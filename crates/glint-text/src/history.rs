//! Linear undo/redo history with transactions and typing coalescing.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::change::ChangeSet;
use crate::selection::SelectionSet;

/// What kind of edit a transaction is; decides whether consecutive edits
/// merge into one undo step.
///
/// Rules (VS Code's, plus a time window): typing merges with typing and
/// deletions with deletions of the same direction while the edits are less
/// than the group interval apart and the caret did not move in between. The
/// first space after a word starts a new step that the next word joins
/// (`foo bar` undoes as ` bar`, then `foo`); a word after several spaces starts
/// its own step. [`EditKind::Other`] never merges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EditKind {
    /// Typing non-whitespace text.
    Typing,
    /// Typing whitespace.
    TypingSpace,
    /// The first whitespace typed after other text (assigned by the history, from
    /// [`EditKind::TypingSpace`]): it starts a new undo step, and the word typed
    /// right after it joins that step, like VS Code (`abc |d` undoes to `abc`).
    TypingFirstSpace,
    /// Backspace-like deletion.
    DeletingLeft,
    /// Delete-key deletion.
    DeletingRight,
    /// Anything else (paste, cut, newline, line operations, replace, ...).
    #[default]
    Other,
}

impl EditKind {
    fn merges_after(self, prev: EditKind) -> bool {
        use EditKind::*;
        match (prev, self) {
            (Typing, Typing) => true,
            // VS Code's `shouldPushStackElementBetween`: an undo stop before the first
            // space, none right after it (`abc |d`), one after several (`abc  |d`).
            (TypingFirstSpace, Typing | TypingSpace) => true,
            (TypingSpace, TypingSpace) => true,
            (DeletingLeft, DeletingLeft) | (DeletingRight, DeletingRight) => true,
            _ => false,
        }
    }
}

/// Where an edit stands in an input method's composition (IME): the marked text a
/// person builds up, key by key and candidate by candidate, before committing it.
///
/// One composition is one undo step, from its first marked text to its commit or
/// cancel, however long the person takes to pick a candidate, as in VS Code. The
/// time window and the caret check that group typing do not split it: a pause of
/// more than the group interval while choosing would otherwise leave an undo step
/// that brings back half-composed text ("ni" for "你").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Composition {
    /// The composition's first edit, its first marked text. It joins the step
    /// before it by the rules of typing.
    Starts,
    /// A later edit of the same composition: an update of the marked text, its
    /// commit or its cancel. It joins the composition's step, unless another edit
    /// or an undo came in between; then it starts a step that the rest of the
    /// composition joins.
    Continues,
}

/// One undo step.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub id: u64,
    pub changes: ChangeSet,
    pub inverse: ChangeSet,
    pub selections_before: Option<SelectionSet>,
    pub selections_after: Option<SelectionSet>,
    pub kind: EditKind,
    pub last_edit_at: Instant,
    /// Text bytes held by `changes` and `inverse` (for the memory budget).
    pub bytes: usize,
}

fn text_bytes(changes: &ChangeSet) -> usize {
    changes.edits().iter().map(|e| e.text.len()).sum()
}

/// Default maximum number of undo steps.
pub const DEFAULT_MAX_UNDO_STEPS: usize = 10_000;
/// Default maximum text bytes kept by the undo stack.
pub const DEFAULT_MAX_UNDO_BYTES: usize = 256 * 1024 * 1024;

/// Undo/redo stacks.
#[derive(Clone, Debug)]
pub(crate) struct History {
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
    sealed: bool,
    group_interval: Duration,
    max_entries: usize,
    max_bytes: usize,
    /// Sum of `Entry::bytes` over the undo stack.
    bytes: usize,
    next_id: u64,
    /// State id of an empty undo stack (changes when old entries are dropped).
    base_id: u64,
    /// Nesting depth of explicit transactions.
    tx_depth: usize,
    /// The entry the open transaction records into.
    tx_entry: Option<u64>,
    /// The entry the input method's open composition records into: its later
    /// edits join it ([`Composition::Continues`]).
    composing: Option<u64>,
}

impl History {
    pub fn new(group_interval: Duration) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            sealed: false,
            group_interval,
            max_entries: DEFAULT_MAX_UNDO_STEPS,
            max_bytes: DEFAULT_MAX_UNDO_BYTES,
            bytes: 0,
            next_id: 1,
            base_id: 0,
            tx_depth: 0,
            tx_entry: None,
            composing: None,
        }
    }

    /// Opens a (possibly nested) transaction: every edit until the matching
    /// [`History::end_transaction`] becomes one undo step.
    pub fn begin_transaction(&mut self) {
        if self.tx_depth == 0 {
            self.tx_entry = None;
        }
        self.tx_depth += 1;
    }

    /// Closes a transaction opened with [`History::begin_transaction`].
    pub fn end_transaction(&mut self) {
        self.tx_depth = self.tx_depth.saturating_sub(1);
        if self.tx_depth == 0 {
            self.tx_entry = None;
            self.sealed = true;
        }
    }

    pub fn set_group_interval(&mut self, interval: Duration) {
        self.group_interval = interval;
    }

    /// Limits the undo stack; the oldest steps are dropped first (the newest
    /// step is always kept).
    pub fn set_limits(&mut self, max_steps: usize, max_bytes: usize) {
        self.max_entries = max_steps.max(1);
        self.max_bytes = max_bytes;
        self.trim();
    }

    fn trim(&mut self) {
        while self.undo.len() > 1
            && (self.undo.len() > self.max_entries || self.bytes > self.max_bytes)
        {
            if let Some(dropped) = self.undo.pop_front() {
                self.bytes -= dropped.bytes;
                self.base_id = dropped.id;
            }
        }
    }

    /// Identifies the current text state among history states.
    pub fn state_id(&self) -> u64 {
        self.undo.back().map_or(self.base_id, |e| e.id)
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Forces the next edit into a new undo step.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Records an applied edit; merges into the previous step when allowed.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        changes: ChangeSet,
        inverse: ChangeSet,
        selections_before: Option<SelectionSet>,
        selections_after: Option<SelectionSet>,
        kind: EditKind,
        now: Instant,
        composition: Option<Composition>,
    ) {
        self.redo.clear();
        let sealed = std::mem::replace(&mut self.sealed, false);
        let in_tx = self.tx_depth > 0;
        // A space after anything but spaces is the first space.
        let kind = match (kind, self.undo.back()) {
            (EditKind::TypingSpace, Some(last))
                if !sealed
                    && matches!(
                        last.kind,
                        EditKind::TypingSpace | EditKind::TypingFirstSpace
                    ) =>
            {
                EditKind::TypingSpace
            }
            (EditKind::TypingSpace, _) => EditKind::TypingFirstSpace,
            (kind, _) => kind,
        };
        let merge = match self.undo.back() {
            Some(last) if in_tx => self.tx_entry == Some(last.id),
            // A composition's later edits join its step, however long the person
            // paused and wherever the input method put the caret; a save's seal
            // does not split it either.
            Some(last)
                if composition == Some(Composition::Continues)
                    && self.composing == Some(last.id) =>
            {
                true
            }
            Some(last) => {
                !sealed
                    && kind.merges_after(last.kind)
                    && now.saturating_duration_since(last.last_edit_at) <= self.group_interval
                    && (selections_before.is_none() || last.selections_after == selections_before)
            }
            None => false,
        };
        if merge && let Some(last) = self.undo.back_mut() {
            // A merged step is a new text state: give it a fresh id so a
            // save recorded at the old id (e.g. inside a transaction) does
            // not make the buffer look clean.
            last.id = self.next_id;
            self.next_id += 1;
            if in_tx {
                self.tx_entry = Some(last.id);
            }
            last.changes = last.changes.compose(&changes);
            last.inverse = inverse.compose(&last.inverse);
            last.selections_after = selections_after;
            last.kind = if in_tx { EditKind::Other } else { kind };
            last.last_edit_at = now;
            let bytes = text_bytes(&last.changes) + text_bytes(&last.inverse);
            self.bytes = self.bytes - last.bytes + bytes;
            last.bytes = bytes;
        } else {
            let id = self.next_id;
            if in_tx {
                self.tx_entry = Some(id);
            }
            self.next_id += 1;
            let bytes = text_bytes(&changes) + text_bytes(&inverse);
            self.bytes += bytes;
            self.undo.push_back(Entry {
                id,
                changes,
                inverse,
                selections_before,
                selections_after,
                kind,
                last_edit_at: now,
                bytes,
            });
        }
        // A composition's edit leaves its step open to the composition's next one;
        // any other edit closes it (and has moved the newest step on anyway).
        self.composing = composition.and(self.undo.back().map(|last| last.id));
        self.trim();
    }

    /// Pops the step to undo; the caller applies `entry.inverse` and hands
    /// the entry back with [`History::push_redo`].
    pub fn pop_undo(&mut self) -> Option<Entry> {
        self.sealed = true;
        self.composing = None;
        let entry = self.undo.pop_back()?;
        self.bytes -= entry.bytes;
        Some(entry)
    }

    pub fn push_redo(&mut self, entry: Entry) {
        self.redo.push(entry);
    }

    pub fn pop_redo(&mut self) -> Option<Entry> {
        self.sealed = true;
        self.composing = None;
        self.redo.pop()
    }

    pub fn push_undo(&mut self, entry: Entry) {
        self.bytes += entry.bytes;
        self.undo.push_back(entry);
        self.trim();
    }
}
