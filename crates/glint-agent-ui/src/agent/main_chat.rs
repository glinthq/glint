//! A project's main chat, what is the chat's own part of it. The app keeps which chat it is, opens
//! it and does what its own tools ask ([`run_calls_with`]); the rest is an ordinary [`AgentView`]
//! that starts chats as any other does ([`super::children`]), with these differences:
//!
//! - it is named "Main Chat", talks to Claude Code or Codex, and works in the project's folder;
//! - its agent is told its role and the project's memory, and the chats it starts the memory
//!   ([`glint_agent::main_chat::Told`]);
//! - what it was told in a turn that failed is news again, and news it was not woken with goes
//!   with the person's next message;
//! - it is not woken while no window of its project is open ([`set_open_projects`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_agent::Agent;
use glint_agent::children::access;
use glint_agent::children::family::TaskStands;
use glint_agent::children::letters::{self, Came};
use glint_agent::children::main_tools::MainCall;
use glint_agent::children::server::Request;
use glint_agent::main_chat::Told;
use gpui_kit::{App, Context, Entity, Window};

pub use super::children::about::TaskWaits;
use super::children::{Stands, family, family_mut, save};
use super::handoff::ChatHandoff;
use super::{AgentEvent, AgentView};
use glint_tools::agents;

/// What its tab and its row say, in English; drawn in the interface's language.
pub const TITLE: &str = glint_l10n::en!("Main Chat");

/// Which project's main chat a chat is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainChat {
    /// The id its record gives it, which is also its family's.
    pub id: String,
    /// The project's main checkout.
    pub project: PathBuf,
}

/// Does what a tool only main chats have asks for, and answers it.
pub type RunCall = Rc<dyn Fn(&Entity<AgentView>, MainCall, Request, &mut App)>;

/// What the app says of main chats.
#[derive(Default)]
struct Hosted {
    run: Option<RunCall>,
    /// The projects a window of is open.
    open: BTreeSet<PathBuf>,
}

impl gpui_kit::Global for Hosted {}

/// Hands the calls of the main chats' own tools to `run`.
pub fn run_calls_with(run: RunCall, cx: &mut App) {
    cx.default_global::<Hosted>().run = Some(run);
}

/// Says which projects (their main checkouts) have a window open: only their main chats are
/// woken.
pub fn set_open_projects(open: BTreeSet<PathBuf>, cx: &mut App) {
    if cx
        .try_global::<Hosted>()
        .is_none_or(|hosted| hosted.open != open)
    {
        cx.default_global::<Hosted>().open = open;
    }
}

pub(super) fn runs_calls(cx: &App) -> Option<RunCall> {
    cx.try_global::<Hosted>()?.run.clone()
}

/// Whether `agent` can be a main chat's: it takes the instructions Glint gives.
pub fn can_be_main(agent: Agent) -> bool {
    matches!(agent, Agent::Claude | Agent::Codex)
}

// ----- what the app asks of the record of started chats -----

/// The id that record knows the main chat of `project` by, when the app's own record of it is
/// lost: the chats it started, and what waits for it, are still its project's.
pub fn known(project: &Path, cx: &App) -> Option<String> {
    super::children::main_families(cx)
        .find(|family| family.project.as_deref() == Some(project))
        .map(|family| family.id.clone())
}

/// How many of the chats and tasks the main chat `id` started have something it has not heard.
pub fn waiting(id: &str, cx: &App) -> usize {
    family(id, cx).map_or(0, |family| family.with_news().count())
}

/// The tasks the main chat `id` made, by their numbers in Work.
pub fn tasks(id: &str, cx: &App) -> Vec<u32> {
    family(id, cx)
        .into_iter()
        .flat_map(|family| family.tasks())
        .filter_map(|task| letters::task_number(&task.id))
        .collect()
}

/// The main chat `id` made the task `number`: it hears what comes of it.
pub fn add_task(id: &str, number: u32, title: &str, cx: &mut App) {
    if let Some(family) = family_mut(id, cx) {
        family.add_task(number, title);
        save(cx);
    }
}

/// The main chat `id` moves the task `number` to `stage` itself: that it is there is no news to it.
pub fn moves_task(id: &str, number: u32, stage: &str, cx: &mut App) {
    if let Some(family) = family_mut(id, cx) {
        family.moves_task(number, stage);
    }
}

/// The task `number` did not move after all.
pub fn task_stayed(id: &str, number: u32, cx: &mut App) {
    if let Some(family) = family_mut(id, cx) {
        family.task_stayed(number);
    }
}

/// Work was read: the tasks of the main chat `id` stand as `stands` says, and those of `gone`
/// are no more. What is new wakes it, as the end of a chat does.
pub fn tasks_stand(id: &str, stands: &[TaskStands], gone: &[u32], cx: &mut App) {
    let Some(family) = family_mut(id, cx) else {
        return;
    };
    let mut changed = !gone.is_empty();
    for number in gone {
        family.drop_task(*number);
    }
    for task in stands {
        changed |= family.task_stands(task);
    }
    if changed {
        super::children::tell(id, cx);
    }
}

impl AgentView {
    /// Makes this new chat its project's main one: before its agent starts.
    pub fn be_main_chat(&mut self, main: MainChat, cx: &mut Context<Self>) {
        self.set_told(
            Some(Told {
                project: main.project.clone(),
                is_main: true,
            }),
            cx,
        );
        super::children::keep_main_family(&main, cx);
        let id = main.id.clone();
        self.children.main = Some(main);
        self.start_in_project();
        self.take_family(id, cx);
        // Its tools are not an ordinary chat's.
        self.refresh_mcp_now(cx);
    }

    /// The project this is the main chat of.
    pub fn main_chat(&self) -> Option<&MainChat> {
        self.children.main.as_ref()
    }

    /// The chat's title as the interface shows it: a main chat's in `locale`.
    pub fn shown_title(&self, locale: glint_l10n::Locale) -> Option<String> {
        if self.is_main_chat() {
            return Some(glint_l10n::tr!(locale, "Main Chat").to_owned());
        }
        self.title()
    }

    /// What the mode menu says of the mode a main chat is in, when that lets it only read: so do
    /// the chats it starts. `None`: they may do more, or this is no main chat.
    pub fn chats_only_read(&self, locale: glint_l10n::Locale) -> Option<&'static str> {
        let reads = access::step(self.agent(), self.session.mode()) == access::Step::Read;
        (self.is_main_chat() && reads)
            .then(|| glint_l10n::tr!(locale, "The chats it starts change nothing either"))
    }

    /// Whether this is a project's main chat.
    pub fn is_main_chat(&self) -> bool {
        self.children.main.is_some()
    }

    /// Whether another chat may open in this one's place: it is blank, and no main chat, which
    /// stays its project's.
    pub fn takes_a_chat(&self) -> bool {
        self.is_blank() && !self.is_main_chat()
    }

    /// What this chat's agent is told beside Glint's other instructions, from its next start on.
    pub(super) fn set_told(&mut self, told: Option<Told>, _: &mut Context<Self>) {
        self.session.set_told(told.clone());
        self.children.told = told;
    }

    /// The chat went on in another one, which is the main chat now.
    pub(super) fn leave_main_chat(&mut self, cx: &mut Context<Self>) {
        if self.children.main.take().is_some() {
            self.set_told(None, cx);
            self.refresh_mcp_now(cx);
        }
    }

    /// The agents and profiles this chat can be switched to: a main chat only those that take
    /// its role.
    pub fn picks(&self, cx: &App) -> Vec<agents::Pick> {
        let mut picks = agents::picks(cx);
        if self.is_main_chat() {
            picks.retain(|pick| can_be_main(pick.agent));
        }
        picks
    }

    /// Gives the main chat an empty conversation, with the same agent, model and mode: the
    /// conversation so far is a past chat. The chats it started go on, and the memory stays.
    pub fn start_main_chat_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.children.main.as_ref().map(|main| main.id.clone()) else {
            return;
        };
        // Nothing of the old conversation comes back into the new one.
        self.cancel_retry();
        self.children.unread = false;
        self._restore = None;
        self.opening = None;
        self.resuming = None;
        self.handoff = ChatHandoff::default();
        self.custom_title = None;
        if let Some(family) = family_mut(&id, cx) {
            // What the turn that ends here was told, the new conversation has not heard.
            family.turn_failed();
            family.session = serde_json::Value::Null;
        }
        self.start_over(window, cx);
        self.children.kept = None;
        save(cx);
    }

    /// The main chat rests: what it was told in the turn that ended it knows now, or, when the
    /// turn failed, is told again.
    pub(super) fn settle_what_was_told(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.children.main.as_ref().map(|main| main.id.clone()) else {
            return;
        };
        // Its row says how many results wait.
        self.check_tab(cx);
        let given = family(&id, cx).is_some_and(|family| family.has_given());
        if !given || self.stands() != Stands::Rests {
            return;
        }
        let failed = matches!(self.came_after(None), Some((Came::Failed, _)));
        if let Some(family) = family_mut(&id, cx) {
            if failed {
                family.turn_failed();
            } else {
                family.turn_went();
            }
        }
        save(cx);
        cx.notify();
    }

    /// Whether a window of the main chat's project is open; `true` for any other chat.
    pub(super) fn has_a_window(&self, cx: &App) -> bool {
        self.children.main.as_ref().is_none_or(|main| {
            cx.try_global::<Hosted>()
                .is_some_and(|hosted| hosted.open.contains(&main.project))
        })
    }

    /// `text`, the person's message to a main chat, with what that has not heard before it: the
    /// chat was not woken with it. An agent's own command goes as it is, and so does a queued
    /// message, which the news comes after.
    pub(super) fn with_what_waits(&mut self, text: &str, cx: &mut Context<Self>) -> Option<String> {
        let id = self.children.main.as_ref()?.id.clone();
        if self.children.sends_queued || letters::is_letter(text) || text.starts_with('/') {
            return None;
        }
        let news = family_mut(&id, cx)?.take_news();
        if news.is_empty() {
            return None;
        }
        super::children::answer_waits_later(&id, cx);
        save(cx);
        Some(letters::with_words(&letters::results(&news), text))
    }

    /// `text`, a message of a turn that failed, as it goes again: what a main chat was told with
    /// it is news once more and goes as such, not a second time inside the message.
    pub(super) fn told_again(&mut self, text: &str, cx: &mut Context<Self>) -> String {
        let Some(id) = self.children.main.as_ref().map(|main| main.id.clone()) else {
            return text.to_owned();
        };
        let words = letters::split_words(text).map(|(_, words)| words.to_owned());
        if words.is_none() && letters::read_results(text).is_none() {
            return text.to_owned();
        }
        let Some(family) = family_mut(&id, cx) else {
            return text.to_owned();
        };
        family.turn_failed();
        if let Some(words) = words {
            // Sending them puts the news before them.
            return words;
        }
        let news = family.take_news();
        if news.is_empty() {
            return text.to_owned();
        }
        super::children::answer_waits_later(&id, cx);
        save(cx);
        letters::results(&news)
    }

    /// A queued message goes right after a turn that ended well: the main chat knows what it was
    /// told in that one, whatever becomes of the next.
    pub(super) fn turn_before_went(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.children.main.as_ref().map(|main| main.id.clone()) else {
            return;
        };
        if !self.session.thread().last_turn_went_well() {
            return;
        }
        if let Some(family) = family_mut(&id, cx).filter(|family| family.has_given()) {
            family.turn_went();
            save(cx);
        }
    }

    /// The last message went again as it was (after a sign-in or an update): what a main chat is
    /// told in it is no news besides.
    pub(super) fn went_again(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.children.main.as_ref().map(|main| main.id.clone()) else {
            return;
        };
        let last = self.session.thread().entries().iter().rev();
        let text = last.into_iter().find_map(|entry| match &entry.kind {
            glint_agent::EntryKind::User { text, .. } => Some(text.as_str()),
            _ => None,
        });
        let told = text.and_then(|text| {
            letters::read_results(letters::split_words(text).map_or(text, |(results, _)| results))
        });
        let Some(told) = told else {
            return;
        };
        if let Some(family) = family_mut(&id, cx) {
            family.given_again(&told);
            save(cx);
        }
    }

    /// The conversation this chat goes on in was not read back. A main chat says so, and its
    /// record keeps naming that conversation until the person writes here.
    pub(super) fn conversation_unread(&mut self, why: &str, cx: &mut Context<Self>) {
        if !self.is_main_chat() || !self.holds_nothing() {
            return;
        }
        self.children.unread = true;
        self.session.note_error(glint_l10n::tr!(
            glint_ui::locale(cx),
            "This chat's conversation could not be read: {why}. Glint tries again when it next starts. Your next message here starts a new conversation.",
            why = why.trim_end_matches('.')
        ));
        self.sync(cx);
    }

    /// Whether the conversation its record names was not read back, and none is in its place.
    pub fn is_unread(&self) -> bool {
        self.children.unread && self.known_session().is_none()
    }

    /// Follows a reply's link to a chat this one started or to a task of the project, by the
    /// ids its agent knows them by. `false`: `href` is neither.
    pub(super) fn open_by_id(&mut self, href: &str, cx: &mut Context<Self>) -> bool {
        let started = self
            .children
            .family
            .as_deref()
            .and_then(|id| family(id, cx))
            .is_some_and(|family| family.child(href).is_some());
        if started {
            self.open_child_chat(href, cx);
            return true;
        }
        match letters::task_number(href).filter(|_| self.is_main_chat()) {
            Some(number) => {
                cx.emit(AgentEvent::ShowTask { number });
                true
            }
            None => false,
        }
    }
}
