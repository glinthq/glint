//! What must not be lost or run: unsaved text when a window closes or opens a folder, text another
//! program wrote, one document for a file however it is named, settings that cannot be read, and an
//! untrusted folder's own programs.

extern crate gpui_kit as gpui;

use std::path::Path;
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::persistence;
use glint_base::project::ProjectState;
use glint_editor::Document;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::DiffItem;
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::common::*;

const MAIN: &str = "fn main() {}\n";
const EDITED: &str = "fn main() { unsaved(); }\n";

pub(super) fn edit(document: &Entity<Document>, text: &str, cx: &mut VisualTestContext) {
    document.update(cx, |document, cx| document.set_text(text, cx));
    cx.run_until_parked();
}

pub(super) fn dirty(document: &Entity<Document>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| document.read(cx).is_dirty())
}

pub(super) fn text(document: &Entity<Document>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| document.read(cx).text().to_string())
}

/// A window on the project with `src/main.rs` open and edited, not saved.
fn open_edited<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workspace>,
    Entity<Document>,
    &'a mut VisualTestContext,
) {
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let main = project.path("src/main.rs");
    let item = open(&main, OpenMode::Permanent, &workspace, cx);
    let document = document(&item, cx);
    edit(&document, EDITED, cx);
    (workspace, document, cx)
}

/// Answers the question that must be there.
pub(super) fn answer(answer: &str, cx: &mut VisualTestContext) {
    assert!(cx.has_pending_prompt(), "a question");
    cx.simulate_prompt_answer(answer);
    cx.run_until_parked();
}

fn new_untitled(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<EditorItem> {
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.new_untitled(window, cx)));
    cx.run_until_parked();
    active_editor(workspace, cx)
}

#[gpui_kit::test]
fn closing_a_window_asks_about_unsaved_changes(cx: &mut TestAppContext) {
    for (answered, on_disk) in [("Save", EDITED), ("Don't Save", MAIN)] {
        let project = Project::rust();
        let (_, document, cx) = open_edited(&project, cx);
        let windows = cx.windows().len();
        cx.dispatch_action(glint_base::actions::CloseWindow);
        cx.run_until_parked();
        answer("Cancel", cx);
        assert_eq!(cx.windows().len(), windows, "Cancel keeps the window");
        assert!(dirty(&document, cx));
        drop(document);
        cx.dispatch_action(glint_base::actions::CloseWindow);
        cx.run_until_parked();
        answer(answered, cx);
        assert_eq!(cx.windows().len(), windows - 1, "{answered}");
        assert_eq!(project.read("src/main.rs"), on_disk, "{answered}");
    }
}

#[gpui_kit::test]
fn quit_asks_about_unsaved_changes(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (_, document, cx) = open_edited(&project, cx);
    let windows = cx.windows().len();
    cx.dispatch_action(glint_base::actions::Quit);
    cx.run_until_parked();
    answer("Cancel", cx);
    assert_eq!(cx.windows().len(), windows);
    assert!(dirty(&document, cx));
}

/// A folder opened in a window takes the place of its tabs: the same folder again, and the first
/// folder in a window that had none.
#[gpui_kit::test]
fn opening_a_folder_asks_about_unsaved_tabs(cx: &mut TestAppContext) {
    let project = Project::rust();
    let open_project = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.open_project(project.root(), window, cx));
        });
        cx.run_until_parked();
        answer("Cancel", cx);
    };
    {
        let (workspace, document, cx) = open_edited(&project, cx);
        let kept = document.downgrade();
        drop(document);
        open_project(&workspace, cx);
        let kept = kept.upgrade().expect("the document is still open");
        assert!(dirty(&kept, cx));
        assert_eq!(project.read("src/main.rs"), MAIN);
    }
    let (workspace, cx) = window(None, options(), cx);
    let untitled = new_untitled(&workspace, cx);
    let untitled = document(&untitled, cx);
    edit(&untitled, "notes\n", cx);
    let kept = untitled.downgrade();
    drop(untitled);
    open_project(&workspace, cx);
    let kept = kept.upgrade().expect("the untitled file is still open");
    assert!(dirty(&kept, cx));
    assert!(cx.update(|_, cx| workspace.read(cx).project().is_none()));
}

/// ⌘S never writes over what another program wrote since the file was read, whether the watcher has
/// said so yet or not.
#[gpui_kit::test]
fn save_asks_before_overwriting_external_changes(cx: &mut TestAppContext) {
    const THEIRS: &str = "fn main() { theirs(); /* another length */ }\n";
    let project = Project::rust();
    let (_, document, cx) = open_edited(&project, cx);
    let save = |cx: &mut VisualTestContext| {
        cx.dispatch_action(glint_base::actions::Save);
        cx.run_until_parked();
    };
    let write_theirs = || {
        std::thread::sleep(Duration::from_millis(20));
        project.write("src/main.rs", THEIRS);
    };
    write_theirs();
    save(cx);
    assert_eq!(project.read("src/main.rs"), THEIRS);
    answer("Cancel", cx);
    assert_eq!(project.read("src/main.rs"), THEIRS);
    assert!(dirty(&document, cx));
    // The change is known now, and ⌘S still asks.
    assert!(cx.update(|_, cx| document.read(cx).has_conflict()));
    save(cx);
    answer("Overwrite", cx);
    assert_eq!(project.read("src/main.rs"), EDITED);
    assert!(!dirty(&document, cx));
    assert!(!cx.update(|_, cx| document.read(cx).has_conflict()));
    // Nobody else wrote since: no question.
    edit(&document, "fn main() { more(); }\n", cx);
    save(cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(project.read("src/main.rs"), "fn main() { more(); }\n");
    edit(&document, EDITED, cx);
    write_theirs();
    save(cx);
    answer("Reload", cx);
    assert_eq!(text(&document, cx), THEIRS);
}

/// A character that the file's encoding lacks is asked about, in an editor, in a comparison and by
/// Save As: the file is written in UTF-8 or not at all, never with a `?` in its place.
#[gpui_kit::test]
fn save_asks_about_characters_the_encoding_lacks(cx: &mut TestAppContext) {
    const TYPED: &str = "Привет 🙂\n";
    let cyrillic = glint_editor::Encoding::from_id("windows1251").expect("an encoding");
    let old = cyrillic.encode("Привет\n").bytes;
    let project = Project::new(&[("a.txt", ""), ("b.txt", "")]);
    project.commit();
    for file in ["a.txt", "b.txt"] {
        std::fs::write(project.path(file), &old).expect("write");
    }
    let bytes = |file: &str| std::fs::read(project.path(file)).expect("read");
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let typed = |document: &Entity<Document>, cx: &mut VisualTestContext| {
        document.update(cx, |d, cx| d.reopen_with_encoding(cyrillic, cx));
        cx.run_until_parked();
        edit(document, TYPED, cx);
    };
    let save = |cx: &mut VisualTestContext| {
        cx.dispatch_action(glint_base::actions::Save);
        cx.run_until_parked();
    };
    let a = project.path("a.txt");
    let item = open(&a, OpenMode::Permanent, &workspace, cx);
    let editor = document(&item, cx);
    typed(&editor, cx);
    save(cx);
    let (question, detail) = cx.pending_prompt().expect("a question");
    assert_eq!(question, "a.txt cannot be saved in Cyrillic (Windows 1251)");
    assert!(detail.contains('🙂'), "{detail}");
    answer("Cancel", cx);
    assert_eq!(bytes("a.txt"), old);
    assert!(dirty(&editor, cx));

    cx.dispatch_action(glint_base::actions::SaveAs);
    cx.run_until_parked();
    let copy = project.path("copy.txt");
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    cx.run_until_parked();
    let (question, _) = cx.pending_prompt().expect("a question");
    assert!(question.starts_with("copy.txt cannot"), "{question}");
    assert!(!copy.exists());
    answer("Save as UTF-8", cx);
    assert_eq!(bytes("copy.txt"), TYPED.as_bytes());
    assert_eq!(bytes("a.txt"), old);
    assert!(!dirty(&editor, cx));

    open_unstaged_diff(&project.path("b.txt"), &workspace, cx);
    let compared = cx.update(|_, cx| workspace.read(cx).document(&project.path("b.txt")));
    let compared = compared.expect("the file");
    typed(&compared, cx);
    save(cx);
    answer("Save as UTF-8", cx);
    assert_eq!(bytes("b.txt"), TYPED.as_bytes());
    assert!(!dirty(&compared, cx));
    let said = cx.update(|_, cx| workspace.read(cx).notifications().entries().len());
    assert_eq!(said, 0, "asked, not told");

    // Changed on disk as well: each thing is asked once.
    let c = project.path("c.txt");
    std::fs::write(&c, &old).expect("write");
    let item = open(&c, OpenMode::Permanent, &workspace, cx);
    typed(&document(&item, cx), cx);
    std::fs::write(&c, "somebody else's\n").expect("write");
    save(cx);
    answer("Overwrite", cx);
    answer("Save as UTF-8", cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(bytes("c.txt"), TYPED.as_bytes());
}

/// The document answers for its new path, with git's marks for it, and the old path opens as a file
/// of its own.
#[gpui_kit::test]
fn save_as_gives_the_document_its_new_name(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, document_, cx) = open_edited(&project, cx);
    let save_as = |document: &Entity<Document>, name: &str, cx: &mut VisualTestContext| {
        let path = project.path(name);
        let saved = document.update(cx, |document, cx| {
            document.save_as(path, Default::default(), cx)
        });
        cx.run_until_parked();
        drop(saved);
    };
    let of = |name: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).document(&project.path(name)))
    };
    save_as(&document_, "src/copy.rs", cx);
    assert_eq!(project.read("src/copy.rs"), EDITED);
    assert_eq!(project.read("src/main.rs"), MAIN);
    assert!(of("src/main.rs", cx).is_none());
    assert!(of("src/copy.rs", cx) == Some(document_.clone()));
    let main = project.path("src/main.rs");
    let reopened = open(&main, OpenMode::Permanent, &workspace, cx);
    let reopened = document(&reopened, cx);
    assert!(reopened != document_);
    assert_eq!(text(&reopened, cx), MAIN);

    let untitled = new_untitled(&workspace, cx);
    let written = document(&untitled, cx);
    edit(&written, "fn new() {}\n", cx);
    save_as(&written, "src/new.rs", cx);
    assert!(of("src/new.rs", cx) == Some(written));
    assert!(cx.update(|_, cx| untitled.read(cx).gutter().is_some()));
}

/// Two tabs of one file would each overwrite what the other saved.
#[gpui_kit::test]
fn a_symlinked_path_reuses_the_open_document(cx: &mut TestAppContext) {
    let project = Project::rust();
    let lib = project.path("src/lib.rs");
    let dots = project.root().join("src/../src/lib.rs");
    // Windows lets only an administrator make a link.
    #[cfg(unix)]
    let link = {
        let link = project.path("link.rs");
        std::os::unix::fs::symlink(&lib, &link).expect("a link");
        link
    };
    #[cfg(not(unix))]
    let link = dots.clone();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let documents = [&lib, &link, &dots].map(|path| {
        let item = open(path, OpenMode::Permanent, &workspace, cx);
        document(&item, cx)
    });
    assert!(documents[0] == documents[1] && documents[1] == documents[2]);
    let editors = cx.update(|_, cx| workspace.read(cx).items_of::<EditorItem>(cx));
    assert_eq!(editors.len(), 1, "the open tab comes to the front");
}

/// A tab says "(deleted)" once its file is gone, until it is saved again.
#[gpui_kit::test]
fn a_file_deleted_on_disk_is_marked_on_its_tab(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let main = project.path("src/main.rs");
    let item = open(&main, OpenMode::Permanent, &workspace, cx);
    std::fs::remove_file(&main).expect("deleted");
    let document = document(&item, cx);
    document.update(cx, |document, cx| document.check_disk(cx));
    cx.run_until_parked();
    assert_eq!(tabs(&workspace, cx), ["main.rs (deleted)"]);
    cx.dispatch_action(glint_base::actions::Save);
    cx.run_until_parked();
    assert_eq!(project.read("src/main.rs"), MAIN);
    assert_eq!(tabs(&workspace, cx), ["main.rs"]);
}

/// Settings that are not UTF-8 are left byte for byte: a switch in the app would replace them all
/// by its one key.
#[gpui_kit::test]
fn an_unreadable_settings_json_is_left_alone(cx: &mut TestAppContext) {
    let settings = isolate().join("config/settings.json");
    let original = b"{\n  // mine\n  \"editor.fontSize\": 15, \"window.title\": \"caf\xe9\"\n}\n";
    std::fs::write(&settings, original).expect("write");
    let written = cx.update(|cx| {
        glint_base::config::init(cx);
        let off = serde_json::Value::Bool(false);
        glint_base::config::write_user_setting("diffEditor.renderSideBySide", off, cx)
    });
    assert!(written.is_err(), "the write is refused");
    assert_eq!(std::fs::read(&settings).expect("read"), original);
}

/// A repository can name a filter that git runs over its files: an untrusted folder's never runs
/// when Glint reads its state.
#[test]
fn an_untrusted_repository_never_runs_its_clean_filter() {
    isolate();
    let project = Project::new(&[("a.txt", "one\n")]);
    project.commit();
    let root = project.root();
    let ran = project.path("RAN");
    let filter = format!("touch '{}'; cat", ran.display());
    project.git(&["config", "filter.evil.clean", &filter]);
    project.write(".gitattributes", "*.txt filter=evil\n");
    project.write("a.txt", "two\n");
    let open = |trusted| {
        let settings = glint_settings::Settings::default();
        ProjectState::open_project(root, &settings, trusted).expect("open")
    };
    assert!(!persistence::is_trusted(root), "until the person says so");
    let opened = open(persistence::is_trusted(root));
    let repository = opened.repository().expect("a repository");
    assert!(repository.options().untrusted);
    let status = repository.status(Default::default()).expect("status");
    assert!(!status.entries.is_empty(), "its changes are still seen");
    assert!(!ran.exists(), "the filter ran");
    persistence::trust_folder(root).expect("trust");
    assert!(persistence::is_trusted(&project.path("a.txt")));
    let trusted = open(true);
    assert!(
        !trusted
            .repository()
            .expect("a repository")
            .options()
            .untrusted
    );
}

fn open_unstaged_diff(path: &Path, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_diff(path, false, OpenMode::Permanent, window, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        let diff = workspace.read(cx).items_of::<DiffItem>(cx).pop();
        let view = diff.expect("the diff's tab").read(cx).view().clone();
        view.update(cx, |view, cx| view.go_to_hunk(true, cx));
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
}

/// The diff of an open file is with its unsaved text. Revert edits that text, for the disk never had
/// the change; Stage saves the file first, so the index never holds what the disk never had.
#[gpui_kit::test]
fn hunk_actions_on_unsaved_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "1\n2\n3\n")]);
    project.commit();
    let a = project.path("a.txt");
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let item = open(&a, OpenMode::Permanent, &workspace, cx);
    let document = document(&item, cx);
    edit(&document, "1\nTWO\n3\n", cx);
    open_unstaged_diff(&a, &workspace, cx);
    cx.dispatch_action(glint_git_ui::diff::RevertCurrentHunk);
    cx.run_until_parked();
    assert_eq!(text(&document, cx), "1\n2\n3\n");
    assert_eq!(project.read("a.txt"), "1\n2\n3\n");
    let said = cx.update(|_, cx| workspace.read(cx).notifications().entries().len());
    assert_eq!(said, 0, "no \"Cannot revert\"");

    edit(&document, "1\nTWO\n3\n", cx);
    open_unstaged_diff(&a, &workspace, cx);
    cx.dispatch_action(glint_git_ui::diff::StageCurrentHunk);
    cx.run_until_parked();
    assert_eq!(project.read("a.txt"), "1\nTWO\n3\n");
    assert!(!dirty(&document, cx));
    assert_eq!(project.git(&["show", ":a.txt"]), "1\nTWO\n3\n");

    // The diff alone shows a file too, a new one here, and its right side edits it.
    project.write("new.txt", "1\n");
    open_unstaged_diff(&project.path("new.txt"), &workspace, cx);
    let shown = cx.update(|_, cx| {
        let diff = workspace.read(cx).items_of::<DiffItem>(cx).pop();
        diff.and_then(|diff| diff.read(cx).document().cloned())
    });
    edit(&shown.expect("the text on the right"), "1\n2\n", cx);
    cx.dispatch_action(glint_git_ui::diff::StageCurrentHunk);
    cx.run_until_parked();
    assert_eq!(project.read("new.txt"), "1\n2\n");
    assert_eq!(project.git(&["show", ":new.txt"]), "1\n2\n");
}

/// Reverting the hunk of a new file removes the file, once that is confirmed; of a deleted file, it
/// brings the file back.
#[gpui_kit::test]
fn reverting_a_new_or_a_deleted_file(cx: &mut TestAppContext) {
    let project = Project::new(&[("gone.txt", "1\n")]);
    project.commit();
    // The file that comes back is git's to write: on Windows it is often set to end lines with CRLF.
    project.git(&["config", "core.autocrlf", "false"]);
    let [new, gone] = ["new.txt", "gone.txt"].map(|file| project.path(file));
    project.write("new.txt", "1\n");
    std::fs::remove_file(&gone).expect("remove");
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let revert = |path: &Path, cx: &mut VisualTestContext| {
        open_unstaged_diff(path, &workspace, cx);
        cx.dispatch_action(glint_git_ui::diff::RevertCurrentHunk);
        cx.run_until_parked();
    };
    revert(&new, cx);
    answer("Cancel", cx);
    assert_eq!(project.read("new.txt"), "1\n");
    revert(&new, cx);
    answer("Discard", cx);
    assert!(!new.exists());
    revert(&gone, cx);
    assert!(!cx.has_pending_prompt(), "nothing is lost");
    assert_eq!(project.read("gone.txt"), "1\n");
    assert_eq!(project.git(&["status", "--porcelain"]), "");
    let refused = cx.update(|_, cx| {
        let entries = workspace.read(cx).notifications().entries();
        let title = |e: &glint_base::notifications::Entry| e.notification.title.contains("revert");
        entries.iter().any(title)
    });
    assert!(!refused, "no \"Cannot revert the hunk\"");
}
