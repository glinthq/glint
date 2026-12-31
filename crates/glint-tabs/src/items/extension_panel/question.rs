//! The answer a person gives in a panel. Questions are supplied by the chat. The guest can offer
//! to show a question, but never gets the form's contents or the ability to submit it.

use super::{Interaction, PanelItem};
use glint_agent_ui::agent::panel::{Answer, Prompt, Question};
use glint_kit::button::Button;
use glint_kit::input::Input;
use glint_l10n::{Locale, tr};
use glint_ui::{Card, IconButton, IconButtonSize, IconName, Kbd, Says as _};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};

/// The longest text the agent's side takes as one answer.
const MOST_BYTES: usize = 4096;

/// Inside a quiet button that stands in line with the title of its row, at its sides.
const SIDE: f32 = 6.;

/// What the person does in the form.
#[derive(Clone, Copy)]
pub(super) enum Press {
    /// The answer with this index: by a press on it, or its number.
    Choice(usize),
    /// "Other…": the person writes an answer of their own.
    Write,
    /// Go on with what is marked or written.
    Next,
    /// Leave this question without an answer.
    Skip,
    /// Send what is answered so far, and skip the rest.
    SendNow,
    /// Go back, or ahead, to the question with this index.
    Turn(usize),
}

/// One question of the form.
#[derive(Default)]
struct Part {
    /// The choices marked now, for a question that does not go at a press.
    picked: Vec<usize>,
    field: Option<Field>,
    /// The field stands in place of "Other…". Only then its text is part of the answer: closed,
    /// it is a draft.
    writing: bool,
    too_long: bool,
    /// What was answered before the form went on to another question.
    answer: Option<Answer>,
}

impl Part {
    /// The words in the field are the answer now, also when the last of them is deleted. They stand
    /// beside the marks only where several answers can be given.
    fn says(&mut self, multiple: bool) {
        self.answer = None;
        if !multiple {
            self.picked.clear();
        }
    }
}

struct Field {
    state: Entity<InputState>,
    _watch: Subscription,
}

/// The form of one request. It stays as long as the request does, drawn or not, and the draft
/// with it.
///
/// shadcn: kit `Questionnaire`. Not used: there a press marks a choice and a button sends it, and
/// here the press itself is the answer, with Undo after it. The box of a choice is an icon and not
/// the kit's `Checkbox`: the whole row is the control, and that would be a second one in it.
pub(super) struct Form {
    question: Question,
    undo_ms: u64,
    parts: Vec<Part>,
    /// The question that is open.
    at: usize,
    focus: FocusHandle,
    away: bool,
    /// The field had the keyboard when the form left the screen.
    back_to_field: bool,
    /// What the agent wrote before it asked.
    pub(super) words: Option<SharedString>,
    /// Whether all of [`Self::words`] is shown.
    pub(super) all_words: bool,
    /// Whether they are more than the row shows at its width.
    pub(super) long_words: bool,
}

impl Form {
    pub(super) fn new(
        question: Question,
        undo_ms: u64,
        words: Option<String>,
        cx: &mut App,
    ) -> Self {
        Self {
            parts: question.items.iter().map(|_| Part::default()).collect(),
            question,
            undo_ms,
            at: 0,
            focus: cx.focus_handle(),
            away: false,
            back_to_field: false,
            words: words.map(SharedString::from),
            all_words: false,
            long_words: false,
        }
    }

    /// Whether the form still answers what `question` asks.
    pub(super) fn answers(&self, question: &Question) -> bool {
        self.question.same_request(question)
    }

    /// The extension can change its mind about the time for Undo.
    pub(super) fn set_undo_ms(&mut self, undo_ms: u64) {
        self.undo_ms = undo_ms
    }

    fn item(&self) -> &Prompt {
        &self.question.items[self.at]
    }

    /// Whether a press on a choice is the answer. Without a way back it only marks the choice.
    fn one_press(&self) -> bool {
        self.undo_ms > 0 && !self.item().multiple
    }

    fn text<'a>(&'a self, index: usize, cx: &'a App) -> Option<SharedString> {
        let text = self.parts[index].field.as_ref()?.state.read(cx).value();
        (!text.trim().is_empty()).then_some(text)
    }

    /// Whether something is written in any of its fields.
    pub(super) fn has_draft(&self, cx: &App) -> bool {
        (0..self.parts.len()).any(|index| self.text(index, cx).is_some())
    }

    /// What is marked or written for the open question now.
    fn given(&self, cx: &App) -> Option<Answer> {
        let part = &self.parts[self.at];
        let picked = part.picked.clone();
        let text = self.text(self.at, cx).filter(|_| part.writing);
        match (picked.is_empty(), text) {
            (true, None) => None,
            (false, None) => Some(Answer::Choice(picked)),
            (true, Some(text)) => Some(Answer::Text(text.to_string())),
            (false, Some(text)) => Some(Answer::Mixed(picked, text.to_string())),
        }
    }

    /// What Enter does while the list has the keyboard: what the person gave already goes first,
    /// then the answer the agent recommends. A form without a way back is not answered by a key of
    /// the list.
    pub(super) fn enter(&self, cx: &App) -> Option<Press> {
        if self.undo_ms == 0 {
            return None;
        }
        if self.given(cx).is_some() {
            return Some(Press::Next);
        }
        // A draft in the closed field is not sent, and nothing else is sent in its place.
        if self.text(self.at, cx).is_some() {
            return Some(Press::Write);
        }
        if let Some(Answer::Choice(had)) = &self.parts[self.at].answer
            && let [index] = had[..]
        {
            return Some(Press::Choice(index));
        }
        self.item().recommended.map(Press::Choice)
    }

    /// Whether `press` is the answer the agent recommends.
    pub(super) fn is_recommended(&self, press: Press) -> bool {
        matches!(press, Press::Choice(index) if self.item().recommended == Some(index))
    }

    /// Whether a press on a choice only marks it.
    pub(super) fn only_marks(&self) -> bool {
        !self.one_press()
    }

    /// Goes on to the next question without an answer. After the last one, all the answers.
    fn go_on(&mut self) -> Option<Vec<Answer>> {
        let count = self.parts.len();
        let mut others = (self.at + 1..count).chain(0..self.at);
        if let Some(next) = others.find(|index| self.parts[*index].answer.is_none()) {
            self.at = next;
            return None;
        }
        Some(self.all(None))
    }

    /// The answers given so far, `open` for the question that is open, and a skip for the rest.
    /// The open question is asked again when the reply is taken back.
    fn all(&mut self, open: Option<Answer>) -> Vec<Answer> {
        let part = &mut self.parts[self.at];
        let open = open.or(part.answer.take());
        let at = self.at;
        let mut answers: Vec<_> = self
            .parts
            .iter()
            .map(|part| part.answer.clone().unwrap_or(Answer::Skip))
            .collect();
        if let Some(open) = open {
            answers[at] = open;
        }
        answers
    }

    /// Whether the open question's text is too long to send. The person reads why.
    fn is_too_long(&mut self, cx: &App) -> bool {
        let text = self.text(self.at, cx);
        let part = &mut self.parts[self.at];
        part.too_long = part.writing && text.is_some_and(|text| text.len() > MOST_BYTES);
        part.too_long
    }

    /// Does what the person pressed. Gives the answers when that was the last thing to do.
    fn press(&mut self, press: Press, cx: &App) -> Option<Vec<Answer>> {
        let (multiple, one_press) = (self.item().multiple, self.one_press());
        let choices = self.item().choices.len();
        let at = self.at;
        match press {
            Press::Choice(index) if index >= choices => None,
            Press::Choice(index) if one_press => {
                self.parts[at].writing = false;
                self.parts[at].answer = Some(Answer::Choice(vec![index]));
                self.go_on()
            }
            Press::Choice(index) => {
                let part = &mut self.parts[at];
                // The marks say more than what was answered before the question was opened again.
                part.answer = None;
                if !multiple {
                    part.picked = vec![index];
                    part.writing = false;
                } else if let Some(place) = part.picked.iter().position(|had| *had == index) {
                    part.picked.remove(place);
                } else {
                    part.picked.push(index);
                    part.picked.sort_unstable();
                }
                None
            }
            Press::Write => {
                // What was answered or marked stays until something is written.
                let draft = self.text(at, cx).is_some();
                let part = &mut self.parts[at];
                part.writing = true;
                if draft {
                    part.says(multiple);
                }
                None
            }
            Press::Next => {
                let answer = self.given(cx)?;
                if self.is_too_long(cx) {
                    return None;
                }
                self.parts[at].answer = Some(answer);
                self.go_on()
            }
            Press::Skip => {
                self.parts[at].answer = Some(Answer::Skip);
                self.go_on()
            }
            Press::SendNow => {
                if self.is_too_long(cx) {
                    return None;
                }
                let open = self.given(cx);
                Some(self.all(open))
            }
            Press::Turn(index) => {
                if self.is_too_long(cx) {
                    return None;
                }
                // What is marked here is this question's answer from now on: left out of the line
                // it folds to, it would be lost without a word.
                if let Some(answer) = self.given(cx) {
                    self.parts[at].answer = Some(answer);
                }
                self.at = index.min(self.parts.len() - 1);
                None
            }
        }
    }

    /// The open question's field, when the person writes in it.
    pub(super) fn field(&self) -> Option<&Entity<InputState>> {
        let part = &self.parts[self.at];
        let field = part.field.as_ref().filter(|_| part.writing)?;
        Some(&field.state)
    }

    fn writes(&self, window: &Window, cx: &App) -> bool {
        self.field()
            .is_some_and(|field| field.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Whether the person answers with the keyboard in this form now.
    pub(super) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// Whether the form has the keyboard and none of its fields takes the keys.
    pub(super) fn takes_numbers(&self, window: &Window, cx: &App) -> bool {
        self.has_keyboard(window, cx) && !self.writes(window, cx)
    }

    /// Whether nothing in the form has the keyboard but the form itself, after a press beside its
    /// buttons.
    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Closes the field, with its draft kept. False when the person does not write in it.
    pub(super) fn stop_writing(&mut self, window: &Window, cx: &App) -> bool {
        let writes = self.writes(window, cx);
        if writes {
            let part = &mut self.parts[self.at];
            part.writing = false;
            part.too_long = false;
            // The words are a draft now, and no longer the answer.
            if matches!(part.answer, Some(Answer::Text(_) | Answer::Mixed(..))) {
                part.answer = None;
            }
        }
        writes
    }

    /// The form leaves the screen with the keyboard in it.
    pub(super) fn leave(&mut self) {
        self.back_to_field = self.field().is_some();
        self.away = true;
    }

    /// The person went on to something else, so the form does not take the keyboard back.
    pub(super) fn let_go(&mut self) {
        self.away = false;
    }

    /// Whether the form took the keyboard with it when it left the screen.
    pub(super) fn is_away(&self) -> bool {
        self.away
    }

    /// The form is on the screen again. Gives what has the keyboard then: the field it was in.
    pub(super) fn come_back(&mut self) -> Option<Entity<InputState>> {
        self.away = false;
        self.field().filter(|_| self.back_to_field).cloned()
    }

    pub(super) fn draw(&self, target: &str, cx: &Context<PanelItem>) -> Div {
        let t = glint_theme::theme(cx);
        let locale = glint_ui::locale(cx);
        let items = self.question.items.iter().enumerate();
        let parts = items.map(|(index, item)| {
            if index == self.at {
                return self.draw_open(target, cx).into_any_element();
            }
            let answer = self.parts[index].answer.as_ref();
            self.draw_line(target, index, item, answer, cx)
        });
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(self.parts.len() > 1, |form| {
                form.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(tr!(
                            locale,
                            "Question {at} of {of}",
                            at = self.at + 1,
                            of = self.parts.len()
                        )),
                )
            })
            .children(parts)
    }

    /// A question that is not open: what was answered, or that it is still to come. A press opens
    /// it.
    fn draw_line(
        &self,
        target: &str,
        index: usize,
        item: &Prompt,
        answer: Option<&Answer>,
        cx: &Context<PanelItem>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let locale = glint_ui::locale(cx);
        let said = answer.map(|answer| {
            let said = item.said(answer);
            SharedString::from(said.unwrap_or_else(|| tr!(locale, "Skipped").to_owned()))
        });
        let (mark, tone) = match said {
            Some(_) => (IconName::Check, t.status.success),
            None => (IconName::Circle, t.text.faint),
        };
        let question = SharedString::from(item.text.clone());
        let whole = match &said {
            Some(said) => SharedString::from(format!("{question}\n{said}")),
            None => question.clone(),
        };
        // The colon stays when the question is cut: without it the two read as one sentence.
        let colon = said.is_some().then_some(":");
        let words = div()
            .flex()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_color(t.text.muted)
                    .child(div().min_w_0().truncate().child(question))
                    .children(colon),
            )
            .children(said.map(|said| {
                div()
                    .min_w_0()
                    .max_w(gpui_kit::relative(0.6))
                    .flex_none()
                    .truncate()
                    .child(said)
            }));
        self.button(("panel-question", index), target, Press::Turn(index), cx)
            .debug_selector(move || format!("panel-question-{index}"))
            .xsmall()
            .justify_start()
            .px(px(SIDE))
            // Its mark stands under the title of the row, and only its fill reaches out.
            .mx(px(-SIDE))
            .child(glint_ui::icon(mark, px(12.), tone))
            .child(words)
            .says(whole)
            .into_any_element()
    }

    /// A quiet button that does `press` in this form.
    fn button(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        target: &str,
        press: Press,
        cx: &Context<PanelItem>,
    ) -> Button {
        let target = target.to_owned();
        Button::new(id).ghost().on_click(
            cx.listener(move |this, _, window, cx| this.press(&target, press, window, cx)),
        )
    }

    fn draw_open(&self, target: &str, cx: &Context<PanelItem>) -> Div {
        let t = glint_theme::theme(cx);
        let locale = glint_ui::locale(cx);
        let (at, item, part) = (self.at, self.item(), &self.parts[self.at]);
        let mut rows: Vec<AnyElement> = (0..item.choices.len())
            .map(|index| self.draw_choice(target, index, cx))
            .collect();
        if self.question.accepts_text {
            rows.push(self.draw_other(target, locale, cx));
        }
        let choices = Card::new("panel-choices")
            .p_0()
            .gap_0()
            .rounded(t.radius.md)
            .border_color(t.border.subtle)
            .bg(t.surface.panel)
            .overflow_hidden()
            .text_size(t.font.ui_size)
            .children(rows.into_iter().enumerate().map(|(index, row)| {
                div()
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(t.border.subtle)
                    })
                    .child(row)
            }));
        let several = self.parts.len() > 1;
        let begun = self.parts.iter().any(|part| part.answer.is_some());
        let last =
            !(0..self.parts.len()).any(|index| index != at && self.parts[index].answer.is_none());
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(
                self.button("panel-skip", target, Press::Skip, cx)
                    .debug_selector(|| "panel-skip".into())
                    .xsmall()
                    .px(px(SIDE))
                    .ml(px(-SIDE))
                    .text_color(t.text.muted)
                    .label(tr!(locale, "Skip")),
            )
            .when(several && begun, |row| {
                row.child(
                    self.button("panel-send-now", target, Press::SendNow, cx)
                        .debug_selector(|| "panel-send-now".into())
                        .xsmall()
                        .label(tr!(locale, "Send now"))
                        .says(tr!(locale, "Send the answers so far and skip the rest")),
                )
            })
            .when(!self.one_press(), |row| {
                let label = match (last, self.undo_ms) {
                    (false, _) => tr!(locale, "Next"),
                    (true, 0) => tr!(locale, "Submit"),
                    (true, _) => tr!(locale, "Send"),
                };
                row.child(div().flex_1()).child(
                    self.button("panel-submit", target, Press::Next, cx)
                        .debug_selector(|| "panel-submit".into())
                        .small()
                        .primary()
                        .label(label)
                        .disabled(self.given(cx).is_none()),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .debug_selector(move || format!("panel-open-question-{at}"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(item.text.clone())),
            )
            .child(choices)
            .when(part.too_long, |form| {
                form.child(
                    div()
                        .debug_selector(|| "panel-text-too-long".into())
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(tr!(locale, "Use at most 4096 bytes per answer.")),
                )
            })
            .child(buttons)
    }

    /// One row of the card: the number, the label with its description, a star at the recommended.
    fn draw_choice(&self, target: &str, index: usize, cx: &Context<PanelItem>) -> AnyElement {
        let t = glint_theme::theme(cx);
        let locale = glint_ui::locale(cx);
        let (at, item, part) = (self.at, self.item(), &self.parts[self.at]);
        // A question opened again shows what was answered.
        let before = part.answer.as_ref().is_some_and(|answer| {
            matches!(answer, Answer::Choice(had) | Answer::Mixed(had, _) if had.contains(&index))
        });
        let picked = part.picked.contains(&index) || (self.one_press() && before);
        let about = item
            .descriptions
            .get(index)
            .filter(|about| !about.is_empty());
        let name = SharedString::from(item.shown(index).to_owned());
        self.choice_row(
            ("panel-choice", at * 100 + index),
            target,
            Press::Choice(index),
            cx,
        )
        .debug_selector(move || format!("panel-choice-{at}-{index}"))
        .accessibility_label(name.clone())
        .aria_toggled(picked.into())
        .open(picked)
        .when(index < 9, |row| {
            row.child(Kbd::new((index + 1).to_string()))
        })
        .when(item.multiple, |row| {
            let (mark, color) = if picked {
                (IconName::SquareCheck, t.text.primary)
            } else {
                (IconName::Square, t.text.muted)
            };
            row.child(glint_ui::icon(mark, px(14.), color))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .child(name)
                .children(about.map(|about| {
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .font_weight(FontWeight::NORMAL)
                        .child(SharedString::from(about.clone()))
                })),
        )
        .when(picked && !item.multiple, |row| {
            row.child(glint_ui::icon(IconName::Check, px(14.), t.text.secondary))
        })
        .when(item.recommended == Some(index), |row| {
            row.child(
                div()
                    .id("recommended")
                    .debug_selector(move || format!("panel-recommended-{at}-{index}"))
                    .says(tr!(locale, "Recommended by the agent"))
                    .child(glint_ui::icon(
                        IconName::StarFill,
                        px(12.),
                        t.status.warning,
                    )),
            )
        })
        .into_any_element()
    }

    /// "Other…", or the field in its place.
    fn draw_other(&self, target: &str, locale: Locale, cx: &Context<PanelItem>) -> AnyElement {
        let t = glint_theme::theme(cx);
        let at = self.at;
        let selector = move || format!("panel-input-{at}");
        let Some(field) = self.field() else {
            let draft = self.text(at, cx);
            return self
                .choice_row(("panel-other", at), target, Press::Write, cx)
                .debug_selector(selector)
                .text_color(t.text.secondary)
                .child(div().flex_none().child(tr!(locale, "Other…")))
                .children(draft.map(|draft| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.muted)
                        .font_weight(FontWeight::NORMAL)
                        .child(draft)
                }))
                .into_any_element();
        };
        let send = self.one_press().then(|| {
            let target = target.to_owned();
            div().debug_selector(|| "panel-submit".into()).child(
                IconButton::new("panel-field-send", IconName::CornerDownLeft)
                    .size(IconButtonSize::Small)
                    .tooltip(tr!(locale, "Send"))
                    .disabled(self.given(cx).is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press(&target, Press::Next, window, cx)
                    })),
            )
        });
        div()
            .debug_selector(selector)
            .p(px(4.))
            .child(
                Input::new(field)
                    .h(px(28.))
                    .when_some(send, |input, send| input.suffix(send)),
            )
            .into_any_element()
    }

    /// A row of the card, as high as its words and at least 32 px.
    fn choice_row(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        target: &str,
        press: Press,
        cx: &Context<PanelItem>,
    ) -> Button {
        self.button(id, target, press, cx)
            .small()
            .w_full()
            .h_auto()
            .min_h(px(32.))
            .py(px(6.))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(0.))
            .justify_start()
    }
}

impl PanelItem {
    /// The person's press in the form of `target`: the form does it, and what it gives goes to the
    /// chat.
    pub(super) fn press(
        &mut self,
        target: &str,
        press: Press,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let writes = matches!(press, Press::Write);
        if writes {
            self.make_field(target, window, cx)
        }
        let Some(form) = self.forms.get_mut(target) else {
            return;
        };
        let (at, wrote) = (form.at, form.writes(window, cx));
        let answers = form.press(press, cx);
        self.settled = form.at != at;
        let field = form.field().cloned();
        let has_keyboard = form.has_keyboard(window, cx);
        // Whether the keyboard can stay where it is. A button that goes with its question takes it
        // along, and the numbers of the next question are the list's keys. The field of a reply
        // that goes keeps it: `keep_keyboard` puts it back there when the reply is undone.
        let stays = has_keyboard
            && if answers.is_some() {
                field.is_some()
            } else {
                form.at == at && !(wrote && field.is_none())
            };
        let (question, undo_ms) = (form.question.clone(), form.undo_ms);
        match field.filter(|_| writes) {
            Some(field) => field.update(cx, |field, cx| field.focus(window, cx)),
            None if stays => {}
            None => window.focus(&self.focus, cx),
        }
        if let Some(answers) = answers {
            let action = Interaction::Answer {
                target: target.to_owned(),
                question: Box::new(question),
                answers,
                undo_ms,
            };
            self.send(action, window, cx);
        }
        cx.notify();
    }

    /// Makes the open question's field, once.
    fn make_field(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.forms.get_mut(target) else {
            return;
        };
        let part = &mut form.parts[form.at];
        if part.field.is_some() {
            return;
        }
        let label = tr!(glint_ui::locale(cx), "Your answer");
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(label));
        let target = target.to_owned();
        let watch = cx.subscribe_in(
            &state,
            window,
            move |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    if let Some(form) = this.forms.get_mut(&target) {
                        let multiple = form.item().multiple;
                        let part = &mut form.parts[form.at];
                        part.too_long = false;
                        part.says(multiple);
                    }
                    cx.notify()
                }
                InputEvent::PressEnter { .. } => this.press(&target, Press::Next, window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        part.field = Some(Field {
            state,
            _watch: watch,
        });
    }
}
