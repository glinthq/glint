//! What the app's tests share: a project in a folder of its own, and a window on it. The settings
//! and the data the app keeps are this process's alone.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use glint_app::workspace::{Overlay, Workspace, WorkspaceOptions};
use glint_base::item::{ItemHandle, OpenMode};
use glint_base::notifications::Notification;
use glint_base::tools::{ToolDescriptor, ToolId};
use glint_editor::{Document, Editor};
use glint_lsp::fake::{FakeLauncher, FakeOptions};
use glint_platform::timing::HANG_GUARD;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::terminal::TerminalTool;
use glint_text::SelectionSet;
use glint_tools::test_support::{self, TempDir};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, ElementId, Entity, Focusable as _, Global, Modifiers, Pixels,
    TestAppContext, VisualTestContext,
};

/// Makes this process's own folder the place of Glint's settings (`config` in it), of its data
/// (`data`) and of Claude Code's (`claude`), and returns it.
pub fn isolate() -> PathBuf {
    static ENV: Once = Once::new();
    let dir = glint_platform::temp::run_dir("glint-app-tests");
    ENV.call_once(|| {
        for (name, folder) in [
            ("GLINT_CONFIG_DIR", "config"),
            ("GLINT_DATA_DIR", "data"),
            ("CLAUDE_CONFIG_DIR", "claude"),
        ] {
            let folder = dir.join(folder);
            std::fs::create_dir_all(&folder).expect("a folder of this process");
            // SAFETY: set once, before anything of the app that reads them runs.
            unsafe { std::env::set_var(name, folder) };
        }
    });
    dir
}

/// A project's folder, removed at the end of its test.
pub struct Project(TempDir);

impl Project {
    pub fn new(files: &[(&str, &str)]) -> Self {
        // A test may trust the folder, or keep something about it, before it opens a window.
        isolate();
        let project = Self(TempDir::new("app").expect("a folder"));
        for (path, text) in files {
            project.write(path, text);
        }
        project
    }

    /// `src/lib.rs`, `src/main.rs` and `README.md`.
    pub fn rust() -> Self {
        Self::new(&[
            ("src/lib.rs", "pub fn lib() {}\n"),
            ("src/main.rs", "fn main() {}\n"),
            ("README.md", "# demo\n"),
        ])
    }

    pub fn root(&self) -> &Path {
        self.0.path()
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root().join(rel)
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).expect("a file of the project")
    }

    pub fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        let path = self.path(rel);
        let folder = path.parent().expect("a file is in a folder");
        std::fs::create_dir_all(folder).expect("the file's folder");
        std::fs::write(path, bytes).expect("the file");
    }

    /// Writes a program of the project, a shell script, and returns its path.
    #[cfg(unix)]
    pub fn program(&self, rel: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        self.write(rel, script);
        let path = self.path(rel);
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&path, executable).expect("an executable");
        path
    }

    /// Runs git here, apart from the settings of whoever runs the tests.
    pub fn git(&self, args: &[&str]) -> String {
        test_support::git(self.root(), args).expect("git")
    }

    /// Makes the folder a repository with all its files in one commit.
    pub fn commit(&self) {
        self.git(&["init", "-q", "-b", "main"]);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "init"]);
    }
}

/// How the tests open a window: nothing on the disk is watched, nothing is kept for the next
/// start, nothing moves.
pub fn options() -> WorkspaceOptions {
    WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: false,
        chrome: None,
        animate: false,
        first_run: false,
    }
}

/// The terminal of a window opened by other means than [`window`] shows a prompt too, and runs no
/// shell: what the app types there does not happen.
pub fn terminal_without_a_shell(cx: &mut VisualTestContext) {
    cx.update(|_, cx| register_terminal(cx));
}

fn register_terminal(cx: &mut gpui_kit::App) {
    glint_base::tools::register(
        ToolDescriptor::new(ToolId::Terminal, |ctx, window, cx| {
            let settings = ctx.settings.clone();
            Box::new(cx.new(|cx| TerminalTool::display_only(b"$ ", &settings, window, cx)))
                as Box<dyn ItemHandle>
        }),
        cx,
    );
}

/// The app is set up: once for a test, however many windows it opens.
struct Ready;

impl Global for Ready {}

/// A window of the app on a folder, or on none. Its terminal shows a prompt and runs no shell.
pub fn window<'a>(
    root: Option<&Path>,
    options: WorkspaceOptions,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    isolate();
    cx.update(|cx| {
        if cx.has_global::<Ready>() {
            return;
        }
        cx.set_global(Ready);
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
        register_terminal(cx);
    });
    let root = root.map(Path::to_path_buf);
    let mut built = None;
    // The kit's root is around it as in Glint: Tab goes from one control to the next there.
    let (_, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| Workspace::new(root, options, window, cx));
        glint_app::app::track_workspace(&workspace, window, cx);
        built = Some(workspace.clone());
        gpui_kit::base::Root::new(workspace, window, cx)
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (built.expect("the workspace"), cx)
}

/// The person's settings.json, from here on.
pub fn settings(text: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| glint_base::config::set_user_settings_text(text, cx));
    settle(cx);
}

/// Lets what waits for a file, for git or for a timer finish.
pub fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(400));
    }
    cx.run_until_parked();
}

/// Waits until `done`: linters, formatters and language servers answer on their own threads. The
/// minute is a guard against a hang, not a window.
pub fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + HANG_GUARD;
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Draws the window.
pub fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.render_frame(cx));
}

/// Opens a file and puts the focus into its text.
pub fn open(
    path: &Path,
    mode: OpenMode,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<EditorItem> {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.open_path(path, mode, None, window, cx))
    });
    settle(cx);
    let item = active_editor(workspace, cx);
    focus(&item, cx);
    item
}

/// The editor in front.
pub fn active_editor(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<EditorItem> {
    cx.update(|_, cx| workspace.read(cx).active_editor(cx).expect("an editor"))
}

/// The text view of the editor in front.
pub fn active_text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<Editor> {
    let item = active_editor(workspace, cx);
    cx.update(|_, cx| item.read(cx).editor().clone())
}

/// The offset of the middle of `words`, which the text has.
pub fn offset_in(words: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
    let text = cx.update(|_, cx| editor.read(cx).document().read(cx).text().to_string());
    text.find(words).expect(words) + words.len() / 2
}

/// Puts the focus into the text and the caret into the middle of `words`.
pub fn caret_in(words: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    let offset = offset_in(words, editor, cx);
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            editor.set_selections(SelectionSet::cursor(offset), cx);
        })
    });
    cx.run_until_parked();
}

pub fn focus(item: &Entity<EditorItem>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let handle = item.read(cx).editor().read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
}

pub fn document(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> Entity<Document> {
    cx.update(|_, cx| item.read(cx).document(cx))
}

/// The titles of the tabs beside the one in front.
pub fn tabs(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().read(cx);
        let titles = pane.tabs().iter().map(|tab| tab.item.title(cx).to_string());
        titles.collect()
    })
}

/// Clicks the element of this id.
pub fn click(id: impl Into<ElementId>, cx: &mut VisualTestContext) {
    frame(cx);
    cx.update(|window, cx| window.click(id, cx));
    settle(cx);
}

/// Clicks it with the other button: its menu opens.
pub fn right_click(id: impl Into<ElementId>, cx: &mut VisualTestContext) {
    frame(cx);
    cx.update(|window, cx| window.right_click(id, cx));
    settle(cx);
}

/// Clicks the row called `label` of the menu that is open.
pub fn choose(label: &str, cx: &mut VisualTestContext) {
    frame(cx);
    cx.update(|window, cx| {
        let mut menu = window.within("popup-menu");
        let row = (0..60_usize).find(|row| {
            let found = menu.find_all(*row);
            found.iter().any(|row| row.label() == Some(label))
        });
        let row = row.unwrap_or_else(|| panic!("the menu has no {label:?}"));
        menu.click(row, cx);
    });
    settle(cx);
}

/// Clicks the option called `label` of the list of a `Select` that is open.
pub fn choose_option(label: &str, cx: &mut VisualTestContext) {
    frame(cx);
    cx.update(|window, cx| {
        let mut list = window.within("select-list");
        let found = |ix: &usize| {
            let options = list.find_all(("select-option", *ix));
            options.iter().any(|option| option.label() == Some(label))
        };
        let option = (0..60_usize).find(found);
        let option = option.unwrap_or_else(|| panic!("the list has no {label:?}"));
        list.click(("select-option", option), cx);
    });
    settle(cx);
}

/// Presses keys, one after the other. A letter that no key has types itself.
pub fn keys(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

/// Types text, a character after the other.
pub fn typed(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

/// Runs a command by its id.
pub fn run(command: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.run_command(command, window, cx));
    });
    settle(cx);
}

/// Trusts the window's folder, and takes away the notice that it is.
pub fn trust(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        workspace.update(cx, |ws, cx| {
            ws.trust_workspace(cx);
            let notice = ws.notifications().entries()[0].id;
            ws.notifications_mut().remove(notice);
        })
    });
    cx.run_until_parked();
}

/// Starts a stand-in for the language server of the file in front, and trusts the window's folder
/// first if nobody has.
pub fn serve(
    options: FakeOptions,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Arc<FakeLauncher> {
    cx.executor().allow_parking();
    let launcher = Arc::new(FakeLauncher::new(options));
    let folder = cx.update(|_, cx| {
        workspace.update(cx, |ws, cx| {
            ws.lsp_unattended(Some(launcher.clone()), cx);
            ws.root(cx).expect("a folder")
        })
    });
    // In a trusted one it is starting now, and trust would start another.
    if !glint_base::persistence::is_trusted(&folder) {
        trust(workspace, cx);
    }
    until(cx, "the server runs", |cx| {
        let line = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.active_language_server(cx)));
        line.is_some_and(|line| line.ends_with("(running)"))
    });
    launcher
}

/// The titles of what the window has said, the newest first.
pub fn said(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let entries = workspace.read(cx).notifications().entries().iter();
        let titles = entries.map(|entry| entry.notification.title.to_string());
        titles.collect()
    })
}

/// The newest notification called `title`.
pub fn notification(
    title: &str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Notification {
    let found = cx.update(|_, cx| {
        let mut entries = workspace.read(cx).notifications().entries().iter();
        let entry = entries.find(|entry| entry.notification.title == title);
        entry.map(|entry| entry.notification.clone())
    });
    found.unwrap_or_else(|| panic!("no {title:?} in {:?}", said(workspace, cx)))
}

/// Opens the bell's list, if it is closed, and draws it as it is now.
pub fn open_bell(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let list = Some(Overlay::Notifications);
    cx.update(|_, cx| {
        workspace.update(cx, |ws, cx| {
            if ws.overlay() != list {
                ws.toggle_overlay(Overlay::Notifications, cx);
            }
        })
    });
    settle(cx);
    frame(cx);
}

/// The labels of the buttons in the row of the newest notification called `title` in the bell's
/// list, which is open.
pub fn row_buttons(
    title: &str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let id = notification_id(title, workspace, cx);
    let said = notification(title, workspace, cx);
    let buttons = ROW_KEYS.into_iter().zip(said.buttons());
    row(id, cx);
    cx.update(|window, _| {
        buttons
            .filter(|(key, _)| window.try_find((*key, id)).is_some())
            .map(|(_, button)| button.label.to_string())
            .collect()
    })
}

/// What the row of the notification `id` covers in the bell's list.
pub fn row(id: u64, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let drawn = cx.debug_bounds(format!("notification-{id}").leak());
    drawn.unwrap_or_else(|| panic!("notification {id} has a row"))
}

/// Clicks the button `label` in that row.
pub fn click_in_row(
    label: &str,
    title: &str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    let id = notification_id(title, workspace, cx);
    let said = notification(title, workspace, cx);
    let mut buttons = ROW_KEYS.into_iter().zip(said.buttons());
    let (key, _) = buttons
        .find(|(_, button)| button.label == label)
        .unwrap_or_else(|| panic!("{title:?} has no {label:?}"));
    let at = cx.update(|window, _| window.find((key, id)).bounds().center());
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
    frame(cx);
}

/// The buttons of a row of the bell's list, from the first.
const ROW_KEYS: [&str; 3] = [
    "notification-action",
    "notification-secondary",
    "notification-tertiary",
];

fn notification_id(title: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> u64 {
    let id = cx.update(|_, cx| {
        let mut entries = workspace.read(cx).notifications().entries().iter();
        let entry = entries.find(|entry| entry.notification.title == title);
        entry.map(|entry| entry.id)
    });
    id.unwrap_or_else(|| panic!("no {title:?} in {:?}", said(workspace, cx)))
}

/// Presses the first button of the newest notification called `title`.
pub fn press(title: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let button = notification(title, workspace, cx).action.expect("a button");
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.run_notification_action(&button.command, button.argument.as_deref(), window, cx)
        })
    });
    cx.run_until_parked();
}
