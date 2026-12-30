//! Questions asked beside the chat: `/btw words` in the field, or the command
//! `glint.agent.sideQuestion`. The answers show in a panel over the field, newest at the bottom,
//! and nothing of them goes into the conversation unless the person adds it.
//!
//! - **One at a time**: while a question waits, the next one stays in the panel's field.
//! - **The panel** is a part of each window's surface, as the find bar is: whether it is open,
//!   what is typed in it and where it is scrolled to. The questions are the chat's
//!   ([`glint_agent::Side`]), the same in every window.
//! - **Esc** closes it with the keyboard anywhere in the chat, before it stops a turn. It has a
//!   command of its own, since Stop from the palette must stop.

use std::collections::HashMap;

use glint_agent::auth::LoginMethod;
use glint_agent::{Agent, NoSide, SideFailure, SideQuestion, SideState};
use glint_kit::button::Button;
use glint_kit::shimmer::ShimmerText;
use glint_kit::textarea::Textarea;
use glint_l10n::{Locale, tr};
use glint_platform::num::saturate;
use glint_ui::Says as _;
use glint_ui::markdown::{self, Growing};
use glint_ui::{Card, IconButton, IconButtonSize, IconName, icon};
use gpui_kit::base::input::{InputEvent, TextareaState};
use gpui_kit::base::text::TextViewState;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};

use super::rewind::COPIED_FOR;
use super::{AgentView, REPLY_OPENS, fill};

/// In the chat's key context while the panel is open: Escape there is Close Side Question
/// (`sideQuestionVisible` in `keymap.json`).
pub const KEY_CONTEXT: &str = "sideQuestionVisible";

/// How much of the window's height the panel gets at most.
const HEIGHT_SHARE: f32 = 0.4;

/// What asks a side question in the field, in either agent: Claude Code's name for it and
/// Codex's.
pub(super) const NAMES: [&str; 2] = ["btw", "side"];

/// What the panel keeps of the chat's.
#[derive(Default)]
pub(super) struct ChatSide {
    /// The questions as the windows were last brought in line with them.
    seen: u64,
    /// The answer Copy copied a moment ago.
    copied: Option<u64>,
    _copied_timer: Option<Task<()>>,
}

/// The panel in one window.
#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    /// Its field, made the first time the panel opens there.
    field: Option<Field>,
    scroll: ScrollHandle,
    /// The person scrolled since the last question was asked: the answer leaves the box where
    /// it is.
    scrolled: bool,
    /// The answers as drawn there, by their questions' numbers.
    answers: HashMap<u64, Answer>,
}

struct Field {
    input: Entity<TextareaState>,
    _keys: Entity<Keys>,
}

/// Takes what is typed in the panel's field to the chat, with the field's own window (see
/// `Relay`: the chat is drawn in several).
struct Keys {
    _typed: Subscription,
}

/// The text view of an answer, and the answer it was given.
struct Answer {
    view: Entity<TextViewState>,
    text: String,
    shown: Growing,
}

impl Answer {
    fn takes(&mut self, text: &str, cx: &mut Context<AgentView>) {
        if self.text != text {
            let shown = self.shown.for_view(text, REPLY_OPENS);
            self.view.update(cx, |view, cx| view.set_text(&shown, cx));
            self.text = text.to_owned();
        }
    }
}

/// The panel as a window shows it (tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidePanelText {
    /// The questions, each with its answer or the line in its place.
    pub items: Vec<(String, String)>,
    /// Why nothing can be asked.
    pub note: Option<String>,
    /// What its field holds; `None`: it has none.
    pub field: Option<String>,
    /// What the line under the field says.
    pub under: Option<String>,
}

/// What `text` asks beside the chat, when it calls for that: nothing after a bare `/btw`.
fn called(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, words) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    NAMES.contains(&name).then_some((name, words.trim()))
}

/// An answer as it goes into the chat's field: with its question, as a quote, and a line under
/// it to go on writing in.
fn quoted(item: &SideQuestion) -> String {
    let quote = |text: &str| {
        text.trim()
            .lines()
            .map(|line| format!("> {line}").trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!("{}\n>\n{}\n\n", quote(&item.question), quote(&item.answer))
}

/// Why there is no answer.
fn failure_text(why: &SideFailure, agent: Agent, locale: Locale) -> String {
    let agent = agent.product();
    match why {
        SideFailure::Unsupported => {
            tr!(locale, "This Claude Code has no side questions. Update it.").to_owned()
        }
        SideFailure::SignedOut => tr!(locale, "{agent} is not signed in", agent = agent),
        SideFailure::Lost(machine) => tr!(
            locale,
            "The connection to {machine} is lost",
            machine = machine
        ),
        SideFailure::Empty => tr!(locale, "{agent} gave no answer", agent = agent),
        SideFailure::Ended => tr!(locale, "{agent} ended before it answered", agent = agent),
        SideFailure::Said(text) => text.clone(),
    }
}

impl AgentView {
    // ----- asking -----

    /// What `text` asks beside this chat. A command or a skill of that name, where the agent has
    /// no side questions, is the agent's.
    pub(super) fn side_words<'a>(&self, text: &'a str, cx: &App) -> Option<&'a str> {
        let (name, words) = called(text)?;
        let another = self.session.agent().speaks_acp()
            && (self.session.commands().iter().any(|c| c.name == name)
                || self.skills_offered(cx).any(|skill| skill.name == name));
        (!another && !self.is_terminal()).then_some(words)
    }

    /// Whether the chat has the panel: a terminal chat's program asks its own side questions.
    pub fn takes_side_questions(&self) -> bool {
        !self.is_terminal()
    }

    /// Enter with `text` in the field: a side question is asked, or the panel opens for one, and
    /// the message goes no further. What is attached stays for the next message. `false`:
    /// `text` asks nothing beside the chat.
    pub(super) fn kept_beside(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(words) = self.side_words(text, cx) else {
            return false;
        };
        let at = self.open_side(window, cx);
        // The text stays where the panel only says why nothing can be asked.
        if self.never_beside(glint_ui::locale(cx)).is_some() {
            return true;
        }
        self.put_draft("", false, window, cx);
        if words.is_empty() {
            self.focus_side(at, window, cx);
        } else if !self.ask_side(at, words, cx) {
            // It waits its turn in the panel's field, after what is there.
            let input = self.side_field(at, window, cx);
            let typed = input.read(cx).value().trim_end().to_owned();
            let text = if typed.is_empty() {
                words.to_owned()
            } else {
                format!("{typed}\n{words}")
            };
            input.update(cx, |input, cx| fill(input, &text, window, cx));
            self.focus_side(at, window, cx);
        }
        true
    }

    /// ⌘; (`glint.agent.sideQuestion`): opens the panel with the keyboard in its field. The
    /// chat's field keeps its text.
    pub fn open_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_side_questions() {
            return;
        }
        let at = self.open_side(window, cx);
        if self.never_beside(glint_ui::locale(cx)).is_some() {
            self.focus_prompt(window, cx);
        } else {
            self.focus_side(at, window, cx);
        }
    }

    fn open_side(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.used_in(window);
        let at = self.surface_of(window, cx);
        let panel = &mut self.surfaces[at].side;
        if !std::mem::replace(&mut panel.open, true) {
            panel.scrolled = false;
            self.show_newest_side(at);
        }
        cx.notify();
        at
    }

    fn focus_side(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.side_field(at, window, cx);
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Asks `words`, if they can go now.
    fn ask_side(&mut self, at: usize, words: &str, cx: &mut Context<Self>) -> bool {
        if self.session.no_side().is_some() || !self.session.ask_beside(words) {
            return false;
        }
        self.surfaces[at].side.scrolled = false;
        self.sync_side(cx);
        cx.notify();
        true
    }

    /// Enter in the panel's field: the question goes, unless another waits for its answer.
    fn submit_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.surface_of(window, cx);
        let input = self.side_field(at, window, cx);
        let words = input.read(cx).value().trim().to_owned();
        if !words.is_empty() && self.ask_side(at, &words, cx) {
            input.update(cx, |input, cx| fill(input, "", window, cx));
        }
    }

    /// Asks the question `id` again.
    pub fn ask_side_again(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.session.ask_beside_again(id) {
            for surface in &mut self.surfaces {
                surface.side.scrolled = false;
            }
            self.sync_side(cx);
            cx.notify();
        }
    }

    /// The person signed in: the last question, if it had no answer for want of that, goes
    /// again, as the message that failed does.
    pub(super) fn side_signed_in(&mut self, cx: &mut Context<Self>) {
        let last = self.session.side().items().last();
        if let Some(id) = last
            .filter(|item| item.state == SideState::Failed(SideFailure::SignedOut))
            .map(|item| item.id)
        {
            self.ask_side_again(id, cx);
        }
    }

    /// Takes the question under way back into the panel's field, before what is typed there.
    pub fn cancel_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(words) = self.session.cancel_beside() else {
            return;
        };
        let at = self.surface_of(window, cx);
        let input = self.side_field(at, window, cx);
        let typed = input.read(cx).value().trim().to_owned();
        let text = if typed.is_empty() {
            words
        } else {
            format!("{words}\n{typed}")
        };
        input.update(cx, |input, cx| fill(input, &text, window, cx));
        self.focus_side(at, window, cx);
        self.sync_side(cx);
        cx.notify();
    }

    /// Clear: the questions go, also one under way.
    pub fn clear_side_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session.clear_beside();
        self.sync_side(cx);
        let at = self.surface_of(window, cx);
        self.focus_side(at, window, cx);
        cx.notify();
    }

    /// Esc and × (`glint.agent.closeSideQuestion`): the panel goes and the chat's field has the
    /// keyboard. A question under way goes on. `false`: it is not open.
    pub fn close_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let at = self.surface_of(window, cx);
        if !std::mem::take(&mut self.surfaces[at].side.open) {
            return false;
        }
        self.focus_prompt(window, cx);
        cx.notify();
        true
    }

    /// Whether the panel is open in the window being drawn.
    pub(super) fn side_is_open(&self) -> bool {
        self.surface().side.open
    }

    /// Add to Chat: the question `id` and its answer go into the chat's field as a quote, after
    /// what is there. Nothing is sent.
    pub fn add_side_answer(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.session.side().items().iter().find(|i| i.id == id);
        if let Some(quote) = item.map(quoted) {
            self.append_to_prompt(&quote, window, cx);
        }
    }

    /// Copies the answer to the question `id`; its Copy shows a check for a moment.
    fn copy_side_answer(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(item) = self.session.side().items().iter().find(|i| i.id == id) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(item.answer.clone()));
        self.side.copied = Some(id);
        self.side._copied_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.side.copied = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Why nothing can be asked beside this chat, whatever comes: its agent has no side
    /// questions, or it is only there to read.
    fn never_beside(&self, locale: Locale) -> Option<String> {
        if let Some(NoSide::Agent(agent)) = self.session.no_side() {
            return Some(tr!(
                locale,
                "{agent} has no side questions",
                agent = agent.product()
            ));
        }
        self.worktree_ended().map(super::worktree::Ended::text)
    }

    // ----- what each window keeps -----

    /// The panel's field in the surface `at`, which is `window`'s.
    fn side_field(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(field) = &self.surfaces[at].side.field {
            return field.input.clone();
        }
        let hint = tr!(glint_ui::locale(cx), "Ask about this chat");
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .placeholder(hint)
                .submit_on_enter(true)
        });
        let chat: WeakEntity<Self> = cx.weak_entity();
        let keys = cx.new(|cx| Keys {
            _typed: cx.subscribe_in(
                &input,
                window,
                move |_, _, event: &InputEvent, window, cx| {
                    chat.update(cx, |chat, cx| match event {
                        InputEvent::PressEnter {
                            shift: false,
                            secondary: false,
                        } => chat.submit_side(window, cx),
                        // The line under the field says when Enter waits.
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    })
                    .ok();
                },
            ),
        });
        self.surfaces[at].side.field = Some(Field {
            input: input.clone(),
            _keys: keys,
        });
        input
    }

    /// Brings every window's panel in line with the questions, once they changed.
    pub(super) fn sync_side(&mut self, cx: &mut Context<Self>) {
        let side = self.session.side();
        if std::mem::replace(&mut self.side.seen, side.revision()) == side.revision() {
            return;
        }
        for surface in &mut self.surfaces {
            let answers = &mut surface.side.answers;
            answers.retain(|id, _| side.items().iter().any(|item| item.id == *id));
            for item in side.items() {
                if let Some(answer) = answers.get_mut(&item.id) {
                    answer.takes(&item.answer, cx);
                }
            }
        }
        for at in 0..self.surfaces.len() {
            self.show_newest_side(at);
        }
    }

    /// Another conversation is in the chat's place: its questions are its own.
    pub(super) fn side_replaced(&mut self) {
        self.side.seen = 0;
        for surface in &mut self.surfaces {
            surface.side.answers.clear();
            surface.side.scrolled = false;
        }
    }

    /// Scrolls the newest question to the top of the box, so its answer reads from its start,
    /// unless the person has scrolled.
    fn show_newest_side(&self, at: usize) {
        let panel = &self.surfaces[at].side;
        if let Some(last) = self.session.side().items().len().checked_sub(1)
            && !panel.scrolled
        {
            panel.scroll.scroll_to_top_of_item(last);
        }
    }

    // ----- drawing -----

    /// What the panel shows in `window`; `None`: it is closed there.
    pub fn side_panel(&self, window: &Window, cx: &App) -> Option<SidePanelText> {
        let own = window.window_handle();
        let surface = self.surfaces.iter().find(|s| s.window == own)?;
        if !surface.side.open {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let agent = self.session.agent();
        let items = self.session.side().items().iter().map(|item| {
            let answer = match &item.state {
                SideState::Waiting { .. } if item.answer.is_empty() => {
                    working_text(&item.state, locale).to_owned()
                }
                SideState::Failed(why) => failure_text(why, agent, locale),
                _ => item.answer.clone(),
            };
            (item.question.clone(), answer)
        });
        let never = self.never_beside(locale);
        let field = surface.side.field.as_ref().filter(|_| never.is_none());
        let typed = field.map(|field| field.input.read(cx).value().to_string());
        Some(SidePanelText {
            items: items.collect(),
            under: typed
                .as_deref()
                .map(|typed| self.under_side_field(typed, locale).to_owned()),
            note: never.or_else(|| self.nothing_said(locale)),
            field: typed,
        })
    }

    fn nothing_said(&self, locale: Locale) -> Option<String> {
        (self.session.no_side() == Some(NoSide::NothingSaid))
            .then(|| tr!(locale, "There is nothing to ask about yet.").to_owned())
    }

    /// The faint line under the panel's field, which holds `typed`.
    fn under_side_field(&self, typed: &str, locale: Locale) -> &'static str {
        if self.session.side().waiting().is_some() && !typed.trim().is_empty() {
            tr!(locale, "Enter to ask once this answer is here")
        } else {
            tr!(locale, "Not added to the chat. Uses your plan's limits.")
        }
    }

    /// The panel over the field, in the window being drawn.
    pub(super) fn render_side(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.side_is_open() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let at = self.drawing;
        let never = self.never_beside(locale);
        let input = never.is_none().then(|| self.side_field(at, window, cx));
        let typed = input.as_ref().map(|input| input.read(cx).value());
        let under = typed.map(|typed| self.under_side_field(&typed, locale));
        let items = self.session.side().items().to_vec();
        let note = never.or_else(|| self.nothing_said(locale));
        let height: Pixels = window.viewport_size().height * HEIGHT_SHARE;
        let close = format!(
            "{} ({})",
            tr!(locale, "Close"),
            glint_tools::ui::command_key_text("glint.agent.closeSideQuestion", "escape", cx)
        );
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(icon(IconName::MessageCircle, px(14.), t.text.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text.primary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr!(locale, "Side question")),
            )
            .when(!items.is_empty(), |header| {
                header.child(
                    div()
                        .debug_selector(|| "agent-side-clear".into())
                        .flex_none()
                        .child(
                            Button::new("agent-side-clear")
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Clear", in "side questions"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_side_questions(window, cx)
                                })),
                        ),
                )
            })
            .child(
                div()
                    .debug_selector(|| "agent-side-close".into())
                    .flex_none()
                    .child(
                        IconButton::new("agent-side-close", IconName::Close)
                            .size(IconButtonSize::Small)
                            .tooltip(close)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_side_question(window, cx);
                            })),
                    ),
            );
        let questions: Vec<AnyElement> = items
            .iter()
            .map(|item| self.render_side_question(item, cx))
            .collect();
        let small = |text: SharedString| div().flex_none().text_size(t.font.ui_size_sm).child(text);
        Some(
            Card::new("agent-side")
                .debug_selector(|| "agent-side".into())
                // It alone gives way when the chat is too low for it and the cards under it.
                .flex_shrink(1.)
                .min_h_0()
                .max_h(height)
                .overflow_hidden()
                .child(header)
                .when(!questions.is_empty(), |card| {
                    card.child(
                        div()
                            .id("agent-side-questions")
                            .debug_selector(|| "agent-side-questions".into())
                            .w_full()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .overflow_y_scroll()
                            .track_scroll(&self.surface().side.scroll)
                            .on_scroll(cx.listener(|this, _, window, cx| {
                                let at = this.surface_of(window, cx);
                                this.surfaces[at].side.scrolled = true;
                            }))
                            .children(questions),
                    )
                })
                .children(note.map(|note| {
                    small(note.into())
                        .debug_selector(|| "agent-side-note".into())
                        .text_color(t.text.muted)
                }))
                .children(input.map(|input| {
                    div()
                        .debug_selector(|| "agent-side-field".into())
                        .flex_none()
                        .w_full()
                        .child(Textarea::new(&input))
                }))
                .children(under.map(|under| {
                    small(under.into())
                        .debug_selector(|| "agent-side-under".into())
                        .text_color(t.text.faint)
                }))
                .into_any_element(),
        )
    }

    /// A question, then its answer, or the line in its place, and what can be done with it.
    fn render_side_question(&mut self, item: &SideQuestion, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let id = item.id;
        let answer = (!item.answer.is_empty()).then(|| {
            let view = self.side_answer(item, cx);
            div()
                .debug_selector(move || format!("agent-side-answer-{id}"))
                .w_full()
                .text_color(t.text.primary)
                .child(self.markdown(
                    markdown::view_of(&view).selectable(true),
                    t.text.primary,
                    cx,
                ))
        });
        let row = || div().flex().flex_wrap().items_center().gap(px(6.));
        let below = match &item.state {
            SideState::Waiting { .. } => row()
                .child(ShimmerText::new(working_text(&item.state, locale)).text_color(t.text.muted))
                .child(
                    side_button("cancel", id).child(
                        Button::new(("agent-side-cancel", saturate::<usize>(id)))
                            .ghost()
                            .xsmall()
                            .label(tr!(locale, "Cancel"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_side_question(window, cx)
                            })),
                    ),
                ),
            SideState::Answered => self.render_side_actions(id, cx),
            SideState::Failed(why) => self.render_side_failure(id, why, cx),
        };
        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .debug_selector(move || format!("agent-side-question-{id}"))
                    .w_full()
                    .text_color(t.text.muted)
                    .child(SharedString::from(item.question.clone())),
            )
            .children(answer)
            .child(below)
            .into_any_element()
    }

    /// Copy and Add to Chat, under an answer.
    fn render_side_actions(&self, id: u64, cx: &mut Context<Self>) -> gpui_kit::Div {
        let locale = glint_ui::locale(cx);
        let copied = self.side.copied == Some(id);
        let (glyph, tip) = if copied {
            (IconName::Check, tr!(locale, "Copied"))
        } else {
            (IconName::Copy, tr!(locale, "Copy"))
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                side_button("copy", id).child(
                    IconButton::new(("agent-side-copy", saturate::<usize>(id)), glyph)
                        .size(IconButtonSize::Small)
                        .tooltip(tip)
                        .on_click(cx.listener(move |this, _, _, cx| this.copy_side_answer(id, cx))),
                ),
            )
            // A chat that is only there to read has no field to add to.
            .when(self.worktree_ended().is_none(), |row| {
                row.child(
                    side_button("add", id).child(
                        Button::new(("agent-side-add", saturate::<usize>(id)))
                            .ghost()
                            .xsmall()
                            .label(tr!(locale, "Add to Chat"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.add_side_answer(id, window, cx)
                            })),
                    ),
                )
            })
    }

    /// Why there is no answer, and the way out of it.
    fn render_side_failure(
        &self,
        id: u64,
        why: &SideFailure,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let agent = self.session.agent();
        // While the sign-in goes on, its own card has the buttons.
        let signs_in = *why == SideFailure::SignedOut && !self.is_signing_in();
        let updates = *why == SideFailure::Unsupported;
        // One question at a time: the next one is under way.
        let again = self.session.side().waiting().is_none();
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .when(signs_in, |row| {
                row.child(
                    side_button("sign-in", id).child(
                        Button::new(("agent-side-sign-in", saturate::<usize>(id)))
                            .outline()
                            .xsmall()
                            .label(tr!(locale, "Sign In"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_sign_in(LoginMethod::Claude, cx)
                            })),
                    ),
                )
            })
            // The chat's card, with the same choices, is there only when the chat needs it.
            .when(signs_in && agent == Agent::Claude, |row| {
                row.child(
                    side_button("sign-in-console", id).child(
                        Button::new(("agent-side-sign-in-console", saturate::<usize>(id)))
                            .ghost()
                            .xsmall()
                            .label(tr!(locale, "Use API Billing"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_sign_in(LoginMethod::Console, cx)
                            })),
                    ),
                )
            })
            .when(signs_in && agent == Agent::Codex, |row| {
                row.child(
                    side_button("sign-in-key", id).child(
                        Button::new(("agent-side-sign-in-key", saturate::<usize>(id)))
                            .ghost()
                            .xsmall()
                            .label(tr!(locale, "Use an API Key"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.enter_api_key(window, cx)),
                            ),
                    ),
                )
            })
            .when(updates, |row| {
                row.child(
                    side_button("update", id).child(
                        Button::new(("agent-side-update", saturate::<usize>(id)))
                            .outline()
                            .xsmall()
                            .label(tr!(locale, "Update in Terminal"))
                            .says(agent.update_command())
                            .on_click(cx.listener(|this, _, _, cx| this.run_update_command(cx))),
                    ),
                )
            })
            .when(again, |row| {
                row.child(
                    side_button("again", id).child(
                        Button::new(("agent-side-again", saturate::<usize>(id)))
                            .ghost()
                            .xsmall()
                            .label(tr!(locale, "Try Again"))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.ask_side_again(id, cx)),
                            ),
                    ),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .debug_selector(move || format!("agent-side-error-{id}"))
                    .w_full()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.status.error)
                    .child(failure_text(why, agent, locale)),
            )
            .child(buttons)
    }

    /// The text view of an answer in the window being drawn, made the first time it is drawn
    /// there.
    fn side_answer(
        &mut self,
        item: &SideQuestion,
        cx: &mut Context<Self>,
    ) -> Entity<TextViewState> {
        let answers = &mut self.surfaces[self.drawing].side.answers;
        if let Some(answer) = answers.get(&item.id) {
            return answer.view.clone();
        }
        let mut shown = Growing::default();
        let view =
            cx.new(|cx| TextViewState::markdown(&shown.for_view(&item.answer, REPLY_OPENS), cx));
        let answer = Answer {
            view: view.clone(),
            text: item.answer.clone(),
            shown,
        };
        answers.insert(item.id, answer);
        view
    }
}

/// What stands where the answer will.
fn working_text(state: &SideState, locale: Locale) -> &'static str {
    match state {
        SideState::Waiting { retrying: true } => tr!(locale, "Trying again…"),
        _ => tr!(locale, "Answering…"),
    }
}

/// The box a button of the question `id` is found by in tests and scenes.
fn side_button(name: &'static str, id: u64) -> gpui_kit::Div {
    div()
        .debug_selector(move || format!("agent-side-{name}-{id}"))
        .flex_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_asks_with_either_name() {
        for (text, words) in [
            ("/btw", Some("")),
            ("/side", Some("")),
            (" /btw  why so? ", Some("why so?")),
            ("/side\nwhy\nso", Some("why\nso")),
            ("/btwx", None),
            ("btw why", None),
            ("why /btw", None),
        ] {
            assert_eq!(called(text).map(|(_, words)| words), words, "{text:?}");
        }
    }
}
