//! What the Overview says of a done task's worktree; the words are [`crate::worktree_note`]'s.

use glint_kit::button::Button;
use glint_l10n::Locale;
use glint_ui::{IconName, icon};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};

use super::TaskPanel;
use crate::WorkEvent;
use crate::worktree_note::{WorktreeAction, WorktreeNote, WorktreePart};

impl TaskPanel {
    /// Where the shown task's worktree stands; `None`: nothing to say.
    pub fn set_worktree(&mut self, note: Option<WorktreeNote>, cx: &mut Context<Self>) {
        if self.worktree != note {
            self.worktree = note;
            cx.notify();
        }
    }

    /// What the Overview says of the shown task's worktree (tests).
    pub fn worktree_part(&self, locale: Locale) -> Option<WorktreePart> {
        self.entry.as_ref()?;
        Some(self.worktree.as_ref()?.part(locale))
    }

    /// Presses the button of the worktree's line or card that does `action`.
    pub fn take_worktree_action(&mut self, action: WorktreeAction, cx: &mut Context<Self>) {
        if let Some(entry) = &self.entry {
            cx.emit(WorkEvent::Worktree(entry.number(), action));
        }
    }

    /// The line under the stage, or the red card in its place.
    pub(super) fn render_worktree_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let part = self.worktree_part(glint_ui::locale(cx))?;
        let t = glint_theme::theme(cx).clone();
        let mut buttons = Vec::new();
        for (index, (label, action)) in part.buttons.iter().enumerate() {
            let button = Button::new(("task-worktree", index))
                .outline()
                .label(SharedString::from(label.clone()));
            let action = *action;
            let button = match (part.card, index) {
                (true, 0) => button.small().danger(),
                (true, _) => button.small().ghost(),
                (false, _) => button.xsmall().outline(),
            };
            buttons.push(button.on_click(cx.listener(move |this, _, _, cx| {
                this.take_worktree_action(action, cx);
            })));
        }
        if !part.card {
            return Some(
                div()
                    .debug_selector(|| "task-worktree-note".into())
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        div()
                            .whitespace_normal()
                            .text_color(t.text.faint)
                            .child(SharedString::from(part.text)),
                    )
                    .children(buttons)
                    .into_any_element(),
            );
        }
        // The removal card of a chat, in the panel.
        let tint = t.status.error;
        let mut lines = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.secondary);
        if part.output {
            lines = lines
                .px(px(10.))
                .py(px(8.))
                .rounded(t.radius.md)
                .bg(t.surface.editor)
                .border_1()
                .border_color(t.border.subtle)
                .font_family(t.font.code_family);
        }
        for line in &part.lines {
            lines = lines.child(
                div()
                    .min_h(px(16.))
                    .whitespace_normal()
                    .child(SharedString::from(line.clone())),
            );
        }
        let mark = icon(
            if part.output {
                IconName::TriangleAlert
            } else {
                IconName::Trash
            },
            px(14.),
            tint,
        );
        Some(
            glint_ui::Card::new("task-worktree-card")
                .debug_selector(|| "task-worktree-card".into())
                .tinted(tint)
                .title(mark, SharedString::from(part.text))
                .children((!part.lines.is_empty()).then_some(lines))
                .actions(buttons)
                .into_any_element(),
        )
    }
}
