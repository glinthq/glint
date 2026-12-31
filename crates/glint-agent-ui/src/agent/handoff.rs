//! Continuing a chat in another agent.
//!
//! The chat's agent menu ("Continue in…" ▸) and `/continue` start it, between turns only; the
//! palette's Continue in Another Agent… writes `/continue ` in the field. A new chat with the
//! chosen agent opens beside this one ([`AgentEvent::ContinuedIn`],
//! [`AgentView::adopt_continuation`]), in the same folder; a worktree passes to it, since a
//! worktree lives with one chat. This chat stays to read and sends nothing more: its field gives
//! way to "Continued in Codex →". The new chat starts with a card that says where it came from and
//! how much of the history goes with the person's first message ([`glint_agent::handoff`] picks it
//! and the session puts it in front of that message).

use glint_agent::Agent;
use glint_agent::handoff::{self, Handoff};
use glint_agent::history::SessionSummary;
use glint_kit::link::Link;
use glint_l10n::Locale;
use glint_ui::{Card, IconName, icon};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, EntityId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Task, Window, div, px,
};
use serde_json::{Value, json};

use super::main_chat::{MainChat, can_be_main};
use super::worktree::Ended;
use super::{AgentEvent, AgentView, WorktreeInfo};
use glint_tools::agents;

/// A chat carried over from this one, for the host to open beside it.
pub struct Continuation {
    agent: Agent,
    title: Option<String>,
    from: ContinuedFrom,
    worktree: Option<WorktreeInfo>,
    history: String,
    /// The chats this one started, which go with it.
    family: Option<String>,
    /// The project it is the main chat of, which the new one is then.
    main: Option<MainChat>,
}

impl Continuation {
    /// The agent it goes on in.
    pub fn agent(&self) -> Agent {
        self.agent
    }

    /// The chat it came from.
    pub fn from(&self) -> &ContinuedFrom {
        &self.from
    }

    /// The worktree that passes to it.
    pub fn worktree(&self) -> Option<&WorktreeInfo> {
        self.worktree.as_ref()
    }

    /// What goes in front of the person's first message.
    pub fn history(&self) -> &str {
        &self.history
    }
}

/// The chat a continued chat came from: its card names it, and a click brings it back.
#[derive(Clone, Debug, PartialEq)]
pub struct ContinuedFrom {
    /// Its agent.
    pub agent: Agent,
    /// Its title, when it had one.
    pub title: Option<String>,
    /// Items of its thread carried over.
    pub carried: usize,
    /// Items in its thread.
    pub total: usize,
    /// The chat, while this one knows it.
    pub chat: Option<EntityId>,
    /// Its session as Past Chats lists it: what reopens it once it is closed.
    pub session: Option<SessionSummary>,
}

/// Where a chat went on: its last line names the agent, and a click goes there.
#[derive(Clone, Debug, PartialEq)]
pub struct ContinuedIn {
    /// The agent it went on in.
    pub agent: Agent,
    /// The new chat, while this one knows it.
    pub chat: Option<EntityId>,
}

/// What a chat knows about being carried over.
#[derive(Default)]
pub(super) struct ChatHandoff {
    /// Made, waiting for the host to open it.
    continuation: Option<Continuation>,
    /// This chat goes on from another one.
    pub(super) from: Option<ContinuedFrom>,
    /// This chat went on in another one.
    pub(super) to: Option<ContinuedIn>,
    /// Writing the whole thread to its file.
    _write: Option<Task<()>>,
}

impl AgentView {
    /// The installed agents this chat can continue in: every listed agent but its own whose CLI was
    /// not found missing; a main chat only in one that takes its role.
    pub fn continue_targets(&self, cx: &App) -> Vec<Agent> {
        let own = self.agent();
        agents::list(cx)
            .into_iter()
            .map(|info| info.agent)
            .filter(|agent| *agent != own && !self.is_missing(*agent))
            .filter(|agent| !self.is_main_chat() || can_be_main(*agent))
            .collect()
    }

    /// Why the chat cannot continue in another agent now, in `locale`; `None`: it can.
    pub fn continue_blocked(&self, locale: Locale) -> Option<String> {
        // No turn to stop, then: Stop is the workflow's own.
        if self.runs_workflow() && !self.session.thread().is_running() {
            return Some(glint_l10n::tr!(locale, "Stop the workflow first").to_owned());
        }
        if self.is_working() {
            return Some(glint_l10n::tr!(locale, "Stop the agent first").to_owned());
        }
        if let Some(ended) = self.worktree_ended() {
            return Some(ended.text());
        }
        // The new chat would have to work in this one's worktree, which is not here.
        if self.works_there() {
            let why = "Not in a chat that works on another machine";
            return Some(glint_l10n::translate(locale, why).to_string());
        }
        if !handoff::has_items(self.session.thread().entries()) {
            return Some(glint_l10n::tr!(locale, "Nothing to carry over yet").to_owned());
        }
        None
    }

    /// Continues the chat in `agent`: the host opens a new chat of it beside this one with
    /// the history to carry over and this chat's worktree, and then tells this chat
    /// ([`continued_as`](Self::continued_as)), which stays to read from then on. Nothing
    /// happens while it cannot ([`continue_blocked`](Self::continue_blocked)) or for an
    /// agent not among [`continue_targets`](Self::continue_targets); and this chat stays
    /// as it is until the new one is open.
    pub fn continue_in(&mut self, agent: Agent, window: &mut Window, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        if self.continue_blocked(locale).is_some() || !self.continue_targets(cx).contains(&agent) {
            return;
        }
        self.used_in(window);
        let own = self.agent();
        let title = self.title();
        // A chat without a session yet is named by the moment: entity ids start again
        // with each run, and an earlier chat's file must not be written over.
        let id = self.known_session().map(str::to_string).unwrap_or_else(|| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            format!("{now}-{}", cx.entity_id().as_u64())
        });
        let file = handoff::file_in(&handoff::folder(), &id);
        let entries = self.session.thread().entries();
        let Handoff {
            carried,
            total,
            history,
        } = handoff::prepare(entries, own.product(), &file);
        // The whole thread, for the agent to read what was left out: written off the UI
        // thread (it takes a moment; the person has yet to write the first message).
        let transcript =
            handoff::transcript(entries, own.product(), title.as_deref().unwrap_or("Chat"));
        let write = cx.background_spawn(async move {
            if let Err(error) = handoff::write(&file, &transcript) {
                log::warn!("agent chat: the carried-over chat was not written: {error}");
            }
        });
        self.handoff._write = Some(cx.spawn(async move |_, _| write.await));
        // The worktree goes with the conversation; this chat lets it go once the new one has it.
        let worktree = self.worktree.worktree.clone();
        self.handoff.continuation = Some(Continuation {
            agent,
            title: title.clone(),
            from: ContinuedFrom {
                agent: own,
                title,
                carried,
                total,
                chat: Some(cx.entity_id()),
                session: self.summary(),
            },
            worktree,
            history,
            family: self.hand_family_over(),
            main: self.main_chat().cloned(),
        });
        cx.emit(AgentEvent::ContinuedIn);
    }

    /// The chat made, for the host to open ([`adopt_continuation`](Self::adopt_continuation)).
    pub fn take_continuation(&mut self) -> Option<Continuation> {
        self.handoff.continuation.take()
    }

    /// The host opened the chat `chat` this one went on in, with `agent`: this chat lets
    /// its worktree go (two agents writing one folder at once would trip each other),
    /// sends nothing more, and its last line goes there.
    pub fn continued_as(&mut self, agent: Agent, chat: EntityId, cx: &mut Context<Self>) {
        self.worktree.worktree = None;
        self.worktree.preview = None;
        self.worktree.card = None;
        self.worktree.ended = Some(Ended::Continued(agent.product().to_owned()));
        self.handoff.to = Some(ContinuedIn {
            agent,
            chat: Some(chat),
        });
        self.family_handed_over(cx);
        self.leave_main_chat(cx);
        self.check_tab(cx);
        cx.notify();
    }

    /// `glint.agent.continueIn`: the field asks `/continue `, whose list names the agents the
    /// chat can go on in (or why it cannot now).
    pub fn offer_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.used_in(window);
        self.set_prompt("/continue ", window, cx);
        self.focus_prompt(window, cx);
    }

    /// Makes this new chat the continuation `continuation`: its agent, the old chat's
    /// title and worktree, the history waiting for the first message, and its card.
    pub fn adopt_continuation(
        &mut self,
        continuation: Continuation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Continuation {
            agent,
            title,
            from,
            worktree,
            history,
            family,
            main,
        } = continuation;
        // Before its agent is made ready, which is told its role then.
        let title = title.filter(|_| main.is_none());
        if let Some(main) = main {
            self.be_main_chat(main, cx);
        }
        if agent != self.agent() {
            self.switch_agent(agent, true, cx);
        }
        if let Some(info) = worktree {
            self.take_worktree(info, cx);
        }
        self.custom_title = title;
        self.session.carry_history(history);
        if let Some(family) = family {
            self.take_family(family, cx);
        }
        // Its row right under the chat it came from, in the list of chats.
        if let Some(chat) = from.chat {
            super::chats_list::place_after(cx.entity_id(), chat, cx);
        }
        self.handoff.from = Some(from);
        self.focus_prompt(window, cx);
        self.check_tab(cx);
        cx.notify();
    }

    /// The chat this one went on from.
    pub fn continued_from(&self) -> Option<&ContinuedFrom> {
        self.handoff.from.as_ref()
    }

    /// Brings the chat this one went on from to the front (the card's click).
    pub fn open_continued_from(&mut self, cx: &mut Context<Self>) {
        let Some(from) = &self.handoff.from else {
            return;
        };
        let chat = from.chat.or_else(|| {
            let session = from.session.as_ref()?;
            let me = cx.entity_id();
            super::chats_list::chats(cx)
                .read(cx)
                .live()
                .into_iter()
                .find(|chat| {
                    chat.entity_id() != me
                        && chat.read(cx).known_session() == Some(session.id.as_str())
                })
                .map(|chat| chat.entity_id())
        });
        cx.emit(AgentEvent::ShowChat {
            chat,
            session: from.session.clone(),
        });
    }

    /// Brings the chat this one went on in to the front (the last line's click): the chat,
    /// or after a restart the live chat that names this one's session as its origin.
    pub fn open_continued_in(&mut self, cx: &mut Context<Self>) {
        let Some(to) = &self.handoff.to else {
            return;
        };
        let live = super::chats_list::chats(cx).read(cx).live();
        // The chat while it is open; once closed (or after a restart), the open chat that
        // names this one's session as where it came from.
        let chat = to
            .chat
            .filter(|chat| live.iter().any(|open| open.entity_id() == *chat))
            .or_else(|| {
                let mine = self.known_session()?.to_string();
                live.iter()
                    .find(|chat| {
                        chat.read(cx)
                            .continued_from()
                            .and_then(|from| from.session.as_ref())
                            .is_some_and(|session| session.id == mine)
                    })
                    .map(|chat| chat.entity_id())
            });
        if chat.is_some() {
            cx.emit(AgentEvent::ShowChat {
                chat,
                session: None,
            });
        }
    }

    // ----- across a restart -----

    /// What the tab keeps: where this chat went on from or in, and the history still waiting
    /// for the first message.
    pub(super) fn saved_handoff(&self) -> (Value, Value, Value) {
        let from = self.handoff.from.as_ref().map(|from| {
            json!({
                "agent": from.agent.as_str(),
                "title": from.title,
                "carried": from.carried,
                "total": from.total,
                "session": from.session.as_ref().map(super::rewind::kept_session),
            })
        });
        let to = self
            .handoff
            .to
            .as_ref()
            .map(|to| json!({ "agent": to.agent.as_str() }));
        (
            from.unwrap_or(Value::Null),
            to.unwrap_or(Value::Null),
            self.session
                .carried_history()
                .map_or(Value::Null, |history| Value::String(history.to_string())),
        )
    }

    /// Takes back what [`saved_handoff`](Self::saved_handoff) kept.
    pub(super) fn restore_handoff(&mut self, state: &Value, cx: &App) {
        if let Some(from) = state.get("continuedFrom").filter(|from| from.is_object()) {
            let count = |key: &str| {
                from.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0)
            };
            if let Some(agent) = from
                .get("agent")
                .and_then(Value::as_str)
                .and_then(|id| agents::find(id, cx))
            {
                self.handoff.from = Some(ContinuedFrom {
                    agent,
                    title: from
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    carried: count("carried"),
                    total: count("total"),
                    chat: None,
                    session: from
                        .get("session")
                        .and_then(|kept| super::rewind::read_kept_session(kept, cx)),
                });
            }
        }
        if let Some(history) = state.get("carried").and_then(Value::as_str) {
            self.session.carry_history(history.to_string());
        }
        if let Some(agent) = state
            .get("continuedIn")
            .and_then(|to| to.get("agent"))
            .and_then(Value::as_str)
            .and_then(|id| agents::find(id, cx))
        {
            self.handoff.to = Some(ContinuedIn { agent, chat: None });
            self.worktree.ended = Some(Ended::Continued(agent.product().to_owned()));
        }
    }

    // ----- drawing -----

    /// A continued chat's card: where it came from, its title, and how much went with it; a
    /// click goes back there.
    pub(super) fn render_continued_from(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let from = self.handoff.from.as_ref()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let mut parts = vec![glint_l10n::tr!(
            locale,
            "Continued from {agent}",
            agent = from.agent.product()
        )];
        if let Some(title) = from
            .title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
        {
            parts.push(title.to_string());
        }
        parts.push(glint_l10n::tr!(
            locale,
            "{carried} of {total} messages carried over",
            carried = from.carried,
            total = from.total
        ));
        let text = SharedString::from(parts.join(" · "));
        let chat = cx.entity().downgrade();
        let opens = from.chat.is_some() || from.session.is_some();
        let words = if opens {
            div()
                .debug_selector(|| "agent-continued-from-link".into())
                .min_w_0()
                .child(
                    Link::new("agent-continued-from-link")
                        .inline(true)
                        .min_w_0()
                        .child(text)
                        .on_click(move |_, window, cx| {
                            chat.update(cx, |this, cx| {
                                this.used_in(window);
                                this.open_continued_from(cx)
                            })
                            .ok();
                        }),
                )
        } else {
            div().min_w_0().child(text)
        };
        Some(
            Card::new("agent-continued-from")
                .debug_selector(|| "agent-continued-from".into())
                .mb(px(10.))
                .flex_row()
                .items_start()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.secondary)
                .child(div().pt(px(2.)).child(icon(
                    IconName::ArrowRightLeft,
                    px(12.),
                    t.text.muted,
                )))
                .child(words)
                .into_any_element(),
        )
    }

    /// The line in place of the field once the chat went on in another agent: "Continued in
    /// Codex →", which goes there.
    pub(super) fn render_continued_in(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let to = self.handoff.to.as_ref()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let text = SharedString::from(format!(
            "{} →",
            glint_l10n::tr!(locale, "Continued in {agent}", agent = to.agent.product())
        ));
        let chat = cx.entity().downgrade();
        // A link only while the chat it went on in is open: closed, it says where only.
        let live = super::chats_list::chats(cx).read(cx).live();
        let opens = to
            .chat
            .is_some_and(|chat| live.iter().any(|open| open.entity_id() == chat))
            || self.known_session().is_some_and(|mine| {
                live.iter().any(|open| {
                    open.read(cx)
                        .continued_from()
                        .and_then(|from| from.session.as_ref())
                        .is_some_and(|session| session.id == mine)
                })
            });
        let words = if opens {
            Link::new("agent-continued-in-link")
                .inline(true)
                .child(text)
                .on_click(move |_, window, cx| {
                    chat.update(cx, |this, cx| {
                        this.used_in(window);
                        this.open_continued_in(cx)
                    })
                    .ok();
                })
                .into_any_element()
        } else {
            div().child(text).into_any_element()
        };
        Some(
            div()
                .debug_selector(|| "agent-continued-in".into())
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .py(px(8.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(icon(IconName::ArrowRightLeft, px(12.), t.text.muted))
                .child(words)
                .into_any_element(),
        )
    }
}
