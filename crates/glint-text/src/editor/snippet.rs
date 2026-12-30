//! Snippet insertion and the snippet session: Tab and ⇧Tab visit the
//! tabstops, mirrors are edited together, the final tabstop or a caret
//! leaving the current one ends it (VS Code's `inSnippetMode`).

use glint_platform::num::signed_diff;

use std::ops::Range;

use super::{Batch, Editor, Place};
use crate::buffer::Applied;
use crate::change::ChangeSet;
use crate::history::EditKind;
use crate::point::Bias;
use crate::rope_ext::RopeExt;
use crate::selection::{Selection, SelectionSet};
use crate::snippet::{self, SnippetContext};

/// The tabstops of an inserted snippet, while Tab visits them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SnippetSession {
    /// Each tabstop's ranges in the buffer, in Tab's order (the final one
    /// last).
    stops: Vec<Vec<Range<usize>>>,
    /// The tabstop the carets are on.
    current: usize,
}

impl SnippetSession {
    /// Follows `changes`: an insertion at a tabstop's edge grows it.
    fn map(&mut self, changes: &ChangeSet) {
        for stop in &mut self.stops {
            for range in stop.iter_mut() {
                let start = changes.map_offset(range.start, Bias::Left);
                let end = changes.map_offset(range.end, Bias::Right).max(start);
                *range = start..end;
            }
        }
    }

    /// Whether every selection lies in a range of the current tabstop.
    fn holds(&self, selections: &SelectionSet) -> bool {
        let stop = &self.stops[self.current];
        selections.iter().all(|selection| {
            let range = selection.range();
            stop.iter()
                .any(|r| r.start <= range.start && range.end <= r.end)
        })
    }
}

fn selections_of(ranges: &[Range<usize>]) -> SelectionSet {
    let last = ranges.len().saturating_sub(1);
    SelectionSet::from_parts(
        ranges
            .iter()
            .map(|range| Selection::new(range.start, range.end)),
        0,
        last,
    )
}

impl Editor {
    /// Inserts the VS Code snippet `body` at every selection (replacing it),
    /// or in place of the `prefix` bytes before each caret (a snippet typed by
    /// its prefix and Tab). `variable` resolves the variables this crate does
    /// not know (`TM_FILENAME`, `CLIPBOARD`, dates …; it knows the selection,
    /// line and caret ones). The carets land on the first tabstop; Tab visits
    /// the others ([`Editor::next_tabstop`]).
    pub fn insert_snippet(
        &mut self,
        body: &str,
        prefix: usize,
        variable: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Applied> {
        self.snippet = None;
        let unit = if self.config.insert_spaces {
            " ".repeat(self.tab_size())
        } else {
            "\t".to_string()
        };
        let rope = self.buffer.text().clone();
        let mut batch = Batch::default();
        let mut expansions = Vec::new();
        let mut last_end = 0;
        for (n, selection) in self.selections.iter().enumerate() {
            let range = if selection.is_empty() && prefix > 0 {
                let start = rope.clip_offset(selection.head.saturating_sub(prefix), Bias::Left);
                start..selection.head
            } else {
                selection.range()
            };
            if range.start < last_end {
                // Prefixes of carets that touch: nothing sensible to do.
                return None;
            }
            last_end = range.end;
            let row = rope.row_of(range.start);
            let line = rope
                .line_text(row)
                .trim_end_matches(['\n', '\r'])
                .to_string();
            let line_start = rope.line_start(row);
            let indent: String = rope
                .text_in(line_start..range.start)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let selected = rope.text_in(selection.range());
            let word = self
                .word_at(selection.head)
                .map(|word| rope.text_in(word))
                .unwrap_or_default();
            let known = |name: &str| -> Option<String> {
                match name {
                    "TM_SELECTED_TEXT" => Some(selected.clone()),
                    "TM_CURRENT_LINE" => Some(line.clone()),
                    "TM_CURRENT_WORD" => Some(word.clone()),
                    "TM_LINE_INDEX" => Some(row.to_string()),
                    "TM_LINE_NUMBER" => Some((row + 1).to_string()),
                    "CURSOR_INDEX" => Some(n.to_string()),
                    "CURSOR_NUMBER" => Some((n + 1).to_string()),
                    other => variable(other),
                }
            };
            let expanded = snippet::expand(
                body,
                &SnippetContext {
                    indent: &indent,
                    indent_unit: &unit,
                    variable: &known,
                },
            );
            let edit = batch.push_edit(range, expanded.text.as_str());
            expansions.push((edit, expanded));
        }
        // Where each insertion starts once all are made.
        let mut starts = Vec::with_capacity(batch.edits.len());
        let mut delta: isize = 0;
        for edit in &batch.edits {
            starts.push(edit.range.start.saturating_add_signed(delta));
            delta += signed_diff(edit.text.len(), edit.range.len());
        }
        // Each tabstop across every insertion, in Tab's order.
        let count = expansions
            .first()
            .map_or(0, |(_, expanded)| expanded.tabstops.len());
        let mut stops: Vec<Vec<Range<usize>>> = vec![Vec::new(); count];
        for (edit, expanded) in &expansions {
            for (i, tabstop) in expanded.tabstops.iter().enumerate().take(count) {
                let at = starts[*edit];
                stops[i].extend(
                    tabstop
                        .ranges
                        .iter()
                        .map(|range| at + range.start..at + range.end),
                );
            }
        }
        for (edit, expanded) in &expansions {
            if let Some(first) = expanded.tabstops.first() {
                for range in &first.ranges {
                    batch.places.push(Place::Span {
                        anchor: (*edit, range.start),
                        head: (*edit, range.end),
                    });
                }
            }
        }
        let applied = self.finish(batch, EditKind::Other);
        // Only a final tabstop: nothing to visit.
        if stops.len() > 1 {
            self.snippet = Some(SnippetSession { stops, current: 0 });
        }
        applied
    }

    /// Whether a snippet's tabstops are being visited (`inSnippetMode`).
    pub fn in_snippet(&self) -> bool {
        self.snippet.is_some()
    }

    /// Whether Tab has a tabstop to go to (`hasNextTabstop`).
    pub fn has_next_tabstop(&self) -> bool {
        self.snippet
            .as_ref()
            .is_some_and(|session| session.current + 1 < session.stops.len())
    }

    /// Whether ⇧Tab has a tabstop to go back to (`hasPrevTabstop`).
    pub fn has_prev_tabstop(&self) -> bool {
        self.snippet
            .as_ref()
            .is_some_and(|session| session.current > 0)
    }

    /// Selects the next tabstop (`jumpToNextSnippetPlaceholder`); the final
    /// one ends the snippet. Returns whether it moved.
    pub fn next_tabstop(&mut self) -> bool {
        self.visit_tabstop(1)
    }

    /// Selects the previous tabstop (`jumpToPrevSnippetPlaceholder`).
    pub fn prev_tabstop(&mut self) -> bool {
        self.visit_tabstop(-1)
    }

    /// Ends the snippet, the carets staying where they are (`leaveSnippet`).
    pub fn leave_snippet(&mut self) {
        self.snippet = None;
    }

    fn visit_tabstop(&mut self, step: isize) -> bool {
        let Some(session) = self.snippet.as_mut() else {
            return false;
        };
        let Some(target) = session
            .current
            .checked_add_signed(step)
            .filter(|&stop| stop < session.stops.len())
        else {
            return false;
        };
        session.current = target;
        let ranges = session.stops[session.current].clone();
        let last = session.current + 1 == session.stops.len();
        self.move_to(selections_of(&ranges));
        if last {
            self.snippet = None;
        }
        true
    }

    /// Follows an edit: the tabstops move with the text, and the session
    /// ends when a caret is no longer in the current tabstop.
    pub(super) fn snippet_after_edit(&mut self, changes: &ChangeSet) {
        if let Some(session) = self.snippet.as_mut() {
            session.map(changes);
        }
        self.snippet_after_move();
    }

    /// Ends the session when a caret left the current tabstop.
    pub(super) fn snippet_after_move(&mut self) {
        if self
            .snippet
            .as_ref()
            .is_some_and(|session| !session.holds(&self.selections))
        {
            self.snippet = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;
    use crate::test_support::add_selection;

    fn none(_: &str) -> Option<String> {
        None
    }

    fn selected(e: &Editor) -> Vec<String> {
        e.selections()
            .iter()
            .map(|s| e.text()[s.range()].to_string())
            .collect()
    }

    #[test]
    fn tab_visits_the_tabstops_and_the_final_one_ends_it() {
        let mut e = Editor::from_str("    ");
        e.set_cursor(4);
        e.insert_snippet("fn ${1:name}(${2:args}) {\n\t$0\n}", 0, &none);
        assert_eq!(e.text(), "    fn name(args) {\n        \n    }");
        assert_eq!(selected(&e), ["name"]);
        assert!(e.in_snippet() && e.has_next_tabstop() && !e.has_prev_tabstop());
        e.insert("run");
        assert_eq!(e.text(), "    fn run(args) {\n        \n    }");
        assert!(e.in_snippet(), "typing stays in the tabstop");
        assert!(e.next_tabstop());
        assert_eq!(selected(&e), ["args"]);
        assert!(e.prev_tabstop());
        assert_eq!(selected(&e), ["run"], "the tabstop grew with the typing");
        e.next_tabstop();
        assert!(e.next_tabstop());
        assert!(!e.in_snippet(), "the final tabstop ends it");
        assert_eq!(
            e.selections().primary().head,
            "    fn run(args) {\n        ".len()
        );
    }

    #[test]
    fn mirrors_are_edited_together_and_prefixes_replaced() {
        let mut e = Editor::from_str("for");
        e.set_cursor(3);
        e.insert_snippet("for ${1:i} in 0..n { f($1) }", 3, &none);
        assert_eq!(e.text(), "for i in 0..n { f(i) }");
        assert_eq!(selected(&e), ["i", "i"]);
        e.insert("k");
        assert_eq!(e.text(), "for k in 0..n { f(k) }");
    }

    #[test]
    fn every_caret_gets_the_snippet_and_leaving_ends_it() {
        let mut e = Editor::from_str("a\nb");
        e.set_cursor(1);
        add_selection(&mut e, 3, 3);
        e.insert_snippet("($1)", 0, &|name| (name == "X").then(String::new));
        assert_eq!(e.text(), "a()\nb()");
        assert_eq!(e.selections().len(), 2);
        assert!(e.in_snippet());
        e.set_cursor(0);
        assert!(!e.in_snippet(), "a caret outside the tabstop ends it");
        let mut plain = Editor::from_str("");
        plain.insert_snippet("done$0", 0, &none);
        assert!(!plain.in_snippet(), "only a final tabstop");
        assert_eq!(plain.selections().primary().head, 4);
    }

    #[test]
    fn variables_of_the_selection_and_line() {
        let mut e = Editor::from_str("let value = 1;");
        e.select_range(4, 9);
        e.insert_snippet(
            "dbg!($TM_SELECTED_TEXT) /* $TM_LINE_NUMBER $CLIP */",
            0,
            &|name| (name == "CLIP").then(|| "x".to_string()),
        );
        assert_eq!(e.text(), "let dbg!(value) /* 1 x */ = 1;");
    }
}
