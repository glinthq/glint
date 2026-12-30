//! How a side question reaches the chat's agent and its answer comes back. The list itself is
//! [`crate::side`].

use std::time::Instant;

use serde_json::Value;

use super::{Session, codex_cwd, codex_servers, fork_of};
use crate::agent::Agent;
use crate::codex::{self, SideEvent};
use crate::protocol::{self, Control, Refusal, SideAnswer};
use crate::side::{NoSide, Side, SideFailure};
use crate::thread::EntryKind;

/// What the ids of the side questions' requests to Claude Code begin with: they take no number
/// of the chat's requests.
const REQUEST: &str = "glint_side_";

/// Whether `request` is a side question's.
pub(super) fn is_request(request: &str) -> bool {
    request.starts_with(REQUEST)
}

impl Session {
    /// The questions asked beside the chat.
    pub fn side(&self) -> &Side {
        &self.side
    }

    /// Why nothing can be asked beside this chat now; `None` when something can.
    pub fn no_side(&self) -> Option<NoSide> {
        if self.agent.speaks_acp() {
            return Some(NoSide::Agent(self.agent));
        }
        let said = self
            .thread
            .entries()
            .iter()
            .any(|entry| matches!(entry.kind, EntryKind::User { .. }));
        // A message shown and not sent yet, or one no session came of, is nothing the agent
        // knows.
        let known = self.session_id().is_some() || self.fork.is_some() || self.thread.is_running();
        (!said || !known).then_some(NoSide::NothingSaid)
    }

    /// Asks `question` beside the chat, starting its agent if it does not run. `false`: nothing
    /// is asked, for there is another under way, no words, or a reason ([`Self::no_side`]).
    pub fn ask_beside(&mut self, question: &str) -> bool {
        let question = question.trim();
        if question.is_empty() || self.side.waiting().is_some() || self.no_side().is_some() {
            return false;
        }
        let id = self.side.ask(question);
        self.goes_beside(id);
        true
    }

    /// Asks the question `id` again, which had no answer. A Claude Code that was not signed in,
    /// or too old, is started anew for it, unless it works.
    pub fn ask_beside_again(&mut self, id: u64) -> bool {
        if self.no_side().is_some() {
            return false;
        }
        let Some(why) = self.side.again(id) else {
            return false;
        };
        if matches!(why, SideFailure::SignedOut | SideFailure::Unsupported)
            && self.process.is_some()
            && !self.thread.is_working(Instant::now())
            && !self.has_background_agents()
        {
            self.drop_process();
            self.side.again(id);
        }
        self.goes_beside(id);
        true
    }

    /// Takes back the question under way. Returns its words.
    pub fn cancel_beside(&mut self) -> Option<String> {
        let question = self.side.take_back()?;
        self.stop_beside();
        Some(question)
    }

    /// Forgets the questions asked beside the chat, also one under way.
    pub fn clear_beside(&mut self) {
        self.stop_beside();
        self.side.clear();
    }

    /// The agent works no more on a question under way, and forgets those before it.
    fn stop_beside(&mut self) {
        if let Some((request, _)) = self.side_request.take()
            && let Some(process) = &self.process
        {
            process.send(protocol::withdraw_line(&request));
        }
        if let Some(client) = &mut self.codex {
            client.drop_side();
        }
    }

    /// Sends the question `id`, which waits.
    fn goes_beside(&mut self, id: u64) {
        // What the lost connection cut off is still cut off: only the chat's own next message
        // goes on from it.
        let lost = self.lost;
        self.ensure_started();
        self.lost = lost;
        let with_earlier = self.side.with_earlier(id);
        if self.agent == Agent::Codex {
            let resume = self.codex_thread();
            let settings = codex_settings!(self, resume.as_deref());
            let question = self
                .side
                .waiting()
                .map(|item| item.question.as_str())
                .unwrap_or_default();
            if let Some(client) = &mut self.codex {
                client.ask_beside(id, question, with_earlier, &settings);
                let told = client.take_side_events();
                self.side_told(told);
            }
            return;
        }
        if let Some(process) = &self.process {
            let request = format!("{REQUEST}{}", protocol::message_uuid());
            process.send(protocol::control_line(
                &request,
                &Control::SideQuestion(with_earlier),
            ));
            self.side_request = Some((request, id));
        }
    }

    /// The question under way, which goes again ([`Self::goes_again`]) once its agent was
    /// replaced.
    pub(super) fn waits_beside(&self) -> Option<u64> {
        self.side.waiting().map(|item| item.id)
    }

    pub(super) fn goes_again(&mut self, question: Option<u64>) {
        if let Some(id) = question
            && self.side.again(id).is_some()
        {
            self.goes_beside(id);
        }
    }

    /// The agent was let go of: it will not answer.
    pub(super) fn side_lost(&mut self) {
        self.side_request = None;
        if let Some(id) = self.waits_beside() {
            self.side.failed(id, SideFailure::Ended);
        }
    }

    /// Claude Code ends by itself, with `code` and the words `why`. Whether a question under
    /// way says it all: the chat was idle, and has nothing to say of it.
    pub(super) fn side_ends(&mut self, code: Option<i32>, why: &str, now: Instant) -> bool {
        self.side_request = None;
        let Some(id) = self.waits_beside() else {
            return false;
        };
        self.side.failed(id, self.end_of(code, why));
        !self.thread.is_working(now)
    }

    /// What the end of the agent means to a question under way.
    fn end_of(&self, code: Option<i32>, why: &str) -> SideFailure {
        match &self.remote {
            Some(remote) if code == Some(glint_platform::remote::SSH_FAILED) => {
                SideFailure::Lost(remote.name.clone())
            }
            _ => SideFailure::Said(why.to_string()),
        }
    }

    /// Claude Code answered the request `request`, maybe one taken back since.
    pub(super) fn side_answered(&mut self, request: &str, result: Result<Value, Refusal>) {
        if let Some((_, id)) = self.side_request.take_if(|(asked, _)| asked == request) {
            self.side
                .claude_answered(id, result.map(|answer| SideAnswer::read(&answer)));
        }
    }

    pub(super) fn side_goes_on(&mut self, request: &str, retrying: bool) {
        if let Some((_, id)) = self
            .side_request
            .as_ref()
            .filter(|(asked, _)| asked == request)
        {
            self.side.retrying(*id, retrying);
        }
    }

    /// News of Codex's side thread.
    pub(super) fn side_told(&mut self, events: Vec<codex::SideEvent>) {
        for event in events {
            match event {
                SideEvent::Writes(id, answer) => self.side.writes(id, &answer),
                SideEvent::Answered(id) => self.side.answered(id),
                SideEvent::Failed(id, why) => self.side.failed(id, why),
                SideEvent::Ended(id, code, why) => {
                    let why = self.end_of(code, &why);
                    self.side.failed(id, why);
                }
            }
        }
    }
}
