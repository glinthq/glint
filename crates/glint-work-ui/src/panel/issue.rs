//! The panel's YouTrack row, with what [`crate::issue`] says of the task's issue.

use std::time::SystemTime;

use glint_kit::button::Button;
use glint_kit::link::Link;
use glint_l10n::tr;
use glint_ui::Says as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, div, px,
};

use super::TaskPanel;
use crate::issue::{IssueNote, row_words};
use crate::{TaskEntry, WorkEvent};

impl TaskPanel {
    /// What the host knows of the shown task's issue.
    pub fn set_issue_note(&mut self, note: IssueNote, cx: &mut Context<Self>) {
        if self.issue_note != note {
            self.issue_note = note;
            cx.notify();
        }
    }

    /// What the host said of the shown task's issue (tests).
    pub fn issue_note(&self) -> &IssueNote {
        &self.issue_note
    }

    /// The YouTrack row in words (tests): the id and what is said beside it.
    pub fn issue_row(&self, cx: &App) -> Option<(String, Vec<String>)> {
        let link = self.task()?.issue()?;
        Some(row_words(&link, SystemTime::now(), glint_ui::locale(cx)))
    }

    /// The Overview's YouTrack row: the id opens the browser, the state as YouTrack names it,
    /// what changed there, and Update.
    pub(super) fn render_issue(
        &self,
        entry: &TaskEntry,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let link = entry.issue()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let number = entry.number();
        let (id, words) = row_words(&link, SystemTime::now(), locale);
        // The address comes from a file: only a web page is opened from it.
        let url = link.url.clone();
        let web = url.starts_with("https://") || url.starts_with("http://");
        let id = if web {
            Link::new("task-issue")
                .inline(true)
                .child(format!("{id} ↗"))
                .on_click(move |_, _, cx| cx.open_url(&url))
                .into_any_element()
        } else {
            div().child(id).into_any_element()
        };
        let update = entry.writable().then(|| {
            Button::new("task-issue-update")
                .outline()
                .xsmall()
                .label(tr!(locale, "Update").to_string())
                .loading(self.issue_note.updating)
                .disabled(self.issue_note.updating)
                .says(
                    tr!(
                        locale,
                        "Replaces youtrack.md and its files. Your description and notes stay."
                    )
                    .to_string(),
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorkEvent::UpdateIssue(number))))
        });
        let attention = link.gone || link.changed();
        Some(
            div()
                .debug_selector(|| "task-youtrack".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_none().text_color(t.text.muted).child("YouTrack"))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .flex_wrap()
                                .items_center()
                                .gap_x(px(8.))
                                .child(id)
                                .child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_size(t.font.ui_size_sm)
                                        .text_color(if attention {
                                            t.text.secondary
                                        } else {
                                            t.text.muted
                                        })
                                        .child(words.join(" · ")),
                                ),
                        )
                        .children(update.map(|update| div().flex_none().child(update))),
                )
                .children(self.issue_note.problem.clone().map(|why| {
                    div()
                        .debug_selector(|| "task-youtrack-problem".into())
                        .whitespace_normal()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(why)
                }))
                .into_any_element(),
        )
    }
}
