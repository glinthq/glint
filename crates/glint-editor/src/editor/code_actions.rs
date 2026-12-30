//! Code actions: ⌘. (`editor.action.quickFix`) asks the host for what can be
//! done at the caret ([`EditorEvent::CodeActionsRequested`]), and the host
//! shows it here ([`Editor::show_code_actions`]): a list under the caret's
//! line, quick fixes first. ↑ ↓ choose, ↵ picks
//! ([`EditorEvent::CodeActionChosen`]), Escape closes; moving the caret or
//! editing closes it too.
//!
//! A lightbulb left of the caret's line says there is something to fix: the
//! line has a problem and the host said it has code actions
//! ([`Editor::set_code_actions_offered`]). A click on it is ⌘.

use std::ops::Range;

use glint_platform::num::step_round;
use glint_ui::{IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};

use super::{Editor, EditorEvent};

/// What kind of action a row is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodeActionKind {
    /// Fixes a problem.
    QuickFix,
    /// Rewrites code.
    Refactor,
    /// Acts on the whole file.
    Source,
    /// Anything else (a command).
    #[default]
    Other,
}

/// A row of the code action list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeActionItem {
    /// What it does.
    pub title: SharedString,
    /// What kind it is (its icon).
    pub kind: CodeActionKind,
    /// The one to pick (drawn first and stronger).
    pub preferred: bool,
    /// Why it cannot be done now (drawn faded, not chosen).
    pub disabled: Option<SharedString>,
}

/// The open list.
pub(crate) struct CodeActionMenu {
    items: Vec<CodeActionItem>,
    selected: usize,
    /// Where it opened: the caret then, and the text's version.
    caret: usize,
    version: u64,
}

impl Editor {
    /// Shows `items` under the caret's line (the host's answer to
    /// [`EditorEvent::CodeActionsRequested`]).
    pub fn show_code_actions(&mut self, items: Vec<CodeActionItem>, cx: &mut Context<Self>) {
        self.hide_completions(cx);
        let selected = items
            .iter()
            .position(|item| item.disabled.is_none())
            .unwrap_or(0);
        self.code_actions = Some(CodeActionMenu {
            items,
            selected,
            caret: self.selections.primary().head,
            version: self.document.read(cx).version(),
        });
        cx.notify();
    }

    /// Closes the list.
    pub fn hide_code_actions(&mut self, cx: &mut Context<Self>) {
        if self.code_actions.take().is_some() {
            cx.notify();
        }
    }

    /// The titles of the list and the selected row, while it is open (tests).
    pub fn code_action_titles(&self) -> Option<(Vec<String>, usize)> {
        let menu = self.code_actions.as_ref()?;
        Some((
            menu.items.iter().map(|i| i.title.to_string()).collect(),
            menu.selected,
        ))
    }

    /// Whether the host has code actions for this file: the lightbulb shows
    /// on a line with a problem.
    pub fn set_code_actions_offered(&mut self, offered: bool, cx: &mut Context<Self>) {
        if self.code_actions_offered != offered {
            self.code_actions_offered = offered;
            cx.notify();
        }
    }

    /// Whether the lightbulb would show on a line with a problem (tests).
    pub fn code_actions_offered(&self) -> bool {
        self.code_actions_offered
    }

    /// ⌘.: asks the host for the code actions of the selection (or caret).
    pub(crate) fn request_code_actions(&mut self, cx: &mut Context<Self>) {
        let range = self.selections.primary().range();
        cx.emit(EditorEvent::CodeActionsRequested { range });
    }

    pub(crate) fn select_code_action(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.code_actions.as_mut() else {
            return;
        };
        let count = menu.items.len();
        if count == 0 {
            return;
        }
        // Past the rows that cannot be chosen.
        let mut at = menu.selected;
        for _ in 0..count {
            at = step_round(at, delta, count).unwrap_or(at);
            if menu.items[at].disabled.is_none() {
                menu.selected = at;
                break;
            }
        }
        cx.notify();
    }

    pub(crate) fn accept_code_action(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.code_actions.take() else {
            return;
        };
        cx.notify();
        if menu
            .items
            .get(menu.selected)
            .is_some_and(|item| item.disabled.is_none())
        {
            cx.emit(EditorEvent::CodeActionChosen {
                index: menu.selected,
            });
        }
    }

    /// Whether the list is open (its keys are in effect).
    pub(crate) fn code_actions_open(&self) -> bool {
        self.code_actions.is_some()
    }

    /// The caret's line, when it has a problem: the bytes of its first one.
    fn problem_on_caret_line(&self, cx: &Context<Self>) -> Option<Range<usize>> {
        use glint_text::RopeExt as _;
        let doc = self.document.read(cx);
        let rope = doc.text();
        let row = rope.row_of(self.selections.primary().head);
        let line = rope.line_range(row);
        doc.diagnostics()
            .iter()
            .find(|d| d.range.start <= line.end && d.range.end >= line.start)
            .map(|d| d.range.clone())
    }

    /// The lightbulb, left of the caret's line.
    pub(crate) fn render_lightbulb(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use glint_text::RopeExt as _;
        if !self.code_actions_offered || self.code_actions.is_some() || !self.can_edit(cx) {
            return None;
        }
        self.problem_on_caret_line(cx)?;
        let line_start = {
            let rope = self.document.read(cx).text();
            rope.line_start(rope.row_of(self.selections.primary().head))
        };
        let origin = self.position_for_offset(line_start, cx)?;
        let t = glint_theme::theme(cx).clone();
        let line_height = self.row_height();
        let size = px(16.);
        Some(
            gpui_kit::deferred(
                gpui_kit::anchored()
                    .position(gpui_kit::point(
                        origin.x - size - px(4.),
                        origin.y + (line_height - size) / 2.,
                    ))
                    .child(
                        // Kit's ghost button; the editor keeps its focus and
                        // its caret where it was.
                        glint_ui::style::keeps_focus(
                            glint_kit::button::Button::new("glint-lightbulb")
                                .ghost()
                                .size(glint_kit::button::ButtonSize::IconXs)
                                .w(size)
                                .h(size)
                                .child(icon(IconName::Lightbulb, px(13.), t.status.warning))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_code_actions(cx);
                                })),
                        )
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation()
                        }),
                    ),
            )
            .into_any_element(),
        )
    }

    /// The list, under the caret's line.
    pub(crate) fn render_code_actions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let stale = self.code_actions.as_ref().is_some_and(|menu| {
            menu.caret != self.selections.primary().head
                || menu.version != self.document.read(cx).version()
        });
        if stale {
            self.code_actions = None;
        }
        let menu = self.code_actions.as_ref()?;
        let origin = self.position_for_offset(menu.caret, cx)?;
        let t = glint_theme::theme(cx).clone();
        let line_height = self.row_height();
        let row_height = t.metrics.row_height;
        let rows: Vec<AnyElement> = menu
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let selected = ix == menu.selected;
                let enabled = item.disabled.is_none();
                let (glyph, color) = match item.kind {
                    CodeActionKind::QuickFix => (IconName::Lightbulb, t.status.warning),
                    CodeActionKind::Refactor => (IconName::Wrench, t.text.muted),
                    CodeActionKind::Source => (IconName::FileCode, t.text.muted),
                    CodeActionKind::Other => (IconName::Zap, t.text.muted),
                };
                div()
                    .id(("glint-code-action", ix))
                    .h(row_height)
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(t.radius.sm)
                    .when(selected && enabled, |row| row.bg(t.surface.elevated_hover))
                    .child(icon(
                        glyph,
                        px(13.),
                        if enabled { color } else { t.text.faint },
                    ))
                    .child(
                        // A long title (an ESLint rule's suggestion) is cut with
                        // "…" at the list's width instead of running past it.
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(if !enabled {
                                t.text.faint
                            } else if selected {
                                t.text.primary
                            } else {
                                t.text.secondary
                            })
                            .when(item.preferred && enabled, |label| {
                                label.font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(item.title.clone()),
                    )
                    .when_some(item.disabled.clone(), |row, reason| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(t.text.faint)
                                .child(reason),
                        )
                    })
                    .when(enabled, |row| {
                        row.on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(menu) = this.code_actions.as_mut() {
                                    menu.selected = ix;
                                }
                                this.accept_code_action(cx);
                                cx.stop_propagation();
                            }),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let list_height = row_height * menu.items.len() as f32 + px(10.);
        let below = origin.y + line_height;
        let room_below = window.viewport_size().height - below;
        let above = room_below < list_height && origin.y > room_below;
        let frame = div()
            .id("glint-code-actions")
            .occlude()
            .min_w(px(260.))
            .max_w(px(560.))
            .p(px(5.))
            .flex()
            .flex_col()
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.lg)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .children(rows);
        let anchor = if above {
            gpui_kit::Anchor::BottomLeft
        } else {
            gpui_kit::Anchor::TopLeft
        };
        Some(
            gpui_kit::deferred(
                gpui_kit::anchored()
                    .position(gpui_kit::point(
                        origin.x - px(13.),
                        if above { origin.y } else { below },
                    ))
                    .anchor(anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(frame),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
