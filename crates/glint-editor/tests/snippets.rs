//! Snippets in the editor view: Tab after a prefix inserts the snippet (`editor.tabCompletion`),
//! Tab and Shift+Tab then visit its tabstops through the keymap's `inSnippetMode` clauses, Escape
//! leaves it.

extern crate gpui_kit as gpui;

use glint_editor::actions::*;
use glint_editor::{KEY_CONTEXT, Snippet, Snippets};
use glint_syntax::LanguageId;
use gpui_kit::{KeyBinding, TestAppContext};

use crate::common::*;

#[gpui::test]
fn tab_expands_a_prefix_and_visits_the_tabstops(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "", Some(LanguageId::Rust));
    let next = "Editor && hasNextTabstop && inSnippetMode";
    let previous = "Editor && hasPrevTabstop && inSnippetMode";
    cx.update(|_, cx| {
        // As the keymap binds them: the snippet bindings after the plain ones.
        cx.bind_keys([
            KeyBinding::new("tab", Tab, Some(KEY_CONTEXT)),
            KeyBinding::new("shift-tab", Outdent, Some(KEY_CONTEXT)),
            KeyBinding::new("tab", NextTabstop, Some(next)),
            KeyBinding::new("shift-tab", PrevTabstop, Some(previous)),
            KeyBinding::new("escape", LeaveSnippet, Some("Editor && inSnippetMode")),
        ]);
        let mut snippets = Snippets::default();
        snippets.add(
            Some(&["rust".to_string()]),
            Snippet {
                name: "Function".into(),
                prefixes: vec!["fn".into()],
                body: "fn ${1:name}(${2:args}) {\n\t$0\n}".into(),
                description: String::new(),
                source: "test".into(),
                extension: None,
            },
        );
        glint_editor::set_snippets(snippets, cx);
    });

    // `editor.tabCompletion` off: Tab indents.
    set_options(&editor, |options| options.tab_completion = false, cx);
    put(&editor, "fnˇ", cx);
    keys("tab", cx);
    assert_eq!(shown(&editor, cx), "fn  ˇ");

    set_options(&editor, |options| options.tab_completion = true, cx);
    put(&editor, "    fnˇ", cx);
    for (pressed, want) in [
        ("tab", "    fn «name»(args) {\n        \n    }"),
        ("tab", "    fn name(«args») {\n        \n    }"),
        ("shift-tab", "    fn «name»(args) {\n        \n    }"),
        ("tab tab", "    fn name(args) {\n        ˇ\n    }"),
        // Past the last tabstop, Tab indents again.
        ("tab", "    fn name(args) {\n            ˇ\n    }"),
    ] {
        keys(pressed, cx);
        assert_eq!(shown(&editor, cx), want, "{pressed}");
    }

    // Escape ends it: the next Tab indents.
    put(&editor, "fnˇ", cx);
    keys("tab escape right tab", cx);
    assert_eq!(shown(&editor, cx), "fn name ˇ(args) {\n    \n}");
}
