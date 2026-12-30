//! The Loop part of the Overview: the check, the rounds and what each of them left. What it says is
//! [`crate::rounds`]'s.

use std::time::SystemTime;

use glint_kit::button::Button;
use glint_kit::input::Input;
use glint_kit::link::Link;
use glint_l10n::tr;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, px};

use super::TaskPanel;
use super::gates::tagged;
use crate::rounds::{LoopNote, LoopPart, LoopSetup, ROUNDS_SHOWN, RoundRow, loop_of, loop_part};
use crate::{TaskEntry, WorkEvent};

/// The part's two fields.
pub(super) struct LoopFields {
    /// The task they belong to.
    number: u32,
    /// The check and the rounds they were filled from, so a change on disk fills them again.
    from: (String, u32),
    check: Entity<InputState>,
    rounds: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// What the panel keeps of the shown task's loop.
#[derive(Default)]
pub(super) struct LoopView {
    /// What the host says it does now.
    note: Option<LoopNote>,
    /// What the host says of loops in this project.
    setup: LoopSetup,
    /// Opened or closed by the person; until then it is open while there is a loop.
    open: Option<bool>,
    /// "Show All" was clicked under the rounds.
    all: bool,
    fields: Option<LoopFields>,
}

impl LoopView {
    /// What the host says the loop does now.
    pub(super) fn note(&self) -> Option<&LoopNote> {
        self.note.as_ref()
    }

    /// Another task is shown.
    pub(super) fn another_task(&mut self) {
        self.open = None;
        self.all = false;
    }
}

/// The field's text for a number of rounds: empty is no limit.
fn rounds_text(rounds: u32) -> String {
    if rounds == 0 {
        String::new()
    } else {
        rounds.to_string()
    }
}

/// The number of rounds the field says; `None` when it is not a number.
fn rounds_of(text: &str) -> Option<u32> {
    match text.trim() {
        "" => Some(0),
        text => text.parse().ok(),
    }
}

impl TaskPanel {
    /// What the shown task's loop does now, and what the host says of loops here.
    pub fn set_loop(&mut self, note: Option<LoopNote>, setup: LoopSetup, cx: &mut Context<Self>) {
        if self.rounds.note != note || self.rounds.setup != setup {
            self.rounds.note = note;
            self.rounds.setup = setup;
            cx.notify();
        }
    }

    /// The Loop part of the shown task, as it would be drawn now; `None`: it has none.
    pub fn loop_part(&self, cx: &gpui_kit::App) -> Option<LoopPart> {
        loop_part(
            self.entry.as_ref()?,
            self.rounds.note.as_ref(),
            &self.rounds.setup,
            SystemTime::now(),
            glint_ui::locale(cx),
        )
    }

    /// Whether the Loop part is open: the person's choice, else while the task has a loop.
    pub fn loop_open(&self, cx: &gpui_kit::App) -> bool {
        self.rounds
            .open
            .unwrap_or_else(|| self.loop_part(cx).is_some_and(|part| part.on))
    }

    /// Opens or closes the Loop part.
    pub fn toggle_loop(&mut self, cx: &mut Context<Self>) {
        self.rounds.open = Some(!self.loop_open(cx));
        cx.notify();
    }

    /// Opens the Loop part with the keyboard in its Check field (`glint.work.startLoop`).
    /// `false`: the shown task cannot have a loop.
    pub fn open_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.loop_part(cx).is_none() {
            return false;
        }
        self.show_tab(super::PanelTab::Overview, cx);
        self.rounds.open = Some(true);
        self.ensure_loop_fields(window, cx);
        if let Some(fields) = &self.rounds.fields {
            fields.check.update(cx, |f, cx| f.focus(window, cx));
        }
        cx.notify();
        true
    }

    /// Types `check` and `rounds` into the part's fields (tests; the person types them).
    pub fn type_loop(
        &mut self,
        check: &str,
        rounds: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_loop_fields(window, cx);
        if let Some(fields) = &self.rounds.fields {
            let (check, rounds) = (check.to_owned(), rounds.to_owned());
            fields
                .check
                .update(cx, |f, cx| f.set_value(check, window, cx));
            fields
                .rounds
                .update(cx, |f, cx| f.set_value(rounds, window, cx));
        }
        cx.notify();
    }

    /// The check and the rounds as typed: `None` without a command or with rounds that are no
    /// number.
    fn typed_loop(&self, cx: &gpui_kit::App) -> Option<(u32, String, u32)> {
        let entry = self.entry.as_ref().filter(|e| e.writable())?;
        let fields = self
            .rounds
            .fields
            .as_ref()
            .filter(|f| f.number == entry.number())?;
        let check = fields.check.read(cx).value().trim().to_owned();
        let rounds = rounds_of(&fields.rounds.read(cx).value())?;
        (!check.is_empty()).then_some((entry.number(), check, rounds))
    }

    /// Start Loop, Loop After Approval or Continue: nothing without a command.
    pub fn start_loop(&mut self, cx: &mut Context<Self>) {
        let offered = self.loop_part(cx).is_some_and(|part| part.start.is_some());
        let Some((number, check, rounds)) = self.typed_loop(cx).filter(|_| offered) else {
            return;
        };
        // The same check goes on where it stood, as Continue on the card does.
        let same = self
            .entry
            .as_ref()
            .and_then(loop_of)
            .and_then(Result::ok)
            .is_some_and(|l| {
                l.is_on() && !l.log.is_empty() && l.check == check && l.rounds == rounds
            });
        cx.emit(if same {
            WorkEvent::StartTask(number)
        } else {
            WorkEvent::StartLoop(number, check, rounds)
        });
    }

    /// Writes the Rounds field for a loop that goes on.
    fn save_rounds(&mut self, cx: &mut Context<Self>) {
        let Some((number, _, rounds)) = self.typed_loop(cx) else {
            return;
        };
        let known = self
            .entry
            .as_ref()
            .and_then(loop_of)
            .and_then(Result::ok)
            .filter(|l| l.is_on() && l.rounds != rounds);
        if known.is_some() {
            cx.emit(WorkEvent::SetLoopRounds(number, rounds));
        }
    }

    /// Opens the chat of round `n`.
    pub fn open_round(&mut self, n: u32, cx: &mut Context<Self>) {
        let row = self
            .loop_part(cx)
            .and_then(|part| part.rounds.into_iter().find(|row| row.n == n))
            .and_then(|row| self.round_chat(&row));
        if let Some(chat) = row {
            cx.emit(WorkEvent::OpenChat(chat));
        }
    }

    /// The chat of a round, as the window knows it by its session.
    fn round_chat(&self, row: &RoundRow) -> Option<glint_agent_ui::agent::chats_list::Row> {
        let id = row.chat.as_deref()?;
        let document = self.entry.as_ref()?.task.file.document.as_ref()?;
        let chat = document["chats"]
            .as_array()?
            .iter()
            .find(|chat| chat["id"].as_str() == Some(id))?;
        self.chats
            .iter()
            .find(|row| {
                row.session.is_some()
                    && row.session.as_deref() == chat["session"].as_str()
                    && Some(row.agent.as_str()) == chat["agent"].as_str()
            })
            .cloned()
    }

    /// Makes the fields for the shown task, or fills them again when its loop changed on disk.
    pub(super) fn ensure_loop_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .entry
            .as_ref()
            .filter(|_| self.loop_part(cx).is_some_and(|p| p.unreadable.is_none()))
        else {
            self.rounds.fields = None;
            return;
        };
        let number = entry.number();
        let from = match loop_of(entry) {
            Some(Ok(l)) => (l.check, l.rounds),
            _ => (String::new(), self.rounds.setup.rounds),
        };
        if let Some(fields) = &mut self.rounds.fields
            && fields.number == number
        {
            if fields.from != from {
                let (check, rounds) = from.clone();
                fields.from = from;
                fields
                    .check
                    .update(cx, |f, cx| f.set_value(check, window, cx));
                fields
                    .rounds
                    .update(cx, |f, cx| f.set_value(rounds_text(rounds), window, cx));
            }
            return;
        }
        let no_limit = tr!(glint_ui::locale(cx), "No limit").to_string();
        let check = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("cargo clippy --all-targets -- -D warnings")
                .default_value(from.0.clone())
        });
        let rounds = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(no_limit)
                .default_value(rounds_text(from.1))
        });
        let subscriptions = vec![
            cx.subscribe_in(&check, window, |this, _, event, _, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.start_loop(cx),
                _ => {}
            }),
            cx.subscribe_in(&rounds, window, |this, _, event, _, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.save_rounds(cx),
                _ => {}
            }),
        ];
        self.rounds.fields = Some(LoopFields {
            number,
            from,
            check,
            rounds,
            _subscriptions: subscriptions,
        });
    }

    /// The part (selector `task-loop`): one line while it is closed.
    pub(super) fn render_loop(
        &self,
        entry: &TaskEntry,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let part = self.loop_part(cx)?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let open = self.loop_open(cx);
        let number = entry.number();
        let small = |color| div().text_size(t.font.ui_size_sm).text_color(color);
        let heading = glint_tools::ui::section_heading(
            "task-loop-heading".into(),
            None,
            Some(!open),
            Some(std::rc::Rc::new(
                cx.listener(|this, _, _, cx| this.toggle_loop(cx)),
            )),
            &t,
        )
        .debug_selector(|| "task-loop-heading".into())
        .gap(px(8.))
        .text_color(t.text.secondary)
        .child(
            div()
                .flex_none()
                .child(tr!(locale, "Loop", in "task").to_string()),
        )
        .child(
            small(t.text.faint)
                .flex_1()
                .min_w_0()
                .truncate()
                .child(format!("· {}", tr!(locale, "work until a check passes"))),
        );
        let whole = div()
            .debug_selector(|| "task-loop".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(heading);
        if !open {
            return Some(whole.into_any_element());
        }
        if let Some(why) = part.unreadable {
            return Some(
                whole
                    .child(
                        div()
                            .whitespace_normal()
                            .text_color(t.status.error)
                            .child(why),
                    )
                    .into_any_element(),
            );
        }
        let fields = self.rounds.fields.as_ref().filter(|f| f.number == number)?;
        let bad_rounds = rounds_of(&fields.rounds.read(cx).value()).is_none();
        let ready = self.typed_loop(cx).is_some();
        let past = part.start.is_none() && !part.on;
        let form =
            (!past).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(small(t.text.faint).child(tr!(locale, "Check", in "loop").to_string()))
                    .child(
                        div()
                            .debug_selector(|| "task-loop-check".into())
                            .font_family(t.font.code_family.clone())
                            .child(Input::new(&fields.check).disabled(!part.editable)),
                    )
                    .child(small(t.text.faint).child(tr!(locale, "Rounds", in "loop").to_string()))
                    .child(
                        div()
                            .debug_selector(|| "task-loop-rounds".into())
                            .w(px(120.))
                            .child(Input::new(&fields.rounds).disabled(!entry.writable())),
                    )
                    .when(bad_rounds, |d| {
                        d.child(small(t.status.error).child(
                            tr!(locale, "Write a number, or nothing for no limit.").to_string(),
                        ))
                    })
                    .children(
                        part.asks
                            .clone()
                            .map(|asks| small(t.text.faint).whitespace_normal().child(asks)),
                    )
            });
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        if let Some(label) = part.start.clone() {
            buttons = buttons.child(tagged(
                "task-loop-start",
                // The Next step card has the main Continue: two primary buttons say one thing
                // twice.
                Button::new("task-loop-start")
                    .outline()
                    .small()
                    .map(|b| if part.on { b.outline() } else { b.primary() })
                    .label(label)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| this.start_loop(cx))),
            ));
        }
        if part.check_now {
            buttons = buttons.child(tagged(
                "task-loop-check-now",
                Button::new("task-loop-check-now")
                    .small()
                    .outline()
                    .label(tr!(locale, "Check Now").to_string())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorkEvent::CheckNow(number)))),
            ));
        }
        if part.on && entry.writable() {
            buttons = buttons.child(tagged(
                "task-loop-off",
                Button::new("task-loop-off")
                    .small()
                    .ghost()
                    .label(tr!(locale, "Turn Off", in "loop").to_string())
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(WorkEvent::TurnLoopOff(number))),
                    ),
            ));
        }
        let checked = part.checked.map(|(how, last, output)| {
            self.loop_line(
                "check".into(),
                tr!(locale, "Check", in "loop").to_string(),
                (how, t.text.secondary),
                last,
                None,
                Some(output),
                cx,
            )
        });
        let hidden = part.rounds.len().saturating_sub(ROUNDS_SHOWN);
        let shown = if self.rounds.all {
            part.rounds.len()
        } else {
            ROUNDS_SHOWN
        };
        let rows: Vec<AnyElement> = part
            .rounds
            .iter()
            .take(shown)
            .map(|row| {
                let how = if row.about.is_empty() {
                    row.how.clone()
                } else {
                    format!("{} · {}", row.how, row.about)
                };
                let color = if row.passed {
                    t.status.success
                } else {
                    t.text.secondary
                };
                self.loop_line(
                    row.n.to_string(),
                    tr!(locale, "Round {round}", round = row.n),
                    (how, color),
                    row.last.clone(),
                    self.round_chat(row).map(|_| row.n),
                    row.output.clone(),
                    cx,
                )
            })
            .collect();
        let more = (hidden > 0 && !self.rounds.all).then(|| {
            tagged(
                "task-loop-all",
                Button::new("task-loop-all")
                    .ghost()
                    .small()
                    .label(tr!(locale, "Show All").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rounds.all = true;
                        cx.notify();
                    })),
            )
        });
        Some(
            whole
                .children(form)
                .child(buttons)
                .children(checked)
                .children(rows)
                .children(more)
                .into_any_element(),
        )
    }

    /// A round (or the check no round ended with): its name, how it ended,
    /// Output, and the check's last line under them. A click on the row opens its chat.
    #[allow(clippy::too_many_arguments)]
    fn loop_line(
        &self,
        id: String,
        name: String,
        (how, color): (String, gpui_kit::Hsla),
        last: String,
        chat: Option<u32>,
        output: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let row_id = format!("task-loop-round-{id}");
        let name_id = format!("{row_id}-name");
        let name = match chat {
            Some(n) => Link::new(SharedString::from(format!("{row_id}-chat")))
                .inline(true)
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.open_round(n, cx)))
                .into_any_element(),
            None => div()
                .text_color(t.text.secondary)
                .child(name)
                .into_any_element(),
        };
        let output = output.map(|path| {
            let selector = format!("task-loop-output-{id}");
            div().debug_selector(move || selector).child(
                Button::new(SharedString::from(format!("{row_id}-output")))
                    .ghost()
                    .xsmall()
                    .label(tr!(locale, "Output", in "check").to_string())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        // The row under it opens the chat.
                        cx.stop_propagation();
                        cx.emit(WorkEvent::OpenFile(path.clone()));
                    })),
            )
        });
        div()
            .id(SharedString::from(row_id.clone()))
            .debug_selector(move || row_id)
            .when_some(chat, |d, n| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_round(n, cx)))
            })
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .debug_selector(move || name_id)
                            .flex_none()
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(color)
                            .child(how),
                    )
                    .children(output.map(|output| output.flex_none())),
            )
            .when(!last.is_empty(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(last),
                )
            })
            .into_any_element()
    }
}
