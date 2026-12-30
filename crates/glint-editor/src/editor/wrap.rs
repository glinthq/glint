//! Soft wrap in the view: which width to wrap at, re-wrapping without losing the place,
//! and the caret commands that move by screen rows (↑/↓, Home/End).
//!
//! A caret on a wrap boundary is drawn at the start of the next screen row, unless it
//! got there from the row above (End, a click right of a row's end, ↑/↓ onto a shorter
//! row): then it stays at the end of that row, as in VS Code. That choice ("upstream")
//! is kept per caret head while the selections stay the ones it was recorded for.

use glint_platform::num::saturate;
use glint_text::{Goal, Motion, Rope, RopeExt, Selection};
use gpui_kit::{Context, Pixels};

use super::{Autoscroll, Editor};
use crate::display_map::{BlockPlacement, DisplayRow, WrapConfig};
use crate::element::TOP_PAD;
use crate::options::SoftWrap;

/// The narrowest a view wraps at, in columns.
const MIN_WRAP_COLUMNS: usize = 10;

impl Editor {
    /// The wrap the options and a text area `text_width` pixels wide ask for (`None`: no
    /// wrapping). Documents above the syntax size limit do not wrap.
    pub(crate) fn wanted_wrap(
        &self,
        text_width: f32,
        cell: Pixels,
        tab_size: usize,
        too_large: bool,
    ) -> Option<WrapConfig> {
        let viewport =
            saturate::<usize>((text_width / f32::from(cell).max(1.)).floor()).max(MIN_WRAP_COLUMNS);
        let width = match self.options.soft_wrap {
            SoftWrap::Off => return None,
            SoftWrap::Viewport => viewport,
            SoftWrap::Column(n) => (n as usize).max(1),
            SoftWrap::Bounded(n) => (n as usize).clamp(1, viewport),
        };
        (!too_large).then_some(WrapConfig { width, tab_size })
    }

    /// Whether the view may scroll sideways: not while wrapping at the view width.
    pub(crate) fn scrolls_sideways(&self) -> bool {
        !self.display.wraps.is_active() || matches!(self.options.soft_wrap, SoftWrap::Column(_))
    }

    /// Re-wraps for `config` before a frame (toggle, resize, zoom, font or tab change)
    /// of the text at document `version`. The buffer row at the top of the view stays
    /// there, and a caret that was on screen stays on screen.
    pub(crate) fn rewrap(
        &mut self,
        config: Option<WrapConfig>,
        rope: &Rope,
        version: u64,
        viewport_h: f32,
    ) {
        // Without wrapping the display rows (folds only) always fit the text.
        let current = !self.display.wraps.is_active() || self.wraps_version == version;
        if self.display.wraps.config() == config {
            if current {
                self.wraps_stale = false;
            } else if self.wraps_stale {
                // Behind for a second frame: the text changed without an edit event.
                self.display.wraps.rebuild(rope, &self.display.inlays);
                self.wraps_version = version;
                self.wraps_stale = false;
            } else {
                // The edit's event is still on its way (it is delivered after this frame
                // when one update edits and draws): it re-wraps just the edited rows.
                self.wraps_stale = true;
            }
            return;
        }
        let lh = self.line_height();
        let pad = f32::from(TOP_PAD);
        let head = self.selections.newest().head.min(rope.len());
        let caret_y = |this: &Self| {
            pad + this.display_of_offset(rope, head, this.is_upstream(head)) as f32 * lh
        };
        // Where the caret and the top row are before (in the old display rows).
        let scroll = self.scroll.y;
        let before = current.then(|| caret_y(self));
        let on_screen = before.filter(|&y| y >= scroll && y + lh <= scroll + viewport_h);
        let top = self.row_at(scroll);
        let top_row = saturate::<usize>(top.floor());
        let anchor = |this: &Self| this.row_top(top_row) + top.fract() * this.row_span(top_row);
        // `row_at` clamps inside the top padding; keep that part as it was.
        let above = if current { scroll - anchor(self) } else { 0.0 };
        if !current {
            // Widths measured for an older text cannot be reused.
            self.display
                .wraps
                .set_config(None, rope, &self.display.inlays);
        }
        self.display
            .wraps
            .set_config(config, rope, &self.display.inlays);
        self.wraps_version = version;
        self.wraps_stale = false;
        self.widest_line = 0.0;
        self.scroll.animation = None;
        // The top row stays put (as in VS Code); a caret that was on screen is then
        // scrolled back into view if the rows above it grew.
        self.scroll.y = (anchor(self) + above).max(0.0);
        if on_screen.is_some() {
            self.autoscroll = self.autoscroll.or(Some(Autoscroll::Fit));
        }
    }

    /// Follows an edit of the document: re-wraps the rows it touched, unless the map was
    /// already computed from a text that includes it. `version` is the document version
    /// after the edit, `current` the document's version now (with `rope` its text).
    pub(crate) fn follow_edit(
        &mut self,
        changes: &[glint_text::ChangeSet],
        version: u64,
        rope: &Rope,
        current: u64,
    ) {
        if !self.display.wraps.is_active() || version <= self.wraps_version {
            return;
        }
        // The inlays already follow the whole batch: they fit only its last change set.
        let inlays = &self.display.inlays;
        let followed = (changes.len() == 1 || inlays.is_empty())
            && changes
                .iter()
                .all(|c| self.display.wraps.apply_changes(c, inlays));
        if !followed || (version == current && !self.display.wraps.describes(rope)) {
            // The edit does not fit the text the map describes: start over.
            self.display.wraps.rebuild(rope, &self.display.inlays);
            self.wraps_version = current;
        } else {
            if version == current {
                self.display.wraps.adopt(rope);
            }
            self.wraps_version = version;
        }
        self.wraps_stale = false;
    }

    /// The first display row of buffer `row` (folds, wrapping and blocks counted).
    pub(crate) fn display_of(&self, row: usize) -> usize {
        self.display.row_to_display(row)
    }

    /// Number of display rows (blocks counted).
    pub(crate) fn display_row_count(&self, line_count: usize) -> usize {
        self.display.row_count(line_count)
    }

    /// The buffer row and segment at a display row. A block's row gives the text it
    /// belongs to: the first segment of its row when it is above it, the last when below.
    pub(crate) fn buffer_at(&self, display: usize) -> (usize, usize) {
        match self.display.row_at(display) {
            DisplayRow::Text { row, segment } => (row, segment),
            DisplayRow::Block { id, .. } => match self.display.blocks.get(id) {
                Some(block) if block.placement == BlockPlacement::Below => {
                    (block.row, self.display.wraps.row_extra(block.row))
                }
                Some(block) => (block.row, 0),
                None => (0, 0),
            },
        }
    }

    /// Whether display row `display` is a block's.
    pub(crate) fn is_block_row(&self, display: usize) -> bool {
        matches!(self.display.row_at(display), DisplayRow::Block { .. })
    }

    /// The text row (wrap layer, blocks not counted) a caret at `offset` is on: caret
    /// motion counts these, so it never stops in a block.
    fn text_row_of_offset(&self, rope: &Rope, offset: usize, upstream: bool) -> usize {
        let (row, seg) = self.wrap_position(rope, offset, upstream);
        self.display.text_row(row) + seg
    }

    /// The buffer row of `offset` and the segment its caret is drawn on.
    pub(crate) fn wrap_position(
        &self,
        rope: &Rope,
        offset: usize,
        upstream: bool,
    ) -> (usize, usize) {
        let row = rope.row_of(offset);
        if !self.display.wraps.is_active() {
            return (row, 0);
        }
        let column = offset.saturating_sub(rope.line_start(row));
        (row, self.display.wraps.segment_of(row, column, upstream))
    }

    /// The display row a caret at `offset` is drawn on.
    pub(crate) fn display_of_offset(&self, rope: &Rope, offset: usize, upstream: bool) -> usize {
        let (row, seg) = self.wrap_position(rope, offset, upstream);
        self.display_of(row) + seg
    }

    /// Column of `offset` on its screen row (from the text's left edge, the wrap indent
    /// included): the goal column of vertical moves.
    pub(crate) fn visual_column(
        &self,
        rope: &Rope,
        offset: usize,
        upstream: bool,
        tab: usize,
    ) -> usize {
        let (row, seg) = self.wrap_position(rope, offset, upstream);
        let column = rope.display_column(offset, tab);
        if seg == 0 {
            return column;
        }
        let (breaks, indent) = self.display.wraps.row(row);
        let start = rope.line_start(row) + breaks[seg - 1] as usize;
        indent + column.saturating_sub(rope.display_column(start, tab))
    }

    /// The offset at visual `column` on segment `seg` of `row` (clamped into the
    /// segment), and whether it is the segment's end at a wrap boundary.
    pub(crate) fn offset_at_visual(
        &self,
        rope: &Rope,
        row: usize,
        seg: usize,
        column: usize,
        tab: usize,
    ) -> (usize, bool) {
        if !self.display.wraps.is_active() {
            return (rope.offset_for_display_column(row, column, tab), false);
        }
        let (breaks, indent) = self.display.wraps.row(row);
        let line = rope.line_range(row);
        let seg = seg.min(breaks.len());
        // Clamped to the line: a map one edit behind may hold breaks past its end.
        let at = |b: u32| (line.start + b as usize).min(line.end);
        let start = if seg == 0 {
            line.start
        } else {
            at(breaks[seg - 1])
        };
        let end = breaks.get(seg).map_or(line.end, |&b| at(b));
        let target = if seg == 0 {
            column
        } else {
            rope.display_column(start, tab) + column.saturating_sub(indent)
        };
        let offset = rope
            .offset_for_display_column(row, target, tab)
            .clamp(start, end);
        (offset, seg < breaks.len() && offset == end)
    }

    /// Heads drawn at the end of the screen row before their wrap boundary.
    pub(crate) fn upstream_heads(&self) -> &[usize] {
        match &self.upstream {
            Some((set, heads)) if *set == self.selections => heads,
            _ => &[],
        }
    }

    pub(crate) fn is_upstream(&self, head: usize) -> bool {
        self.upstream_heads().contains(&head)
    }

    /// Records which heads of the current selections are drawn upstream.
    pub(crate) fn set_upstream(&mut self, heads: Vec<usize>) {
        self.upstream = (!heads.is_empty()).then(|| (self.selections.clone(), heads));
    }

    /// Up/Down by screen rows while wrapping, keeping the goal column.
    pub(crate) fn vertical_wrapped(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let (next, upstream) = {
            let doc = self.document.read(cx);
            let rope = doc.text();
            let tab = doc.tab_size();
            let rows = self
                .display
                .wraps
                .display_row_count(&self.display.folds, rope.line_count());
            let upstream_now = self.upstream_heads();
            let mut upstream = Vec::new();
            let mut next = self.selections.clone();
            next.map_each(|sel| {
                let pos = if !extend && !sel.is_empty() {
                    if delta < 0 { sel.start() } else { sel.end() }
                } else {
                    sel.head
                };
                let up = pos == sel.head && upstream_now.contains(&pos);
                let column = match sel.goal {
                    Goal::Column(c) => c,
                    Goal::None => self.visual_column(rope, pos, up, tab),
                };
                let from = self.text_row_of_offset(rope, pos, up);
                let (head, head_up) = match from.checked_add_signed(delta) {
                    None => (0, false),
                    Some(target) if target >= rows => (rope.len(), false),
                    Some(target) => {
                        let (row, seg) = self.display.wraps.to_buffer(&self.display.folds, target);
                        self.offset_at_visual(rope, row, seg, column, tab)
                    }
                };
                if head_up {
                    upstream.push(head);
                }
                let goal = Goal::Column(column);
                if extend {
                    Selection {
                        anchor: sel.anchor,
                        head,
                        goal,
                    }
                } else {
                    Selection::cursor(head).with_goal(goal)
                }
            });
            (next, upstream)
        };
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(next));
        self.set_upstream(upstream);
    }

    /// Home / End (and ⌘← / ⌘→): with wrapping they act on the screen row first, as in
    /// VS Code: End goes to the end of the row, then of the line; Home to the start of
    /// a continuation row, then to the line's first non-blank (smart Home on the first
    /// row).
    pub(crate) fn line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        if !self.display.wraps.is_active() {
            let motion = if end {
                Motion::LineEnd
            } else {
                Motion::LineStart
            };
            self.motion(motion, extend, cx);
            return;
        }
        self.expand_stack.clear();
        let (next, upstream) = {
            let rope = self.document.read(cx).text();
            let upstream_now = self.upstream_heads();
            let mut upstream = Vec::new();
            let mut next = self.selections.clone();
            next.map_each(|sel| {
                let head = sel.head;
                let up = upstream_now.contains(&head);
                let (row, seg) = self.wrap_position(rope, head, up);
                let line = rope.line_range(row);
                let (breaks, _) = self.display.wraps.row(row);
                // Clamped to the line: a map one edit behind may hold breaks past its end.
                let at = |b: u32| (line.start + b as usize).min(line.end);
                let (target, target_up) = if end {
                    match breaks.get(seg) {
                        Some(&b) if !(up && head == at(b)) && at(b) < line.end => (at(b), true),
                        _ => (line.end, false),
                    }
                } else {
                    let start = match seg {
                        0 => None,
                        _ => Some(at(breaks[seg - 1])),
                    };
                    match start {
                        Some(start) if !(head == start && !up) => (start, false),
                        _ => (smart_home(rope, row, head), false),
                    }
                };
                if target_up {
                    upstream.push(target);
                }
                if extend {
                    Selection {
                        anchor: sel.anchor,
                        head: target,
                        goal: Goal::None,
                    }
                } else {
                    Selection::cursor(target)
                }
            });
            (next, upstream)
        };
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(next));
        self.set_upstream(upstream);
    }
}

/// Smart Home on `row`: the first non-blank character, or column 0 from there (or on a
/// blank line).
fn smart_home(rope: &Rope, row: usize, head: usize) -> usize {
    let start = rope.line_start(row);
    let first = rope.first_non_whitespace(row);
    if first == rope.line_end(row) || head == first {
        start
    } else {
        first
    }
}
