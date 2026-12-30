//! The completion list and the hover card, driven as a person would.

extern crate gpui_kit as gpui;

use std::ops::Range;
use std::sync::{Arc, Mutex};

use glint_editor::actions::*;
use glint_editor::{CompletionItem, Completions, Diagnostic, Editor, EditorEvent, Severity};
use glint_text::Rope;
use gpui_kit::http_client::{FakeHttpClient, Response};
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px};

use crate::common::*;

fn item(label: &str, replace: Range<usize>) -> CompletionItem {
    CompletionItem {
        label: label.to_string().into(),
        filter_text: label.to_string().into(),
        sort_text: label.to_string().into(),
        insert: label.to_string().into(),
        replace,
        ..Default::default()
    }
}

/// The document's text now, as a server is asked about it.
fn asked_about(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Rope {
    editor.read_with(cx, |editor, cx| editor.document().read(cx).text().clone())
}

/// A server's answer about `text` with the caret at `offset`, which is not all it has; whether the
/// list takes it. No frame is drawn by hand: the list asks for its own.
fn answer(
    editor: &Entity<Editor>,
    items: Vec<CompletionItem>,
    (text, offset): (Rope, usize),
    cx: &mut VisualTestContext,
) -> bool {
    let completions = Completions {
        items,
        incomplete: true,
        text,
        offset,
    };
    editor.update(cx, |editor, cx| {
        let taken = editor.show_completions(completions, cx);
        // What makes the host ask again as more is typed.
        assert_eq!(editor.completion_incomplete(), taken);
        taken
    })
}

/// Shows the list for the text as it is now, at the caret.
fn show(editor: &Entity<Editor>, items: Vec<CompletionItem>, cx: &mut VisualTestContext) {
    let text = asked_about(editor, cx);
    let offset = editor.read_with(cx, |editor, _| editor.selections().primary().head);
    assert!(answer(editor, items, (text, offset), cx));
}

/// The rows of the list and which is selected; nothing when it is closed.
fn list(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<(String, usize)> {
    editor.read_with(cx, |editor, _| {
        let (labels, selected) = editor.completion_labels()?;
        Some((labels.join(" "), selected))
    })
}

#[gpui::test]
fn accepting_a_completion(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "v.ˇ\nw;", None);
    let events = events(&editor, cx);

    // Typing narrows the list and Enter takes the item.
    typed("p", cx);
    let heard = |event: EditorEvent| events.borrow().contains(&event);
    assert!(heard(EditorEvent::Typed { text: "p".into() }));
    let items = ["push", "pop", "len", "as_ptr"].map(|label| item(label, 2..3));
    show(&editor, items.to_vec(), cx);
    // `as_ptr` matches where its second word starts, below the prefixes.
    assert_eq!(list(&editor, cx), Some(("pop push as_ptr".into(), 0)));
    assert!(heard(EditorEvent::CompletionSelected { index: 1 }));
    typed("u", cx);
    assert_eq!(list(&editor, cx), Some(("push".into(), 0)));
    keys("enter", cx);
    assert_eq!(shown(&editor, cx), "v.pushˇ\nw;");
    assert_eq!(list(&editor, cx), None);
    assert!(heard(EditorEvent::CompletionAccepted { index: 0 }));
    keys("cmd-z", cx);
    assert_eq!(text(&editor, cx), "v.pu\nw;", "back to what was typed");

    // A snippet, to its first tabstop. It is two changes, the word goes and the snippet comes, and
    // a fold below keeps its rows through both.
    put(&editor, "v.pˇ;\n\nfn f() {\n    1;\n}", cx);
    editor.update(cx, |editor, cx| editor.fold_rows(2, 4, cx));
    let snippet = CompletionItem {
        insert: "push(value)".into(),
        snippet: Some("push(${1:value})$0".into()),
        ..item("push", 2..3)
    };
    show(&editor, vec![snippet], cx);
    keys("enter", cx);
    assert_eq!(
        shown(&editor, cx),
        "v.push(«value»);\n\nfn f() {\n    1;\n}"
    );
    let folded = editor.read_with(cx, |editor, _| editor.folded_rows());
    assert_eq!(folded, [(2, 4)]);
    run(NextTabstop, cx);
    assert_eq!(shown(&editor, cx), "v.push(value)ˇ;\n\nfn f() {\n    1;\n}");

    // With an import and a caret of its own: one edit.
    put(&editor, "haˇ;", cx);
    let with_import = CompletionItem {
        insert: "hash_map()".into(),
        cursor: Some(9),
        additional_edits: vec![(0..0, "use std;\n".into())],
        ..item("hash_map", 0..2)
    };
    show(&editor, vec![with_import], cx);
    keys("enter", cx);
    assert_eq!(shown(&editor, cx), "use std;\nhash_map(ˇ);");
    keys("cmd-z", cx);
    assert_eq!(text(&editor, cx), "ha;");

    // An answer that comes after more was typed replaces all of it.
    put(&editor, "v.pˇ;", cx);
    let asked = (asked_about(&editor, cx), 3);
    typed("us", cx);
    let push = || vec![item("push", 2..3)];
    assert!(answer(&editor, push(), asked.clone(), cx));
    keys("enter", cx);
    assert_eq!(shown(&editor, cx), "v.pushˇ;");
    // After an edit somewhere else it is not taken.
    put(&editor, "ˇv.p;", cx);
    typed("x", cx);
    assert!(!answer(&editor, push(), asked.clone(), cx));
    // Nor with a second caret, which would not get the item, or with text selected.
    for marked in ["v.pˇ;ˇ", "v.«p»;"] {
        put(&editor, marked, cx);
        assert!(!answer(&editor, push(), asked.clone(), cx), "{marked}");
    }
}

#[gpui::test]
fn keys_in_the_list_and_what_closes_it(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "v.ˇ;", None);
    let three = || {
        ["alpha", "beta", "gamma"]
            .map(|label| item(label, 2..2))
            .to_vec()
    };
    show(&editor, three(), cx);
    for (pressed, selected) in [("down down", 2), ("down", 0), ("up", 2)] {
        keys(pressed, cx);
        assert_eq!(
            list(&editor, cx).map(|(_, selected)| selected),
            Some(selected)
        );
        assert_eq!(shown(&editor, cx), "v.ˇ;", "the caret stays");
    }
    keys("tab", cx);
    assert_eq!(shown(&editor, cx), "v.gammaˇ;");

    // Escape, a caret that leaves the word and a character that ends it close the list; Up is the
    // text's again.
    for (start, kept, closing, want) in [
        ("v.ˇ;", "", "escape", "ˇv.;"),
        ("v.leˇ;", "backspace backspace", "backspace", "ˇv;"),
        ("v.leˇ;", "", "(", "ˇv.le();"),
    ] {
        put(&editor, start, cx);
        let word = 2..start.find('ˇ').expect("the caret");
        show(&editor, vec![item("len", word)], cx);
        for key in kept.split_whitespace() {
            keys(key, cx);
        }
        assert!(list(&editor, cx).is_some(), "{start}: still in the word");
        keys(&format!("{closing} up"), cx);
        assert_eq!(list(&editor, cx), None, "{start}: {closing}");
        assert_eq!(shown(&editor, cx), want);
    }

    // What asks for the list and the definition.
    put(&editor, "v.lˇen;", cx);
    let events = events(&editor, cx);
    run(TriggerSuggest, cx);
    run(RevealDefinition, cx);
    let definition = EditorEvent::DefinitionRequested { offset: 3 };
    assert_eq!(
        *events.borrow(),
        [EditorEvent::CompletionRequested, definition]
    );
}

/// A language server's text, in the documentation under the list and in the hover card, asks the
/// network for no picture. One in it is a link that opens the browser.
#[gpui::test]
fn a_servers_text_fetches_no_picture(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "v.ˇ;", None);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let client = FakeHttpClient::create(move |request| {
        log.lock().expect("the log").push(request.uri().to_string());
        let missing = Response::builder().status(404).body(Default::default());
        std::future::ready(missing.map_err(Into::into))
    });
    cx.update(|_, cx| cx.set_http_client(client));

    let picture = |name: &str| {
        format!(
            "![How it grows](https://pictures.example/{name}.png)\n\n\
             <img src=\"http://pictures.example/tag.png\" alt=\"a tag\">"
        )
    };
    for card in ["glint-completion-docs", "glint-hover"] {
        if card == "glint-hover" {
            keys("escape", cx);
            editor.update(cx, |editor, cx| {
                editor.hover_at(0, cx);
                editor.show_hover(0, Some(0..1), picture(card).into(), cx);
            });
        } else {
            let documented = CompletionItem {
                documentation: Some(picture(card).into()),
                ..item("push", 2..2)
            };
            show(&editor, vec![documented], cx);
        }
        for _ in 0..3 {
            cx.run_until_parked();
            frame(cx);
        }
        let bounds = cx.debug_bounds(card).expect("the card is drawn");
        let opened = format!("https://pictures.example/{card}.png");
        assert_ne!(cx.opened_url(), Some(opened.clone()), "by itself");
        // On its first word.
        cx.simulate_click(bounds.origin + point(px(18.), px(18.)), Modifiers::none());
        assert_eq!(cx.opened_url(), Some(opened));
    }
    assert_eq!(*asked.lock().expect("the log"), Vec::<String>::new());
}

#[gpui::test]
fn the_hover_card_shows_problems_and_the_hosts_answer(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "Vec::new()ˇ", None);
    let events = events(&editor, cx);
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| {
        let unused = Diagnostic::new(5..8, Severity::Warning, "unused");
        document.set_diagnostics(vec![unused], cx)
    });
    let card = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            editor.hover_markdown().map(|text| text.unwrap_or_default())
        })
    };
    let hover = |cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| editor.hover_at(6, cx));
        frame(cx);
    };
    hover(cx);
    assert_eq!(
        *events.borrow(),
        [EditorEvent::HoverRequested { offset: 5 }]
    );
    assert_eq!(card(cx).as_deref(), Some(""), "open, with the problem");
    // The answer about this word is shown, one about another is not.
    for (offset, answer) in [(5, "fn new()"), (0, "struct Vec")] {
        editor.update(cx, |editor, cx| {
            editor.show_hover(offset, None, answer.into(), cx)
        });
        assert_eq!(card(cx).as_deref(), Some("fn new()"));
    }
    // Escape closes it, and so does typing.
    keys("escape", cx);
    assert_eq!(card(cx), None);
    hover(cx);
    typed("x", cx);
    assert_eq!(card(cx), None);
}
