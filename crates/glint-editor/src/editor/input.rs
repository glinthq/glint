//! Text input and IME (`EntityInputHandler`). Offsets crossing this boundary are UTF-16
//! code units over the whole document; the rope converts them in `O(log n)`.

use std::ops::Range;

use glint_text::{Composition, RopeExt, Selection, SelectionSet};
use gpui_kit::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};

use super::{Autoscroll, Editor};

impl Editor {
    fn utf16_to_range(&self, range: &Range<usize>, cx: &Context<Self>) -> Range<usize> {
        let rope = self.document.read(cx).text();
        let start = rope.utf16_to_offset(range.start);
        let end = rope.utf16_to_offset(range.end.max(range.start));
        start..end
    }

    fn range_to_utf16(&self, range: &Range<usize>, cx: &Context<Self>) -> Range<usize> {
        let rope = self.document.read(cx).text();
        rope.offset_to_utf16(range.start)..rope.offset_to_utf16(range.end)
    }

    /// Replaces each of `ranges` (sorted, disjoint) with `text` as a step of the input
    /// method's composition; the carets end after each inserted text. `newest` is the
    /// composition's newest caret, the one the platform tracks.
    fn compose_at(
        &mut self,
        ranges: &[Range<usize>],
        newest: usize,
        text: &str,
        step: Composition,
        cx: &mut Context<Self>,
    ) {
        if ranges.is_empty() {
            return;
        }
        let text = text.to_string();
        let ranges = ranges.to_vec();
        self.edit(true, cx, |t, out| {
            out.extend(t.compose(&ranges, &text, step))
        });
        // `finish` keeps the previous primary/newest indices; the composition's newest
        // caret is the one the platform tracks.
        if newest < self.selections.len() && self.selections.newest_index() != newest {
            let selections: Vec<Selection> = self.selections.iter().copied().collect();
            let primary = self.selections.primary_index();
            self.selections = SelectionSet::from_parts(selections, primary, newest);
        }
    }

    /// Commits typed text at every caret (auto-closing, overtype and surround apply).
    pub fn handle_text_input(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() || !self.can_edit(cx) {
            return;
        }
        self.arm_linked_editing(cx);
        self.typing = true;
        self.expand_stack.clear();
        let id = cx.entity_id();
        let mut sels = self.selections.clone();
        let typed = self
            .document
            .update(cx, |doc, cx| doc.type_text(Some(id), &mut sels, text, cx));
        self.pause_blink();
        self.commit_selections(sels, Some(Autoscroll::Fit), cx);
        self.typing = false;
        if typed {
            cx.emit(super::EditorEvent::Typed {
                text: text.to_string().into(),
            });
        }
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.utf16_to_range(&range_utf16, cx);
        *adjusted_range = Some(self.range_to_utf16(&range, cx));
        Some(self.document.read(cx).text().text_in(range))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let primary = self.selections.newest();
        Some(UTF16Selection {
            range: self.range_to_utf16(&primary.range(), cx),
            reversed: primary.is_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        // The platform sees the composition at the newest caret.
        let marked = self.marked.get(self.marked_newest)?;
        Some(self.range_to_utf16(marked, cx))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit(cx) {
            self.marked.clear();
            return;
        }
        let explicit = range_utf16.as_ref().map(|r| self.utf16_to_range(r, cx));
        let marked = std::mem::take(&mut self.marked);
        let primary_marked = marked.get(self.marked_newest).cloned();
        // Committing a composition: every caret's marked text becomes `text` (the
        // platform names the newest caret's range, or none).
        if !marked.is_empty() && (explicit.is_none() || explicit == primary_marked) {
            let newest = self.marked_newest.min(marked.len().saturating_sub(1));
            self.compose_at(&marked, newest, text, Composition::Continues, cx);
            return;
        }
        match explicit {
            // A replacement the platform asked for (accent menu): one caret after it.
            Some(range) => {
                let text = text.to_string();
                self.edit(true, cx, |t, out| out.extend(t.replace_range(range, &text)));
            }
            None => self.handle_text_input(text, cx),
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit(cx) {
            return;
        }
        // Compositions happen at every caret, like typing (VS Code does the same):
        // an update replaces each caret's marked text, a new composition each
        // selection, and a range the platform names (no composition yet) the newest.
        let targets: Vec<Range<usize>> = if !self.marked.is_empty() {
            self.marked.clone()
        } else if let Some(range) = range_utf16.as_ref() {
            vec![self.utf16_to_range(range, cx)]
        } else {
            self.selections.ranges().collect()
        };
        let newest = if self.marked.is_empty() && range_utf16.is_none() {
            self.selections.newest_index()
        } else {
            self.marked_newest.min(targets.len().saturating_sub(1))
        };
        // The first marked text starts a composition; its updates, and the empty text
        // that cancels it, continue it: one undo step, however long the person takes.
        let step = if self.marked.is_empty() {
            Composition::Starts
        } else {
            Composition::Continues
        };
        self.compose_at(&targets, newest, new_text, step, cx);
        if new_text.is_empty() {
            self.marked.clear();
            return;
        }
        // The carets sit after each inserted text: that text is the composition.
        let len = new_text.len();
        self.marked = self
            .selections
            .iter()
            .map(|s| s.head.saturating_sub(len)..s.head)
            .collect();
        self.marked_newest = self.selections.newest_index();
        if let Some(sel) = new_selected_range_utf16 {
            // Relative to the composed text, in UTF-16 units.
            let to_byte = |units: usize| {
                let mut count = 0;
                for (i, ch) in new_text.char_indices() {
                    if count >= units {
                        return i;
                    }
                    count += ch.len_utf16();
                }
                new_text.len()
            };
            let (anchor, head) = (to_byte(sel.start), to_byte(sel.end));
            let selections: Vec<Selection> = self
                .marked
                .iter()
                .map(|m| Selection::new(m.start + anchor, m.start + head))
                .collect();
            let primary = self.selections.primary_index();
            self.selections = SelectionSet::from_parts(selections, primary, self.marked_newest);
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.utf16_to_range(&range_utf16, cx);
        let g = self.geometry.as_ref()?;
        let doc = self.document.read(cx);
        let tab = doc.tab_size();
        let rope = doc.text();
        let row = rope.row_of(range.start);
        let upstream = self.is_upstream(range.start);
        let display = self.display_of_offset(rope, range.start, upstream);
        let layout = g.rows.iter().find(|(_, l)| l.row == row).map(|(_, l)| l);
        let x = match layout {
            Some(l) => l.position(range.start, upstream, g.cell_width).1,
            None => g.cell_width * self.visual_column(rope, range.start, upstream, tab) as f32,
        };
        let origin = point(g.text_left + x, g.text_top + g.line_height * display as f32);
        Some(Bounds::new(origin, size(px(2.), g.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.geometry.as_ref()?;
        let offset = self.offset_at(point, cx);
        Some(self.document.read(cx).text().offset_to_utf16(offset))
    }

    fn text_length_utf16(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let rope = self.document.read(cx).text();
        Some(rope.offset_to_utf16(rope.len()))
    }
}
