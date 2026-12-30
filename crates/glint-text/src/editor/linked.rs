//! Linked editing (VS Code's `editor.linkedEditing`): ranges that hold the same text
//! and change together, such as the names of an element's opening and closing tags. An
//! edit inside one range is made in the others in the same change set, so one undo step
//! reverts all of them and typing coalesces as usual; the caret stays in the range it was
//! in. The session lives here rather than in the syntax layer so that it survives states
//! the parser no longer pairs: `<div>` → `<>` → `<p>`.

use glint_platform::num::signed_diff;

use std::ops::Range;

use super::Editor;
use crate::change::{ChangeSet, Edit};
use crate::point::Bias;
use crate::rope_ext::RopeExt;
use crate::selection::{Selection, SelectionSet};

/// The ranges being edited together, sorted and apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LinkedSession {
    ranges: Vec<Range<usize>>,
}

/// Characters a tag name can hold: letters, digits, `-`, `_`, `.` and `:` (`x-card`,
/// `Foo.Bar`, `svg:rect`). Typing any other character ends the session.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')
}

impl LinkedSession {
    /// Follows `changes`: an insertion at a range's edge grows it, so a name emptied to
    /// `<>` takes what is typed next.
    fn map(&mut self, changes: &ChangeSet) {
        for range in &mut self.ranges {
            let start = changes.map_offset(range.start, Bias::Left);
            let end = changes.map_offset(range.end, Bias::Right).max(start);
            *range = start..end;
        }
    }

    /// Whether there is exactly one selection and it lies in one of the ranges (a caret
    /// at either end of a range is in it).
    fn holds(&self, selections: &SelectionSet) -> bool {
        selections.len() == 1 && self.index_of(&selections.primary().range()).is_some()
    }

    /// The range that contains `range`.
    fn index_of(&self, range: &Range<usize>) -> Option<usize> {
        self.ranges
            .iter()
            .position(|r| r.start <= range.start && range.end <= r.end)
    }

    /// The change set and selections of an edit made in every range, if exactly one edit
    /// of `changes` lies inside one range, inserts only name characters, and the other
    /// edits (an auto-import) keep clear of every range. `after` (the selections after
    /// `changes` alone) is moved by the copies made before the edited range.
    fn mirror(
        &self,
        changes: &ChangeSet,
        after: &SelectionSet,
    ) -> Option<(ChangeSet, SelectionSet)> {
        let mut inside = changes
            .edits()
            .iter()
            .filter_map(|edit| Some((edit, self.index_of(&edit.range)?)));
        let (edit, active) = inside.next()?;
        if inside.next().is_some() || !edit.text.chars().all(is_name_char) {
            return None;
        }
        let clear = |other: &Edit| {
            self.ranges
                .iter()
                .all(|r| other.range.end < r.start || other.range.start > r.end)
        };
        if !changes
            .edits()
            .iter()
            .all(|other| std::ptr::eq(other, edit) || clear(other))
        {
            return None;
        }
        let base = &self.ranges[active];
        let (from, to) = (edit.range.start - base.start, edit.range.end - base.start);
        let mut edits: Vec<Edit> = changes.edits().to_vec();
        let mut shift: isize = 0;
        for (i, range) in self.ranges.iter().enumerate() {
            if i == active {
                continue;
            }
            // Equal texts have equal lengths; anything else is not a linked pair any more.
            if range.len() != base.len() {
                return None;
            }
            let copy = Edit::new(range.start + from..range.start + to, edit.text.clone());
            if range.start < base.start {
                shift += signed_diff(copy.text.len(), copy.range.len());
            }
            edits.push(copy);
        }
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        let mut after = after.clone();
        after.map_each(|selection| {
            let moved = |offset: usize| offset.saturating_add_signed(shift);
            Selection {
                anchor: moved(selection.anchor),
                head: moved(selection.head),
                goal: selection.goal,
            }
        });
        Some((ChangeSet::from_sorted(edits), after))
    }
}

impl Editor {
    /// Starts editing `ranges` together (`editor.action.linkedEditing`): sorted ranges
    /// apart from each other, holding the same text made of name characters, with the
    /// only selection inside one of them. Returns whether the session started; it ends
    /// when a non-name character is typed, the selection leaves the ranges, a second
    /// caret is added, on undo or redo and on [`Editor::cancel_linked_editing`].
    ///
    /// ```
    /// use glint_text::Editor;
    /// let mut e = Editor::from_str("<div>x</div>");
    /// e.set_cursor(4);
    /// assert!(e.start_linked_editing(&[1..4, 8..11]));
    /// e.insert("s");
    /// assert_eq!(e.text(), "<divs>x</divs>");
    /// e.undo();
    /// assert_eq!(e.text(), "<div>x</div>");
    /// ```
    pub fn start_linked_editing(&mut self, ranges: &[Range<usize>]) -> bool {
        self.linked = None;
        if !self.can_link(ranges) {
            return false;
        }
        let session = LinkedSession {
            ranges: ranges.to_vec(),
        };
        if !session.holds(&self.selections) {
            return false;
        }
        self.linked = Some(session);
        true
    }

    /// Whether [`Self::start_linked_editing`] would link `ranges` for selections inside
    /// one of them: two or more ranges, sorted and apart, on character boundaries, all
    /// reading the same text of name characters.
    pub fn can_link(&self, ranges: &[Range<usize>]) -> bool {
        if ranges.len() < 2 {
            return false;
        }
        let rope = self.buffer.text();
        let on_boundaries = ranges.iter().all(|r| {
            r.start <= r.end
                && r.end <= rope.len()
                && rope.clip_offset(r.start, Bias::Left) == r.start
                && rope.clip_offset(r.end, Bias::Left) == r.end
        });
        let apart = ranges.windows(2).all(|w| w[0].end < w[1].start);
        if !on_boundaries || !apart {
            return false;
        }
        let first = rope.text_in(ranges[0].clone());
        let same = ranges[1..]
            .iter()
            .all(|r| r.len() == ranges[0].len() && rope.text_in(r.clone()) == first);
        same && first.chars().all(is_name_char)
    }

    /// Whether a linked editing session is running.
    pub fn in_linked_editing(&self) -> bool {
        self.linked.is_some()
    }

    /// The ranges of the running session (empty without one), in current coordinates.
    pub fn linked_ranges(&self) -> &[Range<usize>] {
        self.linked
            .as_ref()
            .map_or(&[], |session| session.ranges.as_slice())
    }

    /// Ends the session; the next edit goes to its own range only
    /// (`cancelLinkedEditingInput`, Escape).
    pub fn cancel_linked_editing(&mut self) {
        self.linked = None;
    }

    /// The change set to commit instead of `changes`: copied into the other ranges when
    /// the session allows it. Any other edit ends the session.
    pub(super) fn linked_mirror(
        &mut self,
        changes: ChangeSet,
        after: SelectionSet,
    ) -> (ChangeSet, SelectionSet) {
        let Some(session) = self.linked.as_ref() else {
            return (changes, after);
        };
        let mirrored = if session.holds(&self.selections) {
            session.mirror(&changes, &after)
        } else {
            None
        };
        match mirrored {
            Some(mirrored) => mirrored,
            None => {
                self.linked = None;
                (changes, after)
            }
        }
    }

    /// Follows a committed edit: the ranges move with the text, and the session ends
    /// when the selection is no longer in one of them.
    pub(super) fn linked_after_edit(&mut self, changes: &ChangeSet) {
        if let Some(session) = self.linked.as_mut() {
            session.map(changes);
        }
        self.linked_after_move();
    }

    /// Ends the session when the selection left its ranges or a second caret came.
    pub(super) fn linked_after_move(&mut self) {
        if self
            .linked
            .as_ref()
            .is_some_and(|session| !session.holds(&self.selections))
        {
            self.linked = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;
    use crate::test_support::add_selection;

    const DIV: &str = "<div>x</div>";
    const OPEN: std::ops::Range<usize> = 1..4;
    const CLOSE: std::ops::Range<usize> = 8..11;

    /// `<div>x</div>` with the caret at `caret` and a session over both names.
    fn linked(caret: usize) -> Editor {
        let mut e = Editor::from_str(DIV);
        e.set_cursor(caret);
        assert!(e.start_linked_editing(&[OPEN, CLOSE]), "session starts");
        e
    }

    fn heads(e: &Editor) -> Vec<usize> {
        e.selections().iter().map(|s| s.head).collect()
    }

    #[test]
    fn typing_mirrors_and_undo_reverts_both() {
        let mut e = linked(4);
        e.insert("s");
        assert_eq!(e.text(), "<divs>x</divs>");
        assert_eq!(heads(&e), [5], "one caret, after the typed letter");
        e.insert("e");
        assert_eq!(e.text(), "<divse>x</divse>");
        assert_eq!(heads(&e), [6]);
        assert!(e.in_linked_editing());
        e.undo();
        assert_eq!(e.text(), DIV, "one undo step reverts both names");
        assert_eq!(heads(&e), [4]);

        // From the closing name: the caret stays there, moved by the opening copy.
        let mut e = linked(9);
        e.insert("V");
        assert_eq!(e.text(), "<dViv>x</dViv>");
        assert_eq!(heads(&e), [11]);
        e.backspace();
        assert_eq!(e.text(), DIV, "Backspace is mirrored too");
        assert_eq!(heads(&e), [9]);
        e.delete();
        assert_eq!(e.text(), "<dv>x</dv>", "and Delete");
        assert_eq!(e.selections().len(), 1);
    }

    #[test]
    fn emptying_and_retyping_the_name() {
        let mut e = linked(4);
        for _ in 0..3 {
            e.backspace();
        }
        assert_eq!(e.text(), "<>x</>");
        assert!(e.in_linked_editing(), "an empty name keeps the session");
        e.insert("p");
        assert_eq!(e.text(), "<p>x</p>");
        assert_eq!(heads(&e), [2]);

        // Replacing a selection of the whole name, and pasting.
        let mut e = Editor::from_str(DIV);
        e.select_range(1, 4);
        assert!(e.start_linked_editing(&[OPEN, CLOSE]));
        e.insert("p");
        assert_eq!(e.text(), "<p>x</p>");
        e.paste_text("section");
        assert_eq!(e.text(), "<psection>x</psection>");
        assert_eq!(heads(&e), [9]);
        assert_eq!(e.linked_ranges(), [1..9, 13..21]);
    }

    /// A completion replaces the typed part of the name: an edit at the caret like
    /// typing, so it is made in the other name too, with an auto-import elsewhere.
    #[test]
    fn a_completion_inside_the_name_is_mirrored() {
        use crate::change::ChangeSet;
        use crate::history::EditKind;
        let mut e = Editor::from_str("<Button>a</Button>");
        e.select_range(1, 7);
        assert!(e.start_linked_editing(&[1..7, 11..17]));
        e.insert("C");
        e.insert("a");
        assert_eq!(e.text(), "<Ca>a</Ca>");
        let card = ChangeSet::from_edits([(1..3, "Card")]).expect("edit");
        e.apply_typed_changes(card, EditKind::Other)
            .expect("applies");
        assert_eq!(e.text(), "<Card>a</Card>");
        assert_eq!(heads(&e), [5]);
        assert!(e.in_linked_editing());
        e.undo();
        assert_eq!(e.text(), "<Ca>a</Ca>", "one undo step for the completion");

        // From the closing name, with an import added at the top.
        let mut e = Editor::from_str("x;\n<Butt>a</Butt>");
        e.set_cursor(16);
        assert!(e.start_linked_editing(&[4..8, 12..16]));
        let import =
            ChangeSet::from_edits([(0..0, "import B;\n"), (12..16, "Button")]).expect("edits");
        e.apply_typed_changes(import, EditKind::Other)
            .expect("applies");
        assert_eq!(e.text(), "import B;\nx;\n<Button>a</Button>");
        assert_eq!(heads(&e), ["import B;\nx;\n<Button>a</Button".len()]);
        assert!(e.in_linked_editing());
    }

    #[test]
    fn what_ends_the_session_and_what_does_not_start_one() {
        use crate::change::ChangeSet;
        use crate::history::EditKind;

        /// What is done to `<div|>x</div>` while both names are linked.
        type Act = fn(&mut Editor);
        let outside: Act = |e| {
            let changes = ChangeSet::from_edits([(1..4, "span")]).expect("edit");
            e.apply_changes(changes, EditKind::Other).expect("applies");
        };
        for (what, act, text) in [
            // A character that is in no name, typed or pasted, stays in the one it came into.
            ("a space", (|e| drop(e.insert(" "))) as Act, "<div >x</div>"),
            (">", |e| drop(e.insert(">")), "<div>>x</div>"),
            ("/", |e| drop(e.insert("/")), "<div/>x</div>"),
            ("=", |e| drop(e.insert("=")), "<div=>x</div>"),
            ("a double quote", |e| drop(e.insert("\"")), "<div\">x</div>"),
            ("a quote", |e| drop(e.insert("'")), "<div'>x</div>"),
            ("a paste", |e| drop(e.paste_text("s x")), "<divs x>x</div>"),
            // A change from outside lands as it is: a reload, a formatter or a language server.
            (
                "a reload",
                |e| drop(e.set_text("<diva>x</div>")),
                "<diva>x</div>",
            ),
            ("a server's edit", outside, "<span>x</div>"),
            ("the caret leaves the name", |e| e.set_cursor(5), DIV),
            ("a second caret", |e| add_selection(e, 10, 10), DIV),
            (
                "an undo",
                |e| {
                    e.insert("s");
                    e.undo();
                },
                DIV,
            ),
            ("Escape", |e| e.cancel_linked_editing(), DIV),
        ] {
            let mut e = linked(4);
            act(&mut e);
            assert_eq!(e.text(), text, "{what}");
            assert!(!e.in_linked_editing(), "{what} ends it");
            assert!(e.linked_ranges().is_empty(), "{what}");
            // The next letter goes to one name.
            let before = e.text().matches('a').count();
            e.set_cursor(2);
            e.insert("a");
            assert_eq!(e.text().matches('a').count(), before + 1, "{what}");
        }

        // Which ranges can be linked, wherever the caret is.
        for (text, ranges, can) in [
            (DIV, &[OPEN, CLOSE][..], true),
            (DIV, &[OPEN], false),
            ("<div>x</span>", &[1..4, 8..12], false),
            ("<div>div</div>", &[1..4, 4..7], false),
            // `$` is in no name.
            ("<a$>x</a$>", &[1..3, 6..8], false),
        ] {
            let mut e = Editor::from_str(text);
            assert_eq!(e.can_link(ranges), can, "{text} {ranges:?}");
            e.set_cursor(2);
            assert_eq!(e.start_linked_editing(ranges), can, "{text} {ranges:?}");
        }
        // The caret has to be in one of the names.
        let mut e = Editor::from_str(DIV);
        e.set_cursor(6);
        assert!(!e.start_linked_editing(&[OPEN, CLOSE]));
        assert!(!e.in_linked_editing());
    }
}
