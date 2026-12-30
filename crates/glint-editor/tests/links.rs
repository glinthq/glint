//! Links in code, the editor's side: the links its host gives ([`Editor::set_links`]) are
//! underlined, take the link colour and the hand while ⌘ (Ctrl off macOS) is held over them, open
//! on ⌘-click, move with the text, and are named in the hover card; a symbol the host has a
//! definition for is a link too while ⌘ is held.

extern crate gpui_kit as gpui;

use std::ops::Range;
use std::time::Duration;

use glint_editor::{Diagnostic, Editor, EditorEvent, EditorLink, Severity};
use glint_syntax::LanguageId;
use glint_text::ChangeSet;
use gpui_kit::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
};

use crate::common::{self, *};

const TS: &str =
    "import { a } from \"./foo\";\n// docs: https://tryglint.dev/x\nconst b = helper(1);\n";

fn range_of(needle: &str) -> Range<usize> {
    let start = TS.find(needle).expect(needle);
    start..start + needle.len()
}

/// The import's path (opened only with ⌘) and the address in the comment (underlined).
fn set_links(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    let link = |id, needle: &str, label: &str, underlined| EditorLink {
        range: range_of(needle),
        label: label.to_string().into(),
        underlined,
        id,
    };
    let address = "https://tryglint.dev/x";
    let links = vec![
        link(1, "./foo", "src/foo.ts", false),
        link(2, address, address, true),
    ];
    editor.update(cx, |editor, cx| {
        let version = editor.document().read(cx).version();
        editor.set_links(links, version, cx)
    });
    frame(cx);
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    let (editor, cx) = common::open(cx, TS, Some(LanguageId::TypeScript));
    set_links(&editor, cx);
    (editor, cx)
}

/// Puts the pointer on the character at `offset`.
fn point_at(
    editor: &Entity<Editor>,
    offset: usize,
    modifiers: Modifiers,
    cx: &mut VisualTestContext,
) {
    let position = over(editor, offset, cx);
    cx.simulate_mouse_move(position, None, modifiers);
    frame(cx);
}

/// The link that a click would open, for which the pointer is a hand.
fn active(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<Range<usize>> {
    editor.read_with(cx, |editor, _| {
        let link = editor.active_link();
        assert_eq!(editor.shows_hand(), link.is_some());
        link
    })
}

/// The links' ids and where they are.
fn links(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<(u64, Range<usize>)> {
    editor.read_with(cx, |editor, _| {
        let links = editor.links().iter();
        links.map(|link| (link.id, link.range.clone())).collect()
    })
}

fn insert(editor: &Entity<Editor>, at: usize, text: &str, cx: &mut VisualTestContext) {
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| {
        document.edit(ChangeSet::insert(at, text), cx)
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_modifier_makes_the_link_under_the_pointer_active(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let path = range_of("./foo");
    let command = Modifiers::command();
    for (offset, modifiers, link) in [
        (path.start + 2, command, true),
        // The quote before it opens it too.
        (path.start - 1, command, true),
        (range_of("const").start + 1, command, false),
        (path.start + 2, Modifiers::none(), false),
    ] {
        point_at(&editor, offset, modifiers, cx);
        let want = link.then(|| path.clone());
        assert_eq!(active(&editor, cx), want, "{offset} {modifiers:?}");
    }
    // ⌘ pressed and released while the pointer rests on it.
    for (modifiers, link) in [(command, true), (Modifiers::none(), false), (command, true)] {
        cx.simulate_modifiers_change(modifiers);
        assert_eq!(active(&editor, cx).is_some(), link, "{modifiers:?}");
    }
    // What takes it away while ⌘ is held.
    type Act = fn(&Entity<Editor>, &mut VisualTestContext);
    let ends: [(&str, Act); 4] = [
        ("another key", |_, cx| cx.simulate_keystrokes("cmd-k")),
        ("a scroll", |editor, cx| {
            let position = over(editor, 20, cx);
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers: Modifiers::command(),
                ..Default::default()
            });
        }),
        ("an edit", |editor, cx| insert(editor, TS.len(), "x", cx)),
        ("the focus lost", |_, cx| {
            cx.update(|window, cx| window.blur(cx));
            cx.run_until_parked();
        }),
    ];
    for (name, end) in ends {
        point_at(&editor, path.start + 2, command, cx);
        assert_eq!(active(&editor, cx), Some(path.clone()), "before {name}");
        end(&editor, cx);
        assert_eq!(active(&editor, cx), None, "{name}");
    }
}

#[gpui::test]
fn document_links_underlined_imports_only_with_cmd(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let address = range_of("https://tryglint.dev/x");
    let path = range_of("./foo");
    let underlines =
        |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.link_underlines());
    assert_eq!(underlines(cx), [(address.clone(), false)]);
    point_at(&editor, path.start + 2, Modifiers::command(), cx);
    assert_eq!(underlines(cx), [(path.clone(), true), (address, false)]);
    // `editor.links` off: no links at all.
    set_options(&editor, |options| options.links = false, cx);
    set_links(&editor, cx);
    point_at(&editor, path.start + 2, Modifiers::command(), cx);
    assert_eq!(underlines(cx), []);
    assert_eq!(links(&editor, cx), []);
}

#[gpui::test]
fn cmd_click_follows_the_link(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let events = events(&editor, cx);
    // Text that is no link: the host looks for a definition.
    let helper = range_of("helper").start + 1;
    for (offset, want) in [
        (
            range_of("./foo").start + 1,
            EditorEvent::FollowLink { id: 1 },
        ),
        (helper, EditorEvent::CmdClick { offset: helper }),
    ] {
        put(&editor, &format!("ˇ{TS}"), cx);
        set_links(&editor, cx);
        point_at(&editor, offset, Modifiers::command(), cx);
        let position = over(&editor, offset, cx);
        events.borrow_mut().clear();
        cx.simulate_click(position, Modifiers::command());
        let clicks = events.borrow().clone().into_iter();
        let clicks: Vec<_> = clicks
            .filter(|event| {
                matches!(
                    event,
                    EditorEvent::FollowLink { .. }
                        | EditorEvent::CmdClick { .. }
                        | EditorEvent::SelectionsChanged
                )
            })
            .collect();
        assert_eq!(clicks, [want], "and the caret stays");
    }
}

/// Links move with the text around them. Typing in one, or at its edge what continues it, takes
/// it away until the host finds it again.
#[gpui::test]
fn what_an_edit_does_to_links(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let (path, address) = (range_of("./foo"), range_of("https://tryglint.dev/x"));
    for (at, text, stays) in [
        (0, "// x\n", true),
        (path.start + 2, "o", false),
        // `../foo` and `./foox`.
        (path.start, ".", false),
        (path.start, " ", true),
        (path.end, "x", false),
        (path.end, " ", true),
    ] {
        put(&editor, TS, cx);
        set_links(&editor, cx);
        insert(&editor, at, text, cx);
        let moved = |range: &Range<usize>| {
            let by = if at <= range.start { text.len() } else { 0 };
            range.start + by..range.end + by
        };
        let mut want = vec![(2, moved(&address))];
        if stays {
            want.insert(0, (1, moved(&path)));
        }
        assert_eq!(links(&editor, cx), want, "{text:?} at {at}");
    }
}

#[gpui::test]
fn the_modifier_is_the_platforms(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let link = range_of("./foo").start + 2;
    let (command, control) = (Modifiers::command(), Modifiers::control());
    for (platform, other, own, hint) in [
        (
            glint_theme::Platform::Windows,
            command,
            control,
            "Follow link (Ctrl + click)",
        ),
        (
            glint_theme::Platform::Linux,
            command,
            control,
            "Follow link (Ctrl + click)",
        ),
        (
            glint_theme::Platform::Mac,
            control,
            command,
            "Follow link (⌘ + click)",
        ),
    ] {
        cx.update(|_, cx| glint_theme::set_platform(platform, cx));
        frame(cx);
        for (modifiers, opens) in [(other, false), (own, true)] {
            point_at(&editor, link, modifiers, cx);
            assert_eq!(active(&editor, cx).is_some(), opens, "{platform:?}");
        }
        editor.update(cx, |editor, cx| editor.hover_at(link, cx));
        let line = editor.read_with(cx, |editor, _| editor.hover_link());
        assert_eq!(line, Some(("src/foo.ts".into(), hint.into())));
    }
}

/// The card says what the link opens, after a problem and the server's text there. It is about
/// the whole link: it stays while the pointer moves along it, and the host is asked once.
#[gpui::test]
fn the_card_names_the_target_and_stays_along_the_link(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let events = events(&editor, cx);
    let path = range_of("./foo");
    // The pointer rests 300 ms first.
    point_at(&editor, path.start, Modifiers::none(), cx);
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |editor, _| editor.hover_card_shown()));
    for offset in [path.start, path.start + 3] {
        point_at(&editor, offset, Modifiers::none(), cx);
        cx.executor().advance_clock(Duration::from_millis(350));
        cx.run_until_parked();
        frame(cx);
        editor.read_with(cx, |editor, _| {
            assert!(editor.hover_card_shown());
            assert_eq!(editor.hover_parts(), ["link"]);
        });
        let asked = events.borrow().clone().into_iter();
        let asked = asked.filter(|event| matches!(event, EditorEvent::HoverRequested { .. }));
        assert_eq!(asked.count(), 1);
    }
    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, cx| {
        let missing = Diagnostic::new(path.clone(), Severity::Error, "Cannot find module");
        document.set_diagnostics(vec![missing], cx)
    });
    editor.update(cx, |editor, cx| {
        editor.hide_hover(cx);
        editor.hover_at(path.start + 2, cx);
        editor.show_hover(path.start, None, "module \"./foo\"".into(), cx);
    });
    let parts = editor.read_with(cx, |editor, _| editor.hover_parts());
    assert_eq!(parts, ["problems", "markdown", "link"]);
}

#[gpui::test]
fn symbol_links_ask_once_per_word(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx);
    let events = events(&editor, cx);
    let helper = range_of("helper");
    let b = range_of("b =").start;
    let asked = || {
        let events = events.borrow().clone().into_iter();
        let asked = events.filter_map(|event| match event {
            EditorEvent::DefinitionLinkRequested { offset } => Some(offset),
            _ => None,
        });
        asked.collect::<Vec<_>>()
    };
    let answer = |range: Range<usize>, cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| {
            editor.show_symbol_link(range.start, range, cx)
        });
        active(&editor, cx)
    };
    for at in [1, 3, 4] {
        point_at(&editor, helper.start + at, Modifiers::command(), cx);
    }
    assert_eq!(asked(), [helper.start]);
    assert_eq!(answer(helper.clone(), cx), Some(helper.clone()));
    // On another word: asked again, and an answer about the first comes too late.
    point_at(&editor, b, Modifiers::command(), cx);
    assert_eq!(asked(), [helper.start, b]);
    assert_eq!(active(&editor, cx), None);
    assert_eq!(answer(helper, cx), None);
    // So does one after ⌘ was released.
    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(answer(b..b + 1, cx), None);
}
