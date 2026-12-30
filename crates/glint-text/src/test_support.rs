//! Marked text, for this crate's tests and those of the crates that show an editor (the
//! `test-support` feature).
//!
//! `ˇ` is a caret; `«text»` is a selection with the head at `»`; `«ˇtext»`
//! is a reversed selection (head at `«`).

use crate::editor::Editor;
use crate::selection::{Selection, SelectionSet};
use crate::{Buffer, EditConfig};

/// Parses marked text into plain text and selections (primary = first).
pub fn marked(text: &str) -> (String, SelectionSet) {
    let mut plain = String::new();
    let mut sels = Vec::new();
    let mut open: Option<usize> = None;
    let mut head_in_sel: Option<usize> = None;
    for ch in text.chars() {
        match ch {
            'ˇ' => {
                if open.is_some() {
                    head_in_sel = Some(plain.len());
                } else {
                    sels.push(Selection::cursor(plain.len()));
                }
            }
            '«' => open = Some(plain.len()),
            '»' => {
                let Some(start) = open.take() else {
                    panic!("» without its « in {text:?}");
                };
                let end = plain.len();
                match head_in_sel.take() {
                    Some(h) if h == start => sels.push(Selection::new(end, start)),
                    _ => sels.push(Selection::new(start, end)),
                }
            }
            c => plain.push(c),
        }
    }
    assert!(open.is_none(), "« without its » in {text:?}");
    let set = if sels.is_empty() {
        SelectionSet::cursor(0)
    } else {
        SelectionSet::from_selections(sels, 0)
    };
    (plain, set)
}

/// Adds a selection, or a caret when both ends are one: the newest, as after an ⌥-click.
pub fn add_selection(editor: &mut Editor, anchor: usize, head: usize) {
    let mut set = editor.selections().clone();
    set.push(Selection::new(anchor, head));
    editor.set_selections(set);
}

/// An editor over marked text with the default config.
pub fn editor(text: &str) -> Editor {
    editor_with(text, EditConfig::default())
}

/// An editor over marked text.
pub fn editor_with(text: &str, config: EditConfig) -> Editor {
    let (plain, sels) = marked(text);
    let mut e = Editor::new(Buffer::from_str(&plain), config);
    e.set_selections(sels);
    e
}

/// Renders the editor's text with selection markers.
pub fn render(editor: &Editor) -> String {
    render_text(&editor.text(), editor.selections())
}

/// Renders a text with selection markers.
pub fn render_text(text: &str, selections: &SelectionSet) -> String {
    let mut marks: Vec<(usize, u8, char)> = Vec::new();
    for s in selections.iter() {
        // At one offset: a previous selection's end, then a start, then a
        // caret.
        if s.is_empty() {
            marks.push((s.head, 2, 'ˇ'));
        } else if s.is_reversed() {
            marks.push((s.start(), 1, '«'));
            marks.push((s.start(), 2, 'ˇ'));
            marks.push((s.end(), 0, '»'));
        } else {
            marks.push((s.start(), 1, '«'));
            marks.push((s.end(), 0, '»'));
        }
    }
    marks.sort_by_key(|&(o, k, _)| (o, k));
    let mut out = String::with_capacity(text.len() + marks.len() * 2);
    let mut pos = 0;
    for (o, _, c) in marks {
        out.push_str(&text[pos..o]);
        out.push(c);
        pos = o;
    }
    out.push_str(&text[pos..]);
    out
}

/// Asserts the editor renders as `expected`.
#[track_caller]
pub fn assert_render(editor: &Editor, expected: &str) {
    assert_eq!(render(editor), expected);
}
