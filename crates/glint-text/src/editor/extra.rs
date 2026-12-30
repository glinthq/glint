//! VS Code editor commands beyond the basics: word-part motion, transpose letters,
//! trim trailing whitespace, carets at the line ends of a selection, column (box)
//! selection and "move last selection to the next match".

use super::{Batch, Editor, Place};
use crate::buffer::Applied;
use crate::history::EditKind;
use crate::rope_ext::RopeExt;
use crate::selection::{Goal, Selection, SelectionSet};

/// Direction of a column-selection step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnDirection {
    /// One line up.
    Up,
    /// One line down.
    Down,
    /// One character left.
    Left,
    /// One character right.
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PartClass {
    Space,
    Lower,
    Upper,
    Digit,
    Underscore,
    Other,
}

fn part_class(c: char) -> PartClass {
    if c.is_whitespace() {
        PartClass::Space
    } else if c == '_' || c == '-' {
        PartClass::Underscore
    } else if c.is_uppercase() {
        PartClass::Upper
    } else if c.is_lowercase() {
        PartClass::Lower
    } else if c.is_numeric() {
        PartClass::Digit
    } else {
        PartClass::Other
    }
}

/// Start of the word part before `col` in `line` (`fooBar|` → `foo|Bar`,
/// `foo_bar|` → `foo_|bar`, `HTTPServer|` → `HTTP|Server`).
fn word_part_left(line: &str, col: usize) -> usize {
    let chars: Vec<(usize, char)> = line[..col].char_indices().collect();
    let mut i = chars.len();
    while i > 0 && part_class(chars[i - 1].1) == PartClass::Space {
        i -= 1;
    }
    while i > 0 && part_class(chars[i - 1].1) == PartClass::Underscore {
        i -= 1;
    }
    if i == 0 {
        return 0;
    }
    let class = part_class(chars[i - 1].1);
    match class {
        PartClass::Lower => {
            while i > 0 && part_class(chars[i - 1].1) == PartClass::Lower {
                i -= 1;
            }
            // `Bar`: the capital starts the part.
            if i > 0 && part_class(chars[i - 1].1) == PartClass::Upper {
                i -= 1;
            }
        }
        PartClass::Upper => {
            while i > 0 && part_class(chars[i - 1].1) == PartClass::Upper {
                i -= 1;
            }
        }
        other => {
            while i > 0 && part_class(chars[i - 1].1) == other {
                i -= 1;
            }
        }
    }
    chars.get(i).map_or(col, |(at, _)| *at)
}

/// End of the word part after `col` in `line` (`|fooBar` → `foo|Bar`).
fn word_part_right(line: &str, col: usize) -> usize {
    let chars: Vec<(usize, char)> = line[col..]
        .char_indices()
        .map(|(i, c)| (col + i, c))
        .collect();
    let mut i = 0;
    let n = chars.len();
    while i < n && part_class(chars[i].1) == PartClass::Space {
        i += 1;
    }
    while i < n && part_class(chars[i].1) == PartClass::Underscore {
        i += 1;
    }
    if i == n {
        return line.len();
    }
    match part_class(chars[i].1) {
        PartClass::Upper => {
            let start = i;
            while i < n && part_class(chars[i].1) == PartClass::Upper {
                i += 1;
            }
            if i < n && part_class(chars[i].1) == PartClass::Lower {
                // `Server`: one capital then lowercase; `HTTPServer`: `HTTP` ends
                // before the capital that starts `Server`.
                if i - start > 1 {
                    i -= 1;
                } else {
                    while i < n && part_class(chars[i].1) == PartClass::Lower {
                        i += 1;
                    }
                }
            }
        }
        other => {
            while i < n && part_class(chars[i].1) == other {
                i += 1;
            }
        }
    }
    chars.get(i).map_or(line.len(), |(at, _)| *at)
}

impl Editor {
    /// `cursorWordPartLeft` / `cursorWordPartRight` (⌃⌥← / ⌃⌥→): camelCase and
    /// snake_case parts; at a line edge it moves to the neighbouring line.
    pub fn move_word_part(&mut self, right: bool, extend: bool) {
        let rope = self.buffer.text().clone();
        let mut next = self.selections.clone();
        next.map_each(|sel| {
            let head = sel.head;
            let row = rope.row_of(head);
            let start = rope.line_start(row);
            let line = rope.line_text(row);
            let col = (head - start).min(line.len());
            let target = if right {
                if col >= line.len() && row + 1 < rope.line_count() {
                    rope.line_start(row + 1)
                } else {
                    start + word_part_right(&line, col)
                }
            } else if col == 0 && row > 0 {
                rope.line_end(row - 1)
            } else {
                start + word_part_left(&line, col)
            };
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
        self.move_to(next);
    }

    /// ⌃T (`editor.action.transposeLetters`): swaps the characters around each
    /// caret and moves after them; at the end of a line it swaps the last two.
    pub fn transpose_letters(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let mut batch = Batch::default();
        let mut last_end = 0;
        for sel in self.selections.iter() {
            if !sel.is_empty() {
                batch.places.push(Place::Fixed(*sel));
                continue;
            }
            let row = rope.row_of(sel.head);
            let start = rope.line_start(row);
            let end = rope.line_end(row);
            let mut at = sel.head;
            if at == end {
                at = rope.prev_grapheme_boundary(at);
            }
            let before = rope.prev_grapheme_boundary(at);
            let after = rope.next_grapheme_boundary(at).min(end);
            if before < start || at <= before || after <= at || before < last_end {
                batch.places.push(Place::Fixed(*sel));
                continue;
            }
            last_end = after;
            let swapped = format!("{}{}", rope.text_in(at..after), rope.text_in(before..at));
            let len = swapped.len();
            let e = batch.push_edit(before..after, swapped);
            batch.places.push(Place::Caret {
                edit: e,
                offset: len,
            });
        }
        if batch.edits.is_empty() {
            return None;
        }
        self.finish(batch, EditKind::Other)
    }

    /// ⌘K ⌘X (`editor.action.trimTrailingWhitespace`): removes spaces and tabs at
    /// the end of every line (one undo step; carets follow).
    pub fn trim_trailing_whitespace(&mut self) -> Option<Applied> {
        let rope = self.buffer.text();
        let mut edits = Vec::new();
        for row in 0..rope.line_count() {
            let range = rope.line_range(row);
            let line = rope.text_in(range.clone());
            let kept = line.trim_end_matches([' ', '\t']).len();
            if kept < line.len() {
                edits.push(crate::change::Edit::new(range.start + kept..range.end, ""));
            }
        }
        let changes = crate::change::ChangeSet::from_vec(edits).ok()?;
        if changes.is_empty() {
            return None;
        }
        self.apply_changes(changes, EditKind::Other).ok()
    }

    /// ⇧⌥I (`editor.action.insertCursorAtEndOfEachLineSelected`): a caret at the
    /// end of every line each selection touches (the last line's caret stays at
    /// the selection's end).
    pub fn insert_cursors_at_line_ends(&mut self) {
        let rope = self.buffer.text().clone();
        let mut out: Vec<Selection> = Vec::new();
        for sel in self.selections.iter() {
            if sel.is_empty() {
                out.push(*sel);
                continue;
            }
            let first = rope.row_of(sel.start());
            let last = rope.row_of(sel.end());
            for row in first..=last {
                let end = rope.line_end(row);
                if row == last {
                    if sel.end() > rope.line_start(row) || first == last {
                        out.push(Selection::cursor(sel.end().min(end)));
                    }
                } else {
                    out.push(Selection::cursor(end));
                }
            }
        }
        let len = out.len();
        self.move_to(SelectionSet::from_parts(out, 0, len.saturating_sub(1)));
    }

    /// ⇧⌥⌘ + arrows (`cursorColumnSelectUp/Down/Left/Right`): grows a box
    /// selection, one selection per line at the same columns.
    pub fn column_select(&mut self, direction: ColumnDirection) {
        let rope = self.buffer.text().clone();
        let tab = self.tab_size();
        match direction {
            ColumnDirection::Up | ColumnDirection::Down => {
                let newest = self.selections.newest();
                let row = rope.row_of(newest.head);
                let delta = if direction == ColumnDirection::Up {
                    -1
                } else {
                    1
                };
                let Some(target) = row
                    .checked_add_signed(delta)
                    .filter(|&target| target < rope.line_count())
                else {
                    return;
                };
                let anchor_col = rope.display_column(newest.anchor, tab);
                let head_col = match newest.goal {
                    Goal::Column(c) => c,
                    Goal::None => rope.display_column(newest.head, tab),
                };
                let added = Selection {
                    anchor: rope.offset_for_display_column(target, anchor_col, tab),
                    head: rope.offset_for_display_column(target, head_col, tab),
                    goal: Goal::Column(head_col),
                };
                let mut next = self.selections.clone();
                next.map_each(|s| {
                    if s.goal == Goal::None {
                        s.with_goal(Goal::Column(rope.display_column(s.head, tab)))
                    } else {
                        s
                    }
                });
                next.push(added);
                self.move_to(next);
            }
            ColumnDirection::Left | ColumnDirection::Right => {
                let mut next = self.selections.clone();
                next.map_each(|s| {
                    let row = rope.row_of(s.head);
                    let head = if direction == ColumnDirection::Left {
                        rope.prev_grapheme_boundary(s.head)
                            .max(rope.line_start(row))
                    } else {
                        rope.next_grapheme_boundary(s.head).min(rope.line_end(row))
                    };
                    Selection {
                        anchor: s.anchor,
                        head,
                        goal: Goal::Column(rope.display_column(head, tab)),
                    }
                });
                self.move_to(next);
            }
        }
    }

    /// ⌘K ⌘D (`editor.action.moveSelectionToNextFindMatch`): like ⌘D, but the
    /// newest selection moves to the next occurrence instead of staying.
    pub fn move_selection_to_next_occurrence(&mut self) -> bool {
        let before = self.selections.clone();
        let newest = before.newest();
        if newest.is_empty() {
            return self.select_next_occurrence();
        }
        if !self.select_next_occurrence() {
            return false;
        }
        let selections: Vec<Selection> = self
            .selections
            .iter()
            .copied()
            .filter(|s| *s != newest)
            .collect();
        let added = self.selections.newest();
        let newest_ix = selections.iter().position(|s| *s == added).unwrap_or(0);
        self.move_to(SelectionSet::from_parts(selections, newest_ix, newest_ix));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Buffer, EditConfig};

    fn editor(text: &str) -> Editor {
        Editor::new(Buffer::from_str(text), EditConfig::default())
    }

    fn sels(e: &Editor) -> Vec<(usize, usize)> {
        e.selections().iter().map(|s| (s.anchor, s.head)).collect()
    }

    #[test]
    fn word_parts() {
        assert_eq!(word_part_left("fooBar", 6), 3);
        assert_eq!(word_part_left("fooBar", 3), 0);
        assert_eq!(word_part_left("foo_bar", 7), 4);
        assert_eq!(word_part_left("HTTPServer", 10), 4);
        assert_eq!(word_part_left("x  ", 3), 0);
        assert_eq!(word_part_right("fooBar", 0), 3);
        assert_eq!(word_part_right("fooBar", 3), 6);
        assert_eq!(word_part_right("HTTPServer", 0), 4);
        assert_eq!(word_part_right("foo_bar", 3), 7);
        let mut e = editor("fooBar\n");
        e.set_cursor(6);
        e.move_word_part(false, false);
        assert_eq!(sels(&e), [(3, 3)]);
        e.move_word_part(true, true);
        assert_eq!(sels(&e), [(3, 6)]);
    }

    #[test]
    fn transpose() {
        let mut e = editor("abc\n");
        e.set_cursor(1);
        e.transpose_letters();
        assert_eq!(e.text(), "bac\n");
        assert_eq!(sels(&e), [(2, 2)]);
        e.set_cursor(3);
        e.transpose_letters();
        assert_eq!(e.text(), "bca\n");
        e.set_cursor(0);
        assert!(e.transpose_letters().is_none());
    }
}
