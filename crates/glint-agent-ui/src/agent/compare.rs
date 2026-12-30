//! The Compare tab: the runs of one request side by side, with what each changed and cost, and
//! Review, Merge…, Open Chat and Remove Worktree… for each.

use std::time::Duration;

use glint_kit::button::{Button, ButtonSize};
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::PopupMenuItem;
use glint_kit::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use glint_kit::tokens::rem;
use glint_l10n::tr;
use glint_ui::Says as _;
use glint_ui::{Card, IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};

use super::runs::{self, RunState};
use super::{AgentEvent, AgentView};

/// How often the rows are read again while the runs work.
const EVERY: Duration = Duration::from_secs(1);

/// The columns' widths: the table fits an editor area of about 650 px beside the panels.
const RUN_WIDTH: f32 = 174.;
/// How narrow the Run column gets where the other columns need the room.
const RUN_NARROWEST: f32 = 158.;
const STATE_WIDTH: f32 = 126.;
/// The Changes column at its narrowest: it takes the rest of a wide row, and what is longer goes on
/// in the next line.
const CHANGES_WIDTH: f32 = 86.;
const COST_WIDTH: f32 = 84.;
/// What the Actions column has beside the words of Review and Merge…: the paddings of the cell and
/// of the buttons, the gaps between them, and "…".
const ACTIONS_ROOM: f32 = 80.;

/// A cell of the Run column.
fn run_column<E: gpui_kit::Styled>(cell: E) -> E {
    cell.w(px(RUN_WIDTH))
        .min_w(px(RUN_NARROWEST))
        .flex_shrink(1.)
}

/// The Compare tab of one group of runs.
pub struct CompareView {
    group: String,
    focus_handle: FocusHandle,
    _timer: Task<()>,
}

impl CompareView {
    /// The tab for the group `group`.
    pub fn new(group: String, cx: &mut Context<Self>) -> Self {
        let timer = cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                cx.background_executor().timer(EVERY).await;
                // Redrawn when what it shows changed ("Working · 4 min" moves on, a run
                // ends, one is merged); otherwise it waits quietly.
                let shown = this.update(cx, |this, cx| {
                    let now = (this.rows(cx), this.card(cx));
                    if Some(&now) != last.as_ref() {
                        cx.notify();
                    }
                    now
                });
                match shown {
                    Ok(now) => last = Some(now),
                    Err(_) => break,
                }
            }
        });
        Self {
            group,
            focus_handle: cx.focus_handle(),
            _timer: timer,
        }
    }

    /// The group's id.
    pub fn group(&self) -> &str {
        &self.group
    }

    /// "Compare · Fix the caret blink".
    pub fn title(&self, cx: &App) -> String {
        AgentView::compare_title(&self.group, cx)
            .unwrap_or_else(|| tr!(glint_ui::locale(cx), "Compare", in "tab").to_string())
    }

    /// "3 runs from main at d7f0879".
    pub fn header(&self, cx: &App) -> Option<String> {
        AgentView::compare_header(&self.group, cx)
    }

    /// The rows, as tests read them.
    pub fn rows(&self, cx: &App) -> Vec<runs::CompareRow> {
        AgentView::compare_rows(&self.group, cx)
    }

    fn member(&self, index: usize, cx: &App) -> Option<gpui_kit::Entity<AgentView>> {
        runs::group_member(&self.group, index, cx)
    }

    /// Review: the run's changes in its Changes tab.
    pub fn review(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(chat) = self.member(index, cx) {
            chat.update(cx, |chat, cx| chat.compare_review(cx));
        }
    }

    /// Merge…: the run's own merge card, in its chat.
    pub fn merge(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.member(index, cx) {
            chat.update(cx, |chat, cx| {
                chat.open_merge_card(window, cx);
                cx.emit(AgentEvent::BringToFront);
            });
        }
    }

    /// Open Chat.
    pub fn open_chat(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(chat) = self.member(index, cx) {
            chat.update(cx, |_, cx| cx.emit(AgentEvent::BringToFront));
        }
    }

    /// Remove Worktree…: the run's own question, in its chat.
    pub fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(chat) = self.member(index, cx) {
            chat.update(cx, |chat, cx| {
                chat.ask_remove_worktree(cx);
                cx.emit(AgentEvent::BringToFront);
            });
        }
    }

    /// The card after a merge, as the runs' fields show it.
    pub fn card(&self, cx: &App) -> Option<(usize, super::WorktreeCardText)> {
        let count = AgentView::compare_rows(&self.group, cx).len();
        (0..count).find_map(|index| {
            let chat = self.member(index, cx)?;
            chat.read(cx).runs_card(cx).map(|card| (index, card))
        })
    }
}

impl Focusable for CompareView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CompareView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let rows = self.rows(cx);
        let header = self.header(cx).unwrap_or_default();
        // The words of the buttons are longer in some languages.
        let words: f32 = [tr!(locale, "Review"), tr!(locale, "Merge…")]
            .iter()
            .map(|word| glint_ui::text_width(word, rem(0.75), window).as_f32())
            .sum();
        let actions_width = (ACTIONS_ROOM + words).ceil();
        let head =
            |column, width: f32, text: String| TableHead::new(column).w(px(width)).child(text);
        let mut body = TableBody::new("agent-compare-runs");
        let this = cx.entity().downgrade();
        for (index, row) in rows.into_iter().enumerate() {
            let agent = self.member(index, cx).map(|chat| chat.read(cx).agent());
            let blocked = row.blocked.clone();
            let open = row.state != RunState::Closed;
            let state_color = match row.state {
                RunState::Failed => t.git.deleted,
                RunState::Waiting => t.git.modified,
                _ => t.text.secondary,
            };
            let actions = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    Button::new(("agent-compare-review", index))
                        .outline()
                        .xsmall()
                        .label(tr!(locale, "Review").to_string())
                        .disabled(!open || blocked.is_some())
                        .when_some(blocked.clone(), |button, reason| button.says(reason))
                        .on_click(cx.listener(move |this, _, _, cx| this.review(index, cx))),
                )
                .child(
                    Button::new(("agent-compare-merge", index))
                        .primary()
                        .xsmall()
                        .label(tr!(locale, "Merge…").to_string())
                        .disabled(!open || blocked.is_some() || row.merged)
                        .when_some(blocked, |button, reason| button.says(reason))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.merge(index, window, cx)),
                        ),
                )
                // The rest under "…", as a row's menu: the table keeps to a narrow editor.
                .child({
                    let (to_open, to_remove) = (this.clone(), this.clone());
                    let (open_label, remove_label) = (
                        SharedString::from(tr!(locale, "Open Chat").to_string()),
                        SharedString::from(tr!(locale, "Remove Worktree…").to_string()),
                    );
                    Button::new(("agent-compare-more", index))
                        .ghost()
                        .size(ButtonSize::IconXs)
                        .icon(IconName::Ellipsis)
                        .says(tr!(locale, "More Actions").to_string())
                        .disabled(!open)
                        .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |menu, _, _| {
                            let (to_open, to_remove) = (to_open.clone(), to_remove.clone());
                            menu.item(PopupMenuItem::new(open_label.clone()).on_click(
                                move |_, _, cx| {
                                    to_open
                                        .update(cx, |this, cx| this.open_chat(index, cx))
                                        .ok();
                                },
                            ))
                            .item(
                                PopupMenuItem::new(remove_label.clone()).on_click(
                                    move |_, _, cx| {
                                        to_remove
                                            .update(cx, |this, cx| this.remove(index, cx))
                                            .ok();
                                    },
                                ),
                            )
                        })
                });
            body = body.row(
                // The first row is the names of the columns.
                TableRow::new(("agent-compare-row", index), index + 2)
                    .child(
                        run_column(TableCell::new(1)).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .when_some(agent, |run, agent| {
                                    run.child(glint_tools::agents::mark(agent, px(16.), cx))
                                })
                                // A long model name ends in an ellipsis rather than running
                                // into the State column.
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(t.text.primary)
                                        .child(row.agent.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(t.text.muted)
                                        .child(row.model.clone()),
                                )
                                .when(row.merged, |run| {
                                    run.child(icon(IconName::GitMerge, px(12.), t.git.added))
                                }),
                        ),
                    )
                    .child(
                        TableCell::new(2)
                            .w(px(STATE_WIDTH))
                            .text_color(state_color)
                            .child(div().min_w_0().truncate().child(row.state_text.clone())),
                    )
                    .child(
                        TableCell::new(3)
                            .whitespace_normal()
                            .min_w(px(CHANGES_WIDTH))
                            .text_color(t.text.secondary)
                            .child(div().min_w_0().child(row.changes.clone())),
                    )
                    .child(
                        TableCell::new(4)
                            .w(px(COST_WIDTH))
                            .text_color(t.text.secondary)
                            .child(row.cost),
                    )
                    .child(TableCell::new(5).w(px(actions_width)).child(actions)),
            );
        }
        let table = Table::new("agent-compare-table")
            .accessibility_label(tr!(locale, "Compare", in "tab").to_string())
            // Wider than a narrow editor area, the table scrolls sideways rather than cut its last
            // column.
            .min_w(px(RUN_NARROWEST
                + STATE_WIDTH
                + CHANGES_WIDTH
                + COST_WIDTH
                + actions_width))
            .header(
                TableHeader::new("agent-compare-header").row(
                    TableRow::new("agent-compare-columns", 1)
                        .child(run_column(TableHead::new(1)).child(tr!(locale, "Run").to_string()))
                        .child(head(2, STATE_WIDTH, tr!(locale, "State").to_string()))
                        .child(
                            TableHead::new(3)
                                .min_w(px(CHANGES_WIDTH))
                                .child(tr!(locale, "Changes").to_string()),
                        )
                        .child(head(4, COST_WIDTH, tr!(locale, "Cost").to_string()))
                        .child(head(5, actions_width, tr!(locale, "Actions").to_string())),
                ),
            )
            .body(body);
        let card = self.card(cx).map(|(index, card)| {
            Card::new("agent-compare-card")
                .w_auto()
                .m(px(12.))
                .text_size(t.font.ui_size_sm)
                .title(
                    icon(IconName::GitMerge, px(14.), t.text.muted),
                    card.title.clone(),
                )
                .children(
                    card.lines
                        .iter()
                        .map(|line| div().text_color(t.text.muted).child(line.clone())),
                )
                .actions([
                    Button::new("agent-compare-remove-others")
                        .danger()
                        .xsmall()
                        .label(SharedString::from(
                            card.buttons[0].trim_end_matches(" (dimmed)").to_owned(),
                        ))
                        .disabled(card.buttons[0].ends_with(" (dimmed)"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(chat) = this.member(index, cx) {
                                chat.update(cx, |chat, cx| chat.remove_other_runs(cx));
                            }
                        })),
                    Button::new("agent-compare-keep")
                        .outline()
                        .xsmall()
                        .label(SharedString::from(card.buttons[1].clone()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(chat) = this.member(index, cx) {
                                chat.update(cx, |chat, cx| chat.keep_other_runs(cx));
                            }
                        })),
                ])
        });
        div()
            .id("agent-compare")
            .debug_selector(|| "agent-compare".into())
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .bg(t.surface.editor)
            .text_color(t.text.primary)
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(t.font.ui_size).child(self.title(cx)))
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(header),
                    ),
            )
            .children(card)
            .child(table)
    }
}
