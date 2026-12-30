//! Writing while the agent works.
//!
//! - **Enter while a turn runs** queues the message or steers it into the turn, as
//!   `glint.agent.followUp` says; ⌘Enter (Ctrl+Enter on Windows and Linux,
//!   `glint.agent.sendOther`) does the other one. An agent that cannot take a message
//!   mid-turn queues on both keys. A faint hint under the field says which key does what.
//! - **Queued messages** are rows over the field, oldest on top, at most [`ROWS_SHOWN`] with
//!   "+N more" for the rest. Each has ✎ (back into the field), ↑ (stop the turn and send it
//!   now) and ×. When a turn ends well the oldest goes as the next turn; a turn the person
//!   stopped, or that failed, holds them.
//! - **A steered message** shows in the thread at once, marked "steered".
//! - **A reply while a permission card is open**: Enter denies the request and sends the
//!   text with it.
//!
//! The queue itself is [`glint_agent::Session`]'s, one for every agent; it dies with the
//! chat.

use std::time::Instant;

use glint_agent::children::letters;
use glint_agent::{EntryId, FollowUp, Queued, Went};
use glint_platform::num::saturate;
use glint_ui::{IconName, icon};
use gpui_kit::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::AgentView;

/// How many queued messages are drawn over the field; the rest fold into "+N more".
pub const ROWS_SHOWN: usize = 3;

/// What Enter does while a turn runs (`glint.agent.followUp`), as the app sets it.
struct FollowUpSetting(FollowUp);

impl gpui_kit::Global for FollowUpSetting {}

/// Sets what Enter does with a message typed while a turn runs (`glint.agent.followUp`).
pub fn set_follow_up(how: FollowUp, cx: &mut App) {
    cx.set_global(FollowUpSetting(how));
}

/// What Enter does with a message typed while a turn runs: queue, unless the app said.
pub fn follow_up(cx: &App) -> FollowUp {
    cx.try_global::<FollowUpSetting>()
        .map_or(FollowUp::Queue, |setting| setting.0)
}

/// What the hint under the field says while a turn runs, in English (the caller translates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hint {
    /// Enter does `enter`, the other key the other one.
    Keys {
        /// What Enter does.
        enter: FollowUp,
    },
    /// The agent cannot take a message mid-turn: both keys queue.
    CannotSteer,
    /// A permission card is open: Enter denies it and sends the text.
    Deny,
    /// A command that waits for the turn, whichever key sends it.
    Waits,
    /// A question that is answered beside the chat: it neither waits nor steers.
    Beside,
}

impl AgentView {
    /// Whether the field's Enter is a follow-up: the agent's turn runs, or it is between two turns
    /// of its goal.
    pub(super) fn turn_runs(&self) -> bool {
        self.session.thread().is_running() || self.goal_goes_on()
    }

    /// The permission request a reply in the field answers: the first one waiting.
    fn open_card(&self) -> Option<String> {
        self.session
            .thread()
            .pending_permissions()
            .first()
            .map(|pending| pending.request_id.clone())
    }

    /// Enter in the field while a turn runs, `other` for ⌘Enter: queues `text` or steers
    /// it, with what is attached. With a permission card open, Enter answers it instead.
    /// `false`: no turn runs, and the message goes as usual.
    pub(super) fn follow_up(&mut self, text: &str, other: bool, cx: &mut Context<Self>) -> bool {
        // A terminal chat's program takes what is typed itself.
        if !self.offers(super::terminal_chat::Feature::Queue) {
            return false;
        }
        if !self.turn_runs() {
            return false;
        }
        // A command is no answer to the card.
        let command = self.codex_command(text).is_some() || self.session.clears_goal(text);
        if !other
            && !command
            && let Some(request) = self.open_card()
        {
            // The card goes with the reply: Deny, with the text as the reason.
            self.session.deny_with(&request, text, Instant::now());
            self.after_follow_up(cx);
            return true;
        }
        let how = match follow_up(cx) {
            how if other => how.other(),
            how => how,
        };
        let attachments = self.take_attachments_for(text);
        match self
            .session
            .follow_up(text, &attachments, how, Instant::now())
        {
            Went::Steered(_) => {
                // What a message sent at once does: the project's servers read again, and a Find
                // Issues request it carries waits for the turn's end.
                self.reread_project_servers(cx);
                self.request_went(text, cx);
            }
            Went::Queued(_) | Went::Ran => {}
        }
        self.after_follow_up(cx);
        true
    }

    pub(super) fn after_follow_up(&mut self, cx: &mut Context<Self>) {
        self.sync(cx);
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        cx.notify();
    }

    /// ⌘Enter (`glint.agent.sendOther`): while a turn runs, the field's text goes the other
    /// way than Enter's. `false`: no turn runs (the field's own ⌘Enter sends, as Enter
    /// does), or the field is empty.
    pub fn send_other(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.turn_runs() {
            return false;
        }
        let at = self.surface_of(window, cx);
        let text = self.surfaces[at].input.read(cx).value().trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return false;
        }
        if self.kept_in_field(&text, window, cx) {
            return true;
        }
        super::chats_list::wrote(cx.entity_id(), cx);
        self.put_draft("", false, window, cx);
        self.follow_up(&text, true, cx)
    }

    /// The queued message `id` goes now: the running turn stops, as Stop does, and it goes
    /// as soon as it has ended; the others stay queued.
    pub fn send_queued_now(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.session.send_queued_now(id) {
            self.send_due(cx);
            cx.notify();
        }
    }

    /// ⌃Enter (`glint.agent.sendQueuedNow`): the oldest queued message goes now. With none queued,
    /// the first of the other rows over the field does: what came of a chat this one started.
    pub fn send_first_queued_now(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.session.queued().first().map(|queued| queued.id) {
            self.send_queued_now(first, cx);
        } else if let Some(first) = self.news_rows(cx).first() {
            self.send_news(&first.chat, cx);
        }
    }

    /// ✎: the queued message `id` goes back into the field, with what it carries, and
    /// leaves the queue; Enter queues it again, at the end. Text already in the field
    /// stays, after it.
    pub fn edit_queued(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(queued) = self.session.take_queued(id) else {
            return;
        };
        let draft = self.draft.trim().to_string();
        // What another chat wrote, without what Glint put around it: sent again, it is the
        // person's.
        let words = letters::said(&queued.text).unwrap_or_default();
        let text = if draft.is_empty() {
            words.into_owned()
        } else {
            format!("{words}\n\n{draft}")
        };
        self.attachments.extend(queued.attachments);
        // Typed in, so the caret is at its end, where the person goes on writing.
        self.put_draft(&text, true, window, cx);
        self.focus_prompt(window, cx);
        cx.notify();
    }

    /// ⌥↑ at the start of an empty field (`glint.agent.editQueued`): the last queued message
    /// goes back into the field. `false`: the field has text, or nothing is queued.
    pub fn edit_last_queued(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.draft.trim().is_empty() {
            return false;
        }
        let Some(last) = self.session.queued().last().map(|queued| queued.id) else {
            return false;
        };
        self.edit_queued(last, window, cx);
        true
    }

    /// ×: the queued message `id` is dropped.
    pub fn remove_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.session.take_queued(id).is_some() {
            cx.notify();
        }
    }

    /// The messages waiting for the turn to end, oldest first.
    pub fn queued(&self) -> &[Queued] {
        self.session.queued()
    }

    /// Sends the queued message that goes now, if one does, as any message of the person's goes (a
    /// worktree chat's waits for its snapshot).
    pub(super) fn send_due(&mut self, cx: &mut Context<Self>) {
        // A chat whose worktree is gone takes no message, and one putting its files back holds
        // them: the queue waits rather than lose one. One message starts the turn: while it waits
        // to go (a snapshot, a skill's text), the next one stays queued.
        if self.worktree_ended().is_some() || self.restoring_files() || self.messages_wait() {
            return;
        }
        let Some(queued) = self.session.take_due() else {
            return;
        };
        let kept = std::mem::replace(&mut self.attachments, queued.attachments);
        // What a main chat has not heard comes after the person's own message.
        self.turn_before_went(cx);
        self.children.sends_queued = true;
        self.send(&queued.text, cx);
        self.children.sends_queued = false;
        self.attachments = kept;
        cx.notify();
    }

    /// What the hint under the field says, while a turn runs and the field has something
    /// in it.
    pub fn hint(&self, cx: &App) -> Option<Hint> {
        if !self.turn_runs() || (self.draft.trim().is_empty() && self.attachments.is_empty()) {
            return None;
        }
        if self.side_words(&self.draft, cx).is_some() {
            return self.session.no_side().is_none().then_some(Hint::Beside);
        }
        // It neither waits nor steers.
        if self.session.clears_goal(&self.draft) {
            return None;
        }
        if let Some(command) = self.codex_command(&self.draft) {
            return command.waits().then_some(Hint::Waits);
        }
        if self.open_card().is_some() {
            return Some(Hint::Deny);
        }
        if !self.session.can_steer() {
            return Some(Hint::CannotSteer);
        }
        Some(Hint::Keys {
            enter: follow_up(cx),
        })
    }

    /// The hint's words, in the interface's language.
    pub fn hint_text(&self, cx: &App) -> Option<String> {
        let locale = glint_ui::locale(cx);
        let agent = self.session.agent().product();
        let other =
            glint_tools::ui::command_key_text("glint.agent.sendOther", "secondary-enter", cx);
        Some(match self.hint(cx)? {
            Hint::Keys {
                enter: FollowUp::Queue,
            } => glint_l10n::tr!(locale, "Enter to queue · {key} to steer", key = other),
            Hint::Keys {
                enter: FollowUp::Steer,
            } => glint_l10n::tr!(locale, "Enter to steer · {key} to queue", key = other),
            Hint::CannotSteer => glint_l10n::tr!(
                locale,
                "Enter to queue · {agent} cannot take a message mid-turn",
                agent = agent
            ),
            Hint::Waits => glint_l10n::tr!(locale, "Enter to run it after this turn").to_string(),
            Hint::Beside => glint_l10n::tr!(locale, "Enter to ask beside the chat").to_string(),
            Hint::Deny => glint_l10n::tr!(
                locale,
                "Enter to deny and send this to {agent}",
                agent = agent
            ),
        })
    }

    /// The faint hint under the field.
    pub(super) fn render_hint(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let text = self.hint_text(cx)?;
        Some(
            div()
                .debug_selector(|| "agent-queue-hint".into())
                .px(px(12.))
                .pb(px(2.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .truncate()
                .child(SharedString::from(text))
                .into_any_element(),
        )
    }

    /// The queued messages over the field: a row each, oldest on top, the rest folded.
    pub(super) fn render_queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let queued = self.session.queued();
        if queued.is_empty() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let mut rows: Vec<AnyElement> = queued
            .iter()
            .take(ROWS_SHOWN)
            .map(|queued| self.render_queued_row(queued, cx))
            .collect();
        let folded = queued.len().saturating_sub(ROWS_SHOWN);
        if folded > 0 {
            rows.push(
                div()
                    .debug_selector(|| "agent-queue-more".into())
                    .px(px(10.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(glint_l10n::tr!(locale, "+{n} more", n = folded))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .debug_selector(|| "agent-queue".into())
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(4.))
                .py(px(4.))
                .border_b_1()
                .border_color(t.border.subtle)
                .children(rows)
                .into_any_element(),
        )
    }

    /// One queued message: its first line, how many things it carries, and ✎ ↑ ×.
    fn render_queued_row(&self, queued: &Queued, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let id = queued.id;
        // Another chat's words are drawn as words, with whose they are after them.
        let (from, words) = match letters::read_from_parent(&queued.text) {
            Some((from, words)) => (Some(from), words),
            None => (None, queued.text.clone()),
        };
        let first_line = words
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .to_string();
        let attached = queued.attachments.len();
        // The kit's icon button, in a box that tests and scenes find by its name.
        let button = |name: &'static str, button: glint_ui::IconButton| {
            div()
                .debug_selector(move || format!("agent-queued-{name}-{id}"))
                .flex_none()
                .child(button.size(glint_ui::IconButtonSize::Small))
        };
        let edit = glint_ui::IconButton::new(
            ("agent-queued-edit", saturate::<usize>(id)),
            IconName::Pencil,
        )
        .tooltip(glint_l10n::tr!(locale, "Edit", in "message"))
        .on_click(cx.listener(move |this, _, window, cx| this.edit_queued(id, window, cx)));
        let now = glint_ui::IconButton::new(
            ("agent-queued-now", saturate::<usize>(id)),
            IconName::ArrowUp,
        )
        .tooltip(glint_l10n::tr!(locale, "Send Now"))
        .on_click(cx.listener(move |this, _, _, cx| this.send_queued_now(id, cx)));
        let remove =
            glint_ui::IconButton::new(("agent-queued-remove", saturate::<usize>(id)), IconName::X)
                .tooltip(glint_l10n::tr!(locale, "Remove"))
                .on_click(cx.listener(move |this, _, _, cx| this.remove_queued(id, cx)));
        div()
            .id(ElementId::NamedInteger("agent-queued".into(), id))
            .debug_selector(move || format!("agent-queued-{id}"))
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(8.))
            .pr(px(2.))
            .rounded(t.radius.sm)
            .bg(t.surface.hover.opacity(0.5))
            .child(icon(IconName::Clock, px(12.), t.text.faint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.primary)
                    .child(SharedString::from(first_line)),
            )
            .children(from.map(|from| {
                div()
                    .debug_selector(move || format!("agent-queued-from-{id}"))
                    .flex_none()
                    .max_w(px(160.))
                    .truncate()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(super::children::from_words(&from, locale))
            }))
            .when(attached > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(icon(IconName::Paperclip, px(11.), t.text.faint))
                        .child(attached.to_string()),
                )
            })
            .child(button("edit", edit))
            .child(button("now", now))
            .child(button("remove", remove))
            .into_any_element()
    }

    /// The small mark under a message steered into a running turn.
    pub(super) fn render_steered_mark(&self, entry: EntryId, cx: &App) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        div()
            .debug_selector(move || format!("agent-steered-{}", entry.0))
            .flex()
            .items_center()
            .gap(px(3.))
            .text_size(t.font.ui_size_xs)
            .text_color(t.text.faint)
            .child(icon(IconName::CornerDownLeft, px(10.), t.text.faint))
            .child(glint_l10n::tr!(locale, "steered"))
            .into_any_element()
    }
}
