//! The Search tool in a window of its own, on a folder of its own: the list of matches, the
//! toggles and keys, and Replace All.

extern crate gpui_kit as gpui;

use crate::common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use common::*;
use glint_project::{ProjectOptions, SearchQuery};
use glint_tools::TextPosition;
use glint_tools::search::{SearchTool, SearchToolEvent, replace_in_files};
use glint_tools::test_support::{TempDir, write};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, TestAppContext, VisualTestContext,
    px, size,
};

const CARET: &str = "/// Caret glide.\npub struct Caret;\nimpl Caret {}\n";
const LIB: &str = "mod caret;\npub use caret::Caret;\n";

struct Fixture {
    dir: TempDir,
    window: AnyWindowHandle,
    tool: Entity<SearchTool>,
    events: Rc<RefCell<Vec<SearchToolEvent>>>,
}

impl Fixture {
    /// Two files that name a caret, one that does not, and `needles` files with a needle each.
    fn open(cx: &mut TestAppContext, needles: usize) -> Self {
        let dir = TempDir::new("search").expect("temp dir");
        for (path, text) in [
            ("src/caret.rs", CARET),
            ("src/lib.rs", LIB),
            ("README.md", "No match here.\n"),
        ] {
            write(dir.path(), path, text).expect("a file");
        }
        for n in 0..needles {
            let path = format!("hay/{n:03}.txt");
            write(dir.path(), &path, "a needle\n").expect("a file");
        }
        let root = dir.path().to_path_buf();
        let (window, tool) = open(cx, move |window, cx| {
            let mut tool = SearchTool::new(window, cx);
            tool.set_root(Some(root), ProjectOptions::default(), cx);
            tool
        });
        let events = record(cx, &tool);
        Self {
            dir,
            window,
            tool,
            events,
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn text(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).expect("a file")
    }

    /// Asks for `query` and does not wait for what it finds.
    fn ask(&self, cx: &mut TestAppContext, query: &str) {
        with_window(cx, self.window, &self.tool, |tool, window, cx| {
            tool.set_query(query, window, cx)
        });
    }

    fn search(&self, cx: &mut TestAppContext, query: &str) {
        self.ask(cx, query);
        settle(cx, self.window);
    }

    fn press(&self, cx: &mut TestAppContext, keys: &str) {
        for key in keys.split(' ') {
            press(cx, self.window, key);
            settle(cx, self.window);
        }
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window, |_, window, cx| window.click(id, cx))
            .expect("window");
        settle(cx, self.window);
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&SearchTool, &App) -> R) -> R {
        cx.update(|cx| f(self.tool.read(cx), cx))
    }

    /// The files of the list, top to bottom.
    fn files(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.read(cx, |tool, _| {
            let files = tool.results().iter();
            files.map(|file| slashed(&file.path)).collect()
        })
    }

    fn matches(&self, cx: &mut TestAppContext) -> usize {
        self.read(cx, |tool, _| tool.match_count())
    }

    /// What the tool said since this was last asked.
    fn events(&self) -> Vec<SearchToolEvent> {
        self.events.take()
    }
}

/// Matches are listed by file as they come, and Stop ends a search. The toggles and their keys
/// search again; a pattern that cannot be read says so. ↓ and ↵ open a match for good, a click
/// previews it, ← goes to its file and folds it.
#[gpui_kit::test]
fn a_query_lists_matches_follows_its_toggles_and_opens_one(cx: &mut TestAppContext) {
    // More files than the list takes at once.
    let f = Fixture::open(cx, 600);
    f.ask(cx, "needle");
    assert!(f.read(cx, |tool, _| tool.is_running()));
    press(cx, f.window, "cmd-.");
    let stopped =
        |cx: &mut TestAppContext| f.read(cx, |tool, _| tool.summary().expect("the end").cancelled);
    assert!(!f.read(cx, |tool, _| tool.is_running()));
    settle(cx, f.window);
    assert!(stopped(cx));
    assert!(f.files(cx).len() < 600);
    f.search(cx, "needle");
    assert!(!stopped(cx));
    assert!(!f.read(cx, |tool, _| tool.is_running()));
    let files = f.files(cx);
    assert_eq!((files.len(), f.matches(cx)), (600, 600));
    assert!(files.is_sorted());

    let both = ["src/caret.rs", "src/lib.rs"];
    let found = |cx: &mut TestAppContext| (f.files(cx), f.matches(cx));
    let expected = |files: &[&str], matches| {
        let files: Vec<_> = files.iter().map(|file| (*file).to_owned()).collect();
        (files, matches)
    };
    f.search(cx, "caret");
    assert_eq!(found(cx), expected(&both, 6));
    f.click(cx, "search-case");
    assert_eq!(found(cx), expected(&both[1..], 2));
    f.search(cx, "car");
    assert_eq!(found(cx), expected(&both[1..], 2));
    f.click(cx, "search-word");
    assert_eq!(found(cx), expected(&[], 0), "no such word");
    f.click(cx, "search-word");
    f.press(cx, "alt-cmd-r");
    f.search(cx, "C[a-z]+t");
    assert_eq!(found(cx), expected(&both, 4));
    f.search(cx, "car(et");
    let error = |cx: &mut TestAppContext| f.read(cx, |tool, _| tool.error().is_some());
    assert!(error(cx));
    f.press(cx, "alt-cmd-r");
    assert!(!error(cx), "it is no pattern now");

    f.search(cx, "pub struct");
    let opened = |preview| SearchToolEvent::OpenAt {
        path: f.path("src/caret.rs"),
        range: TextPosition::new(1, 0)..TextPosition::new(1, 10),
        preview,
    };
    // The file, then its match.
    f.press(cx, "down down enter");
    assert_eq!(f.events(), [opened(false)]);
    f.click(cx, ("search-row", 1_usize));
    assert_eq!(f.events(), [opened(true)]);
    let folded = |cx: &mut TestAppContext| f.read(cx, |tool, _| tool.results()[0].collapsed);
    f.press(cx, "left");
    assert!(!folded(cx));
    f.press(cx, "left");
    assert!(folded(cx));
}

/// Replace All asks, then rewrites the files and searches again. A file with unsaved text is
/// left alone, and the tool says so.
#[gpui_kit::test]
fn replace_all_rewrites_files_after_confirmation(cx: &mut TestAppContext) {
    let f = Fixture::open(cx, 0);
    let saved = "use demo::Caret;\n";
    write(f.dir.path(), "src/main.rs", saved).expect("a file");
    let unsaved = "use demo::Caret; // and more\n";
    let buffers = [(f.path("src/main.rs"), unsaved.into())];
    f.tool
        .update(cx, |tool, _| tool.set_buffers(buffers.into()));
    f.click(cx, "search-case");
    f.search(cx, "Caret");
    assert_eq!(f.matches(cx), 5);
    with_window(cx, f.window, &f.tool, |tool, window, cx| {
        tool.set_replacement("Cursor", window, cx)
    });
    f.press(cx, "alt-cmd-enter escape alt-cmd-enter");
    assert_eq!(f.text("src/lib.rs"), LIB, "not before the answer");
    f.click(cx, "glint-confirm-ok");
    assert_eq!(f.text("src/lib.rs"), "mod caret;\npub use caret::Cursor;\n");
    assert_eq!(
        f.text("src/caret.rs"),
        "/// Cursor glide.\npub struct Cursor;\nimpl Cursor {}\n"
    );
    assert_eq!(f.text("src/main.rs"), saved);
    let replaced = SearchToolEvent::FilesReplaced {
        paths: vec![f.path("src/caret.rs"), f.path("src/lib.rs")],
        replacements: 4,
    };
    let main = PathBuf::from("src").join("main.rs");
    let message = format!(
        "Not replaced in {} (unsaved changes; save first)",
        main.display()
    );
    assert_eq!(f.events(), [replaced, SearchToolEvent::Error { message }]);
    assert_eq!(f.files(cx), ["src/main.rs"], "searched again");
}

/// `$1` is what the pattern caught, in a regular expression only. A file that is gone is
/// reported and the others are rewritten.
#[test]
fn regex_replacement_expands_captures() {
    let dir = TempDir::new("search-replace").expect("temp dir");
    let files = ["a.rs", "gone.rs", "b.rs"].map(|name| dir.path().join(name));
    let text = |ix: usize| std::fs::read_to_string(&files[ix]).expect("a file");
    write(dir.path(), "a.rs", "let a = foo(1);\nlet b = foo(22);\n").expect("a file");
    write(dir.path(), "b.rs", "foo(3)\n").expect("a file");
    let mut query = SearchQuery::new(r"foo\((\d+)\)");
    query.regex = true;
    let report = replace_in_files(&query, "bar($1, 0)", &files).expect("replaced");
    assert_eq!(report.paths, [files[0].clone(), files[2].clone()]);
    assert_eq!((report.replacements, report.failures.len()), (3, 1));
    assert_eq!(text(0), "let a = bar(1, 0);\nlet b = bar(22, 0);\n");
    assert_eq!(text(2), "bar(3, 0)\n");

    replace_in_files(&SearchQuery::new("bar"), "$1", &files).expect("replaced");
    assert_eq!(text(2), "$1(3, 0)\n");
}

/// A result reached through a link: the link stays one, and the file it leads to is rewritten.
#[cfg(unix)]
#[test]
fn replace_all_keeps_links() {
    let dir = TempDir::new("search-replace-link").expect("temp dir");
    write(dir.path(), "shared/real.txt", "hello world\n").expect("write");
    let real = dir.path().join("shared/real.txt");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&real, &link).expect("a link");
    let query = SearchQuery::new("hello");
    let report = replace_in_files(&query, "bye", std::slice::from_ref(&link)).expect("replace");
    assert_eq!(report.replacements, 1);
    assert_eq!(std::fs::read_link(&link).expect("still a link"), real);
    let text = std::fs::read_to_string(&real).expect("read");
    assert_eq!(text, "bye world\n");
}

/// At the panel's 200px no result and no file name runs past its edge: each ends in "…" inside it.
#[gpui_kit::test]
fn results_fit_a_narrow_panel(cx: &mut TestAppContext) {
    let f = Fixture::open(cx, 0);
    f.search(cx, "caret");
    let window = VisualTestContext::from_window(f.window, cx);
    window.simulate_resize(size(px(200.), px(900.)));
    settle(cx, f.window);
    settle(cx, f.window);
    let mut window = VisualTestContext::from_window(f.window, cx);
    for selector in ["search-file-name", "search-line"] {
        let bounds = window.debug_bounds(selector).expect(selector);
        assert!(bounds.right() <= px(200.), "{selector}: {bounds:?}");
    }
}
