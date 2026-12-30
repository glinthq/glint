//! The plan's steps and the activity, drawn in the Overview; what they say is [`crate::activity`]'s.

use std::time::SystemTime;

use glint_kit::button::Button;
use glint_l10n::tr;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClickEvent, Context, div, px};

use super::{TaskPanel, part_heading};
use crate::TaskEntry;
use crate::activity::{ACTIVITY_SHOWN, StepState, activity_lines, shows_steps, steps_part};

impl TaskPanel {
    /// The plan's steps while the task is built (selector `task-steps`).
    pub(super) fn render_steps(
        &self,
        entry: &TaskEntry,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !shows_steps(entry) {
            return None;
        }
        let part = steps_part(entry)?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let rows = part.steps.iter().map(|(state, text)| {
            let (mark, mark_color, text_color) = match state {
                StepState::Done => (
                    tr!(locale, "done", in "step"),
                    t.status.success,
                    t.text.muted,
                ),
                StepState::Now => (
                    tr!(locale, "now", in "step"),
                    t.accent.primary,
                    t.text.primary,
                ),
                StepState::Next => ("", t.text.faint, t.text.secondary),
            };
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(mark_color)
                        .child(mark),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(text_color)
                        .child(text.clone()),
                )
        });
        Some(
            div()
                .id("task-steps")
                .debug_selector(|| "task-steps".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(part_heading(
                    tr!(
                        locale,
                        "Steps · {done} of {total}",
                        done = part.done,
                        total = part.steps.len()
                    ),
                    None,
                    &t,
                ))
                .children(rows)
                .into_any_element(),
        )
    }

    /// What happened to the task, newest first (selector `task-activity`); the first
    /// [`ACTIVITY_SHOWN`] lines, and "Show all" for the rest.
    pub(super) fn render_activity(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.activity.is_empty() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let lines = activity_lines(&self.activity, SystemTime::now(), locale);
        let hidden = lines.len().saturating_sub(ACTIVITY_SHOWN);
        let shown = if self.activity_all {
            lines.len()
        } else {
            ACTIVITY_SHOWN
        };
        let rows = lines.into_iter().take(shown).map(|(when, what)| {
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(when),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(t.text.secondary)
                        .child(what),
                )
        });
        let more = (hidden > 0 && !self.activity_all).then(|| {
            Button::new("task-activity-all")
                .ghost()
                .small()
                .debug_selector(|| "task-activity-all".into())
                .label(glint_l10n::trn!(
                    locale,
                    hidden,
                    "Show {n} more",
                    "Show {n} more"
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.activity_all = true;
                    cx.notify();
                }))
        });
        Some(
            div()
                .id("task-activity")
                .debug_selector(|| "task-activity".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(part_heading(tr!(locale, "Activity").to_string(), None, &t))
                .children(rows)
                .children(more)
                .into_any_element(),
        )
    }
}
