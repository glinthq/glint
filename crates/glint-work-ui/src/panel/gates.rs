//! The loop's two gates, drawn in the Overview; what they decide and say is [`crate::gates`]'s.

use glint_kit::button::Button;
use glint_kit::input::Input;
use glint_l10n::tr;
use glint_ui::{IconName, icon};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window, div, px,
};

use super::TaskPanel;
use crate::gates::{GateField, ReviewLineState, ReviewPart};
use crate::{TaskEntry, WorkEvent};

impl TaskPanel {
    /// Opens the field under the gate card; Enter sends what it holds.
    pub fn open_gate_field(
        &mut self,
        field: GateField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |f, cx| f.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, move |this, input, event, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let text = input.read(cx).value().trim().to_string();
                this.send_gate_field(field, text, cx);
            }
        });
        self.set_gate_field(Some((field, input)), subscription, cx);
    }

    /// Sends `text` through the open gate field (Back to Research, Send Back) and closes
    /// it. Empty text sends nothing.
    pub fn send_gate_field(&mut self, field: GateField, text: String, cx: &mut Context<Self>) {
        if let Some(number) = self.task().map(TaskEntry::number)
            && !text.is_empty()
        {
            cx.emit(match field {
                GateField::BackToResearch => WorkEvent::BackToResearch(number, text),
                GateField::SendBack => WorkEvent::SendBack(number, text),
            });
        }
        self.close_gate_field(cx);
    }

    /// The Review part of the Overview: the reviewer's round, its findings as whole sentences with
    /// who fixed each, open ones first, the agent's own review, and the lessons the branch adds
    /// with Keep and Skip. What to do about it is the Next step card's, above.
    pub(super) fn render_review(
        &self,
        review: &ReviewPart,
        number: u32,
        writable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        // One finding: its state in a narrow column, then the whole sentence, wrapped, and
        // who or which round in muted words after it.
        let line = |state: String, color, text: String, who: Option<String>| {
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(color)
                        .child(state),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(t.text.secondary)
                        .child(text)
                        .children(who.map(|who| {
                            div()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .child(who)
                        })),
                )
                .into_any_element()
        };
        let mut lines: Vec<(u8, AnyElement)> = Vec::new();
        let mut total = 0;
        if let Some(part) = &review.reviewer {
            for finding in &part.lines {
                total += 1;
                let round = tr!(locale, "round {round}", round = part.round);
                let (order, state, color, who) = match finding.state {
                    ReviewLineState::OwnerOnly => (
                        0,
                        tr!(locale, "only you").to_string(),
                        t.status.warning,
                        round,
                    ),
                    ReviewLineState::Open => (
                        1,
                        tr!(locale, "open", in "finding").to_string(),
                        t.status.warning,
                        round,
                    ),
                    ReviewLineState::FixedByBuilder => (
                        2,
                        tr!(locale, "fixed", in "finding").to_string(),
                        t.status.success,
                        tr!(locale, "the builder, after a send-back").to_string(),
                    ),
                    ReviewLineState::FixedByReviewer => (
                        2,
                        tr!(locale, "fixed", in "finding").to_string(),
                        t.status.success,
                        tr!(locale, "the reviewer").to_string(),
                    ),
                    ReviewLineState::Moved => (
                        3,
                        tr!(locale, "moved").to_string(),
                        t.text.faint,
                        tr!(locale, "to a task of its own").to_string(),
                    ),
                };
                lines.push((order, line(state, color, finding.text.clone(), Some(who))));
            }
        }
        for finding in &review.findings {
            total += 1;
            let (order, state, color) = if finding.open {
                (1, tr!(locale, "open", in "finding"), t.status.warning)
            } else {
                (2, tr!(locale, "fixed", in "finding"), t.status.success)
            };
            lines.push((
                order,
                line(
                    state.to_string(),
                    color,
                    finding.title.clone(),
                    Some(finding.place.clone()),
                ),
            ));
        }
        // Open first; within a state, as written.
        lines.sort_by_key(|(order, _)| *order);
        let round = review.reviewer.as_ref().map(|part| {
            let text = if part.working {
                tr!(
                    locale,
                    "Reviewer at work · round {round}",
                    round = part.round
                )
            } else {
                tr!(locale, "Reviewer · round {round}", round = part.round)
            };
            div()
                .debug_selector(|| "task-reviewer-round".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(t.text.faint)
                .child(if part.working {
                    glint_ui::spinner(px(12.), t.text.faint, cx)
                } else {
                    icon(IconName::ShieldCheck, px(12.), t.text.faint).into_any_element()
                })
                .child(text)
        });
        let lessons = review
            .reviewer
            .as_ref()
            .filter(|part| !part.lessons.is_empty())
            .map(|part| self.render_lessons(&part.lessons, number, writable, cx));
        let heading = if total == 0 {
            tr!(locale, "Review", in "section").to_string()
        } else {
            glint_l10n::trn!(
                locale,
                total,
                "Review · {n} finding",
                "Review · {n} findings"
            )
        };
        div()
            .debug_selector(|| "task-review".into())
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(super::part_heading(heading, None, &t))
            .children(round)
            .children(lines.into_iter().map(|(_, line)| line))
            .children(lessons)
            .into_any_element()
    }

    /// New lessons: each line the branch adds to the lessons file as plain words, with Keep and
    /// Skip, and Keep All while any waits.
    fn render_lessons(
        &self,
        lessons: &[String],
        number: u32,
        writable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let waiting: Vec<String> = lessons
            .iter()
            .filter(|l| !self.lesson_kept(number, l))
            .cloned()
            .collect();
        let keep_all = (writable && waiting.len() > 1).then(|| {
            let all = waiting.clone();
            tagged(
                "task-keep-all-lessons",
                Button::new("task-keep-all-lessons")
                    .ghost()
                    .xsmall()
                    .label(tr!(locale, "Keep All").to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        for lesson in &all {
                            this.keep_lesson(lesson.clone(), cx);
                        }
                    })),
            )
        });
        let rows: Vec<AnyElement> = lessons
            .iter()
            .enumerate()
            .map(|(i, lesson)| {
                let kept = self.lesson_kept(number, lesson);
                let keep = lesson.clone();
                let skip = lesson.clone();
                let moves = if kept {
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(tr!(locale, "kept").to_string())
                        .into_any_element()
                } else if writable {
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(2.))
                        .child(
                            div()
                                .debug_selector(move || format!("task-keep-lesson-{i}"))
                                .child(
                                    Button::new(("task-keep-lesson", i))
                                        .ghost()
                                        .xsmall()
                                        .label(tr!(locale, "Keep").to_string())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.keep_lesson(keep.clone(), cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("task-skip-lesson-{i}"))
                                .child(
                                    Button::new(("task-skip-lesson", i))
                                        .ghost()
                                        .xsmall()
                                        .label(tr!(locale, "Skip").to_string())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.skip_lesson(skip.clone(), cx)
                                        })),
                                ),
                        )
                        .into_any_element()
                } else {
                    div().into_any_element()
                };
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .px(px(9.))
                    .py(px(6.))
                    .rounded(t.radius.md)
                    .bg(t.surface.elevated)
                    .border_1()
                    .border_color(t.border.subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(t.text.secondary)
                            .child(crate::next_step::lesson_text(lesson)),
                    )
                    .child(moves)
                    .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "task-new-lessons".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(super::part_heading(
                glint_l10n::trn!(
                    locale,
                    lessons.len(),
                    "New lessons · {n}",
                    "New lessons · {n}"
                ),
                keep_all.map(gpui_kit::IntoElement::into_any_element),
                &t,
            ))
            .children(rows)
            .into_any_element()
    }

    pub(super) fn render_gate_input(
        &self,
        input: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .on_key_down(cx.listener(|this, e: &gpui_kit::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.close_gate_field(cx);
                    cx.stop_propagation();
                }
            }))
            .child(Input::new(input))
            .into_any_element()
    }
}

/// A gate card's button, found by its id in tests.
pub(super) fn tagged(id: &'static str, button: Button) -> gpui_kit::Div {
    div().debug_selector(move || id.into()).child(button)
}
