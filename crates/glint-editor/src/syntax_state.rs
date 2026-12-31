//! The syntax side of a [`crate::Document`]: the tree-sitter tree, incremental reparsing
//! (inline with a time budget, else on a background thread) and the folding ranges derived
//! from the tree, cached by a generation counter.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

#[cfg(test)]
use glint_syntax::LanguageId;
use glint_syntax::{FoldRange, ParseControl, ParseError, SyntaxTree};
use glint_text::Rope;

/// Time budget of an inline reparse after a keystroke. Longer reparses (big Markdown files)
/// move to a background thread; the edited tree keeps highlighting meanwhile.
pub(crate) const INLINE_REPARSE_BUDGET: Duration = Duration::from_millis(3);

/// Converts a `glint-text` edit record into the `glint-syntax` one (same fields).
pub(crate) fn to_syntax_edit(e: &glint_text::TextEdit) -> glint_syntax::TextEdit {
    let p = |p: glint_text::Point| glint_syntax::Point::new(p.row, p.column);
    glint_syntax::TextEdit {
        start_byte: e.start_byte,
        old_end_byte: e.old_end_byte,
        new_end_byte: e.new_end_byte,
        start_point: p(e.start_point),
        old_end_point: p(e.old_end_point),
        new_end_point: p(e.new_end_point),
    }
}

/// Tree plus bookkeeping.
#[derive(Default)]
pub(crate) struct SyntaxState {
    tree: Option<SyntaxTree>,
    textmate: Option<glint_syntax::textmate::Snapshot>,
    /// Bumped whenever highlights may have changed (edit applied, tree replaced).
    generation: u64,
    /// A background reparse is running.
    parsing: bool,
    /// Edits applied since the background reparse took its snapshot.
    edits_since_snapshot: Vec<glint_syntax::TextEdit>,
    folds: Option<(u64, Arc<[FoldRange]>)>,
}

impl SyntaxState {
    pub fn new(tree: Option<SyntaxTree>) -> Self {
        Self {
            tree,
            generation: 1,
            ..Default::default()
        }
    }

    pub fn tree(&self) -> Option<&SyntaxTree> {
        self.tree.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Replaces the tree (new language, reload, highlighting toggled).
    pub fn set_tree(&mut self, tree: Option<SyntaxTree>) {
        self.tree = tree;
        self.textmate = None;
        self.parsing = false;
        self.edits_since_snapshot.clear();
        self.generation += 1;
    }

    /// The last completed TextMate parse, adjusted for any later edits.
    pub fn textmate(&self) -> Option<&glint_syntax::textmate::Snapshot> {
        self.textmate.as_ref()
    }

    pub fn set_textmate(&mut self, parsed: glint_syntax::textmate::Snapshot) {
        self.set_tree(None);
        self.textmate = Some(parsed);
    }

    /// Applies edit records (positions stay correct until the next reparse).
    pub fn edit(&mut self, edits: &[glint_syntax::TextEdit]) {
        if let Some(snapshot) = &mut self.textmate {
            snapshot.edit(edits);
            self.generation += 1;
            return;
        }
        let Some(tree) = self.tree.as_mut() else {
            return;
        };
        tree.edit(edits);
        if self.parsing {
            self.edits_since_snapshot.extend_from_slice(edits);
        }
        self.generation += 1;
    }

    /// Whether the tree has edits that a reparse has not seen yet.
    pub fn is_stale(&self) -> bool {
        self.tree.as_ref().is_some_and(SyntaxTree::is_stale)
    }

    /// Reparses within `budget`. Returns `true` when the tree is up to date afterwards,
    /// `false` when the caller should schedule a background reparse.
    pub fn reparse_inline(&mut self, text: &Rope, budget: Duration) -> bool {
        if self.parsing {
            return false;
        }
        let Some(tree) = self.tree.as_mut() else {
            return true;
        };
        if !tree.is_stale() {
            return true;
        }
        match tree.reparse_with(text, &ParseControl::new().timeout(budget)) {
            Ok(_) => {
                self.generation += 1;
                true
            }
            Err(ParseError::TimedOut) => false,
            Err(e) => {
                log::warn!("reparse failed: {e:?}");
                true
            }
        }
    }

    /// Starts a background reparse: returns a cheap clone of the tree to parse off-thread.
    pub fn begin_background(&mut self) -> Option<SyntaxTree> {
        if self.parsing {
            return None;
        }
        let tree = self.tree.as_ref()?.clone();
        self.parsing = true;
        self.edits_since_snapshot.clear();
        Some(tree)
    }

    /// Installs the result of a background reparse, replaying edits made in the meantime.
    /// Returns whether another reparse is needed.
    pub fn finish_background(&mut self, mut parsed: SyntaxTree) -> bool {
        if !self.parsing {
            return false;
        }
        self.parsing = false;
        if self.tree.is_none() {
            // Highlighting was turned off while parsing.
            self.edits_since_snapshot.clear();
            return false;
        }
        let replay = std::mem::take(&mut self.edits_since_snapshot);
        if !replay.is_empty() {
            parsed.edit(&replay);
        }
        let stale = parsed.is_stale();
        self.tree = Some(parsed);
        self.generation += 1;
        stale
    }

    /// Abandons a background reparse (its result will be ignored).
    pub fn cancel_background(&mut self) {
        self.parsing = false;
        self.edits_since_snapshot.clear();
    }

    /// Folding ranges of the current tree (cached per generation).
    pub fn folding_ranges(&mut self) -> Arc<[FoldRange]> {
        if let Some((generation, folds)) = &self.folds
            && *generation == self.generation
        {
            return folds.clone();
        }
        let folds: Arc<[FoldRange]> = match &self.tree {
            Some(tree) => tree.folding_ranges().into(),
            None => Arc::from(Vec::new()),
        };
        self.folds = Some((self.generation, folds.clone()));
        folds
    }

    /// Highlight spans for `range` from the active parser.
    pub fn highlights_into(
        &self,
        text: &Rope,
        range: Range<usize>,
        out: &mut Vec<glint_syntax::HighlightSpan>,
    ) {
        out.clear();
        if let Some(tree) = &self.tree {
            tree.highlights_into(text, range, out);
        } else if let Some(snapshot) = &self.textmate {
            snapshot.highlights_into(text, range, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_reparse_replays_later_edits() {
        let mut text = Rope::from_str("fn main() {}\n");
        let tree = SyntaxTree::parse(LanguageId::Rust, &text).ok();
        let mut state = SyntaxState::new(tree);
        let g0 = state.generation();
        // Edit 1, then a background snapshot is taken.
        let e1 = glint_syntax::TextEdit::insert(&text, 0, "pub ");
        text.insert(0, "pub ");
        state.edit(&[e1]);
        let snapshot_text = text.clone();
        let mut snapshot = state.begin_background().expect("tree");
        assert!(state.begin_background().is_none(), "one parse at a time");
        // Edit 2 arrives while the snapshot parses.
        let e2 = glint_syntax::TextEdit::insert(&text, text.len(), "// end\n");
        text.insert(text.len(), "// end\n");
        state.edit(&[e2]);
        snapshot.reparse(&snapshot_text);
        let again = state.finish_background(snapshot);
        assert!(again, "edit 2 still needs a parse");
        assert!(state.reparse_inline(&text, Duration::from_secs(1)));
        assert!(!state.is_stale());
        assert!(state.generation() > g0);
        let folds = state.folding_ranges();
        assert!(folds.is_empty());
        let tree = state.tree().expect("tree");
        assert_eq!(tree.outline(&text)[0].name, "main");
    }
}
