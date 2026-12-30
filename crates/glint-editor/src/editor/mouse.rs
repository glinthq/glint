//! Pointer input: clicks, multi-clicks, drags with auto-scroll, the gutter, the scrollbar
//! and the wheel / trackpad.

use std::time::Duration;

use glint_platform::num::saturate;
use glint_text::{RopeExt, Selection, SelectionSet};
use gpui_kit::{
    Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, Window, px,
};

use super::{Autoscroll, Drag, DragMode, Editor, EditorEvent, Hover};
use crate::element::{TEXT_PAD_LEFT, TOP_PAD};

/// Interval of the drag auto-scroll loop.
const AUTOSCROLL_TICK: Duration = Duration::from_millis(16);

/// Where a pointer position falls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Zone {
    Text,
    Gutter { fold_zone: bool },
    Scrollbar,
    FoldChip(usize),
    Outside,
}

impl Editor {
    pub(crate) fn zone(&self, position: Point<Pixels>) -> Zone {
        let Some(g) = &self.geometry else {
            return Zone::Outside;
        };
        if !g.bounds.contains(&position) {
            return Zone::Outside;
        }
        if let Some(sb) = &g.scrollbar
            && sb.track.contains(&position)
        {
            return Zone::Scrollbar;
        }
        if let Some((_, row)) = self
            .chip_bounds
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
        {
            return Zone::FoldChip(*row);
        }
        if position.x < g.text_area_left {
            let fold_zone = g.fold_zone.contains(&position.x);
            return Zone::Gutter { fold_zone };
        }
        Zone::Text
    }

    /// Screen y of display row 0 and screen x of content x = 0, with the current scroll.
    fn origins(&self) -> Option<(Pixels, Pixels)> {
        let g = self.geometry.as_ref()?;
        Some((
            g.bounds.top() + TOP_PAD - px(self.scroll.y),
            g.text_area_left + TEXT_PAD_LEFT - px(self.scroll.x),
        ))
    }

    /// The display row under `y` (clamped to the document).
    pub(crate) fn display_row_at(&self, y: Pixels) -> usize {
        let Some((top, _)) = self.origins() else {
            return 0;
        };
        let lh = self.line_height();
        let rows = self.geometry.as_ref().map_or(1, |g| g.display_rows.max(1));
        let row = (f32::from(y - top) / lh).floor();
        if row < 0.0 {
            0
        } else {
            saturate::<usize>(row).min(rows - 1)
        }
    }

    /// The buffer offset under a window position (clamped into the document).
    pub(crate) fn offset_at(&self, position: Point<Pixels>, cx: &gpui_kit::App) -> usize {
        self.hit(position, cx).0
    }

    /// The buffer offset under a window position, and whether it is a wrap boundary on
    /// the right of the screen row under the pointer (its caret stays on that row).
    pub(crate) fn hit(&self, position: Point<Pixels>, cx: &gpui_kit::App) -> (usize, bool) {
        let doc = self.document.read(cx);
        let rope = doc.text();
        let Some((_, left)) = self.origins() else {
            return (0, false);
        };
        let Some(g) = &self.geometry else {
            return (0, false);
        };
        let display = self.display_row_at(position.y);
        let x = position.x - left;
        if let Some((first, row)) = g
            .rows
            .iter()
            .find(|(d, l)| *d <= display && display < *d + l.segment_count())
        {
            return row.hit_segment(display - first, x, rope);
        }
        // Off screen (drag auto-scroll): columns from the cell width.
        let (row, seg) = self.buffer_at(display);
        let row = row.min(rope.line_count() - 1);
        let column = saturate::<usize>(
            (f32::from(x) / f32::from(g.cell_width).max(1.0))
                .round()
                .max(0.0),
        );
        self.offset_at_visual(rope, row, seg, column, doc.tab_size())
    }

    pub(crate) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A right click; on macOS a Control-click is one too.
        let secondary = event.button == MouseButton::Right
            || (event.button == MouseButton::Left
                && event.modifiers.control
                && !event.modifiers.platform
                && glint_ui::platform(cx).is_mac());
        if secondary {
            self.context_click(event, window, cx);
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        let zone = self.zone(event.position);
        if zone == Zone::Outside {
            return;
        }
        // A block's rows belong to its element: the caret does not go there.
        if matches!(zone, Zone::Text | Zone::Gutter { .. })
            && self.is_block_row(self.display_row_at(event.position.y))
        {
            return;
        }
        self.hide_hover(cx);
        self.hide_completions(cx);
        window.focus(&self.focus_handle, cx);
        cx.stop_propagation();
        // The chevron sits on a line's first screen row; the rest of a wrapped line's
        // gutter selects it like the line numbers.
        let (_, seg) = self.buffer_at(self.display_row_at(event.position.y));
        let zone = match zone {
            Zone::Gutter { fold_zone: true } if seg > 0 => Zone::Gutter { fold_zone: false },
            zone => zone,
        };
        match zone {
            Zone::Scrollbar => self.scrollbar_down(event.position, cx),
            Zone::FoldChip(row) => {
                if self.display.folds.unfold_row(row) {
                    self.cache = crate::layout::LayoutCache::default();
                    cx.notify();
                }
            }
            Zone::Gutter { fold_zone: true } => {
                let display = self.display_row_at(event.position.y);
                let (row, _) = self.buffer_at(display);
                self.toggle_fold_at_row(row, cx);
            }
            Zone::Gutter { fold_zone: false } => {
                let offset = self.offset_at(event.position, cx);
                self.start_selection((offset, false), DragMode::Line, event, cx);
            }
            Zone::Text
                if !event.modifiers.modified() && self.inline_note_at(event.position).is_some() =>
            {
                // A problem's note: its hover card, the caret stays. The next clicks of a double
                // click select nothing: the note is not text. With a modifier the click is the
                // text's (Shift extends to the line's end).
                if event.click_count == 1
                    && let Some(range) = self.inline_note_at(event.position)
                {
                    self.open_inline_note(range, cx);
                }
            }
            Zone::Text => {
                let hit = self.hit(event.position, cx);
                // ⌘-click on macOS, Ctrl-click elsewhere: a link opens, other text goes
                // to its definition.
                if glint_ui::primary_modifier(&event.modifiers, cx) && !event.modifiers.alt {
                    match self.link_id_under(event.position, cx) {
                        Some(id) => cx.emit(EditorEvent::FollowLink { id }),
                        None => cx.emit(EditorEvent::CmdClick { offset: hit.0 }),
                    }
                    return;
                }
                let mode = match event.click_count {
                    0 | 1 => DragMode::Char,
                    2 => DragMode::Word,
                    _ => DragMode::Line,
                };
                self.start_selection(hit, mode, event, cx);
            }
            Zone::Outside => {}
        }
    }

    /// A right click in the text: the caret goes where it was, unless that is
    /// inside a selection (the menu acts on it), and the host is asked for its
    /// context menu.
    fn context_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.zone(event.position) != Zone::Text {
            return;
        }
        window.focus(&self.focus_handle, cx);
        cx.stop_propagation();
        let (offset, upstream) = self.hit(event.position, cx);
        let inside = self.selections.iter().any(|selection| {
            !selection.is_empty() && (selection.start()..=selection.end()).contains(&offset)
        });
        if !inside {
            let set = SelectionSet::single(Selection::new(offset, offset));
            self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(set));
            self.set_upstream(if upstream { vec![offset] } else { Vec::new() });
        }
        cx.emit(EditorEvent::ContextMenu {
            position: event.position,
        });
    }

    fn start_selection(
        &mut self,
        (offset, upstream): (usize, bool),
        mode: DragMode,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let doc = self.document.read(cx);
        let rope = doc.text().clone();
        let origin = match mode {
            DragMode::Char => offset..offset,
            DragMode::Word => doc.text_editor().word_at(offset).unwrap_or(offset..offset),
            DragMode::Line => line_with_break(&rope, rope.row_of(offset)),
        };
        let add = event.modifiers.alt && !event.modifiers.shift;
        // A click right of a wrapped row's end keeps the caret on that row.
        let upstream = if upstream && mode == DragMode::Char {
            vec![offset]
        } else {
            Vec::new()
        };
        if event.modifiers.shift && mode == DragMode::Char {
            // Extend the primary selection.
            let anchor = self.selections.primary().anchor;
            let set = SelectionSet::single(Selection::new(anchor, offset));
            self.drag = Some(Drag::Select {
                mode,
                origin: anchor..anchor,
                keep: None,
            });
            self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(set));
            self.set_upstream(upstream);
            return;
        }
        let keep = add.then(|| self.selections.clone());
        let selection = Selection::new(origin.start, origin.end);
        let set = match &keep {
            Some(existing) => {
                let mut set = existing.clone();
                set.push(selection);
                set
            }
            None => SelectionSet::single(selection),
        };
        self.drag = Some(Drag::Select { mode, origin, keep });
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(set));
        self.set_upstream(upstream);
    }

    pub(crate) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zone = self.zone(event.position);
        let hover = Hover {
            in_gutter: matches!(zone, Zone::Gutter { .. } | Zone::FoldChip(_)),
            over_scrollbar: zone == Zone::Scrollbar
                || matches!(self.drag, Some(Drag::Scrollbar { .. })),
        };
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
        if self.drag.is_none() && event.pressed_button.is_none() {
            self.hover_pointer(event.position, zone == Zone::Text, cx);
            self.link_pointer(event.position, &event.modifiers, zone == Zone::Text, cx);
        } else {
            self.link_pointer(event.position, &event.modifiers, false, cx);
        }
        let Some(drag) = self.drag.clone() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.drag_position = None;
            return;
        }
        match drag {
            Drag::Scrollbar {
                start_y,
                start_scroll,
            } => {
                if let Some(sb) = self.geometry.as_ref().and_then(|g| g.scrollbar.clone()) {
                    let travel = f32::from(sb.track.size.height - sb.thumb.size.height).max(1.0);
                    let dy = f32::from(event.position.y - start_y);
                    let y = start_scroll + dy * sb.max_scroll / travel;
                    let x = self.scroll.x;
                    self.scroll_to(x, y, false, cx);
                }
            }
            Drag::Select { .. } => {
                self.drag_position = Some(event.position);
                self.update_drag_selection(event.position, cx);
                if let Some(g) = &self.geometry {
                    let outside =
                        event.position.y < g.bounds.top() || event.position.y > g.bounds.bottom();
                    if outside {
                        self.start_autoscroll(window, cx);
                    }
                }
            }
        }
    }

    fn update_drag_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(Drag::Select { mode, origin, keep }) = self.drag.clone() else {
            return;
        };
        let (offset, upstream) = self.hit(position, cx);
        let doc = self.document.read(cx);
        let rope = doc.text().clone();
        let target = match mode {
            DragMode::Char => offset..offset,
            DragMode::Word => doc.text_editor().word_at(offset).unwrap_or(offset..offset),
            DragMode::Line => line_with_break(&rope, rope.row_of(offset)),
        };
        let selection = if target.start < origin.start {
            Selection::new(origin.end, target.start)
        } else {
            Selection::new(origin.start, target.end.max(origin.end))
        };
        let selection = if mode == DragMode::Char {
            Selection::new(origin.start, offset)
        } else {
            selection
        };
        let set = match keep {
            Some(existing) => {
                let mut set = existing;
                set.push(selection);
                set
            }
            None => SelectionSet::single(selection),
        };
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(set));
        if upstream && mode == DragMode::Char {
            self.set_upstream(vec![offset]);
        }
    }

    pub(crate) fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.drag.take().is_some() {
            self.drag_position = None;
            cx.notify();
        }
    }

    fn start_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.autoscrolling {
            return;
        }
        self.autoscrolling = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSCROLL_TICK).await;
                let keep = this
                    .update(cx, |this, cx| this.autoscroll_tick(cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// One drag auto-scroll step; faster the further the pointer is outside.
    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(position), Some(g), Some(Drag::Select { .. })) = (
            self.drag_position,
            self.geometry.as_ref(),
            self.drag.as_ref(),
        ) else {
            self.autoscrolling = false;
            return false;
        };
        let distance = if position.y < g.bounds.top() {
            f32::from(position.y - g.bounds.top())
        } else if position.y > g.bounds.bottom() {
            f32::from(position.y - g.bounds.bottom())
        } else {
            self.autoscrolling = false;
            return false;
        };
        let step = (distance.abs() * 0.4).clamp(2.0, 60.0) * distance.signum();
        let (x, y) = (self.scroll.x, self.scroll.y + step);
        self.scroll_to(x, y, false, cx);
        self.update_drag_selection(position, cx);
        true
    }

    fn scrollbar_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(sb) = self.geometry.as_ref().and_then(|g| g.scrollbar.clone()) else {
            return;
        };
        if sb.thumb.contains(&position) {
            self.drag = Some(Drag::Scrollbar {
                start_y: position.y,
                start_scroll: self.scroll.y,
            });
            cx.notify();
            return;
        }
        // Click on the track: jump there (centered), animated.
        let travel = f32::from(sb.track.size.height - sb.thumb.size.height).max(1.0);
        let y = f32::from(position.y - sb.track.top() - sb.thumb.size.height / 2.0);
        let target = (y / travel).clamp(0.0, 1.0) * sb.max_scroll;
        let x = self.scroll.x;
        self.scroll_to(x, target, true, cx);
        self.drag = Some(Drag::Scrollbar {
            start_y: position.y,
            start_scroll: target,
        });
    }

    pub(crate) fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        self.hide_hover(cx);
        self.deactivate_link(cx);
        let lh = self.line_height();
        let cell = self
            .geometry
            .as_ref()
            .map_or(8.0, |g| f32::from(g.cell_width));
        match event.delta {
            ScrollDelta::Pixels(delta) => {
                let (mut dx, mut dy) = (f32::from(delta.x), f32::from(delta.y));
                if event.modifiers.shift && dx == 0.0 {
                    std::mem::swap(&mut dx, &mut dy);
                }
                // Lock to the dominant axis for small diagonal noise.
                if dx.abs() < dy.abs() * 0.5 {
                    dx = 0.0;
                } else if dy.abs() < dx.abs() * 0.5 {
                    dy = 0.0;
                }
                let (x, y) = match &self.scroll.animation {
                    Some(a) => a.to,
                    None => (self.scroll.x, self.scroll.y),
                };
                self.scroll_to(x - dx, y - dy, false, cx);
            }
            ScrollDelta::Lines(delta) => {
                let (mut dx, mut dy) = (delta.x * cell * 6.0, delta.y * lh * 3.0);
                if event.modifiers.shift && dx == 0.0 {
                    std::mem::swap(&mut dx, &mut dy);
                }
                let (x, y) = self.scroll_target();
                self.scroll_to(x - dx, y - dy, true, cx);
            }
        }
        cx.stop_propagation();
    }
}

/// The range of `row` including its line break.
fn line_with_break(rope: &glint_text::Rope, row: usize) -> std::ops::Range<usize> {
    let start = rope.line_start(row);
    let end = if row + 1 < rope.line_count() {
        rope.line_start(row + 1)
    } else {
        rope.len()
    };
    start..end
}
