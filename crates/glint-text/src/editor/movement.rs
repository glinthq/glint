//! Cursor movement and selection commands.

use std::ops::Range;

use crate::brackets;
use crate::rope_ext::RopeExt;
use crate::search::{SearchQuery, Searcher};
use crate::selection::{Goal, Selection, SelectionSet};
use crate::word;

use super::{Editor, OccurrenceState};

/// A cursor motion. With `extend` the anchor stays and the head moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Motion {
    /// One grapheme left; collapses a selection to its start (`cursorLeft`).
    Left,
    /// One grapheme right; collapses a selection to its end (`cursorRight`).
    Right,
    /// To the previous word start (`cursorWordStartLeft`, ⌥←).
    WordLeft,
    /// To the next word end (`cursorWordEndRight`, ⌥→).
    WordRight,
    /// Smart Home: first non-blank character, then column 0 (`cursorHome`).
    LineStart,
    /// Column 0 of the line.
    LineStartAbsolute,
    /// End of the line (`cursorEnd`).
    LineEnd,
    /// Start of the text (`cursorTop`).
    DocumentStart,
    /// End of the text (`cursorBottom`).
    DocumentEnd,
    /// To the matching bracket (`editor.action.jumpToBracket`).
    MatchingBracket,
}

impl Editor {
    /// Moves (or with `extend`, extends) every selection.
    pub fn move_cursors(&mut self, motion: Motion, extend: bool) {
        let mut next = self.selections.clone();
        let rope = self.buffer.text().clone();
        next.map_each(|sel| self.moved(&rope, sel, motion, extend));
        self.move_to(next);
    }

    fn moved(&self, rope: &ropey::Rope, sel: Selection, motion: Motion, extend: bool) -> Selection {
        let collapse = !extend && !sel.is_empty();
        let (head, goal) = match motion {
            Motion::Left if collapse => (sel.start(), Goal::None),
            Motion::Right if collapse => (sel.end(), Goal::None),
            Motion::Left => (rope.prev_grapheme_boundary(sel.head), Goal::None),
            Motion::Right => (rope.next_grapheme_boundary(sel.head), Goal::None),
            Motion::WordLeft => (
                word::move_word_left(rope, &self.words, sel.head),
                Goal::None,
            ),
            Motion::WordRight => (
                word::move_word_right(rope, &self.words, sel.head),
                Goal::None,
            ),
            Motion::LineStart => {
                let row = rope.row_of(sel.head);
                let start = rope.line_start(row);
                let first = rope.first_non_whitespace(row);
                let target = if first == rope.line_end(row) || sel.head == first {
                    start
                } else {
                    first
                };
                (target, Goal::None)
            }
            Motion::LineStartAbsolute => (rope.line_start(rope.row_of(sel.head)), Goal::None),
            Motion::LineEnd => (rope.line_end(rope.row_of(sel.head)), Goal::None),
            Motion::DocumentStart => (0, Goal::None),
            Motion::DocumentEnd => (rope.len(), Goal::None),
            Motion::MatchingBracket => (self.bracket_target(rope, sel.head), Goal::None),
        };
        if extend {
            Selection {
                anchor: sel.anchor,
                head,
                goal,
            }
        } else {
            Selection::cursor(head).with_goal(goal)
        }
    }

    fn bracket_target(&self, rope: &ropey::Rope, head: usize) -> usize {
        let pairs = &self.config.brackets;
        let limit = self.config.bracket_scan_limit;
        if let Some(m) = brackets::matching_bracket(rope, head, pairs, limit) {
            // Jump to the same side of the other bracket.
            return if m.open.end == head {
                m.close.end
            } else if m.open.start == head {
                m.close.start
            } else if m.close.end == head {
                m.open.end
            } else {
                m.open.start
            };
        }
        brackets::enclosing_brackets(rope, head, pairs, limit).map_or(head, |m| m.close.start)
    }

    /// ⌘A (`editor.action.selectAll`).
    pub fn select_all(&mut self) {
        let len = self.buffer.len();
        self.move_to(SelectionSet::single(Selection::new(0, len)));
    }

    /// ⌘L (`expandLineSelection`): selects whole lines; repeating extends by
    /// one line.
    pub fn select_line(&mut self) {
        let rope = self.buffer.text().clone();
        let mut next = self.selections.clone();
        next.map_each(|sel| {
            let start_row = rope.row_of(sel.start());
            let end_row = rope.row_of(sel.end());
            let end = if end_row + 1 < rope.line_count() {
                rope.line_start(end_row + 1)
            } else {
                rope.len()
            };
            Selection::new(rope.line_start(start_row), end)
        });
        self.move_to(next);
    }

    /// ⌥⌘↑ (`editor.action.insertCursorAbove`).
    pub fn add_cursor_above(&mut self) {
        self.add_cursor_vertical(-1);
    }

    /// ⌥⌘↓ (`editor.action.insertCursorBelow`).
    pub fn add_cursor_below(&mut self) {
        self.add_cursor_vertical(1);
    }

    fn add_cursor_vertical(&mut self, delta: isize) {
        let rope = self.buffer.text();
        let tab = self.tab_size();
        let last = rope.line_count() - 1;
        // Grow from the outermost caret in the direction of travel.
        let mut added = Vec::new();
        for sel in self.selections.iter() {
            let row = rope.row_of(sel.head);
            let Some(target) = row.checked_add_signed(delta).filter(|&row| row <= last) else {
                continue;
            };
            let column = match sel.goal {
                Goal::Column(c) => c,
                Goal::None => rope.display_column(sel.head, tab),
            };
            let offset = rope.offset_for_display_column(target, column, tab);
            added.push(Selection::cursor(offset).with_goal(Goal::Column(column)));
        }
        if added.is_empty() {
            return;
        }
        let mut next = self.selections.clone();
        // Keep existing goals so repeated presses stay in a column.
        next.map_each(|s| {
            if s.goal == Goal::None && s.is_empty() {
                s.with_goal(Goal::Column(rope.display_column(s.head, tab)))
            } else {
                s
            }
        });
        // The outermost new caret becomes the newest selection.
        let ordered: Vec<Selection> = if delta < 0 {
            added.into_iter().rev().collect()
        } else {
            added
        };
        for s in ordered {
            next.push(s);
        }
        self.move_to(next);
    }

    /// Escape: drops secondary selections, or collapses the only selection
    /// to its caret (`removeSecondaryCursors` / `cancelSelection`).
    pub fn collapse_selections(&mut self) {
        if self.selections.len() > 1 {
            let mut next = self.selections.clone();
            next.retain_primary();
            self.move_to(next);
        } else {
            let p = self.selections.primary();
            self.move_to(SelectionSet::cursor(p.head));
        }
    }

    /// ⌘D (`editor.action.addSelectionToNextFindMatch`). On a caret, selects
    /// the word under each caret (later matches are then whole-word and
    /// case-sensitive); otherwise adds the next occurrence of the newest
    /// selection's text, wrapping around. Returns whether a selection was
    /// added or expanded.
    pub fn select_next_occurrence(&mut self) -> bool {
        let newest = self.selections.newest();
        if newest.is_empty() {
            return self.expand_carets_to_words();
        }
        let rope = self.buffer.text();
        let text = rope.text_in(newest.range());
        let (whole_word, case_sensitive) = self.occurrence_mode();
        let query = SearchQuery {
            pattern: text,
            is_regex: false,
            case_sensitive,
            whole_word,
        };
        let Ok(searcher) = Searcher::with_word_separators(&query, &self.config.word_separators)
        else {
            return false;
        };
        let mut from = newest.end();
        let mut found = None;
        for _ in 0..=self.selections.len() {
            let Some(m) = searcher.find_next(rope, from, true) else {
                break;
            };
            if !overlaps_any(&self.selections, &m) {
                found = Some(m);
                break;
            }
            from = m.end;
        }
        let Some(m) = found else {
            return false;
        };
        let mut next = self.selections.clone();
        next.push(Selection::from_range(m));
        self.move_to(next);
        self.occurrence = Some(OccurrenceState {
            selections: self.selections.clone(),
            whole_word,
            case_sensitive,
        });
        true
    }

    /// ⌘⇧L (`editor.action.selectHighlights`): selects every occurrence of
    /// the newest selection's text (or of the word under the caret), at most
    /// [`MAX_MATCH_SELECTIONS`](super::MAX_MATCH_SELECTIONS).
    pub fn select_all_occurrences(&mut self) -> bool {
        let rope = self.buffer.text();
        let newest = self.selections.newest();
        let (range, whole_word, case_sensitive) = if newest.is_empty() {
            match word::word_range_at(rope, &self.words, newest.head) {
                Some(r) => (r, true, true),
                None => return false,
            }
        } else {
            let (w, c) = self.occurrence_mode();
            (newest.range(), w, c)
        };
        let query = SearchQuery {
            pattern: rope.text_in(range.clone()),
            is_regex: false,
            case_sensitive,
            whole_word,
        };
        let Ok(searcher) = Searcher::with_word_separators(&query, &self.config.word_separators)
        else {
            return false;
        };
        let matches = searcher.find_all(rope, 0..rope.len(), super::MAX_MATCH_SELECTIONS);
        if matches.is_empty() {
            return false;
        }
        let primary = matches.iter().position(|m| *m == range).unwrap_or(0);
        let set = SelectionSet::from_parts(
            matches.into_iter().map(Selection::from_range),
            primary,
            primary,
        );
        self.move_to(set);
        self.occurrence = Some(OccurrenceState {
            selections: self.selections.clone(),
            whole_word,
            case_sensitive,
        });
        true
    }

    /// Whole-word / case mode for the next occurrence search: the mode set by
    /// a previous ⌘D while the selections are unchanged, else VS Code's
    /// find-widget defaults (case-insensitive, not whole word).
    fn occurrence_mode(&self) -> (bool, bool) {
        match &self.occurrence {
            Some(state) if state.selections == self.selections => {
                (state.whole_word, state.case_sensitive)
            }
            _ => (false, false),
        }
    }

    fn expand_carets_to_words(&mut self) -> bool {
        let rope = self.buffer.text().clone();
        let newest = self.selections.newest();
        if word::word_range_at(&rope, &self.words, newest.head).is_none() {
            return false;
        }
        let mut next = self.selections.clone();
        next.map_each(|sel| {
            if !sel.is_empty() {
                return sel;
            }
            match word::word_range_at(&rope, &self.words, sel.head) {
                Some(r) => Selection::from_range(r),
                None => sel,
            }
        });
        self.move_to(next);
        self.occurrence = Some(OccurrenceState {
            selections: self.selections.clone(),
            whole_word: true,
            case_sensitive: true,
        });
        true
    }
}

fn overlaps_any(sels: &SelectionSet, m: &Range<usize>) -> bool {
    let slice = sels.as_slice();
    // Selections are sorted by start: find the first that ends after m.start.
    let idx = slice.partition_point(|s| s.end() < m.start);
    slice[idx..]
        .iter()
        .take_while(|s| s.start() <= m.end)
        .any(|s| s.range() == *m || (s.start() < m.end && m.start < s.end()))
}
