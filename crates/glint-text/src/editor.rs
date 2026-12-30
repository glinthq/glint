//! [`Editor`]: a buffer with selections and the VS Code command set.
//!
//! Every command applies to all selections and builds exactly one
//! [`ChangeSet`], so one command is one undo step (or merges into the current
//! typing step) and yields one [`Applied`] for the syntax layer.
//!
//! Command ids in the docs are the VS Code ids the keymap binds.

/// Records an internal inconsistency: panics in this crate's unit tests,
/// counts it (see [`internal_error_count`]) and degrades gracefully
/// elsewhere.
macro_rules! internal_bug {
    ($($t:tt)*) => {{
        INTERNAL_ERRORS.with(|n| n.set(n.get() + 1));
        if cfg!(test) {
            panic!($($t)*);
        }
    }};
}

thread_local! {
    static INTERNAL_ERRORS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Number of commands on this thread that were dropped because they
/// produced an invalid change set (always 0 unless there is a bug). Used by
/// property tests.
#[doc(hidden)]
pub fn internal_error_count() -> usize {
    INTERNAL_ERRORS.with(|n| n.get())
}

mod clipboard;
mod edit;
mod extra;
mod find;
mod lines;
mod linked;
mod movement;
mod snippet;

use glint_platform::num::signed_diff;

use std::ops::Range;

use ropey::Rope;

use crate::brackets::{self, BracketMatch};
use crate::buffer::{Applied, Buffer, EditMeta};
use crate::change::{ChangeSet, ChangeSetError, Edit};
use crate::chars::WordClassifier;
use crate::config::EditConfig;
use crate::history::{Composition, EditKind};
use crate::point::Bias;
use crate::rope_ext::RopeExt;
use crate::selection::{Selection, SelectionSet};
use crate::word;

pub use clipboard::{ClipboardItem, ClipboardSegment};

/// Upper bound on the selections created by "select all occurrences" and
/// "select all matches" (VS Code's find-widget match limit), so a one-letter
/// query on a huge file cannot create millions of carets.
pub const MAX_MATCH_SELECTIONS: usize = 19_999;
pub use extra::ColumnDirection;
pub use movement::Motion;

/// An auto-inserted bracket/quote pair being tracked for overtype and
/// pair-aware Backspace (offsets of the opening and closing characters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AutoClosed {
    open: usize,
    close: usize,
}

/// Mode remembered between consecutive "select next occurrence" commands.
#[derive(Clone, Debug)]
struct OccurrenceState {
    selections: SelectionSet,
    whole_word: bool,
    case_sensitive: bool,
}

/// A buffer, its selections and the editing configuration, with the full
/// command set. UI-independent: the view layer maps keys to these methods
/// and feeds the returned [`Applied`] to syntax highlighting.
///
/// Several views of one buffer: keep one `Editor` per buffer and map other
/// views' [`SelectionSet`]s through [`Applied::changes`] with
/// [`SelectionSet::map_through`].
#[derive(Clone, Debug)]
pub struct Editor {
    buffer: Buffer,
    selections: SelectionSet,
    config: EditConfig,
    words: WordClassifier,
    autoclosed: Vec<AutoClosed>,
    occurrence: Option<OccurrenceState>,
    /// The inserted snippet whose tabstops Tab visits.
    snippet: Option<snippet::SnippetSession>,
    /// Ranges edited together (the names of a tag pair).
    linked: Option<linked::LinkedSession>,
}

/// Where a selection lands after a batch of edits.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// Caret at the new start of edit `edit` plus `offset`.
    Caret { edit: usize, offset: usize },
    /// Selection between two edit-relative positions.
    Span {
        anchor: (usize, usize),
        head: (usize, usize),
    },
    /// An old selection mapped through the change set; carets use `bias`.
    Mapped(Selection, Bias),
    /// A selection already expressed in new coordinates.
    Fixed(Selection),
}

/// Edits plus selection placements built by a command, in selection order.
#[derive(Debug, Default)]
struct Batch {
    edits: Vec<Edit>,
    places: Vec<Place>,
    /// New auto-closed pairs: (edit index, offset of the opener within the
    /// inserted text, offset of the closer within the inserted text).
    pairs: Vec<(usize, usize, usize)>,
    /// The batch's place in an input method's composition, if it is part of one.
    composition: Option<Composition>,
}

impl Batch {
    fn push_edit(&mut self, range: Range<usize>, text: impl Into<std::sync::Arc<str>>) -> usize {
        self.edits.push(Edit::new(range, text));
        self.edits.len() - 1
    }
}

impl Editor {
    /// Creates an editor with a caret at the start of the buffer.
    pub fn new(buffer: Buffer, config: EditConfig) -> Self {
        let mut buffer = buffer;
        buffer.set_undo_group_interval(config.undo_group_interval);
        Self {
            words: WordClassifier::new(&config.word_separators),
            buffer,
            selections: SelectionSet::cursor(0),
            config,
            autoclosed: Vec::new(),
            occurrence: None,
            snippet: None,
            linked: None,
        }
    }

    /// An editor over `text` with the default configuration (convenient in
    /// tests and tools).
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self::new(Buffer::from_str(text), EditConfig::default())
    }

    /// The buffer.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// Mutable access to the buffer, e.g. to mark it saved. Edits made
    /// directly on the buffer do not update the selections; prefer
    /// [`Editor::apply_changes`].
    pub fn buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffer
    }

    /// The text as a `String` (LF line endings). Allocates; use
    /// [`Buffer::text`] for large buffers.
    pub fn text(&self) -> String {
        self.buffer.text().to_string()
    }

    /// The rope.
    pub fn rope(&self) -> &Rope {
        self.buffer.text()
    }

    /// The configuration.
    pub fn config(&self) -> &EditConfig {
        &self.config
    }

    /// Replaces the configuration.
    pub fn set_config(&mut self, config: EditConfig) {
        self.words = WordClassifier::new(&config.word_separators);
        self.buffer
            .set_undo_group_interval(config.undo_group_interval);
        self.config = config;
    }

    /// The selections.
    pub fn selections(&self) -> &SelectionSet {
        &self.selections
    }

    /// Replaces the selections (clamped to the text). Ends the current undo
    /// group, like any cursor movement.
    pub fn set_selections(&mut self, selections: SelectionSet) {
        self.move_to(selections);
    }

    /// A single caret at `offset`.
    pub fn set_cursor(&mut self, offset: usize) {
        self.move_to(SelectionSet::cursor(offset));
    }

    /// A single selection from `anchor` to `head`.
    pub fn select_range(&mut self, anchor: usize, head: usize) {
        self.move_to(SelectionSet::single(Selection::new(anchor, head)));
    }

    /// The word (run of word characters) touching `offset`.
    pub fn word_at(&self, offset: usize) -> Option<Range<usize>> {
        word::word_range_at(self.rope(), &self.words, offset)
    }

    /// The bracket pair matching a bracket next to the primary caret.
    pub fn matching_bracket(&self) -> Option<BracketMatch> {
        brackets::matching_bracket(
            self.rope(),
            self.selections.primary().head,
            &self.config.brackets,
            self.config.bracket_scan_limit,
        )
    }

    /// Applies an external change set (LSP edits, formatting, IME): the
    /// selections are mapped through it. One undo step. It ends a linked
    /// editing session: a reload or a formatter is not an edit of a tag name.
    pub fn apply_changes(
        &mut self,
        changes: ChangeSet,
        kind: EditKind,
    ) -> Result<Applied, ChangeSetError> {
        self.linked = None;
        self.apply_change_set(changes, kind, true)
    }

    /// [`Editor::apply_changes`] for an edit that no view made (a formatter, a rename, a
    /// save). The selections kept here are those of whichever view edited last, so the
    /// undo step does not remember them: undoing maps the selections of the view that
    /// undoes, and its caret stays where the person sees it.
    pub fn apply_outside_changes(&mut self, changes: ChangeSet) -> Result<Applied, ChangeSetError> {
        self.linked = None;
        self.apply_change_set(changes, EditKind::Other, false)
    }

    /// [`Editor::apply_changes`] for an edit made at the caret on the person's
    /// behalf (an accepted completion): in a linked editing session, an edit
    /// inside one linked range is made in the others too, as typing is.
    pub fn apply_typed_changes(
        &mut self,
        changes: ChangeSet,
        kind: EditKind,
    ) -> Result<Applied, ChangeSetError> {
        self.apply_change_set(changes, kind, true)
    }

    fn apply_change_set(
        &mut self,
        changes: ChangeSet,
        kind: EditKind,
        remember_selections: bool,
    ) -> Result<Applied, ChangeSetError> {
        // Normalize first so the selections recorded for redo are computed
        // against the change set that is actually applied.
        let changes = crate::buffer::normalize_changes(changes);
        changes.validate(self.buffer.text())?;
        if changes.is_empty() {
            return self.buffer.edit(changes);
        }
        let before = self.selections.clone();
        let mut after = before.clone();
        after.map_through(&changes);
        // A completion accepted in a linked tag name is an edit inside it like typing.
        let (changes, mut after) = self.linked_mirror(changes, after);
        self.buffer.seal_undo_group();
        let applied = self.buffer.edit_with(
            changes,
            EditMeta {
                kind,
                selections_before: remember_selections.then_some(before),
                selections_after: remember_selections.then(|| after.clone()),
                timestamp: None,
                composition: None,
            },
        )?;
        self.buffer.seal_undo_group();
        after.clip(self.buffer.text());
        self.selections = after;
        self.map_autoclosed(&applied.changes);
        self.prune_autoclosed();
        self.snippet_after_edit(&applied.changes);
        self.linked_after_edit(&applied.changes);
        Ok(applied)
    }

    /// Replaces the whole text (reload after a change on disk, formatter
    /// output) as one undo step. Only the differing middle is replaced, and
    /// the selections are mapped through it. Returns `None` when the text is
    /// unchanged.
    ///
    /// ```
    /// use glint_text::Editor;
    /// let mut e = Editor::from_str("let x = 1;");
    /// e.set_cursor(10);
    /// e.set_text("let xy = 1;");
    /// assert_eq!(e.selections().primary().head, 11);
    /// ```
    pub fn set_text(&mut self, text: &str) -> Option<Applied> {
        let changes = self.buffer.changes_to(text);
        if changes.is_empty() {
            return None;
        }
        self.apply_changes(changes, EditKind::Other).ok()
    }

    /// Replaces `range` with `text` and leaves a single caret after it
    /// (IME commit, completion acceptance).
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) -> Option<Applied> {
        let rope = self.rope();
        let start = rope.clip_offset(range.start, Bias::Left);
        let end = rope.clip_offset(range.end, Bias::Left).max(start);
        let text = crate::line_ending::normalize(text);
        let mut batch = Batch::default();
        let e = batch.push_edit(start..end, text.as_ref());
        batch.places.push(Place::Caret {
            edit: e,
            offset: text.len(),
        });
        self.finish(batch, EditKind::Typing)
    }

    /// Replaces each of `ranges` (sorted, non-overlapping) with `text` as a step of an
    /// input method's composition, and leaves a caret after every insertion (IME, at
    /// every caret like VS Code). One composition, from [`Composition::Starts`] to its
    /// commit or cancel, is one undo step however long the person takes between its
    /// updates; it groups with the typing around it like typing.
    pub fn compose(
        &mut self,
        ranges: &[Range<usize>],
        text: &str,
        step: Composition,
    ) -> Option<Applied> {
        let mut batch = self.ranges_batch(ranges, text);
        batch.composition = Some(step);
        self.finish(batch, EditKind::Typing)
    }

    fn ranges_batch(&self, ranges: &[Range<usize>], text: &str) -> Batch {
        let rope = self.rope();
        let text = crate::line_ending::normalize(text);
        let mut batch = Batch::default();
        let mut last_end = 0;
        for range in ranges {
            let start = rope.clip_offset(range.start, Bias::Left).max(last_end);
            let end = rope.clip_offset(range.end, Bias::Left).max(start);
            last_end = end;
            let e = batch.push_edit(start..end, text.as_ref());
            batch.places.push(Place::Caret {
                edit: e,
                offset: text.len(),
            });
        }
        batch
    }

    /// Runs `f` as one undo step: every edit it makes (commands, external
    /// change sets) is undone and redone together.
    ///
    /// ```
    /// use glint_text::Editor;
    /// let mut e = Editor::from_str("");
    /// e.transaction(|e| {
    ///     e.insert("fn ");
    ///     e.newline();
    ///     e.insert("x");
    /// });
    /// e.undo();
    /// assert_eq!(e.text(), "");
    /// ```
    pub fn transaction<R>(&mut self, f: impl FnOnce(&mut Editor) -> R) -> R {
        /// Closes the transaction even if `f` unwinds, so a panic in a
        /// caller's closure cannot leave every later edit merged into one
        /// undo step.
        struct Guard<'a>(&'a mut Editor);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.buffer.end_transaction();
            }
        }
        self.buffer.begin_transaction();
        let guard = Guard(self);
        f(&mut *guard.0)
    }

    /// Undoes the last step and restores its selections.
    pub fn undo(&mut self) -> Option<Applied> {
        let reverted = self.buffer.undo()?;
        self.after_history(reverted)
    }

    /// Redoes the last undone step and restores its selections.
    pub fn redo(&mut self) -> Option<Applied> {
        let reverted = self.buffer.redo()?;
        self.after_history(reverted)
    }

    fn after_history(&mut self, reverted: crate::buffer::Reverted) -> Option<Applied> {
        let mut sels = match reverted.selections {
            Some(s) => s,
            None => {
                let mut s = self.selections.clone();
                s.map_through(&reverted.applied.changes);
                s
            }
        };
        sels.clip(self.buffer.text());
        self.selections = sels;
        self.autoclosed.clear();
        self.occurrence = None;
        self.snippet = None;
        self.linked = None;
        Some(reverted.applied)
    }

    // ------------------------------------------------------------------
    // Plumbing

    /// Sets selections as a pure cursor movement.
    fn move_to(&mut self, mut selections: SelectionSet) {
        selections.clip(self.buffer.text());
        if selections != self.selections {
            self.buffer.seal_undo_group();
        }
        self.selections = selections;
        self.prune_autoclosed();
        self.snippet_after_move();
        self.linked_after_move();
    }

    /// Resolves a batch into a change set and selections and commits it.
    fn finish(&mut self, batch: Batch, kind: EditKind) -> Option<Applied> {
        let Batch {
            edits,
            places,
            pairs,
            composition,
        } = batch;
        if !edits.windows(2).all(|w| w[0].range.end <= w[1].range.start)
            || edits.iter().any(|e| e.range.start > e.range.end)
        {
            internal_bug!("command produced overlapping edits: {edits:?}");
            return None;
        }
        let mut new_starts = Vec::with_capacity(edits.len());
        let mut delta: isize = 0;
        for e in &edits {
            new_starts.push(e.range.start.saturating_add_signed(delta));
            delta += signed_diff(e.text.len(), e.range.len());
        }
        let at = |(edit, offset): (usize, usize)| new_starts.get(edit).map_or(0, |s| s + offset);
        let changes = ChangeSet::from_sorted(edits);
        let selections: Vec<Selection> = places
            .iter()
            .map(|p| match *p {
                Place::Caret { edit, offset } => Selection::cursor(at((edit, offset))),
                Place::Span { anchor, head } => Selection::new(at(anchor), at(head)),
                Place::Mapped(sel, bias) => {
                    if sel.is_empty() {
                        Selection::cursor(changes.map_offset(sel.head, bias)).with_goal(sel.goal)
                    } else {
                        sel.map(&changes)
                    }
                }
                Place::Fixed(sel) => sel,
            })
            .collect();
        let after = SelectionSet::from_parts(
            selections,
            self.selections.primary_index(),
            self.selections.newest_index(),
        );
        let new_pairs: Vec<AutoClosed> = pairs
            .iter()
            .map(|&(edit, open, close)| AutoClosed {
                open: at((edit, open)),
                close: at((edit, close)),
            })
            .collect();
        let applied = self.commit(changes, after, kind, composition)?;
        self.autoclosed.extend(new_pairs);
        self.prune_autoclosed();
        Some(applied)
    }

    /// Applies `changes` and installs `after` as the new selections. An
    /// empty change set only moves the selections.
    fn commit(
        &mut self,
        changes: ChangeSet,
        after: SelectionSet,
        kind: EditKind,
        composition: Option<Composition>,
    ) -> Option<Applied> {
        if changes.is_empty() {
            self.move_to(after);
            return None;
        }
        // In a linked editing session an edit of one tag name is made in the other too.
        let (changes, after) = self.linked_mirror(changes, after);
        let before = self.selections.clone();
        let meta = EditMeta {
            kind,
            selections_before: Some(before),
            selections_after: Some(after.clone()),
            timestamp: None,
            composition,
        };
        match self.buffer.edit_with(changes, meta) {
            Ok(applied) => {
                let mut after = after;
                after.clip(self.buffer.text());
                self.selections = after;
                self.map_autoclosed(&applied.changes);
                self.snippet_after_edit(&applied.changes);
                self.linked_after_edit(&applied.changes);
                if kind == EditKind::Other {
                    self.buffer.seal_undo_group();
                }
                Some(applied)
            }
            Err(e) => {
                internal_bug!("command produced an invalid change set: {e}");
                None
            }
        }
    }

    /// Deletes `ranges` (one per selection, possibly empty or overlapping)
    /// and leaves a caret at the start of each.
    fn delete_ranges(&mut self, ranges: Vec<Range<usize>>, kind: EditKind) -> Option<Applied> {
        let mut sorted: Vec<Range<usize>> =
            ranges.iter().filter(|r| !r.is_empty()).cloned().collect();
        sorted.sort_by_key(|r| (r.start, r.end));
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(sorted.len());
        for r in sorted {
            match merged.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => merged.push(r),
            }
        }
        let changes =
            ChangeSet::from_sorted(merged.into_iter().map(|r| Edit::new(r, "")).collect());
        let sels = ranges
            .iter()
            .map(|r| Selection::cursor(changes.map_offset(r.start, Bias::Left)));
        let after = SelectionSet::from_parts(
            sels,
            self.selections.primary_index(),
            self.selections.newest_index(),
        );
        self.commit(changes, after, kind, None)
    }

    fn map_autoclosed(&mut self, changes: &ChangeSet) {
        self.autoclosed.retain_mut(|p| {
            match (changes.map_char(p.open), changes.map_char(p.close)) {
                (Some(o), Some(c)) => {
                    p.open = o;
                    p.close = c;
                    true
                }
                _ => false,
            }
        });
    }

    /// Drops tracked pairs that no caret is inside of.
    fn prune_autoclosed(&mut self) {
        if self.autoclosed.is_empty() {
            return;
        }
        let sels = &self.selections;
        self.autoclosed.retain(|p| {
            sels.iter()
                .any(|s| s.is_empty() && p.open < s.head && s.head <= p.close)
        });
    }

    fn tab_size(&self) -> usize {
        self.config.tab()
    }
}

/// Rows touched by a selection; a non-empty selection ending at column 0
/// does not touch its last row.
pub(crate) fn selection_rows(rope: &Rope, sel: &Selection) -> (usize, usize) {
    let start_row = rope.row_of(sel.start());
    let mut end_row = rope.row_of(sel.end());
    if end_row > start_row && sel.end() == rope.line_start(end_row) {
        end_row -= 1;
    }
    (start_row, end_row)
}

/// Row blocks touched by the selections, merged when overlapping (and when
/// adjacent if `merge_adjacent`), each with the indices of its selections.
pub(crate) fn row_blocks(
    rope: &Rope,
    sels: &SelectionSet,
    merge_adjacent: bool,
) -> Vec<(usize, usize, Vec<usize>)> {
    let mut blocks: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    for (i, sel) in sels.iter().enumerate() {
        let (a, b) = selection_rows(rope, sel);
        if let Some(last) = blocks.last_mut() {
            let joins = if merge_adjacent {
                a <= last.1 + 1
            } else {
                a <= last.1
            };
            if joins {
                last.1 = last.1.max(b);
                last.2.push(i);
                continue;
            }
        }
        blocks.push((a, b, vec![i]));
    }
    blocks
}

#[cfg(test)]
mod tests;
