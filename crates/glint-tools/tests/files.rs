//! The Explorer in a window of its own, on a folder of its own: the keys and the clicks that walk
//! it, new names, delete, what changes on the disk, and cut, copy and paste.

extern crate gpui_kit as gpui;

use crate::common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use common::*;
use glint_project::{Project, ProjectEvent, ProjectOptions};
use glint_tools::files::{
    CopyRelativePath, FilesEvent, FilesOptions, FilesTool, NewFile, NewFolder, file_clipboard,
};
use glint_tools::test_support::{TempDir, demo_repo, git_options, write};
use glint_ui::GitStatus;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Action, AnyWindowHandle, App, AppContext as _, Bounds, ClipboardItem, Context, ElementId,
    Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, Window, point, px,
};

/// The rows of [`Fixture::plain`], everything closed.
const CLOSED: [&str; 5] = ["project", "alpha", "beta", "main.rs", "README.md"];

/// The Explorer in a window, on a folder called "project".
struct Fixture {
    dir: TempDir,
    window: AnyWindowHandle,
    files: Entity<FilesTool>,
    events: Rc<RefCell<Vec<FilesEvent>>>,
}

impl Fixture {
    /// Two folders and two files, without git. Delete skips the Trash, which is the person's.
    fn plain(cx: &mut TestAppContext) -> Self {
        Self::open(cx, ProjectOptions::default(), |root| {
            for (path, text) in [
                ("alpha/a1.rs", "fn a1() {}\n"),
                ("alpha/a2.rs", "fn a2() {}\n"),
                ("beta/b1.txt", "b\n"),
                ("README.md", "# readme\n"),
                ("main.rs", "fn main() {}\n"),
            ] {
                write(root, path, text).expect("a file");
            }
        })
    }

    /// The demo repository, with `files` in it from the start.
    fn demo(cx: &mut TestAppContext, options: ProjectOptions, files: &[(&str, &str)]) -> Self {
        Self::open(cx, options, |root| {
            demo_repo(root).expect("demo repo");
            for (path, text) in files {
                write(root, path, text).expect("a file");
            }
        })
    }

    fn open(cx: &mut TestAppContext, options: ProjectOptions, fill: impl FnOnce(&Path)) -> Self {
        let dir = TempDir::new("files").expect("temp dir");
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).expect("root");
        fill(&root);
        let project = Project::open_with_git(&root, options, git_options()).expect("project");
        let (window, files) = open(cx, move |window, cx| {
            let mut tool = FilesTool::new(window, cx);
            tool.set_options(asking(false), cx);
            tool.set_project(Some(project), cx);
            tool
        });
        let events = record(cx, &files);
        settle(cx, window);
        Self {
            dir,
            window,
            files,
            events,
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("project").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.path(rel), text).expect("a file");
    }

    /// A file's text; nothing when it is not there.
    fn text(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.path(rel)).ok()
    }

    /// Runs `f` on the tool, then what it started.
    fn act(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut FilesTool, &mut Window, &mut Context<FilesTool>),
    ) {
        with_window(cx, self.window, &self.files, f);
        settle(cx, self.window);
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&FilesTool, &App) -> R) -> R {
        cx.update(|cx| f(self.files.read(cx), cx))
    }

    fn press(&self, cx: &mut TestAppContext, keys: &str) {
        for key in keys.split(' ') {
            press(cx, self.window, key);
            settle(cx, self.window);
        }
    }

    /// Types a name into the row that asks for one, and ↵.
    fn name(&self, cx: &mut TestAppContext, name: &str) {
        type_text(cx, self.window, name);
        self.press(cx, "enter");
    }

    fn run(&self, cx: &mut TestAppContext, action: impl Action) {
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_action(Box::new(action), cx)
        })
        .expect("window");
        settle(cx, self.window);
    }

    fn in_window(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| f(window, cx))
            .expect("window");
        settle(cx, self.window);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        self.in_window(cx, |window, cx| window.click(id, cx));
    }

    /// Clicks a row, the folder's own being 0, with ⌘ or ⇧ held.
    fn click_row(&self, cx: &mut TestAppContext, row: usize, held: Modifiers) {
        let row = ("files-row", row);
        self.in_window(cx, |window, cx| window.click_with_modifiers(row, held, cx));
    }

    /// The rows as drawn, each without its indent; `+` is a new entry's field.
    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        let rows = self.read(cx, |files, _| files.shown_rows());
        rows.iter().map(|row| row.trim().to_owned()).collect()
    }

    /// The selected entries, top to bottom; "" is the folder's own row.
    fn selected(&self, cx: &mut TestAppContext) -> Vec<String> {
        let paths = self.read(cx, |files, _| files.selected_paths());
        paths.iter().map(|path| self.relative(path)).collect()
    }

    /// Selects an entry, in whatever folder it is.
    fn pick(&self, cx: &mut TestAppContext, rel: &str) {
        let path = self.path(rel);
        self.act(cx, |files, _, cx| assert!(files.reveal(&path, cx), "{rel}"));
    }

    fn relative(&self, path: &Path) -> String {
        slashed(path.strip_prefix(self.path("")).expect("in the folder"))
    }

    fn git(&self, cx: &mut TestAppContext, rel: &str) -> Option<GitStatus> {
        self.read(cx, |files, _| files.decoration(Path::new(rel)))
    }

    /// Whether a question is drawn over the list.
    fn asks(&self, cx: &mut TestAppContext) -> bool {
        let asks = |window: &mut Window| window.try_find("glint-confirm-ok").is_some();
        cx.update_window(self.window, |_, window, _| asks(window))
            .expect("window")
    }

    /// What was cut or copied, and whether it was cut.
    fn clipboard(&self, cx: &mut TestAppContext) -> Option<(Vec<String>, bool)> {
        let (paths, cut) = cx.update(|cx| file_clipboard(cx))?;
        Some((paths.iter().map(|path| self.relative(path)).collect(), cut))
    }

    /// What the tool said since this was last asked.
    fn events(&self) -> Vec<FilesEvent> {
        self.events.take()
    }
}

fn asking(enable_trash: bool) -> FilesOptions {
    FilesOptions {
        enable_trash,
        confirm_delete: true,
    }
}

/// The keys: arrows walk, open and close folders, a letter goes to the next entry that starts
/// with it and Esc forgets what was typed, ↵ opens a file for good and Space previews it.
#[gpui_kit::test]
fn the_keyboard_walks_finds_and_opens_entries(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    assert_eq!(f.rows(cx), CLOSED);
    let open = [
        "project",
        "alpha",
        "a1.rs",
        "a2.rs",
        "beta",
        "main.rs",
        "README.md",
    ];
    for (key, selected, rows) in [
        ("down", "", &CLOSED[..]),
        ("down", "alpha", &CLOSED),
        ("right", "alpha", &open),
        ("right", "alpha/a1.rs", &open),
        ("down", "alpha/a2.rs", &open),
        ("up", "alpha/a1.rs", &open),
        ("a", "alpha/a2.rs", &open),
        ("a", "alpha", &open),
        ("escape", "alpha", &open),
        ("right", "alpha/a1.rs", &open),
        ("left", "alpha", &open),
        ("left", "alpha", &CLOSED),
        ("end", "README.md", &CLOSED),
        ("m", "main.rs", &CLOSED),
    ] {
        f.press(cx, key);
        assert_eq!(f.selected(cx), [selected], "{key}");
        assert_eq!(f.rows(cx), rows, "{key}");
    }
    f.press(cx, "enter space");
    let opened = |preview| FilesEvent::OpenFile {
        path: f.path("main.rs"),
        preview,
    };
    assert_eq!(f.events(), [opened(false), opened(true)]);
}

/// New File and New Folder ask for the name where the entry lands: in the selected folder or
/// beside the selected file, below the subfolders. A new file opens, a taken name is refused.
#[gpui_kit::test]
fn a_new_entry_is_typed_where_it_lands(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.pick(cx, "alpha");
    f.run(cx, NewFile);
    // The folder opens for it.
    assert_eq!(f.rows(cx)[1..5], ["alpha", "+", "a1.rs", "a2.rs"]);
    f.name(cx, "new.rs");
    let created = |rel: &str, is_dir| FilesEvent::Created {
        path: f.path(rel),
        is_dir,
    };
    let opened = FilesEvent::OpenFile {
        path: f.path("alpha/new.rs"),
        preview: false,
    };
    assert_eq!(f.events(), [created("alpha/new.rs", false), opened]);
    assert_eq!(f.text("alpha/new.rs").as_deref(), Some(""));
    assert_eq!(f.selected(cx), ["alpha/new.rs"]);

    f.run(cx, NewFolder);
    f.name(cx, "nested");
    assert_eq!(f.events(), [created("alpha/nested", true)]);
    assert!(f.path("alpha/nested").is_dir());

    f.run(cx, NewFile);
    f.press(cx, "escape");
    f.pick(cx, "alpha/a1.rs");
    f.run(cx, NewFile);
    f.name(cx, "a2.rs");
    let refused = f.read(cx, |files, _| files.error().map(str::to_owned));
    assert!(refused.is_some_and(|why| why.contains("a2.rs")));
    assert_eq!(f.text("alpha/a2.rs").as_deref(), Some("fn a2() {}\n"));

    // At the top: below the folders and what is open in them.
    f.press(cx, "home");
    f.run(cx, NewFolder);
    let rows = [
        "project",
        "alpha",
        "nested",
        "a1.rs",
        "a2.rs",
        "new.rs",
        "beta",
        "+",
        "main.rs",
        "README.md",
    ];
    assert_eq!(f.rows(cx), rows);
    f.press(cx, "escape");
    assert_eq!(f.rows(cx)[7..], ["main.rs", "README.md"]);
}

/// F2 asks for a new name with the old one's stem selected; Esc leaves the name.
#[gpui_kit::test]
fn f2_renames_and_escape_cancels(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.pick(cx, "main.rs");
    f.press(cx, "f2");
    f.name(cx, "app");
    let renamed = FilesEvent::Renamed {
        from: f.path("main.rs"),
        to: f.path("app.rs"),
    };
    assert_eq!(f.events(), [renamed]);
    assert_eq!(f.text("app.rs").as_deref(), Some("fn main() {}\n"));
    assert_eq!(f.text("main.rs"), None);

    f.press(cx, "f2");
    type_text(cx, f.window, "other");
    f.press(cx, "escape");
    assert_eq!(f.rows(cx)[3..], ["app.rs", "README.md"]);
    assert!(f.path("app.rs").exists());
}

/// A name that is half typed waits while the field's own menu is open: leaving the field renames.
#[gpui_kit::test]
fn a_right_click_in_the_name_does_not_rename(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.in_window(cx, |window, _| window.activate_window());
    f.pick(cx, "main.rs");
    settle(cx, f.window);
    let mut row = Bounds::default();
    f.in_window(cx, |window, _| {
        row = window.find(("files-row", 3usize)).bounds()
    });
    f.press(cx, "f2");
    type_text(cx, f.window, "ap");
    let mut view = VisualTestContext::from_window(f.window, cx);
    view.write_to_clipboard(ClipboardItem::new_string("p".into()));
    let name = row.origin + point(px(150.), row.size.height / 2.);
    view.simulate_mouse_down(name, MouseButton::Right, Modifiers::none());
    view.simulate_mouse_up(name, MouseButton::Right, Modifiers::none());
    view.run_until_parked();
    let paste = view
        .debug_bounds("menu-content 2")
        .expect("the field's menu");
    assert!(f.events().is_empty(), "nothing is renamed yet");
    view.simulate_click(paste.center(), Modifiers::none());
    view.run_until_parked();
    f.press(cx, "enter");
    assert!(f.path("ap.rsp").exists(), "{:?}", f.rows(cx));
    assert_eq!(f.events().len(), 1, "it is renamed once, by Enter");
}

/// Delete asks first, and Esc keeps the file. Afterwards a neighbour has the keyboard.
#[gpui_kit::test]
fn delete_asks_first(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.pick(cx, "README.md");
    f.press(cx, "cmd-backspace");
    assert!(f.asks(cx));
    f.press(cx, "escape");
    assert!(!f.asks(cx));
    assert_eq!(f.rows(cx), CLOSED);

    // Tab goes to the question's buttons, not to those of the tool under it, and ↵ presses them.
    f.press(cx, "cmd-backspace tab enter");
    assert!(!f.asks(cx));
    assert!(f.path("README.md").exists(), "Cancel");
    // Two buttons: the third Tab is on the first one again.
    f.press(cx, "cmd-backspace tab tab tab enter");
    assert!(!f.asks(cx));
    assert!(f.path("README.md").exists(), "Cancel again");
    assert_eq!(f.events(), []);

    // The list has the keyboard again.
    f.press(cx, "cmd-backspace");
    assert!(f.path("README.md").exists());
    f.press(cx, "enter");
    assert!(!f.path("README.md").exists());
    let path = f.path("README.md");
    assert_eq!(f.events(), [FilesEvent::Deleted { path }]);
    assert_eq!(f.rows(cx), CLOSED[..4]);
    assert_eq!(f.selected(cx), ["main.rs"]);
}

/// ↵ and Space on a button of the header press it, and leave the selected row alone.
#[gpui_kit::test]
fn enter_presses_the_button_that_has_the_keyboard(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let f = Fixture::plain(cx);
        f.pick(cx, "main.rs");
        f.act(cx, |files, window, cx| {
            let handle = gpui_kit::Focusable::focus_handle(files, cx);
            window.focus(&handle, cx);
        });
        // The first button is New File: it asks for a name beside the selected file.
        f.press(cx, &format!("tab {key}"));
        assert_eq!(f.events(), [], "{key} opens nothing");
        f.name(cx, "new.rs");
        assert!(f.path("new.rs").exists(), "{key}");
    }
}

/// The question before the Trash comes back until "Don't ask again" is ticked, which the app
/// hears about once. What cannot be undone always asks.
#[gpui_kit::test]
fn the_trash_question_stops_only_when_told_to(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.act(cx, |files, _, cx| files.set_options(asking(true), cx));
    f.pick(cx, "README.md");
    // Gone behind the tree's back: the person's own Trash gets nothing.
    std::fs::remove_file(f.path("README.md")).expect("removed");
    let asks = |cx: &mut TestAppContext| f.read(cx, |files, _| files.is_confirming());
    let told = || {
        let mut events = f.events();
        events.retain(|event| *event == FilesEvent::StopConfirmingTrash);
        events.len()
    };
    f.press(cx, "cmd-backspace enter");
    assert!(!asks(cx));
    f.press(cx, "cmd-backspace");
    assert!(asks(cx));
    assert_eq!(told(), 0);
    // Space on the box ticks it, and does nothing to the selected row under the question. The
    // question's second button moves the file.
    f.press(cx, "tab space");
    assert_eq!(f.events(), []);
    assert!(asks(cx));
    f.press(cx, "tab tab enter");
    assert_eq!(told(), 1);
    f.press(cx, "cmd-backspace");
    assert!(!asks(cx));

    f.press(cx, "alt-cmd-backspace");
    assert!(asks(cx));
    let ticks = |window: &mut Window| window.try_find("glint-confirm-dont-ask").is_some();
    f.in_window(cx, |window, _| assert!(!ticks(window)));
    f.press(cx, "escape");
    assert_eq!(told(), 0);
}

/// A click below the rows selects the folder itself, so that a new file lands at the top. Every
/// click on a folder opens or closes it: the second of a double click used to be ignored, and
/// the folder stayed open.
#[gpui_kit::test]
fn clicks_select_the_root_and_toggle_folders(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.click_row(cx, 3, Modifiers::none());
    assert_eq!(f.selected(cx), ["main.rs"]);
    let below = point(px(200.), px(600.));
    VisualTestContext::from_window(f.window, cx).simulate_click(below, Modifiers::none());
    assert_eq!(f.selected(cx), [""]);

    f.click_row(cx, 1, Modifiers::none());
    assert_eq!(f.rows(cx).len(), 7, "alpha is open");
    f.click_row(cx, 1, Modifiers::none());
    assert_eq!(f.rows(cx), CLOSED);
    f.in_window(cx, |window, cx| {
        window.double_click(("files-row", 1_usize), cx)
    });
    assert_eq!(f.rows(cx), CLOSED);
}

/// What changes on the disk changes the tree. Git is asked again once for a burst of changes,
/// and not at all when git ignores what changed: a log that grows, a build.
#[gpui_kit::test]
fn changes_reach_the_tree_and_only_visible_ones_ask_git(cx: &mut TestAppContext) {
    let options = ProjectOptions {
        tree_show_ignored: true,
        ..ProjectOptions::default()
    };
    // The demo repository ignores `*.log`.
    let f = Fixture::demo(cx, options, &[("old.log", "old\n")]);
    assert_eq!(f.git(cx, "old.log"), Some(GitStatus::Ignored));
    let asked = |cx: &mut TestAppContext| f.read(cx, |files, _| files.git_refreshes());
    let pause = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, f.window);
    };
    let created = |rel: &str| ProjectEvent::Created {
        path: f.path(rel),
        is_dir: false,
    };
    let before = asked(cx);
    f.write("server.log", "started\n");
    let event = created("server.log");
    f.act(cx, |files, _, cx| files.apply_ignored_events(&[event], cx));
    pause(cx);
    assert_eq!(f.git(cx, "server.log"), Some(GitStatus::Ignored));
    assert_eq!(asked(cx), before);

    f.write("zeta.txt", "z\n");
    f.write("zero.txt", "0\n");
    for rel in ["zeta.txt", "zero.txt"] {
        let event = created(rel);
        f.act(cx, |files, _, cx| files.apply_events(&[event], cx));
    }
    let rows = f.rows(cx);
    assert_eq!(rows[rows.len() - 2..], ["zero.txt", "zeta.txt"]);
    pause(cx);
    assert_eq!(asked(cx), before + 1);
    assert_eq!(f.git(cx, "zeta.txt"), Some(GitStatus::Untracked));

    let path = f.path("zeta.txt");
    std::fs::remove_file(&path).expect("removed");
    let event = ProjectEvent::Removed { path };
    f.act(cx, |files, _, cx| files.apply_events(&[event], cx));
    assert_eq!(f.rows(cx).last().expect("a row"), "zero.txt");
}

#[gpui_kit::test]
fn git_status_decorates_files_and_folders(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx, ProjectOptions::default(), &[]);
    f.pick(cx, "crates/glint-editor/src/element.rs");
    f.pick(cx, "crates/glint-theme/src/motion.rs");
    for (path, letter) in [
        ("Cargo.toml", "M"),
        ("crates/glint-editor/src/element.rs", "M"),
        ("crates/glint-editor/src/caret.rs", "A"),
        ("crates/glint-theme/src/motion.rs", "U"),
        // A folder has a dot in the color of the letter.
        ("crates", "M"),
    ] {
        let status = f.git(cx, path).expect(path);
        assert_eq!(status.letter(), Some(letter), "{path}");
    }
    assert_eq!(f.git(cx, "README.md"), None);
}

/// `explorer.excludeGitIgnore` and `files.exclude` hold when the folder opens and when they
/// change while it is open, and changing them asks git nothing. What git ignores is dimmed.
#[gpui_kit::test]
fn filters_apply_when_opening_and_when_changed(cx: &mut TestAppContext) {
    let options = |show_ignored: bool, exclude: Option<&str>| {
        let mut options = ProjectOptions {
            tree_show_ignored: show_ignored,
            ..ProjectOptions::default()
        };
        options.exclude.extend(exclude.map(Into::into));
        options
    };
    let files = [
        (".gitignore", ".env\n"),
        (".env", "TOKEN=standin\n"),
        ("scratch.tmp", "notes\n"),
    ];
    let f = Fixture::demo(cx, options(false, None), &files);
    let asked = f.read(cx, |files, _| files.git_refreshes());
    let shown = |cx: &mut TestAppContext| {
        let mut rows = f.rows(cx);
        rows.retain(|row| row == ".env" || row == "scratch.tmp");
        rows
    };
    assert_eq!(shown(cx), ["scratch.tmp"], "as it opens");
    for (options, rows) in [
        (options(true, None), &[".env", "scratch.tmp"][..]),
        (options(true, Some("*.tmp")), &[".env"]),
        (options(false, None), &["scratch.tmp"]),
    ] {
        let why = format!("{:?} {}", options.exclude, options.tree_show_ignored);
        f.act(cx, |files, _, cx| {
            let project = files.project().expect("a project").with_options(options);
            files.replace_project(project, cx);
        });
        assert_eq!(shown(cx), rows, "{why}");
        let dimmed = rows.contains(&".env").then_some(GitStatus::Ignored);
        assert_eq!(f.git(cx, ".env"), dimmed, "{why}");
    }
    assert_eq!(f.read(cx, |files, _| files.git_refreshes()), asked);
}

#[gpui_kit::test]
fn empty_state_buttons_emit_events(cx: &mut TestAppContext) {
    let (window, files) = open(cx, FilesTool::new);
    let events = record::<_, FilesEvent>(cx, &files);
    cx.update_window(window, |_, window, cx| {
        window.click("files-open", cx);
        window.click("files-clone", cx);
    })
    .expect("window");
    assert_eq!(
        *events.borrow(),
        [FilesEvent::OpenFolder, FilesEvent::CloneRepository]
    );
}

/// ⌘-click adds or removes one entry, ⇧-click and ⇧↑ ⇧↓ take the range from the anchor, ⌘A
/// takes them all and Esc keeps the one in focus. None of it opens anything. Copy Path copies
/// every selected path and delete asks once for all of them.
#[gpui_kit::test]
fn several_entries_are_selected_by_keys_and_clicks(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    let all = ["alpha", "beta", "main.rs", "README.md"];
    f.pick(cx, "main.rs");
    for (key, selected) in [
        ("shift-up", &all[1..3]),
        ("shift-up", &all[..3]),
        ("shift-down", &all[1..3]),
        ("escape", &all[1..2]),
        ("cmd-a", &all[..]),
        ("down", &all[2..3]),
        ("shift-up", &all[1..3]),
    ] {
        f.press(cx, key);
        assert_eq!(f.selected(cx), selected, "{key}");
    }
    f.run(cx, CopyRelativePath);
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("beta\nmain.rs"));

    let (cmd, shift) = (Modifiers::command(), Modifiers::shift());
    f.click_row(cx, 3, Modifiers::none());
    assert_eq!(f.events().len(), 1, "a plain click previews the file");
    for (row, held, selected) in [
        (4, cmd, &all[2..]),
        (3, cmd, &all[3..]),
        // From the entry ⌘ was last on.
        (1, shift, &all[..3]),
        (4, cmd | shift, &all[..]),
        (4, cmd, &all[..3]),
    ] {
        f.click_row(cx, row, held);
        assert_eq!(f.selected(cx), selected, "{row} {held:?}");
    }
    assert_eq!(f.rows(cx), CLOSED, "no folder opens");
    assert!(f.events().is_empty());

    f.press(cx, "cmd-backspace enter");
    let deleted = all[..3]
        .iter()
        .map(|rel| FilesEvent::Deleted { path: f.path(rel) });
    assert_eq!(f.events(), deleted.collect::<Vec<_>>());
    assert!(!f.path("alpha").exists() && !f.path("main.rs").exists());
    assert_eq!(f.rows(cx), ["project", "README.md"]);
    assert_eq!(f.selected(cx), ["README.md"]);
}

/// The folder's own row has VS Code's buttons: New File, New Folder, Refresh and Collapse.
#[gpui_kit::test]
fn the_workspace_row_has_new_refresh_and_collapse(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.pick(cx, "alpha/a1.rs");
    f.click(cx, "files-header-collapse");
    assert_eq!(f.rows(cx), CLOSED);

    f.write("zeta.txt", "z\n");
    f.click(cx, "files-header-refresh");
    assert_eq!(f.rows(cx).last().expect("a row"), "zeta.txt");
    f.click(cx, "files-header-new-folder");
    f.name(cx, "gamma");
    assert!(f.path("gamma").is_dir());
    f.click(cx, "files-header-new-file");
    f.name(cx, "delta.txt");
    assert!(f.path("gamma/delta.txt").is_file());
}

/// A cut is pasted once, and open tabs hear where the file went. A name that is taken asks: Skip
/// keeps both, Replace takes the new one. A folder does not go into itself.
#[gpui_kit::test]
fn cut_entries_move_once_and_ask_before_replacing(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    let readme = |cut| Some((vec!["README.md".to_owned()], cut));
    f.pick(cx, "README.md");
    for (key, clipboard) in [
        ("cmd-x", readme(true)),
        ("escape", None),
        ("cmd-x", readme(true)),
        ("cmd-c", readme(false)),
        ("escape", readme(false)),
        ("cmd-x", readme(true)),
    ] {
        f.press(cx, key);
        assert_eq!(f.clipboard(cx), clipboard, "{key}");
    }
    f.pick(cx, "beta");
    f.press(cx, "cmd-v");
    let moved = FilesEvent::Renamed {
        from: f.path("README.md"),
        to: f.path("beta/README.md"),
    };
    assert_eq!(f.events(), std::slice::from_ref(&moved));
    assert_eq!(f.clipboard(cx), None);
    assert_eq!(f.text("README.md"), None);
    assert_eq!(f.text("beta/README.md").as_deref(), Some("# readme\n"));
    assert_eq!(f.selected(cx), ["beta/README.md"]);
    let open = ["project", "alpha", "beta", "b1.txt", "README.md", "main.rs"];
    assert_eq!(f.rows(cx), open);

    f.write("README.md", "# new\n");
    f.click(cx, "files-header-refresh");
    let cut_into_beta = |cx: &mut TestAppContext| {
        f.pick(cx, "README.md");
        f.press(cx, "cmd-x");
        f.pick(cx, "beta");
        f.press(cx, "cmd-v");
        assert!(f.asks(cx));
    };
    cut_into_beta(cx);
    f.press(cx, "escape");
    assert!(!f.asks(cx));
    assert_eq!(f.text("README.md").as_deref(), Some("# new\n"));
    assert_eq!(f.text("beta/README.md").as_deref(), Some("# readme\n"));
    assert!(f.events().is_empty());
    cut_into_beta(cx);
    f.press(cx, "enter");
    assert_eq!(f.text("README.md"), None);
    assert_eq!(f.text("beta/README.md").as_deref(), Some("# new\n"));
    assert_eq!(f.events(), [moved]);

    f.pick(cx, "alpha");
    f.press(cx, "cmd-x");
    f.pick(cx, "alpha/a1.rs");
    f.press(cx, "cmd-v");
    let error = f.read(cx, |files, _| files.error().map(str::to_owned));
    assert_eq!(error.as_deref(), Some("Can't paste “alpha” into itself."));
    assert!(f.path("alpha/a1.rs").exists());
}

/// A copy goes into the selected folder, or beside the selected file, as often as it is pasted, off
/// the thread that draws; in place it is a duplicate. Other apps get its path.
#[gpui_kit::test]
fn copied_entries_are_pasted_by_the_selection(cx: &mut TestAppContext) {
    let f = Fixture::plain(cx);
    f.pick(cx, "main.rs");
    f.press(cx, "cmd-c");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, f.path("main.rs").to_str().map(str::to_owned));
    with_window(cx, f.window, &f.files, |files, _, cx| files.paste(cx));
    assert!(f.read(cx, |files, _| files.is_pasting()));
    assert!(!f.path("main copy.rs").exists());
    settle(cx, f.window);
    assert!(!f.read(cx, |files, _| files.is_pasting()));
    assert_eq!(f.selected(cx), ["main copy.rs"]);
    f.press(cx, "cmd-v");
    for name in ["main.rs", "main copy.rs", "main copy 2.rs"] {
        assert_eq!(f.text(name).as_deref(), Some("fn main() {}\n"), "{name}");
    }

    // A folder goes beside itself, not into itself.
    f.pick(cx, "alpha");
    f.press(cx, "cmd-c cmd-v");
    assert!(f.path("alpha copy/a1.rs").exists());
    // Beside the selected file, and with the folder's own row selected, at the top.
    f.pick(cx, "README.md");
    f.press(cx, "cmd-c");
    f.pick(cx, "alpha/a1.rs");
    f.press(cx, "cmd-v home cmd-v");
    assert!(f.path("alpha/README.md").exists());
    assert!(f.path("README copy.md").exists());

    // Several stay selected where they land; what is in a selected folder goes with it.
    f.pick(cx, "main.rs");
    f.press(cx, "shift-down cmd-c");
    f.pick(cx, "beta");
    f.press(cx, "cmd-v");
    assert_eq!(f.selected(cx), ["beta/main.rs", "beta/README copy.md"]);
    f.press(cx, "cmd-a cmd-c");
    let (entries, _) = f.clipboard(cx).expect("copied");
    assert_eq!(
        entries,
        [
            "alpha",
            "alpha copy",
            "beta",
            "main copy 2.rs",
            "main copy.rs",
            "main.rs",
            "README copy.md",
            "README.md",
        ]
    );
}

/// The file clipboard is the app's, so files cut in one window go into another.
#[gpui_kit::test]
fn paste_into_another_window(cx: &mut TestAppContext) {
    let first = Fixture::plain(cx);
    let second = Fixture::plain(cx);
    first.pick(cx, "README.md");
    first.act(cx, |files, _, cx| files.cut_selected(cx));
    second.pick(cx, "beta");
    second.act(cx, |files, _, cx| files.paste(cx));
    assert_eq!(first.text("README.md"), None);
    assert!(second.path("beta/README.md").exists());
    assert_eq!(first.clipboard(cx), None);
}

/// A name in any script is found by typing it. A folder that is gone from under the Explorer
/// leaves it as it was: no key brings Glint down.
#[gpui_kit::test]
fn files_tool_tolerates_unicode_and_missing_roots(cx: &mut TestAppContext) {
    let f = Fixture::open(cx, ProjectOptions::default(), |root| {
        for path in ["données/été.txt", "日本語.md", "🌍.rs"] {
            write(root, path, "x").expect("a file");
        }
    });
    type_text(cx, f.window, "日");
    assert_eq!(f.selected(cx), ["日本語.md"]);
    std::fs::remove_dir_all(f.path("")).expect("the folder goes");
    f.press(cx, "home right down right f2 escape");
}
