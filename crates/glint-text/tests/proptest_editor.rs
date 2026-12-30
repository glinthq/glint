//! Property tests for the editor: random command sequences keep every
//! invariant, every returned `Applied` describes the change exactly, and
//! undo/redo round-trips text and selections.

use glint_text::{
    Applied, ClipboardItem, EditConfig, Editor, Motion, Point, Rope, RopeExt, SearchQuery,
    Selection, TextEdit,
};
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    Type(char),
    Insert(String),
    Newline,
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    DeleteToLineStart,
    DeleteToLineEnd,
    Tab,
    ShiftTab,
    Comment,
    MoveLinesUp,
    MoveLinesDown,
    DuplicateDown,
    DuplicateUp,
    DeleteLines,
    InsertLineBelow,
    Cut,
    Copy,
    Paste,
    PasteText(String),
    Move(Motion, bool),
    SetCursor(usize),
    AddCursor(usize),
    Select(usize, usize),
    SelectLine,
    SelectAll,
    AddCursorAbove,
    AddCursorBelow,
    SelectNext,
    SelectAllOccurrences,
    Collapse,
    ReplaceAll(char, String),
    ReplaceNext(char, String),
    FindNextRegex(&'static str),
    FindPrevRegex(&'static str),
    IndentLines,
    InsertLineAbove,
    SetText(String),
    ApplyCrlf(usize, String),
    Transaction(Vec<Op>),
    Seal,
    Undo,
    Redo,
}

fn small_text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(vec![
            'a', 'b', ' ', '\n', '\t', '(', ')', '{', '}', '"', 'é', '😀', '中', '\u{301}', '/',
        ]),
        0..12,
    )
    .prop_map(|v| v.into_iter().collect())
}

fn motion() -> impl Strategy<Value = Motion> {
    prop_oneof![
        Just(Motion::Left),
        Just(Motion::Right),
        Just(Motion::WordLeft),
        Just(Motion::WordRight),
        Just(Motion::LineStart),
        Just(Motion::LineStartAbsolute),
        Just(Motion::LineEnd),
        Just(Motion::DocumentStart),
        Just(Motion::DocumentEnd),
        Just(Motion::MatchingBracket),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    let typed = prop::sample::select(vec![
        'a', 'z', ' ', '(', ')', '[', ']', '{', '}', '"', '\'', 'é', '😀', '中', '\u{301}',
    ]);
    prop_oneof![
        8 => typed.prop_map(Op::Type),
        2 => small_text().prop_map(Op::Insert),
        2 => Just(Op::Newline),
        3 => Just(Op::Backspace),
        2 => Just(Op::Delete),
        1 => Just(Op::DeleteWordLeft),
        1 => Just(Op::DeleteWordRight),
        1 => Just(Op::DeleteToLineStart),
        1 => Just(Op::DeleteToLineEnd),
        1 => Just(Op::Tab),
        1 => Just(Op::ShiftTab),
        1 => Just(Op::Comment),
        1 => Just(Op::MoveLinesUp),
        1 => Just(Op::MoveLinesDown),
        1 => Just(Op::DuplicateDown),
        1 => Just(Op::DuplicateUp),
        1 => Just(Op::DeleteLines),
        1 => Just(Op::InsertLineBelow),
        1 => Just(Op::Cut),
        1 => Just(Op::Copy),
        1 => Just(Op::Paste),
        1 => small_text().prop_map(Op::PasteText),
        6 => (motion(), any::<bool>()).prop_map(|(m, e)| Op::Move(m, e)),
        2 => (0usize..200).prop_map(Op::SetCursor),
        2 => (0usize..200).prop_map(Op::AddCursor),
        2 => (0usize..200, 0usize..200).prop_map(|(a, b)| Op::Select(a, b)),
        1 => Just(Op::SelectLine),
        1 => Just(Op::SelectAll),
        1 => Just(Op::AddCursorAbove),
        1 => Just(Op::AddCursorBelow),
        1 => Just(Op::SelectNext),
        1 => Just(Op::SelectAllOccurrences),
        1 => Just(Op::Collapse),
        1 => (prop::sample::select(vec!['a', ' ', '\n', 'é']), small_text()).prop_map(|(c, t)| Op::ReplaceAll(c, t)),
        1 => (prop::sample::select(vec!['a', ' ', '\n', 'é']), small_text()).prop_map(|(c, t)| Op::ReplaceNext(c, t)),
        1 => prop::sample::select(vec!["^", "$", r"\b", "a*", "[^a]+", r"\s"]).prop_map(Op::FindNextRegex),
        1 => prop::sample::select(vec!["^", "$", r"\b", "a*", "[^a]+", r"\s"]).prop_map(Op::FindPrevRegex),
        1 => Just(Op::IndentLines),
        1 => Just(Op::InsertLineAbove),
        1 => small_text().prop_map(Op::SetText),
        1 => (0usize..40, small_text()).prop_map(|(o, t)| Op::ApplyCrlf(o, t.replace('\n', "\r\n"))),
        1 => Just(Op::Seal),
        2 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

/// Ops including transactions of plain ops.
fn op_or_tx() -> impl Strategy<Value = Op> {
    prop_oneof![
        12 => op(),
        1 => prop::collection::vec(op(), 0..5).prop_map(Op::Transaction),
    ]
}

/// Number of cases; `GLINT_PROPTEST_CASES` raises it for soak runs.
fn cases(default: u32) -> u32 {
    std::env::var("GLINT_PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn point_of(s: &str, offset: usize) -> Point {
    let before = &s[..offset];
    Point::new(
        before.matches('\n').count(),
        offset - before.rfind('\n').map_or(0, |i| i + 1),
    )
}

fn check_edits(old: &str, new: &str, edits: &[TextEdit]) -> Result<(), TestCaseError> {
    let mut model = old.to_string();
    for e in edits {
        prop_assert_eq!(e.start_point, point_of(&model, e.start_byte));
        prop_assert_eq!(e.old_end_point, point_of(&model, e.old_end_byte));
        model.replace_range(
            e.start_byte..e.old_end_byte,
            &new[e.start_byte..e.new_end_byte],
        );
        prop_assert_eq!(e.new_end_point, point_of(&model, e.new_end_byte));
    }
    prop_assert_eq!(model, new);
    Ok(())
}

fn check_invariants(e: &Editor) -> Result<(), TestCaseError> {
    let text = e.text();
    let sels = e.selections().as_slice();
    prop_assert!(!sels.is_empty());
    for s in sels {
        prop_assert!(s.anchor <= text.len() && s.head <= text.len());
        prop_assert!(text.is_char_boundary(s.anchor) && text.is_char_boundary(s.head));
    }
    for w in sels.windows(2) {
        prop_assert!(
            w[0].end() <= w[1].start(),
            "unsorted or overlapping {:?}",
            sels
        );
    }
    prop_assert!(!text.contains('\r'));
    Ok(())
}

fn run(e: &mut Editor, op: &Op, clipboard: &mut Option<ClipboardItem>) -> Option<Applied> {
    match op {
        Op::Type(c) => e.insert(&c.to_string()),
        Op::Insert(t) => e.insert(t),
        Op::Newline => e.newline(),
        Op::Backspace => e.backspace(),
        Op::Delete => e.delete(),
        Op::DeleteWordLeft => e.delete_word_left(),
        Op::DeleteWordRight => e.delete_word_right(),
        Op::DeleteToLineStart => e.delete_to_line_start(),
        Op::DeleteToLineEnd => e.delete_to_line_end(),
        Op::Tab => e.tab(),
        Op::ShiftTab => e.shift_tab(),
        Op::Comment => e.toggle_line_comment("//"),
        Op::MoveLinesUp => e.move_lines_up(),
        Op::MoveLinesDown => e.move_lines_down(),
        Op::DuplicateDown => e.duplicate_lines_down(),
        Op::DuplicateUp => e.duplicate_lines_up(),
        Op::DeleteLines => e.delete_lines(),
        Op::InsertLineBelow => e.insert_line_below(),
        Op::Cut => {
            let (item, applied) = e.cut()?;
            *clipboard = Some(item);
            applied
        }
        Op::Copy => {
            *clipboard = e.copy();
            None
        }
        Op::Paste => match clipboard.clone() {
            Some(item) => e.paste(&item),
            None => None,
        },
        Op::PasteText(t) => e.paste_text(t),
        Op::Move(m, extend) => {
            e.move_cursors(*m, *extend);
            None
        }
        Op::SetCursor(o) => {
            e.set_cursor(*o);
            None
        }
        Op::AddCursor(o) => {
            let mut set = e.selections().clone();
            set.push(Selection::cursor(*o));
            e.set_selections(set);
            None
        }
        Op::Select(a, b) => {
            e.select_range(*a, *b);
            None
        }
        Op::SelectLine => {
            e.select_line();
            None
        }
        Op::SelectAll => {
            e.select_all();
            None
        }
        Op::AddCursorAbove => {
            e.add_cursor_above();
            None
        }
        Op::AddCursorBelow => {
            e.add_cursor_below();
            None
        }
        Op::SelectNext => {
            e.select_next_occurrence();
            None
        }
        Op::SelectAllOccurrences => {
            e.select_all_occurrences();
            None
        }
        Op::Collapse => {
            e.collapse_selections();
            None
        }
        Op::ReplaceAll(c, t) => e
            .replace_all(&SearchQuery::literal(c.to_string()), t)
            .ok()
            .flatten(),
        Op::ReplaceNext(c, t) => e
            .replace_next(&SearchQuery::literal(c.to_string()), t)
            .ok()
            .flatten(),
        Op::FindNextRegex(r) => {
            e.find_next(&SearchQuery::regex(*r)).ok();
            None
        }
        Op::FindPrevRegex(r) => {
            e.find_prev(&SearchQuery::regex(*r)).ok();
            None
        }
        Op::IndentLines => e.indent_lines(),
        Op::InsertLineAbove => e.insert_line_above(),
        Op::SetText(t) => e.set_text(t),
        Op::ApplyCrlf(o, t) => {
            let rope = e.rope();
            let o = rope.clip_offset(*o, glint_text::Bias::Left);
            e.apply_changes(
                glint_text::ChangeSet::insert(o, t.as_str()),
                glint_text::EditKind::Other,
            )
            .ok()
            .filter(|a| !a.changes.is_empty())
        }
        Op::Transaction(ops) => {
            // A transaction is checked through the invariants and the final
            // undo/redo round trip.
            e.transaction(|e| {
                for op in ops {
                    run(e, op, clipboard);
                }
            });
            None
        }
        Op::Seal => {
            e.buffer_mut().seal_undo_group();
            None
        }
        Op::Undo => e.undo(),
        Op::Redo => e.redo(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(cases(400)))]

    #[test]
    fn random_commands_keep_invariants_and_round_trip(
        initial in small_text(),
        ops in prop::collection::vec(op_or_tx(), 1..40),
        tabs in any::<bool>(),
        smart in any::<bool>(),
    ) {
        let config = EditConfig {
            insert_spaces: !tabs,
            auto_indent: smart,
            auto_surround: smart,
            empty_selection_clipboard: smart,
            ..EditConfig::default()
        };
        let mut e = Editor::new(glint_text::Buffer::from_str(&initial), config);
        let initial_text = e.text();
        let mut clipboard = None;
        for op in &ops {
            let before = e.text();
            let version = e.buffer().version();
            let errors = glint_text::editor::internal_error_count();
            let applied = run(&mut e, op, &mut clipboard);
            prop_assert_eq!(glint_text::editor::internal_error_count(), errors, "internal error in {:?}", op);
            let after = e.text();
            check_invariants(&e)?;
            if matches!(op, Op::Transaction(_)) {
                prop_assert!(e.buffer().version() >= version);
                continue;
            }
            match applied {
                Some(a) => {
                    prop_assert!(e.buffer().version() > version);
                    prop_assert_eq!(&a.changes.apply_to_string(&before), &after);
                    check_edits(&before, &after, &a.edits)?;
                }
                None => prop_assert_eq!(&before, &after, "text changed without Applied after {:?}", op),
            }
            prop_assert_eq!(e.buffer().len(), after.len());
            let rope = Rope::from_str(&after);
            prop_assert_eq!(e.rope().line_count(), rope.line_count());
        }
        // Go to the tip of the redo stack, undo everything, redo everything.
        while e.redo().is_some() {
            check_invariants(&e)?;
        }
        let final_text = e.text();
        let mut undone = 0;
        while e.undo().is_some() {
            undone += 1;
            check_invariants(&e)?;
            prop_assert!(undone < 10_000);
        }
        prop_assert_eq!(e.text(), initial_text);
        prop_assert!(!e.buffer().is_dirty());
        while e.redo().is_some() {
            check_invariants(&e)?;
        }
        prop_assert_eq!(e.text(), final_text);
    }

}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(cases(300)))]

    /// Every single command that changes the text is undone back to the
    /// exact text and selections it started from, and redone to the exact
    /// text and selections it produced.
    #[test]
    fn each_step_undoes_to_its_exact_before_state(
        initial in small_text(),
        ops in prop::collection::vec(op(), 1..30),
    ) {
        let mut e = Editor::new(glint_text::Buffer::from_str(&initial), EditConfig::default());
        let mut clipboard = None;
        for op in &ops {
            if matches!(op, Op::Undo | Op::Redo | Op::Transaction(_)) {
                continue;
            }
            e.buffer_mut().seal_undo_group();
            let text = e.text();
            let sels = e.selections().clone();
            let applied = run(&mut e, op, &mut clipboard);
            if applied.is_none() {
                continue;
            }
            let after_text = e.text();
            let after_sels = e.selections().clone();
            prop_assert!(e.undo().is_some());
            prop_assert_eq!(e.text(), text, "undo text after {:?}", op);
            prop_assert_eq!(e.selections(), &sels, "undo selections after {:?}", op);
            prop_assert!(e.redo().is_some());
            prop_assert_eq!(e.text(), after_text, "redo text after {:?}", op);
            // `replace_next` selects the following match after its edit;
            // redo restores the caret the edit itself left.
            if !matches!(op, Op::ReplaceNext(..)) {
                prop_assert_eq!(e.selections(), &after_sels, "redo selections after {:?}", op);
            }
        }
    }
}
