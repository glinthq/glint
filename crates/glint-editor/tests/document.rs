//! `Document` loading, saving, reloading and conflicts against real files in temp dirs.

extern crate gpui_kit as gpui;

use glint_platform::temp;

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use glint_editor::encoding::Encoding;
use glint_editor::{Document, DocumentEvent, GutterHunk, HunkKind, LoadState, SaveOptions};
use glint_syntax::LanguageId;
use glint_text::{ChangeSet, IndentStyle, LineEnding};
use gpui_kit::{AppContext as _, Context, Entity, Task, TestAppContext};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A fresh directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = temp::run_dir(&format!(
            "glint-editor-doc-{}",
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).expect("write");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

type Events = Rc<RefCell<Vec<String>>>;

fn open(cx: &mut TestAppContext, path: &Path) -> (Entity<Document>, Events) {
    let path = path.to_path_buf();
    let doc = cx.update(|cx| cx.new(|cx| Document::open(path, cx)));
    let events: Events = Rc::default();
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&doc, move |_, e: &DocumentEvent, _| {
            let name = match e {
                DocumentEvent::Edited { .. } => "Edited".to_string(),
                other => format!("{other:?}"),
            };
            sink.borrow_mut().push(name);
        })
        .detach();
    });
    cx.run_until_parked();
    (doc, events)
}

fn saw(events: &Events, name: &str) -> bool {
    events.borrow().iter().any(|e| e.starts_with(name))
}

/// Lets a save finish; what it says.
fn finish(save: Task<io::Result<()>>, cx: &mut TestAppContext) -> io::Result<()> {
    cx.run_until_parked();
    cx.foreground_executor().block_test(save)
}

/// A text file opens with its language, highlighted and clean. One that is not UTF-8 is shown
/// but not edited or saved, since that would lose bytes. What can't be read leaves the document
/// empty and says so, until a reload finds the file there.
#[gpui::test]
fn what_opening_a_file_gives(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    dir.file("main.rs", b"fn main() {}\n");
    dir.file("bad.rs", b"ok \xff\xfe bytes\n");
    fs::create_dir(dir.0.join("folder")).expect("a folder");
    let rust = Some(LanguageId::Rust);
    for (name, loads, text, language, editable) in [
        ("main.rs", true, "fn main() {}\n", rust, true),
        ("bad.rs", true, "ok \u{fffd}\u{fffd} bytes\n", rust, false),
        ("folder", false, "", None, false),
        ("late.rs", false, "", None, false),
    ] {
        let (doc, events) = open(cx, &dir.0.join(name));
        assert!(saw(&events, if loads { "Loaded" } else { "LoadFailed" }));
        doc.read_with(cx, |doc, _| {
            assert!(!doc.is_loading(), "{name}");
            assert_eq!(doc.load_state() == &LoadState::Ready, loads, "{name}");
            assert_eq!(doc.is_lossy(), name == "bad.rs", "{name}");
            assert_eq!(doc.text().to_string(), text, "{name}");
            assert_eq!(doc.language(), language, "{name}");
            assert_eq!(doc.is_highlighted(), loads, "{name}");
            assert_eq!(doc.is_editable(), editable, "{name}");
            assert_eq!(doc.title().as_ref(), name);
            assert!(!doc.is_dirty(), "{name}");
        });
        if !editable {
            let edited = doc.update(cx, |doc, cx| doc.edit(ChangeSet::insert(0, "x"), cx));
            assert!(!edited, "{name}");
            let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
            finish(save, cx).expect_err(name);
        }
        if name == "late.rs" {
            let path = dir.file(name, b"fn main() {}\n");
            doc.update(cx, |doc, cx| doc.reload(cx));
            cx.run_until_parked();
            doc.read_with(cx, |doc, _| {
                assert_eq!(doc.load_state(), &LoadState::Ready, "{path:?}");
                assert_eq!(doc.text().to_string(), "fn main() {}\n");
                assert!(doc.is_editable() && doc.is_highlighted());
            });
        }
    }
}

#[gpui::test]
fn save_preserves_bom_and_crlf_and_applies_transforms(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let path = dir.file("a.txt", "\u{feff}one  \r\ntwo\r\n\r\n\r\n".as_bytes());
    let (doc, events) = open(cx, &path);
    cx.update(|cx| {
        doc.update(cx, |d, cx| {
            assert_eq!(d.line_ending(), LineEnding::CrLf);
            assert!(d.has_bom());
            assert!(d.edit(ChangeSet::insert(0, ">"), cx));
            assert!(d.is_dirty());
        })
    });
    assert!(saw(&events, "DirtyChanged(true)"));
    let options = SaveOptions {
        trim_trailing_whitespace: true,
        insert_final_newline: true,
        trim_final_newlines: true,
    };
    let save = doc.update(cx, |doc, cx| doc.save(options, cx));
    finish(save, cx).expect("saved");
    assert_eq!(
        fs::read(&path).expect("read"),
        "\u{feff}>one\r\ntwo\r\n".as_bytes()
    );
    cx.update(|cx| assert!(!doc.read(cx).is_dirty()));
    assert!(saw(&events, "Saved"));
    assert!(saw(&events, "DirtyChanged(false)"));
    // The transforms are an undo step of their own.
    let mut text = doc.read_with(cx, |doc, _| doc.text_editor().clone());
    text.undo();
    assert_eq!(text.text(), ">one  \ntwo\n\n\n");
    // Other line endings are a change to save, too.
    doc.update(cx, |doc, cx| doc.set_line_ending(LineEnding::Lf, cx));
    doc.read_with(cx, |doc, _| assert!(doc.is_dirty()));
    let save = doc.update(cx, |doc, cx| doc.save(options, cx));
    finish(save, cx).expect("saved");
    let saved = fs::read_to_string(&path).expect("read");
    assert_eq!(saved, "\u{feff}>one\ntwo\n");
    doc.read_with(cx, |doc, _| assert!(!doc.is_dirty()));
}

/// "Convert Indentation to Tabs" and "to Spaces" keep every line as far in as it was, "Trim
/// Trailing Whitespace" takes what ends the lines: each is one step to undo.
#[gpui::test]
fn converting_the_indentation_keeps_the_columns(cx: &mut TestAppContext) {
    const MIXED: &str = "a\n    four\n      six  \n\ttab\n  \tboth\t\n";
    type Act = fn(&mut Document, &mut Context<Document>);
    let tabs: Act = |doc, cx| doc.convert_indentation(IndentStyle::Tabs, cx);
    let spaces: Act = |doc, cx| doc.convert_indentation(IndentStyle::Spaces(4), cx);
    let trim: Act = |doc, cx| doc.trim_trailing_whitespace(cx);
    let dir = TempDir::new();
    let path = dir.file("mixed.txt", MIXED.as_bytes());
    for (tab, act, text) in [
        (4, tabs, "a\n\tfour\n\t  six  \n\ttab\n\tboth\t\n"),
        (4, spaces, "a\n    four\n      six  \n    tab\n    both\t\n"),
        (2, tabs, "a\n\t\tfour\n\t\t\tsix  \n\ttab\n\t\tboth\t\n"),
        (2, spaces, "a\n    four\n      six  \n  tab\n    both\t\n"),
        (4, trim, "a\n    four\n      six\n\ttab\n  \tboth\n"),
    ] {
        let (doc, _) = open(cx, &path);
        doc.update(cx, |doc, cx| {
            doc.set_tab_size(tab, cx);
            act(doc, cx);
        });
        let mut after = doc.read_with(cx, |doc, _| doc.text_editor().clone());
        assert_eq!(after.text(), text, "a tab of {tab}");
        after.undo();
        assert_eq!(after.text(), MIXED, "one step to undo {text:?}");
    }
}

/// Save As gives an untitled document its name, and with it its language. Without a name, or
/// where it can't be written, the save fails, the text stays unsaved and the document keeps the
/// name it had.
#[gpui::test]
fn save_as_names_the_file_or_says_why_not(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let doc = cx.update(|cx| cx.new(|cx| Document::new("", None, cx)));
    doc.update(cx, |doc, cx| doc.set_text("print('hi')\n", cx));
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    finish(save, cx).expect_err("it has no name");
    for (path, saved) in [("no/such/folder/a.py", false), ("script.py", true)] {
        let path = dir.0.join(path);
        let save = doc.update(cx, |doc, cx| doc.save_as(&path, SaveOptions::default(), cx));
        assert_eq!(finish(save, cx).is_ok(), saved, "{path:?}");
        doc.read_with(cx, |doc, _| {
            assert_eq!(doc.is_dirty(), !saved, "{path:?}");
            assert!(!doc.is_saving(), "{path:?}");
            assert_eq!(doc.path(), saved.then_some(path.as_path()));
        });
    }
    let text = fs::read_to_string(dir.0.join("script.py")).expect("read");
    assert_eq!(text, "print('hi')\n");
    doc.read_with(cx, |doc, _| {
        assert_eq!(doc.language(), Some(LanguageId::Python));
        assert_eq!(doc.title().as_ref(), "script.py");
    });

    // A named file stays the file it was: the next save goes there, and asks nothing.
    doc.update(cx, |doc, cx| doc.set_text("print('more')\n", cx));
    let nowhere = dir.0.join("no/such/folder/b.rs");
    let save = doc.update(cx, |doc, cx| {
        doc.save_as(nowhere, SaveOptions::default(), cx)
    });
    finish(save, cx).expect_err("no such folder");
    doc.read_with(cx, |doc, _| {
        assert_eq!(doc.language(), Some(LanguageId::Python));
        assert_eq!(doc.title().as_ref(), "script.py");
    });
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    finish(save, cx).expect("saved where it was");
    let text = fs::read_to_string(dir.0.join("script.py")).expect("read");
    assert_eq!(text, "print('more')\n");
}

/// ⌘S while a Save As is being written goes to the new name too, not over the old file.
#[gpui::test]
fn a_save_during_save_as_goes_to_the_new_name(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let (doc, _) = open(cx, &dir.file("old.txt", b"old\n"));
    let new = dir.0.join("new.txt");
    let (first, second) = doc.update(cx, |doc, cx| {
        doc.set_text("one\n", cx);
        let first = doc.save_as(&new, SaveOptions::default(), cx);
        doc.set_text("two\n", cx);
        (first, doc.save(SaveOptions::default(), cx))
    });
    finish(first, cx).expect("saved as");
    finish(second, cx).expect("saved");
    let read = |name: &str| fs::read_to_string(dir.0.join(name)).expect("read");
    assert_eq!(read("old.txt"), "old\n");
    assert_eq!(read("new.txt"), "two\n");
    doc.read_with(cx, |doc, _| {
        assert_eq!(doc.path(), Some(new.as_path()));
        assert!(!doc.is_dirty());
    });
}

/// A character the file's encoding has no bytes for is not written as `?`: nothing is written, and
/// the caller asks. In UTF-8 the same text is saved.
#[gpui::test]
fn a_character_the_encoding_lacks_is_never_replaced(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let cyrillic = Encoding::from_id("windows1251").expect("an encoding");
    let bytes = cyrillic.encode("Привет\n").bytes;
    let path = dir.file("a.txt", &bytes);
    let (doc, events) = open(cx, &path);
    doc.update(cx, |doc, cx| doc.reopen_with_encoding(cyrillic, cx));
    cx.run_until_parked();
    doc.update(cx, |doc, cx| doc.set_text("Привет 🙂 你\n", cx));
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    let error = finish(save, cx).expect_err("no bytes for them");
    let lost = glint_editor::io::unencodable(&error).expect("it says what");
    assert_eq!((lost.first, lost.count), ('🙂', 2));
    assert_eq!(lost.encoding, cyrillic);
    assert_eq!(fs::read(&path).expect("read"), bytes);
    assert!(!saw(&events, "SaveFailed"), "a question, not a failure");
    doc.read_with(cx, |doc, _| assert!(doc.is_dirty()));
    doc.update(cx, |doc, cx| doc.set_encoding(Encoding::UTF8, cx));
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    finish(save, cx).expect("saved");
    let saved = fs::read_to_string(&path).expect("read");
    assert_eq!(saved, "Привет 🙂 你\n");
    doc.read_with(cx, |doc, _| assert!(!doc.is_dirty()));

    // An encoding the file was not saved in is not the file's: a reload reads what is there.
    doc.update(cx, |doc, cx| doc.set_encoding(cyrillic, cx));
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    finish(save, cx).expect_err("no bytes for them");
    doc.update(cx, |doc, cx| doc.reload(cx));
    cx.run_until_parked();
    doc.read_with(cx, |doc, _| {
        assert_eq!(doc.text().to_string(), saved);
        assert_eq!(doc.encoding(), Encoding::UTF8);
    });
}

#[gpui::test]
fn syntax_limit_and_hunk_shifting(cx: &mut TestAppContext) {
    let doc =
        cx.update(|cx| cx.new(|cx| Document::new("a\nb\nc\nd\n", Some(LanguageId::Rust), cx)));
    // A grammar's first use compiles its queries in the background; later parses of a
    // small text are immediate.
    cx.run_until_parked();
    cx.update(|cx| {
        doc.update(cx, |d, cx| {
            assert!(d.is_highlighted());
            d.set_syntax_limit(4, cx);
            assert!(!d.is_highlighted());
            assert!(d.exceeds_syntax_limit());
            d.set_syntax_limit(1 << 20, cx);
            assert!(d.is_highlighted());
            d.set_diff_hunks(
                vec![
                    GutterHunk::new(HunkKind::Added, 2..3),
                    GutterHunk::new(HunkKind::Deleted, 3..3),
                ],
                cx,
            );
            // Two lines inserted at the top push the hunks down.
            d.edit(ChangeSet::insert(0, "x\ny\n"), cx);
            let hunks = d.diff_hunks().to_vec();
            assert_eq!(hunks[0].rows, 4..5);
            assert_eq!(hunks[1].rows, 5..5);
        })
    });
}

#[gpui::test]
fn save_refuses_to_overwrite_an_external_change(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let path = dir.file("a.txt", b"one\n");
    let (doc, events) = open(cx, &path);
    cx.update(|cx| doc.update(cx, |d, cx| d.set_text("mine\n", cx)));
    // Another size, so the change shows on any file system's clock.
    fs::write(&path, "theirs, longer\n").expect("write");
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    let error = finish(save, cx).expect_err("a conflict");
    assert!(glint_editor::io::is_save_conflict(&error), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("read"), "theirs, longer\n");
    assert!(
        !saw(&events, "SaveFailed"),
        "a conflict is a question, not a failure"
    );
    cx.update(|cx| assert!(doc.read(cx).has_conflict() && doc.read(cx).is_dirty()));
    let save = doc.update(cx, |doc, cx| {
        doc.save_overwriting(SaveOptions::default(), cx)
    });
    finish(save, cx).expect("overwrite");
    assert_eq!(fs::read_to_string(&path).expect("read"), "mine\n");
    cx.update(|cx| assert!(!doc.read(cx).has_conflict() && !doc.read(cx).is_dirty()));
    // A deleted file is simply written again.
    fs::remove_file(&path).expect("rm");
    cx.update(|cx| doc.update(cx, |d, cx| d.set_text("again\n", cx)));
    let save = doc.update(cx, |doc, cx| doc.save(SaveOptions::default(), cx));
    finish(save, cx).expect("re-create");
    assert_eq!(fs::read_to_string(&path).expect("read"), "again\n");
}

#[gpui::test]
fn history_without_a_focused_text_editor(cx: &mut TestAppContext) {
    let doc = cx.update(|cx| cx.new(|cx| Document::new("ab", None, cx)));
    doc.update(cx, |doc, cx| {
        let edits = ChangeSet::from_edits([(0..1, "one"), (1..2, "two")]).unwrap();
        assert!(doc.edit(edits, cx));
        assert!(doc.undo(cx));
        assert_eq!(doc.text().to_string(), "ab");
        assert!(doc.redo(cx));
        assert_eq!(doc.text().to_string(), "onetwo");
        doc.set_read_only(true, cx);
        assert!(!doc.undo(cx));
        assert_eq!(doc.text().to_string(), "onetwo");
    });
}

#[gpui::test]
fn watching_permissions_preserves_unsaved_text(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let path = dir.file("plan.board", b"original");
    let (doc, _) = open(cx, &path);
    doc.update(cx, |doc, cx| doc.set_text("draft", cx));
    let original = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    for permissions in [readonly, original] {
        let expected = permissions.readonly();
        fs::set_permissions(&path, permissions).unwrap();
        doc.update(cx, |doc, cx| doc.check_disk(cx));
        cx.run_until_parked();
        doc.read_with(cx, |doc, _| {
            assert_eq!(doc.disk_state().readonly, expected);
            assert!(!doc.has_conflict());
            assert_eq!(doc.text().to_string(), "draft");
        });
    }
}
