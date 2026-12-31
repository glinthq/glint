//! Dragging a chat in Chats, as in Claude (the owner, 2026-12-29).
//!
//! - **Into the Pinned part.** A chat dropped between two pinned ones is pinned there, or
//!   moves there when it was pinned; an accent line shows the place. While nothing is pinned, a
//!   place that says so shows on top as a chat is dragged. Its heading takes one to the top, or to the
//!   end while the part is folded; what stands above it takes a pinned one to the top.
//! - **Out of it.** A pinned chat dropped on the others is not pinned any more. The others
//!   stand by when the person last wrote in each: dragged among themselves, they stay.
//! - **What can be dragged**: a chat with a conversation, not a project's main chat; and not
//!   while the list searches, as it then shows only some of the pinned ones.

use std::collections::HashMap;

use glint_agent::Agent;
use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::chats_list::{self, Item, Row, Section};
use glint_agent_ui::agent::pins::{self, Part};
use glint_l10n::{en, tr, translate};
use glint_tools::ui::SectionHeader;
use glint_ui::ToolRow;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, DragMoveEvent, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Render, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};

use super::ChatsList;
use super::row_menu::{RowAction, RowActionKind};

/// The width of the row under the pointer.
const DRAGGED_WIDTH: f32 = 240.;

/// A chat by its agent and session: what a pin is known by.
type Key = (Agent, String);

/// The key of the chat of `row`, when it can be pinned.
fn key_of(row: &Row) -> Option<Key> {
    let id = row.session.as_ref().filter(|_| row.main.is_none())?;
    Some((row.agent, id.clone()))
}

/// Where a dragged chat would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// Pinned, before this pinned chat.
    Before(Agent, String),
    /// Pinned, after every other one.
    End,
    /// Not pinned.
    Unpinned,
}

/// The drag over the list.
#[derive(Default)]
pub(super) struct Drag {
    /// The chat dragged last: it is being dragged while the app has a drag.
    chat: Option<Key>,
    slot: Option<Slot>,
}

/// The chat being dragged, as the pointer carries it. Every row drawn holds one, so it names
/// the chat and does not hold it: a chat ends as its last tab closes, not at the next frame.
#[derive(Clone)]
pub(super) struct DraggedChat {
    key: Key,
    title: SharedString,
}

/// The row under the pointer: the chat's mark and title.
struct DraggedChatView(DraggedChat);

impl Render for DraggedChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        div()
            .debug_selector(|| "agents-row-dragged".into())
            .w(px(DRAGGED_WIDTH))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded(t.radius.md)
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.focus)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.primary)
            .child(glint_tools::agents::mark(self.0.key.0, px(18.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.0.title.clone()),
            )
    }
}

/// What a row of the Pinned part does with a chat dragged over it.
#[derive(Clone)]
pub(super) struct RowPlace {
    /// Where one over its upper half goes, and over its lower half.
    above: Slot,
    below: Slot,
    /// The line that shows the place: over the row, under it.
    line_above: bool,
    line_below: bool,
}

/// How the list as drawn takes the chat dragged over it.
#[derive(Default)]
pub(super) struct DropPlaces {
    /// The rows of the Pinned part, and those above it while a pinned chat is dragged, by
    /// their index in the list.
    pub(super) rows: HashMap<usize, RowPlace>,
    /// Where a chat let go on the Pinned heading goes.
    pub(super) top: Option<Slot>,
    /// Nothing is pinned, and a chat is dragged: the place that pins it shows.
    pub(super) zone: bool,
    /// Let go here, the pinned chat is unpinned.
    pub(super) unpins: bool,
}

/// How the rows of `sections` take the chat `dragged` (`None`: none is), now over `slot`. A
/// place it stands at already has no line.
fn places(sections: &[Section], dragged: Option<&Key>, slot: Option<&Slot>) -> DropPlaces {
    let mut first = 0;
    let mut pinned: Option<(usize, &Section)> = None;
    for section in sections {
        if section.heading == Some(chats_list::PINNED_HEADING) {
            pinned = Some((first, section));
        }
        first += section.rows.len();
    }
    let mut made = DropPlaces {
        unpins: slot == Some(&Slot::Unpinned),
        ..DropPlaces::default()
    };
    let Some((first, section)) = pinned else {
        made.zone = dragged.is_some();
        return made;
    };
    // Each pinned chat with how many rows it has: those it started stand under it.
    let mut blocks: Vec<(Key, usize)> = Vec::new();
    for row in &section.rows {
        match (key_of(row).filter(|_| !row.under_first), blocks.last_mut()) {
            (Some(key), _) => blocks.push((key, 1)),
            (None, Some((_, rows))) => *rows += 1,
            (None, None) => {}
        }
    }
    let own = dragged.and_then(|dragged| blocks.iter().position(|(key, _)| key == dragged));
    let slot_at = |at: usize| match blocks.get(at) {
        Some(((agent, id), _)) => Slot::Before(*agent, id.clone()),
        None => Slot::End,
    };
    let shows =
        |at: usize| slot == Some(&slot_at(at)) && own.is_none_or(|own| at != own && at != own + 1);
    made.top = Some(slot_at(0));
    if own.is_some() {
        // Dragged past the top of the part, it goes to the top.
        for above in 0..first {
            let place = RowPlace {
                above: slot_at(0),
                below: slot_at(0),
                line_above: false,
                line_below: false,
            };
            made.rows.insert(above, place);
        }
    }
    let mut index = first;
    for (at, (_, rows)) in blocks.iter().enumerate() {
        for row in 0..*rows {
            let is_last = at + 1 == blocks.len() && row + 1 == *rows;
            // Between two blocks one line shows, over the lower one.
            let place = RowPlace {
                above: slot_at(if row == 0 { at } else { at + 1 }),
                below: slot_at(at + 1),
                line_above: row == 0 && shows(at),
                line_below: is_last && shows(at + 1),
            };
            made.rows.insert(index, place);
            index += 1;
        }
    }
    made
}

impl ChatsList {
    // ----- pinning -----

    /// Pin, or Unpin, for `row`; `None` while there is no conversation to pin.
    pub(super) fn pin_action(&self, row: &Row, cx: &App) -> Option<RowAction> {
        let (agent, id) = key_of(row)?;
        let pinned = chats_list::chats_read(cx)
            .is_some_and(|chats| chats.pins().place(agent, &id).is_some());
        let (kind, label) = if pinned {
            (RowActionKind::Unpin, en!("Unpin"))
        } else {
            (RowActionKind::Pin, en!("Pin"))
        };
        Some(RowAction {
            kind,
            label: label.to_owned(),
            dimmed: None,
            destructive: false,
            ticked: false,
        })
    }

    /// Pins the chat of `row` before the pinned chat `before`, or at the end.
    pub(super) fn pin_row(&mut self, row: &Row, before: Option<(Agent, &str)>, cx: &mut App) {
        let summary = match &row.item {
            Item::Live(chat) => chat.read(cx).summary(),
            Item::Past(summary) => Some(summary.clone()),
            Item::Main(_) => None,
        };
        // One that went back in its conversation has no session until its next message: it
        // moves as its pin holds it.
        let kept = || {
            let (agent, id) = key_of(row)?;
            let pinned = chats_list::chats_read(cx)?.pins().listed(cx);
            let of_row =
                |(summary, _): &(SessionSummary, _)| summary.agent == agent && summary.id == id;
            Some(pinned.into_iter().find(of_row)?.0)
        };
        let Some(summary) = summary.or_else(kept) else {
            return;
        };
        let project = row.project.clone();
        let project = project.unwrap_or_else(|| summary.folder.clone());
        pins::pin(&summary, &project, before, cx);
    }

    /// The chat of `row` is not pinned any more.
    pub(super) fn unpin_row(&mut self, row: &Row, cx: &mut App) {
        if let Some((agent, id)) = key_of(row) {
            pins::unpin(agent, &id, cx);
        }
    }

    // ----- dragging -----

    /// How the list `sections` takes the chat dragged now, if one is.
    pub(super) fn drop_places(&mut self, sections: &[Section], cx: &App) -> DropPlaces {
        if !cx.has_active_drag() {
            self.drag = Drag::default();
        }
        places(sections, self.drag.chat.as_ref(), self.drag.slot.as_ref())
    }

    /// The dragged chat is over `slot`.
    fn drag_over(&mut self, dragged: &DraggedChat, slot: Option<Slot>, cx: &mut Context<Self>) {
        // Only a pinned chat can be unpinned.
        let slot = slot.filter(|slot| {
            let (agent, id) = &dragged.key;
            *slot != Slot::Unpinned
                || chats_list::chats_read(cx)
                    .is_some_and(|chats| chats.pins().place(*agent, id).is_some())
        });
        if self.drag.slot != slot {
            self.drag.slot = slot;
            cx.notify();
        }
    }

    fn drop_chat(&mut self, dragged: &DraggedChat, cx: &mut Context<Self>) {
        let slot = std::mem::take(&mut self.drag).slot;
        let rows = self.rows(cx);
        let row = rows
            .iter()
            .find(|row| key_of(row).as_ref() == Some(&dragged.key));
        match (slot, row) {
            (Some(Slot::Before(agent, id)), Some(row)) => self.pin_row(row, Some((agent, &id)), cx),
            (Some(Slot::End), Some(row)) => self.pin_row(row, None, cx),
            (Some(Slot::Unpinned), Some(row)) => self.unpin_row(row, cx),
            _ => {}
        }
        cx.notify();
    }

    /// `part` of the list takes a chat dragged over it to `slot`.
    fn takes_to<E: InteractiveElement>(
        &self,
        part: E,
        slot: impl Fn(Point<Pixels>, gpui_kit::Bounds<Pixels>) -> Slot + 'static,
        cx: &mut Context<Self>,
    ) -> E {
        part.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<DraggedChat>, _, cx| {
                let at = event.event.position;
                if event.bounds.contains(&at) {
                    let dragged = event.drag(cx).clone();
                    this.drag_over(&dragged, Some(slot(at, event.bounds)), cx);
                }
            }),
        )
    }

    /// The list `body` as the chat dragged over it is let go in it; dragged out of the list,
    /// it goes nowhere.
    pub(super) fn takes_dragged(
        &self,
        body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        body.on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<DraggedChat>, _, cx| {
                if !event.bounds.contains(&event.event.position) {
                    let dragged = event.drag(cx).clone();
                    this.drag_over(&dragged, None, cx);
                }
            }),
        )
        .on_drop(cx.listener(|this, dragged: &DraggedChat, _, cx| this.drop_chat(dragged, cx)))
    }

    /// `drawn`, the row of `row`, as it is dragged, and as it takes another: in the Pinned
    /// part at `place`, else among the others.
    pub(super) fn drags(
        &self,
        drawn: ToolRow,
        row: &Row,
        place: Option<RowPlace>,
        cx: &mut Context<Self>,
    ) -> ToolRow {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let searching = !self.query.read(cx).value().trim().is_empty();
        let line = |id: &'static str| {
            div()
                .debug_selector(move || id.into())
                .absolute()
                .left_0()
                .right_0()
                .h(px(2.))
                .rounded_full()
                .bg(t.accent.primary)
        };
        let drawn = match place {
            Some(place) => {
                let (above, below) = (place.above, place.below);
                self.takes_to(
                    drawn,
                    move |at, bounds| {
                        if at.y < bounds.center().y {
                            above.clone()
                        } else {
                            below.clone()
                        }
                    },
                    cx,
                )
                .when(place.line_above, |row| {
                    row.child(line("agents-drop-line").top(px(-1.)))
                })
                .when(place.line_below, |row| {
                    row.child(line("agents-drop-line").bottom(px(-1.)))
                })
            }
            None => self.takes_to(drawn, |_, _| Slot::Unpinned, cx),
        };
        let key = key_of(row).filter(|_| !searching);
        drawn.when_some(key, |drawn, key| {
            let list = cx.entity().downgrade();
            let dragged = DraggedChat {
                key,
                title: super::list::title_text(row, locale).into(),
            };
            drawn.on_drag(dragged, move |dragged, _, _, cx| {
                list.update(cx, |list, cx| {
                    list.drag.chat = Some(dragged.key.clone());
                    cx.notify();
                })
                .ok();
                cx.new(|_| DraggedChatView(dragged.clone()))
            })
        })
    }

    // ----- the headings -----

    /// The heading of `section`: its name, how many rows it has, and a chevron that folds it.
    fn heading(
        &self,
        id: &'static str,
        section: &Section,
        cx: &mut Context<Self>,
    ) -> SectionHeader {
        let locale = glint_ui::locale(cx);
        let heading = section.heading.unwrap_or_default();
        let part = match heading {
            chats_list::PINNED_HEADING => Part::Pinned,
            chats_list::FOUND_HEADING => Part::Found,
            _ => Part::Recents,
        };
        let folded = section.folded.is_some();
        SectionHeader::new(id, translate(locale, heading).to_string())
            .count(section.count())
            .collapsed(folded)
            .on_toggle(cx.listener(move |this, _, _, cx| {
                this.cursor = None;
                pins::set_folded(part, !folded, cx);
            }))
    }

    /// Pinned; `top`: where a chat let go on it goes.
    pub(super) fn render_pinned_heading(
        &self,
        section: &Section,
        top: Option<Slot>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let part = div()
            .id("agents-pinned-part")
            .debug_selector(|| "agents-list-pinned".into())
            .flex_none()
            .child(self.heading("agents-pinned", section, cx));
        let top = top.unwrap_or(Slot::End);
        self.takes_to(part, move |_, _| top.clone(), cx)
            .into_any_element()
    }

    /// Recents, over the chats that are not pinned; lit while a pinned one let go here is
    /// unpinned.
    pub(super) fn render_recents_heading(
        &self,
        section: &Section,
        unpins: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let part = div()
            .id("agents-recents-part")
            .debug_selector(|| "agents-list-recents".into())
            .flex_none()
            .rounded(t.radius.sm)
            .when(unpins, |part| part.bg(t.surface.selected))
            .child(self.heading("agents-recents", section, cx));
        self.takes_to(part, |_, _| Slot::Unpinned, cx)
            .into_any_element()
    }

    /// Found in conversations, over the chats found by what they say.
    pub(super) fn render_found_heading(
        &self,
        section: &Section,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .debug_selector(|| "agents-list-found".into())
            .flex_none()
            .child(self.heading("agents-found", section, cx))
            .into_any_element()
    }

    /// Where a chat is dropped to be the first pinned one.
    pub(super) fn render_pin_zone(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let over = self.drag.slot == Some(Slot::End);
        let part = div()
            .id("agents-pin-zone")
            .debug_selector(|| "agents-pin-zone".into())
            .flex_none()
            .h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(t.radius.md)
            .bg(if over {
                t.surface.selected
            } else {
                t.surface.hover
            })
            .text_size(t.font.ui_size_sm)
            .text_color(if over { t.text.primary } else { t.text.muted })
            .child(tr!(glint_ui::locale(cx), "Drop here to pin").to_string());
        self.takes_to(part, |_, _| Slot::End, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::time::UNIX_EPOCH;

    fn row(id: &str) -> Row {
        let summary = SessionSummary {
            id: id.to_string(),
            title: id.to_string(),
            modified: UNIX_EPOCH,
            path: PathBuf::new(),
            agent: Agent::Claude,
            folder: PathBuf::from("/p"),
            branch: None,
            profile: None,
            machine: None,
        };
        Row::past(&summary, Path::new("/p"))
    }

    /// Dragged past the top of the Pinned part, onto the main chat over it, a pinned chat goes
    /// to the top and is not unpinned; one that is not pinned goes nowhere there.
    #[test]
    fn past_the_top_is_the_top() {
        let part = |heading, ids: &[&str]| Section {
            heading,
            folded: None,
            rows: ids.iter().map(|id| row(id)).collect(),
        };
        let sections = [
            part(None, &["main"]),
            part(Some(chats_list::PINNED_HEADING), &["a", "b"]),
            part(Some(chats_list::RECENTS_HEADING), &["c"]),
        ];
        let key = |id: &str| (Agent::Claude, id.to_string());
        let first = Slot::Before(Agent::Claude, "a".to_string());
        let made = places(&sections, Some(&key("b")), Some(&first));
        assert_eq!(made.rows[&0].above, first);
        assert_eq!(made.rows[&0].below, first);
        assert!(made.rows[&1].line_above, "the line over the first one");
        assert!(!made.rows.contains_key(&3));
        let made = places(&sections, Some(&key("c")), None);
        assert!(!made.rows.contains_key(&0));
        assert_eq!(made.top, Some(first));
    }
}
