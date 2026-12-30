//! Matching tags in the editor view: editing a tag name edits its pair (`editor.linkedEditing`),
//! Start Linked Editing and Go to Matching Tag, what ends a session, and the box and the fill
//! around both names (`highlight-matching-tag.enabled`).

extern crate gpui_kit as gpui;

use std::ops::Range;

use glint_editor::actions::*;
use glint_editor::{CompletionItem, Completions, Editor, EditorOptions};
use glint_syntax::LanguageId;
use glint_text::SelectionSet;
use gpui_kit::{AppContext as _, Entity, KeyBinding, TestAppContext, VisualTestContext};

use crate::common::{self, *};

const HTML: LanguageId = LanguageId::Html;
const TSX: LanguageId = LanguageId::TypeScriptReact;

fn open(cx: &mut TestAppContext, language: LanguageId) -> (Entity<Editor>, &mut VisualTestContext) {
    let (editor, cx) = common::open(cx, "", Some(language));
    cx.update(|_, cx| {
        // As the keymap binds them: the linked editing Escape after the plain one.
        let linked = Some("Editor && LinkedEditingInputVisible");
        cx.bind_keys([
            KeyBinding::new("escape", CancelLinkedEditing, linked),
            KeyBinding::new("shift-cmd-f2", StartLinkedEditing, Some("Editor")),
        ]);
    });
    (editor, cx)
}

/// The text and the caret after `pressed` on `start`.
fn after(
    editor: &Entity<Editor>,
    start: &str,
    pressed: &str,
    cx: &mut VisualTestContext,
) -> String {
    put(editor, start, cx);
    keys(pressed, cx);
    shown(editor, cx)
}

#[gpui::test]
fn editing_a_tag_name_edits_its_pair(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    for (start, pressed, want) in [
        ("<divˇ>x</div>", "s", "<divsˇ>x</divs>"),
        ("<divˇ>x</div>", "s e", "<divseˇ>x</divse>"),
        // One undo step for both names.
        ("<divˇ>x</div>", "s e cmd-z", "<divˇ>x</div>"),
        ("<dˇiv>x</div>", "delete", "<dˇv>x</dv>"),
        ("<dˇiv>x</div>", "delete backspace", "<ˇv>x</v>"),
        ("<div>x</divˇ>", "s", "<divs>x</divsˇ>"),
        // Emptied, then another name.
        ("<bq>x</bqˇ>", "backspace backspace", "<>x</ˇ>"),
        ("<bq>x</bqˇ>", "backspace backspace p", "<p>x</pˇ>"),
    ] {
        assert_eq!(
            after(&editor, start, pressed, cx),
            want,
            "{start} {pressed}"
        );
    }
    // In JSX the name is the whole `Foo.Bar`.
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| document.set_language(Some(TSX), cx));
    let start = "const a = <Foo.Barˇ>x</Foo.Bar>;";
    let want = "const a = <Foo.Barzˇ>x</Foo.Barz>;";
    assert_eq!(after(&editor, start, "z", cx), want);
}

#[gpui::test]
fn linked_editing_off_and_start_linked_editing(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    set_options(&editor, |options| options.linked_editing = false, cx);
    for (start, pressed, want) in [
        ("<divˇ>x</div>", "s", "<divsˇ>x</div>"),
        ("<divˇ>x</div>", "shift-cmd-f2 s", "<divsˇ>x</divs>"),
        // Not in a name: there is nothing to link.
        ("<div>ˇx</div>", "shift-cmd-f2 s", "<div>sˇx</div>"),
    ] {
        assert_eq!(
            after(&editor, start, pressed, cx),
            want,
            "{start} {pressed}"
        );
    }
    // A click elsewhere ends it, and one back in the name does not start it again.
    after(&editor, "<divˇ>x</div>", "shift-cmd-f2", cx);
    put(&editor, "<div>xˇ</div>", cx);
    let back = after(&editor, "<divˇ>x</div>", "s", cx);
    assert_eq!(back, "<divsˇ>x</div>");
}

/// After Escape, or with the caret out of the name, what is typed goes to one place. After an
/// undo the names are linked afresh.
#[gpui::test]
fn what_ends_linked_editing(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    for (pressed, want) in [
        ("s escape t", "<divstˇ>x</divs>"),
        ("s escape t cmd-z", "<divˇ>x</div>"),
        ("s right t", "<divs>tˇx</divs>"),
        ("s cmd-z t", "<divtˇ>x</divt>"),
    ] {
        assert_eq!(
            after(&editor, "<divˇ>x</div>", pressed, cx),
            want,
            "{pressed}"
        );
    }
    // A second caret.
    put(&editor, "<divˇ>x</div>", cx);
    keys("s", cx);
    put(&editor, "<divsˇ>xˇ</divs>", cx);
    keys("t", cx);
    assert_eq!(shown(&editor, cx), "<divstˇ>xtˇ</divs>");
}

/// A caret moved in a second view of the document leaves the first view's rename alone, here
/// where only the session knows that the emptied names are a pair.
#[gpui::test]
fn another_view_does_not_end_the_session(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    let other = cx.update(|window, cx| cx.new(|cx| Editor::new(document, window, cx)));
    put(&editor, "<bˇ>x</b>", cx);
    keys("backspace", cx);
    other.update(cx, |other, cx| {
        other.set_selections(SelectionSet::cursor(3), cx)
    });
    cx.run_until_parked();
    keys("p", cx);
    assert_eq!(shown(&editor, cx), "<pˇ>x</p>");
}

#[gpui::test]
fn go_to_matching_tag(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    for (start, want) in [
        (
            "<ul>\n  <lˇi class=\"a\">one</li>\n</ul>\n",
            "<ul>\n  <li class=\"a\">one</lˇi>\n</ul>\n",
        ),
        (
            "<ul>\n  <li class=\"a\">one</liˇ>\n</ul>\n",
            "<ul>\n  <liˇ class=\"a\">one</li>\n</ul>\n",
        ),
        // In the content there is no pair: the caret stays.
        ("<li>oˇne</li>", "<li>oˇne</li>"),
        // Right after the opening `>`, with only whitespace before `</li>`: still the opening
        // tag, and the caret goes to the end of the other name.
        ("<li class=\"a\">ˇ\n</li>", "<li class=\"a\">\n</liˇ>"),
    ] {
        put(&editor, start, cx);
        run(GoToMatchingTag, cx);
        assert_eq!(shown(&editor, cx), want);
    }
}

/// A completion accepted in a name, before anything is typed there or after, goes to both names,
/// and an import may come along. So does the letter typed next, an `s` here. A snippet, which has
/// places of its own to visit, goes to its own tag only.
#[gpui::test]
fn a_completion_renames_both_names(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TSX);
    let item = |insert: &str| CompletionItem {
        label: insert.to_string().into(),
        filter_text: insert.to_string().into(),
        insert: insert.to_string().into(),
        ..Default::default()
    };
    let with_import = CompletionItem {
        additional_edits: vec![(0..0, "import \"./ui\";\n".into())],
        ..item("Group")
    };
    let snippet = CompletionItem {
        snippet: Some("Group$0".into()),
        ..item("Group")
    };
    for (start, typed, item, want) in [
        (
            "const a = <Buttˇ>x</Butt>;",
            "",
            item("Button"),
            "const a = <Buttonsˇ>x</Buttons>;",
        ),
        (
            "const a = <Butt>x</Buttˇ>;",
            "o",
            item("Button"),
            "const a = <Buttons>x</Buttonsˇ>;",
        ),
        (
            "const a = <Grˇ>x</Gr>;",
            "o",
            with_import,
            "import \"./ui\";\nconst a = <Groupsˇ>x</Groups>;",
        ),
        (
            "const a = <Grˇ>x</Gr>;",
            "o",
            snippet,
            "const a = <Groupsˇ>x</Gro>;",
        ),
    ] {
        put(&editor, start, cx);
        common::typed(typed, cx);
        let completions = editor.read_with(cx, |editor, cx| {
            let text = editor.document().read(cx).text().clone();
            let offset = editor.selections().primary().head;
            let before = text.to_string()[..offset].to_string();
            let name = before.rfind(['<', '/']).expect("a tag") + 1;
            Completions {
                items: vec![CompletionItem {
                    replace: name..offset,
                    ..item
                }],
                incomplete: false,
                text,
                offset,
            }
        });
        let listed = editor.update(cx, |editor, cx| editor.show_completions(completions, cx));
        assert!(listed, "{start}");
        frame(cx);
        run(AcceptSelectedSuggestion, cx);
        common::typed("s", cx);
        assert_eq!(shown(&editor, cx), want);
    }
}

/// As in VS Code, the names are linked as soon as the caret rests in one of them: Escape before
/// any edit unlinks them until the caret moves, and that Escape does nothing else. Where nothing
/// is linked, one Escape does its usual work, such as closing the find bar.
#[gpui::test]
fn escape_before_the_first_letter_unlinks_the_names(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    for (start, pressed, want) in [
        ("<dˇiv>x</div>", "escape s", "<dsˇiv>x</div>"),
        ("<«divˇ»>x</div>", "escape p", "<pˇ>x</div>"),
        ("<dˇiv>x</div>", "escape right s", "<disˇv>x</disv>"),
        ("<dˇiv>x</div>", "escape right left s", "<dsˇiv>x</dsiv>"),
    ] {
        assert_eq!(
            after(&editor, start, pressed, cx),
            want,
            "{start} {pressed}"
        );
    }

    type Change = fn(&mut EditorOptions);
    let on: Change = |_| {};
    let off: Change = |options| options.linked_editing = false;
    let read_only: Change = |options| options.read_only = true;
    for (start, change, linked) in [
        ("<dˇiv>x</div>", on, true),
        ("<div>xˇ</div>", on, false),
        ("<dˇiv>xˇ</div>", on, false),
        ("<dˇiv>x</div>", off, false),
        ("<dˇiv>x</div>", read_only, false),
    ] {
        put(&editor, start, cx);
        run(Find, cx);
        focus(&editor, cx);
        set_options(&editor, change, cx);
        let bar = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.is_find_open());
        assert!(bar(cx));
        keys("escape", cx);
        assert_eq!(bar(cx), linked, "{start}: the first Escape");
        keys("escape", cx);
        assert!(!bar(cx), "{start}: the second one");
        set_options(&editor, |options| *options = EditorOptions::default(), cx);
    }
}

/// The text with `[…]` around the names that are boxed and `{…}` around those that are filled.
fn drawn(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    let (boxes, fills) = editor.read_with(cx, |editor, _| {
        let fills = editor.linked_name_fills().to_vec();
        (editor.matching_tag_boxes().to_vec(), fills)
    });
    let mut text = text(editor, cx);
    let mut marks: Vec<(Range<usize>, &str, &str)> = Vec::new();
    marks.extend(boxes.into_iter().map(|range| (range, "[", "]")));
    marks.extend(fills.into_iter().map(|range| (range, "{", "}")));
    // From the end, so that a mark moves none of those still to come; a fill inside its box.
    marks.sort_by_key(|(range, open, _)| (std::cmp::Reverse(range.start), *open == "["));
    let mut placed: Vec<(usize, usize)> = Vec::new();
    for (range, open, close) in marks {
        let inner = placed.iter().filter(|(start, _)| *start == range.start);
        let end = range.end + inner.map(|(_, width)| width).sum::<usize>();
        text.insert_str(end, close);
        text.insert_str(range.start, open);
        placed.push((range.start, open.len() + close.len()));
    }
    text
}

/// Both names are boxed like brackets while the caret is in either tag, and filled, as VS Code
/// does (`editor.linkedEditingBackground`), while an edit would go to both.
#[gpui::test]
fn boxes_and_fills_by_caret_focus_and_option(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, HTML);
    type Change = fn(&mut EditorOptions);
    let on: Change = |_| {};
    let no_boxes: Change = |options| options.highlight_matching_tag = false;
    let unlinked: Change = |options| options.linked_editing = false;
    for (start, pressed, change, want) in [
        ("<dˇiv>x</div>", "", on, "<[{div}]>x</[{div}]>"),
        ("<div>x</divˇ>", "", on, "<[{div}]>x</[{div}]>"),
        ("<div>ˇxy</div>", "right", on, "<div>xy</div>"),
        // A selection is no caret in a tag.
        ("<«diˇ»v>x</div>", "", on, "<{div}>x</{div}>"),
        // In a tag but not in its name, which the next letter would not change.
        ("<div>xˇ</div>", "", on, "<[div]>x</[div]>"),
        ("<p iˇd=\"a\">x</p>", "", on, "<[p] id=\"a\">x</[p]>"),
        // Escape unlinks the names, and that shows.
        ("<dˇiv>x</div>", "escape", on, "<[div]>x</[div]>"),
        // The fill follows a rename, an emptied name included: the next letter goes there.
        ("<divˇ>x</div>", "s", on, "<[{divs}]>x</[{divs}]>"),
        ("<pˇ>x</p>", "backspace", on, "<{}>x</{}>"),
        ("<dˇiv>x</div>", "", no_boxes, "<{div}>x</{div}>"),
        ("<dˇiv>x</div>", "", unlinked, "<[div]>x</[div]>"),
        (
            "<dˇiv>x</div>",
            "shift-cmd-f2",
            unlinked,
            "<[{div}]>x</[{div}]>",
        ),
    ] {
        set_options(&editor, change, cx);
        after(&editor, start, pressed, cx);
        assert_eq!(drawn(&editor, cx), want, "{start} {pressed}");
        set_options(&editor, |options| *options = EditorOptions::default(), cx);
    }

    put(&editor, "<pˇ>x</p>", cx);
    frame(cx);
    cx.update(|window, cx| window.blur(cx));
    frame(cx);
    assert_eq!(drawn(&editor, cx), "<p>x</p>", "without the focus");

    // Another language has no tags.
    focus(&editor, cx);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| {
        document.set_language(Some(LanguageId::Rust), cx)
    });
    cx.run_until_parked();
    frame(cx);
    assert_eq!(drawn(&editor, cx), "<p>x</p>", "in Rust");
}
