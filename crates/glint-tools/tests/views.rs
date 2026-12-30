//! Structure, Problems and Welcome views: keyboard navigation and the
//! events they emit.

extern crate gpui_kit as gpui;

use crate::common;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use common::*;
use glint_syntax::{LanguageId, Rope, SyntaxTree};
use glint_tools::TextPosition;
use glint_tools::problems::{Diagnostic, ProblemsEvent, ProblemsTool, Severity};
use glint_tools::structure::{StructureEvent, StructureTool};
use glint_tools::test_support::ELEMENT_RS_NEW;
use glint_tools::welcome::{RecentWorkspace, WelcomeEvent, WelcomeView};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, VisualTestContext};

/// ↵ reveals the symbol the caret is in, ↑ goes to the one before it, ← folds what is inside
/// one, and typing narrows the outline to what fits with what it stands in.
#[gpui_kit::test]
fn structure_follows_the_caret_filters_and_reveals(cx: &mut TestAppContext) {
    let caret = ELEMENT_RS_NEW.find("let glide").expect("caret");
    let (window, view) = open(cx, move |window, cx| {
        let rope = Rope::from_str(ELEMENT_RS_NEW);
        let tree = SyntaxTree::parse(LanguageId::Rust, &rope).expect("parse");
        let mut tool = StructureTool::new(window, cx);
        tool.set_outline(tree.outline(&rope), Some(caret..caret), cx);
        tool
    });
    let events = record::<_, StructureEvent>(cx, &view);
    let names = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).visible_names());
    assert_eq!(
        names(cx),
        [
            "EditorElement",
            "  style",
            "  animation",
            "impl EditorElement",
            "  new",
            "  visible_rows",
            "  paint_carets",
            "  gutter_width",
        ]
    );
    let active = cx.update(|cx| view.read(cx).active_symbol().map(|s| s.name.clone()));
    assert_eq!(active.as_deref(), Some("paint_carets"));

    for key in ["enter", "up", "enter"] {
        press(cx, window, key);
    }
    let revealed: Vec<String> = events
        .borrow()
        .iter()
        .map(|StructureEvent::RevealRange { name_range, .. }| {
            ELEMENT_RS_NEW[name_range.clone()].to_string()
        })
        .collect();
    assert_eq!(revealed, ["paint_carets", "visible_rows"]);

    for key in ["home", "down", "down", "down", "left"] {
        press(cx, window, key);
    }
    let folded = [
        "EditorElement",
        "  style",
        "  animation",
        "impl EditorElement",
    ];
    assert_eq!(names(cx), folded);

    for key in ["r", "o", "w", "s"] {
        press(cx, window, key);
    }
    assert_eq!(names(cx), ["impl EditorElement", "  visible_rows"]);
    // Esc clears the filter first.
    press(cx, window, "escape");
    assert_eq!(names(cx), folded);
}

/// Files with errors come first; in a file the severity counts, then the line. ↵ opens the
/// place of the chosen problem, which stays chosen when the language server says another above
/// it. A severity can be hidden.
#[gpui_kit::test]
fn problems_group_by_file_and_open_on_enter(cx: &mut TestAppContext) {
    let problem = |path: &str, line: u32, severity: Severity, message: &str| Diagnostic {
        path: PathBuf::from("/p").join(path),
        range: TextPosition::new(line, 2)..TextPosition::new(line, 6),
        severity,
        message: message.to_string(),
        source: Some("rustc".into()),
        code: None,
    };
    let mut problems = vec![
        problem("b.rs", 9, Severity::Warning, "unused b"),
        problem("a.rs", 4, Severity::Warning, "unused a"),
        problem("b.rs", 2, Severity::Error, "mismatched types"),
        problem("a.rs", 1, Severity::Hint, "consider"),
    ];
    let first = problems.clone();
    let (window, view) = open(cx, |window, cx| {
        let mut tool = ProblemsTool::new(window, cx);
        tool.set_root(Some(PathBuf::from("/p")), cx);
        tool.set_diagnostics(first, cx);
        tool
    });
    let events = record::<_, ProblemsEvent>(cx, &view);
    let rows = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).visible_rows());
    // A file's row is its path as the system writes it (`/p\b.rs` on Windows).
    let file = |name: &str| PathBuf::from("/p").join(name).display().to_string();
    let (a, b) = (file("a.rs"), file("b.rs"));
    let (a, b) = (a.as_str(), b.as_str());
    #[rustfmt::skip]
    assert_eq!(rows(cx), [b, "  mismatched types", "  unused b", a, "  unused a", "  consider"]);
    assert_eq!(cx.update(|cx| view.read(cx).count(Severity::Warning)), 2);

    for key in ["down", "down", "enter"] {
        press(cx, window, key);
    }
    let opened = ProblemsEvent::OpenAt {
        path: PathBuf::from("/p/b.rs"),
        range: TextPosition::new(2, 2)..TextPosition::new(2, 6),
        preview: false,
    };
    assert_eq!(*events.borrow(), [opened]);

    problems.push(problem("b.rs", 0, Severity::Error, "unresolved import"));
    view.update(cx, |tool, cx| tool.set_diagnostics(problems, cx));
    let chosen = cx.update(|cx| view.read(cx).selected_message());
    assert_eq!(chosen.as_deref(), Some("mismatched types"));

    view.update(cx, |tool, cx| {
        tool.set_severity_visible(Severity::Warning, false, cx)
    });
    #[rustfmt::skip]
    assert_eq!(rows(cx), [b, "  unresolved import", "  mismatched types", a, "  consider"]);
}

/// ↓ goes from the actions to the recent projects, the newest first, and ↵ opens the one
/// chosen, also after the list got shorter. An action that is not built yet is tagged "Soon"
/// and can still be chosen: its command says that it is not available.
#[gpui_kit::test]
fn welcome_keyboard_opens_actions_and_recent(cx: &mut TestAppContext) {
    let now = SystemTime::now();
    let recent = |name: &str, days: u64| RecentWorkspace {
        name: name.into(),
        path: PathBuf::from("/w").join(name),
        branch: None,
        last_opened: now - Duration::from_secs(86400 * days),
    };
    let projects = vec![recent("old", 3), recent("ide", 0), recent("site", 1)];
    let (window, view) = open(cx, move |window, cx| {
        let mut welcome = WelcomeView::new(window, cx);
        welcome.set_available(&WelcomeEvent::CloneRepository, false, cx);
        welcome.set_recent(projects, cx);
        welcome
    });
    let mut drawn = VisualTestContext::from_window(window, cx);
    let tag = drawn.debug_bounds("soon-tag").expect("a tag");
    let row = drawn.update(|window, _| window.find(("welcome-action", 1_usize)).bounds());
    assert!(row.contains(&tag.center()), "{tag:?} in {row:?}");

    let events = record::<_, WelcomeEvent>(cx, &view);
    let chosen = |downs: usize, cx: &mut TestAppContext| {
        for _ in 0..downs {
            press(cx, window, "down");
        }
        press(cx, window, "enter");
        events.borrow_mut().pop()
    };
    let open = |name: &str| {
        Some(WelcomeEvent::OpenRecent {
            path: PathBuf::from("/w").join(name),
        })
    };
    assert_eq!(chosen(0, cx), Some(WelcomeEvent::OpenFolder));
    assert_eq!(chosen(1, cx), Some(WelcomeEvent::CloneRepository));
    assert_eq!(chosen(3, cx), open("ide"));
    assert_eq!(chosen(2, cx), open("old"));
    view.update(cx, |view, cx| view.set_recent(vec![recent("only", 9)], cx));
    assert_eq!(chosen(0, cx), open("only"));
}
