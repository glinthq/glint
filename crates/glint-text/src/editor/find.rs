//! Find and replace on the editor.

use std::ops::Range;

use crate::buffer::Applied;
use crate::history::EditKind;
use crate::point::Bias;
use crate::rope_ext::RopeExt;
use crate::search::{SearchError, SearchQuery, Searcher};
use crate::selection::{Selection, SelectionSet};

use super::{Batch, Editor, Place};

impl Editor {
    /// Compiles `query` with the configured word separators.
    pub fn searcher(&self, query: &SearchQuery) -> Result<Searcher, SearchError> {
        Searcher::with_word_separators(query, &self.config.word_separators)
    }

    /// All matches of `query` (at most `limit`).
    pub fn find_all(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Vec<Range<usize>>, SearchError> {
        let s = self.searcher(query)?;
        Ok(s.find_all(self.rope(), 0..self.rope().len(), limit))
    }

    /// Selects the next match after the primary selection (wrapping), like
    /// Enter in the find widget. Returns the match.
    pub fn find_next(&mut self, query: &SearchQuery) -> Result<Option<Range<usize>>, SearchError> {
        let s = self.searcher(query)?;
        let current = self.selections.primary().range();
        let rope = self.rope();
        let from = current.end;
        let mut m = s.find_next(rope, from, true);
        if m.as_ref().is_some_and(|r| r.is_empty() && *r == current) {
            // An empty match at the caret (`^`, `$`, `\b`): step past it.
            let next = rope.clip_offset(from + 1, Bias::Right);
            m = if next > from {
                s.find_next(rope, next, true)
            } else {
                s.find_next(rope, 0, false)
            };
        }
        if let Some(m) = &m {
            self.move_to(SelectionSet::single(Selection::from_range(m.clone())));
        }
        Ok(m)
    }

    /// Selects the previous match before the primary selection (wrapping).
    pub fn find_prev(&mut self, query: &SearchQuery) -> Result<Option<Range<usize>>, SearchError> {
        let s = self.searcher(query)?;
        let current = self.selections.primary().range();
        let rope = self.rope();
        let from = current.start;
        let mut m = s.find_prev(rope, from, true);
        if m.as_ref().is_some_and(|r| r.is_empty() && *r == current) {
            m = if from > 0 {
                s.find_prev(rope, rope.clip_offset(from - 1, Bias::Left), true)
            } else {
                s.find_prev(rope, rope.len(), false)
            };
        }
        if let Some(m) = &m {
            self.move_to(SelectionSet::single(Selection::from_range(m.clone())));
        }
        Ok(m)
    }

    /// Selects every match (⌥↩ in the find widget), at most
    /// [`MAX_MATCH_SELECTIONS`](super::MAX_MATCH_SELECTIONS). Returns the
    /// count.
    pub fn select_all_matches(&mut self, query: &SearchQuery) -> Result<usize, SearchError> {
        let matches = self.find_all(query, super::MAX_MATCH_SELECTIONS)?;
        if matches.is_empty() {
            return Ok(0);
        }
        let n = matches.len();
        self.move_to(SelectionSet::from_selections(
            matches.into_iter().map(Selection::from_range),
            0,
        ));
        Ok(n)
    }

    /// Replaces the current match (when the primary selection is exactly a
    /// match) and selects the next one; otherwise just selects the next
    /// match. `replacement` follows [`Searcher::replacements`] syntax.
    pub fn replace_next(
        &mut self,
        query: &SearchQuery,
        replacement: &str,
    ) -> Result<Option<Applied>, SearchError> {
        let s = self.searcher(query)?;
        let primary = self.selections.primary().range();
        let current = s
            .replacements(self.rope(), primary.clone(), replacement, 1)
            .into_iter()
            .find(|(r, _)| *r == primary);
        let Some((range, text)) = current else {
            self.find_next(query)?;
            return Ok(None);
        };
        let mut batch = Batch::default();
        let len = text.len();
        let e = batch.push_edit(range, text);
        batch.places.push(Place::Caret {
            edit: e,
            offset: len,
        });
        // One placement for the primary only: `finish` collapses to a single
        // caret while undo still restores every selection.
        let applied = self.finish(batch, EditKind::Other);
        let from = self.selections.primary().end();
        if let Some(m) = s.find_next(self.rope(), from, true) {
            self.move_to(SelectionSet::single(Selection::from_range(m)));
        }
        Ok(applied)
    }

    /// Replaces every match in one undo step (⌥⌘↩). Selections are mapped.
    pub fn replace_all(
        &mut self,
        query: &SearchQuery,
        replacement: &str,
    ) -> Result<Option<Applied>, SearchError> {
        let s = self.searcher(query)?;
        let rope = self.rope();
        let changes = s.replace_all(rope, 0..rope.len(), replacement);
        if changes.is_empty() {
            return Ok(None);
        }
        let mut batch = Batch {
            edits: changes.edits().to_vec(),
            ..Batch::default()
        };
        for sel in self.selections.iter() {
            batch
                .places
                .push(Place::Mapped(*sel, crate::point::Bias::Left));
        }
        Ok(self.finish(batch, EditKind::Other))
    }
}
