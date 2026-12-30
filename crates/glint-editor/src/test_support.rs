//! Marked text for the tests that show an editor: `ˇ` is a caret, `«text»` a selection with its
//! head at the end, `«ˇtext»` one with its head at the start.

use gpui_kit::{Entity, SharedString, VisualTestContext};

use glint_text::test_support::{marked, render_text};

use crate::Editor;

/// Makes the marked text the editor's text, with its carets and selections.
pub fn put(editor: &Entity<Editor>, text: &str, cx: &mut VisualTestContext) {
    let (text, selections) = marked(text);
    let document = cx.update(|_, cx| editor.read(cx).document().clone());
    // Once the update ends, the view takes its old carets along with the edit: the new ones are
    // set after that.
    document.update(cx, |document, cx| document.set_text(&text, cx));
    cx.run_until_parked();
    editor.update(cx, |editor, cx| editor.set_selections(selections, cx));
    cx.run_until_parked();
}

/// The editor's text with its carets and selections marked.
pub fn shown(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        let editor = editor.read(cx);
        let text = editor.document().read(cx).text().to_string();
        render_text(&text, editor.selections())
    })
}

/// What the last frame drew of the host's notes after the lines: a cut one ends with "…".
pub fn drawn_notes(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<SharedString> {
    editor.read_with(cx, |editor, _| editor.drawn_notes.clone())
}
