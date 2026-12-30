//! Line operations: move, duplicate, delete.

use glint_platform::num::signed_diff;

use crate::buffer::Applied;
use crate::history::EditKind;
use crate::point::Bias;
use crate::rope_ext::RopeExt;
use crate::selection::{Goal, Selection};

use super::{Batch, Editor, Place, row_blocks};

impl Editor {
    /// ⌥↑ (`editor.action.moveLinesUpAction`). Does nothing when a block is
    /// already at the top.
    pub fn move_lines_up(&mut self) -> Option<Applied> {
        self.move_lines(true)
    }

    /// ⌥↓ (`editor.action.moveLinesDownAction`).
    pub fn move_lines_down(&mut self) -> Option<Applied> {
        self.move_lines(false)
    }

    fn move_lines(&mut self, up: bool) -> Option<Applied> {
        let rope = self.buffer.text();
        let last = rope.line_count() - 1;
        let blocks = row_blocks(rope, &self.selections, true);
        if blocks
            .iter()
            .any(|&(a, b, _)| if up { a == 0 } else { b == last })
        {
            return None;
        }
        let sels = self.selections.as_slice();
        let mut batch = Batch::default();
        let mut places = vec![Place::Fixed(Selection::default()); sels.len()];
        let mut delta: isize = 0;
        for (a, b, members) in &blocks {
            let (a, b) = (*a, *b);
            let block = rope.text_in(rope.line_start(a)..rope.line_end(b));
            let (region, text, shift) = if up {
                let above = rope.line_text(a - 1).into_owned();
                let region = rope.line_start(a - 1)..rope.line_end(b);
                let shift = signed_diff(0, above.len() + 1);
                (region, format!("{block}\n{above}"), shift)
            } else {
                let below = rope.line_text(b + 1).into_owned();
                let region = rope.line_start(a)..rope.line_end(b + 1);
                let shift = signed_diff(below.len() + 1, 0);
                (region, format!("{below}\n{block}"), shift)
            };
            for &i in members {
                let s = sels[i];
                let map = |o: usize| o.saturating_add_signed(delta + shift);
                places[i] = Place::Fixed(Selection {
                    anchor: map(s.anchor),
                    head: map(s.head),
                    goal: s.goal,
                });
            }
            // Same length in and out: later blocks are unaffected.
            delta += signed_diff(text.len(), region.len());
            batch.push_edit(region, text);
        }
        batch.places = places;
        self.finish(batch, EditKind::Other)
    }

    /// ⇧⌥↓ (`editor.action.copyLinesDownAction`): duplicates the lines and
    /// moves the selections to the copy below.
    pub fn duplicate_lines_down(&mut self) -> Option<Applied> {
        self.duplicate_lines(true)
    }

    /// ⇧⌥↑ (`editor.action.copyLinesUpAction`): duplicates the lines; the
    /// selections stay on the upper copy.
    pub fn duplicate_lines_up(&mut self) -> Option<Applied> {
        self.duplicate_lines(false)
    }

    fn duplicate_lines(&mut self, down: bool) -> Option<Applied> {
        let rope = self.buffer.text();
        let blocks = row_blocks(rope, &self.selections, false);
        let sels = self.selections.as_slice();
        let mut batch = Batch::default();
        let mut places = vec![Place::Fixed(Selection::default()); sels.len()];
        let mut delta = 0usize;
        for (a, b, members) in &blocks {
            let (a, b) = (*a, *b);
            let block = rope.text_in(rope.line_start(a)..rope.line_end(b));
            let inserted = block.len() + 1;
            let extra = if down { inserted } else { 0 };
            for &i in members {
                let s = sels[i];
                places[i] = Place::Fixed(Selection {
                    anchor: s.anchor + delta + extra,
                    head: s.head + delta + extra,
                    goal: s.goal,
                });
            }
            if down {
                let end = rope.line_end(b);
                batch.push_edit(end..end, format!("\n{block}"));
            } else {
                let start = rope.line_start(a);
                batch.push_edit(start..start, format!("{block}\n"));
            }
            delta += inserted;
        }
        batch.places = places;
        self.finish(batch, EditKind::Other)
    }

    /// ⇧⌘K (`editor.action.deleteLines`): deletes the touched lines; carets
    /// keep their column on the line that moves up.
    pub fn delete_lines(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let tab = self.tab_size();
        let count = rope.line_count();
        let blocks = row_blocks(rope, &self.selections, true);
        let mut batch = Batch::default();
        let mut targets = Vec::with_capacity(self.selections.len());
        for (a, b, members) in &blocks {
            let (a, b) = (*a, *b);
            let range = if b + 1 < count {
                rope.line_start(a)..rope.line_start(b + 1)
            } else if a > 0 {
                rope.line_end(a - 1)..rope.len()
            } else {
                0..rope.len()
            };
            // Caret lands on the surviving neighbour at the same column.
            let neighbour = if b + 1 < count {
                Some(b + 1)
            } else {
                a.checked_sub(1)
            };
            for &i in members {
                let s = self.selections.as_slice()[i];
                let column = match s.goal {
                    Goal::Column(c) => c,
                    Goal::None => rope.display_column(s.head, tab),
                };
                let target =
                    neighbour.map_or(0, |row| rope.offset_for_display_column(row, column, tab));
                targets.push((i, target, column));
            }
            batch.push_edit(range, "");
        }
        let changes = crate::change::ChangeSet::from_sorted(batch.edits.clone());
        let mut places = vec![Place::Fixed(Selection::default()); self.selections.len()];
        for (i, target, column) in targets {
            let offset = changes.map_offset(target, Bias::Left);
            places[i] = Place::Fixed(Selection::cursor(offset).with_goal(Goal::Column(column)));
        }
        batch.places = places;
        self.finish(batch, EditKind::Other)
    }
}
