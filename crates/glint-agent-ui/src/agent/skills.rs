//! Skills in every agent's chat: read in the background as a "/" is typed, for the list, and again
//! before a message that calls one goes. What is sent is [`glint_agent::skills`]'s.

use std::path::PathBuf;

use glint_agent::skills::{self, Skill};
use gpui_kit::{App, AppContext as _, Context, Subscription, Task};

use super::AgentView;
use super::slash::ChatCommand;

/// Whether chats call skills their agent does not know (`glint.agent.skills`, which the app
/// sets): they do unless set.
struct Skills(bool);

impl gpui_kit::Global for Skills {}

/// Turns skills on or off (`glint.agent.skills`). Off, a message goes as typed.
/// Every chat hears of a change; the app says it again at every settings change.
pub fn set_skills(on: bool, cx: &mut App) {
    if skills_on(cx) != on {
        cx.set_global(Skills(on));
    }
}

fn skills_on(cx: &App) -> bool {
    cx.try_global::<Skills>().is_none_or(|skills| skills.0)
}

/// The reading for the "/" list.
#[derive(Default)]
pub(super) struct SkillList {
    /// The field held a command at its last change: its skills were read as it began.
    typing: bool,
    reading: Option<Task<()>>,
}

/// Has a chat read its skills as they are turned on, and forget them as they are turned off: a
/// message sent again must not carry one read before.
pub(super) fn register(cx: &mut Context<AgentView>) -> Subscription {
    cx.observe_global::<Skills>(|chat, cx| {
        chat.read_skills(cx);
        cx.notify();
    })
}

impl AgentView {
    /// The field's text changed: the skills are read once as a command begins.
    pub(super) fn skills_typed(&mut self, cx: &mut Context<Self>) {
        let typing = self.draft.starts_with('/');
        if typing && !self.skill_list.typing {
            self.read_skills(cx);
        }
        self.skill_list.typing = typing;
    }

    /// Reads the skills of the chat's folder in the background, for the "/" list and the +
    /// menu.
    pub(super) fn read_skills(&mut self, cx: &mut Context<Self>) {
        if !skills_on(cx) {
            self.skill_list.reading = None;
            self.session.set_skills(Vec::new());
            return;
        }
        let folder = self.session.cwd().to_path_buf();
        let of = folder.clone();
        let read = cx.background_spawn(async move { skills::read_for(&of) });
        self.skill_list.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                // The chat moved into its worktree meanwhile: its message reads them there.
                if this.session.cwd() == folder {
                    this.session.set_skills(read);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The skills the "/" list and the + menu offer: none while they are off, and none named
    /// as a command the chat has of its own, which the name calls.
    pub(super) fn skills_offered(&self, cx: &App) -> impl Iterator<Item = &Skill> {
        let on = skills_on(cx);
        let agent = self.session.agent();
        self.session.skills().filter(move |skill| {
            on && !ChatCommand::ALL
                .iter()
                .any(|command| command.is_for(agent) && command.is_called(&skill.name))
        })
    }

    /// The folder whose skills are to be read before a message saying one of `texts` goes, as
    /// it calls a command the agent has not listed; `None`: they go as they are.
    pub(super) fn skills_wanted<'a>(
        &mut self,
        mut texts: impl Iterator<Item = &'a str>,
        cx: &App,
    ) -> Option<PathBuf> {
        if !skills_on(cx) {
            // Read before it was turned off.
            self.session.set_skills(Vec::new());
            return None;
        }
        texts
            .any(|text| self.session.calls_unknown(text))
            .then(|| self.session.cwd().to_path_buf())
    }

    /// The skills read for messages about to go; none if they were turned off meanwhile.
    pub(super) fn skills_came(&mut self, read: Vec<Skill>, cx: &App) {
        self.session
            .set_skills(if skills_on(cx) { read } else { Vec::new() });
    }
}
