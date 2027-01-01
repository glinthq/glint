//! One folder in several windows. Its project, its documents and its servers are its host's, one
//! for all: for a window of the folder, and for a window of another folder that has files and chats
//! of this one in its tabs, as a guest. A guest file has what its own folder gives it, and what is
//! asked or said about it comes once, in the window in front.
//!
//! In each test `there` is the folder's own window and `here` one of another folder.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use glint_agent_ui::agent::AgentView;
use glint_app::app;
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::extensions;
use glint_base::item::{OpenMode, TabItem as _};
use glint_base::notifications::Notification;
use glint_base::persistence::{is_trusted, trust_folder};
use glint_base::project::ProjectUpdate;
use glint_base::tools::ToolId;
use glint_editor::{Document, DocumentEvent};
use glint_lsp::fake::{FakeLauncher, FakeOptions};
use glint_project::ProjectEvent;
use glint_project_host::project_host::{HostEvent, ProjectHost};
use glint_tabs::items::markdown_preview::MarkdownPreview;
use glint_tabs::items::tools::{DiffItem, FilesItem, ProblemsItem};
use glint_tools::problems::Severity;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Context, Entity, Focusable, TestAppContext, VisualTestContext, point, px};

use super::qa_robustness::{answer, dirty, edit, text};
use super::tools::Tools;
use crate::common::*;

/// A window of the app, and what its keys and clicks go through.
struct AppWindow {
    workspace: Entity<Workspace>,
    cx: VisualTestContext,
    /// Its folder, where the test has no other use for it.
    _folder: Option<Project>,
}

impl AppWindow {
    /// The project's own window.
    fn of(project: &Project, cx: &TestAppContext) -> Self {
        Self::with(options(), project, cx)
    }

    fn with(options: WorkspaceOptions, project: &Project, cx: &TestAppContext) -> Self {
        // A new chat asks its agent on a thread of its own.
        cx.executor().allow_parking();
        let mut app = cx.clone();
        let (workspace, window) = window(Some(project.root()), options, &mut app);
        let cx = window.clone();
        Self {
            workspace,
            cx,
            _folder: None,
        }
    }

    /// A window of another folder, with a chat of this project and so with its host.
    fn elsewhere(guest: &Project, cx: &TestAppContext) -> Self {
        let folder = Project::new(&[]);
        let mut here = Self::of(&folder, cx);
        here._folder = Some(folder);
        here.chat_of(guest.root());
        here
    }

    fn chat_of(&mut self, folder: &Path) -> Entity<AgentView> {
        let folder = Some(folder.to_path_buf());
        let chat = self.cx.update(|window, cx| {
            let chat = |ws: &mut Workspace, cx: &mut Context<Workspace>| {
                ws.new_chat_in(folder, window, cx)
            };
            self.workspace.update(cx, chat)
        });
        settle(&mut self.cx);
        chat
    }

    /// Opens a file in a tab that stays.
    fn open(&mut self, path: &Path) -> Entity<Document> {
        self.open_as(OpenMode::Permanent, path)
    }

    fn open_as(&mut self, mode: OpenMode, path: &Path) -> Entity<Document> {
        let item = open(path, mode, &self.workspace, &mut self.cx);
        document(&item, &mut self.cx)
    }

    /// Opens what is changed in a file and not staged.
    fn diff(&mut self, mode: OpenMode, path: &Path) -> Entity<DiffItem> {
        self.cx.update(|window, cx| {
            let diff = |ws: &mut Workspace, cx: &mut Context<Workspace>| {
                ws.open_diff(path, false, mode, window, cx)
            };
            self.workspace.update(cx, diff)
        });
        settle(&mut self.cx);
        let mut diffs = self.items::<DiffItem>().into_iter();
        let shown = diffs.find(|diff| self.cx.update(|_, cx| diff.read(cx).path() == path));
        shown.expect("its diff")
    }

    fn show(&mut self, tool: ToolId) {
        self.cx.update(|window, cx| {
            let show =
                |ws: &mut Workspace, cx: &mut Context<Workspace>| ws.focus_tool(tool, window, cx);
            self.workspace.update(cx, show)
        });
        settle(&mut self.cx);
    }

    /// The tabs of a kind.
    fn items<T: 'static>(&mut self) -> Vec<Entity<T>> {
        let workspace = &self.workspace;
        self.cx.update(|_, cx| workspace.read(cx).items_of::<T>(cx))
    }

    fn has_keyboard(&mut self, item: &Entity<impl Focusable>) -> bool {
        self.cx.update(|window, cx| {
            let handle = item.read(cx).focus_handle(cx);
            handle.contains_focused(window, cx)
        })
    }

    fn keys(&mut self, pressed: &str) {
        keys(pressed, &mut self.cx);
    }

    fn bring_to_front(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
    }

    /// Closes the window, which asks nothing.
    fn close(self) {
        let Self {
            workspace, mut cx, ..
        } = self;
        drop(workspace);
        let windows = cx.windows().len();
        keys("cmd-shift-w", &mut cx);
        assert!(!cx.has_pending_prompt(), "nothing to ask");
        assert_eq!(cx.windows().len(), windows - 1);
    }
}

/// The host of the project, while a window has it.
fn host(project: &Project, cx: &mut TestAppContext) -> Option<Entity<ProjectHost>> {
    cx.update(|cx| ProjectHost::existing(project.root(), cx))
}

/// Trusts the project and gives its host stand-ins for the language servers.
fn servers(options: FakeOptions, project: &Project, cx: &mut TestAppContext) -> Arc<FakeLauncher> {
    let launcher = Arc::new(FakeLauncher::new(options));
    trust_folder(project.root()).expect("trusted");
    let host = host(project, cx).expect("a window has the project");
    cx.update(|cx| {
        host.update(cx, |host, cx| {
            host.lsp_unattended(Some(launcher.clone()), cx);
            host.trusted_now(cx);
        })
    });
    launcher
}

/// How often the project's servers heard this.
fn heard(method: &str, servers: &FakeLauncher) -> usize {
    let servers = servers.started();
    let said = servers.iter().flat_map(|server| server.received());
    said.filter(|heard| heard == method).count()
}

/// Lets the project's linters and formatters run in a test.
fn attend(project: &Project, cx: &mut TestAppContext) {
    let host = host(project, cx).expect("a window has the project");
    cx.update(|cx| {
        host.update(cx, |host, cx| {
            host.lint_unattended(cx);
            host.format_unattended(cx);
        })
    });
}

/// What linters and servers say about the text.
fn problems(document: &Entity<Document>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let said = document.read(cx).diagnostics().iter();
        said.map(|problem| problem.message.to_string()).collect()
    })
}

/// What the ESLint of [`javascript`] finds, as the text shows it.
const UNUSED: &str = "unused eslint(no-unused-vars)";

/// A project whose ESLint finds one thing in every file and whose Prettier puts one space on each
/// side of every `=`.
fn javascript() -> Project {
    let project = Project::new(&[
        ("eslint.config.js", ""),
        (".prettierrc", "{}"),
        ("app.js", "let a=1\n"),
    ]);
    project.program(
        "node_modules/.bin/eslint",
        r#"#!/bin/sh
cat > /dev/null
echo '[{"messages":[{"ruleId":"no-unused-vars","severity":1,"message":"unused","line":1,"column":5}]}]'
"#,
    );
    project.program(
        "node_modules/.bin/prettier",
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 3.7.4 && exit\nsed 's/ *= */ = /g'\n",
    );
    project
}

/// A project in git with one file, `README.md`, that has a change.
fn changed() -> Project {
    let project = Project::new(&[("README.md", "committed\n")]);
    project.commit();
    project.write("README.md", "changed\n");
    project
}

#[gpui_kit::test]
fn grammar_selection_belongs_to_the_serving_folder(cx: &mut TestAppContext) {
    let project = Project::new(&[
        (
            ".glint/settings.json",
            r#"{"files.associations":{"*.demo":"json"}}"#,
        ),
        ("file.demo", "{}"),
    ]);
    let mut owner = AppWindow::of(&project, cx);
    let mut guest = AppWindow::elsewhere(&project, cx);
    let path = project.path("file.demo");
    let first = owner.open(&path);
    // Check the owner before introducing another view. A wrong resolution here would
    // otherwise leave two listeners each undoing the other's mode.
    assert_eq!(
        first.read_with(cx, |d, _| d.language()),
        Some(glint_syntax::LanguageId::Json)
    );
    let other = guest.open(&path);
    assert_eq!(first, other);
    settle(&mut owner.cx);
    assert_eq!(
        other.read_with(cx, |d, _| d.language()),
        Some(glint_syntax::LanguageId::Json)
    );
}

#[gpui_kit::test]
fn windows_of_one_folder_share_its_host_until_the_last_goes(cx: &mut TestAppContext) {
    let project = Project::rust();
    let main = project.path("src/main.rs");
    let unrelated = Project::new(&[]);
    let mut unrelated = AppWindow::of(&unrelated, cx);
    let mut there = AppWindow::of(&project, cx);
    let servers = servers(FakeOptions::default(), &project, cx);
    let opened = there.open(&main).entity_id();
    until(&mut there.cx, "its server", |_| {
        heard("textDocument/didOpen", &servers) == 1
    });
    let here = AppWindow::elsewhere(&project, cx);
    let shared = host(&project, cx).expect("the project's host");
    cx.update(|cx| {
        let (there, here) = (there.workspace.read(cx), here.workspace.read(cx));
        assert_eq!(there.host(), &shared);
        assert_eq!(here.guest_host(project.root()), Some(shared.clone()));
        let shared = shared.read(cx);
        assert_eq!(there.project(), shared.project());
        let document = shared.documents().get(&main).expect("the open file");
        assert_eq!(document.0.entity_id(), opened);
    });
    drop(shared);

    there.close();
    assert!(host(&project, cx).is_some(), "the other window has it");
    assert_eq!(heard("shutdown", &servers), 0);
    here.close();
    until(&mut unrelated.cx, "the host ends", |cx| {
        host(&project, cx).is_none()
    });
    until(&mut unrelated.cx, "the server stops", |_| {
        heard("shutdown", &servers) == 1
    });
}

/// A tab and a window that close ask about unsaved text only when no other tab in the app shows it,
/// and quitting asks once about all of it.
#[gpui_kit::test]
fn only_the_last_view_in_the_app_asks_about_unsaved_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.txt", ""), ("notes.txt", "")]);
    let [main, notes] = ["main.txt", "notes.txt"].map(|file| project.path(file));
    let mut there = AppWindow::of(&project, cx);
    let mut here = AppWindow::elsewhere(&project, cx);
    there.open(&main);
    let document = here.open(&main);
    edit(&document, "mine\n", &mut here.cx);

    here.keys("cmd-w");
    assert!(!cx.has_pending_prompt());
    assert!(dirty(&document, &mut here.cx));
    there.keys("cmd-w");
    answer("Cancel", &mut there.cx);

    here.open(&main);
    let other = here.open(&notes);
    edit(&other, "mine\n", &mut here.cx);
    let may_quit = Rc::new(Cell::new(None));
    let (asked, answered) = (cx.update(app::ask_before_quit), may_quit.clone());
    cx.spawn(async move |_| answered.set(Some(asked.await)))
        .detach();
    cx.run_until_parked();
    let (_, unsaved) = cx.pending_prompt().expect("a question");
    for file in ["main.txt", "notes.txt"] {
        assert_eq!(unsaved.matches(file).count(), 1, "{unsaved}");
    }
    answer("Don't Save", &mut here.cx);
    assert!(!cx.has_pending_prompt(), "asked once");
    assert_eq!(may_quit.get(), Some(true));

    drop((document, other));
    there.close();
    here.keys("cmd-shift-w");
    answer("Cancel", &mut here.cx);
    assert_eq!(cx.windows().len(), 1);
}

/// How often the window has asked about a file that changed on the disk under unsaved text.
fn conflicts(window: &AppWindow, cx: &mut TestAppContext) -> usize {
    cx.update(|cx| {
        let entries = window.workspace.read(cx).notifications().entries().iter();
        let titles = entries.map(|entry| entry.notification.title.as_str());
        titles
            .filter(|title| title.contains("changed on disk"))
            .count()
    })
}

/// What another program writes is read once, however many windows show the file and look at the
/// disk, and over unsaved text it is asked about once, in the window in front if that shows the
/// file, in an editor or in a diff, whichever window opened it first.
#[gpui_kit::test]
fn a_disk_change_reloads_once_and_asks_only_where_the_file_shows(cx: &mut TestAppContext) {
    let project = changed();
    let readme = project.path("README.md");
    let mut here = AppWindow::elsewhere(&project, cx);
    let diff = here.diff(OpenMode::Permanent, &readme);
    let document = cx.update(|cx| diff.read(cx).document().cloned());
    let document = document.expect("the diff is of the file on the disk");
    let mut there = AppWindow::of(&project, cx);

    let written = Cell::new(0);
    let conflict = |front: &mut AppWindow| {
        edit(&document, "mine\n", &mut front.cx);
        written.set(written.get() + 1);
        project.write("README.md", format!("theirs, {}\n", written.get()));
        front.bring_to_front();
        front
            .cx
            .update(|_, cx| document.update(cx, |document, cx| document.check_disk(cx)));
        until(&mut front.cx, "the conflict", |cx| {
            cx.update(|_, cx| document.read(cx).has_conflict())
        });
        settle(&mut front.cx);
        front
            .cx
            .update(|_, cx| document.update(cx, |document, cx| document.keep_local(cx)));
        front.cx.run_until_parked();
    };
    let mut asked =
        |here: &AppWindow, there: &AppWindow| [conflicts(here, cx), conflicts(there, cx)];
    conflict(&mut here);
    assert_eq!(asked(&here, &there), [1, 0], "its diff is shown");
    here.open(&readme);
    there.open(&readme);
    conflict(&mut here);
    assert_eq!(asked(&here, &there), [2, 0]);
    conflict(&mut there);
    assert_eq!(asked(&here, &there), [2, 1]);
    there.keys("cmd-w");
    conflict(&mut there);
    assert_eq!(asked(&here, &there), [3, 1], "it shows the file no more");
    here.keys("cmd-w");
    conflict(&mut here);
    assert_eq!(asked(&here, &there), [4, 1], "its diff is still shown");

    here.open(&readme);
    there.open(&readme);
    here.keys("cmd-s");
    until(&mut here.cx, "saved", |_| {
        project.read("README.md") == "mine\n"
    });
    let read = Rc::new(Cell::new(0));
    let counted = read.clone();
    let _heard = cx.update(|cx| {
        cx.subscribe(&document, move |_, event: &DocumentEvent, _| {
            if matches!(event, DocumentEvent::Reloaded) {
                counted.set(counted.get() + 1);
            }
        })
    });
    project.write("README.md", "theirs at last\n");
    let host = host(&project, cx).expect("the project's host");
    cx.update(|cx| {
        let project = host.read(cx).project().cloned().expect("a project");
        let written = ProjectEvent::Modified { path: readme };
        project.update(cx, |_, cx| {
            cx.emit(ProjectUpdate::Files(Arc::new(vec![written])))
        })
    });
    here.bring_to_front();
    there.bring_to_front();
    until(&mut there.cx, "read again", |cx| {
        text(&document, cx) == "theirs at last\n"
    });
    assert_eq!(read.get(), 1);
}

/// The problems of a file that only another window shows are in its own folder's Problems, not in
/// that window's.
#[gpui_kit::test]
fn one_list_of_problems_per_folder(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", "fn main() {\n    // FIXME later\n}\n")]);
    let mut there = AppWindow::of(&project, cx);
    let mut here = AppWindow::elsewhere(&project, cx);
    servers(FakeOptions::default(), &project, cx);
    let [listed_there, listed_here] = [&mut there, &mut here].map(|window| {
        window.show(ToolId::Problems);
        window.items::<ProblemsItem>().remove(0)
    });
    here.open(&project.path("src/main.rs"));
    let count = |listed: &Entity<ProblemsItem>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let tool = listed.read(cx).tool().read(cx);
            tool.count(Severity::Warning)
        })
    };
    until(&mut there.cx, "the problem", |cx| {
        frame(cx);
        count(&listed_there, cx) == 1
    });
    frame(&mut here.cx);
    assert_eq!(count(&listed_here, &mut here.cx), 0);
}

/// A guest file asks its own folder's server, and what the answer names opens in this window. A
/// place picked in the list of references has the keyboard then, though the list that closes gives
/// it back.
#[gpui_kit::test]
fn a_guest_files_server_answers_and_its_references_open_here(cx: &mut TestAppContext) {
    let project = Project::new(&[
        (
            "src/main.rs",
            "fn helper() {}\nfn main() {\n    helper();\n    other();\n}\n",
        ),
        ("src/other.rs", "pub fn other() {}\n"),
        ("src/uses.rs", "// helper\n"),
    ]);
    let [main, other, uses] =
        ["main", "other", "uses"].map(|name| project.path(&format!("src/{name}.rs")));
    let mut here = AppWindow::elsewhere(&project, cx);
    let options = FakeOptions {
        definition_files: vec![("other".into(), other.clone())],
        ..FakeOptions::default()
    };
    let servers = servers(options, &project, cx);
    here.open(&main);
    until(&mut here.cx, "its server", |_| {
        heard("textDocument/didOpen", &servers) == 1
    });
    let editor = active_text(&here.workspace, &mut here.cx);
    caret_in("    helper", &editor, &mut here.cx);
    here.keys("cmd-k cmd-i");
    until(&mut here.cx, "the hover", |cx| {
        let hover = cx.update(|_, cx| editor.read(cx).hover_markdown().flatten());
        hover.is_some_and(|hover| hover.contains("helper"))
    });
    here.keys("escape");

    let in_front = |path: &Path, here: &mut AppWindow| {
        let workspace = here.workspace.clone();
        until(&mut here.cx, "the file", |cx| {
            let item = active_editor(&workspace, cx);
            let shown = document(&item, cx);
            cx.update(|_, cx| shown.read(cx).path() == Some(path))
        });
    };
    caret_in("    other", &editor, &mut here.cx);
    here.keys("f12");
    in_front(&other, &mut here);

    here.open(&main);
    caret_in("    helper", &editor, &mut here.cx);
    here.keys("shift-f12");
    let workspace = here.workspace.clone();
    until(&mut here.cx, "the references", |cx| {
        cx.update(|_, cx| workspace.read(cx).locations_picker().is_some())
    });
    frame(&mut here.cx);
    typed("uses", &mut here.cx);
    here.keys("enter");
    in_front(&uses, &mut here);
    frame(&mut here.cx);
    let picked = active_text(&here.workspace, &mut here.cx);
    assert!(here.has_keyboard(&picked));
    assert_eq!(cx.windows().len(), 1);
}

/// A guest file is linted, and formatted by the key and as it is saved, by its own folder's tools.
#[gpui_kit::test]
fn a_file_in_a_window_with_no_folder_has_its_services(cx: &mut TestAppContext) {
    let project = javascript();
    trust_folder(project.root()).expect("trusted");
    let mut here = AppWindow::elsewhere(&project, cx);
    attend(&project, cx);
    // The save waits for the formatter as long as a guard against a hang does.
    let on_save = r#"{ "editor.formatOnSave": true, "glint.format.saveTimeout": 60000 }"#;
    settings(on_save, &mut here.cx);
    let document = here.open(&project.path("app.js"));
    until(&mut here.cx, "the linter's finding", |cx| {
        problems(&document, cx) == [UNUSED]
    });
    typed("b=2;", &mut here.cx);
    here.keys("cmd-s");
    until(&mut here.cx, "saved in order", |_| {
        project.read("app.js") == "b = 2;let a = 1\n"
    });
    edit(&document, "let c=3\n", &mut here.cx);
    here.keys("shift-alt-f");
    until(&mut here.cx, "in order", |cx| {
        text(&document, cx) == "let c = 3\n"
    });
}

/// Nothing of a folder runs before somebody trusts it. The button of a notice trusts the folder of
/// the file that the notice is about, whatever is in front by then: its files are linted in every
/// window, and no other folder's are.
#[gpui_kit::test]
fn trust_reaches_every_window_of_the_folder_and_no_other(cx: &mut TestAppContext) {
    const NOTICE: &str = "Prettier runs only in a trusted folder";
    let [project, own] = [javascript(), javascript()];
    let [guest_file, own_file] = [&project, &own].map(|project| project.path("app.js"));
    let mut there = AppWindow::of(&project, cx);
    let mut here = AppWindow::of(&own, cx);
    here.chat_of(project.root());
    attend(&project, cx);
    attend(&own, cx);
    there.open(&guest_file);
    let own_text = here.open(&own_file);
    let guest_text = here.open(&guest_file);
    here.bring_to_front();
    here.keys("shift-alt-f");
    let workspace = here.workspace.clone();
    until(&mut here.cx, NOTICE, |cx| said(&workspace, cx) == [NOTICE]);
    settle(&mut here.cx);
    assert!(problems(&guest_text, &mut here.cx).is_empty());

    here.open(&own_file);
    press(NOTICE, &here.workspace, &mut here.cx);
    until(&mut here.cx, "the guest's finding", |cx| {
        problems(&guest_text, cx) == [UNUSED]
    });
    let found = cx.update(|cx| there.workspace.read(cx).lint_findings(&guest_file).len());
    assert_eq!(found, 1, "in its own window too");
    assert!(is_trusted(project.root()) && !is_trusted(own.root()));
    assert!(problems(&own_text, &mut here.cx).is_empty());

    here.keys("shift-alt-f");
    until(&mut here.cx, NOTICE, |cx| said(&workspace, cx)[0] == NOTICE);
    here.open(&guest_file);
    press(NOTICE, &here.workspace, &mut here.cx);
    assert!(is_trusted(own.root()));
    until(&mut here.cx, "the finding", |cx| {
        problems(&own_text, cx) == [UNUSED]
    });
}

/// The tab that has just closed does not count as another view of its text.
#[gpui_kit::test]
fn close_all_on_a_split_unsaved_file_asks(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.txt", "disk\n")]);
    let mut there = AppWindow::of(&project, cx);
    let document = there.open(&project.path("main.txt"));
    there.keys("cmd-\\");
    edit(&document, "mine\n", &mut there.cx);
    there.keys("cmd-k cmd-w");
    answer("Cancel", &mut there.cx);
    assert!(!cx.has_pending_prompt(), "asked once");
}

/// A preview gives its place to the next one, unless it is the only view of unsaved text: of what
/// was typed in another window, whose tab has closed.
#[gpui_kit::test]
fn a_preview_of_unsaved_text_is_kept(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.txt", ""), ("other.txt", "")]);
    project.commit();
    for file in ["main.txt", "other.txt"] {
        project.write(file, "changed\n");
    }
    let main = project.path("main.txt");
    for diff in [false, true] {
        let mut there = AppWindow::of(&project, cx);
        let mut here = AppWindow::elsewhere(&project, cx);
        let preview = |file: &str, there: &mut AppWindow| {
            let path = project.path(file);
            if diff {
                there.diff(OpenMode::Preview, &path);
            } else {
                there.open_as(OpenMode::Preview, &path);
            }
        };
        preview("main.txt", &mut there);
        let document = here.open(&main);
        edit(&document, "mine\n", &mut here.cx);
        here.keys("cmd-w");
        assert!(!cx.has_pending_prompt(), "diff: {diff}");
        drop(document);
        preview("other.txt", &mut there);
        let tabs = tabs(&there.workspace, &mut there.cx);
        assert_eq!(tabs.len(), 2, "diff: {diff}, {tabs:?}");
        assert!(tabs[0].starts_with("main.txt"), "{tabs:?}");
    }
}

/// The right side of an unstaged diff is the file: typed in, it is saved and asked about as in an
/// editor, once with the file's other views in the app.
#[gpui_kit::test]
fn an_unsaved_diff_is_a_view_of_its_file(cx: &mut TestAppContext) {
    let project = changed();
    let readme = project.path("README.md");
    let mut here = AppWindow::elsewhere(&project, cx);
    let diff = here.diff(OpenMode::Permanent, &readme);
    let document = cx.update(|cx| diff.read(cx).document().cloned());
    let document = document.expect("the file");
    drop(diff);
    edit(&document, "mine\n", &mut here.cx);
    here.keys("cmd-s");
    until(&mut here.cx, "saved", |_| {
        project.read("README.md") == "mine\n"
    });
    edit(&document, "more\n", &mut here.cx);
    here.keys("cmd-w");
    answer("Cancel", &mut here.cx);
    assert_eq!(here.items::<DiffItem>().len(), 1);

    let mut there = AppWindow::of(&project, cx);
    assert_eq!(there.open(&readme), document);
    there.diff(OpenMode::Permanent, &readme);
    cx.update(app::ask_before_quit).detach();
    cx.run_until_parked();
    let (question, detail) = cx.pending_prompt().expect("a question");
    let said = format!("{question}\n{detail}");
    assert_eq!(said.matches("README.md").count(), 1, "{said}");
    answer("Cancel", &mut there.cx);
    for left in [1, 0] {
        there.keys("cmd-w");
        assert!(!cx.has_pending_prompt(), "the other window shows it");
        assert_eq!(tabs(&there.workspace, &mut there.cx).len(), left);
    }
}

/// A guest folder's server hears of each file that opens and closes. The folder's own window,
/// opened and closed meanwhile, neither starts another nor stops this one: that does the last tab
/// of the folder here.
#[gpui_kit::test]
fn a_guests_host_runs_its_server_until_its_last_tab_goes(cx: &mut TestAppContext) {
    let project = Project::rust();
    let main = project.path("src/main.rs");
    let mut here = AppWindow::elsewhere(&project, cx);
    let servers = servers(FakeOptions::default(), &project, cx);
    let hears = |method: &str, times: usize, here: &mut AppWindow| {
        until(&mut here.cx, method, |cx| {
            // A closed file is let go of once the window is drawn without it.
            frame(cx);
            heard(method, &servers) == times
        });
    };
    here.open(&main);
    hears("textDocument/didOpen", 1, &mut here);
    here.keys("cmd-w");
    hears("textDocument/didClose", 1, &mut here);
    here.open(&main);
    hears("textDocument/didOpen", 2, &mut here);

    let mut there = AppWindow::of(&project, cx);
    there.open(&project.path("src/lib.rs"));
    hears("textDocument/didOpen", 3, &mut here);
    there.close();
    // The test's platform holds the window in front, with its editor, until another one is.
    here.bring_to_front();
    hears("textDocument/didClose", 2, &mut here);
    assert_eq!(servers.started().len(), 1);
    assert_eq!(heard("shutdown", &servers), 0);

    // The file, and the chat beside it.
    here.keys("cmd-w");
    assert!(host(&project, cx).is_some(), "the chat is of the folder");
    here.keys("cmd-w");
    hears("shutdown", 1, &mut here);
    assert_eq!(host(&project, cx), None);
}

/// Makes a worktree of the project's repository where Glint keeps its agents', and gives its path in
/// the project.
fn worktree(project: &Project) -> &'static str {
    const PLACE: &str = ".glint/worktrees/w1";
    project.git(&["worktree", "add", "-q", "-b", "w1", PLACE]);
    PLACE
}

/// A file of an agent's worktree is named as one, shows what the agent writes there, and its diff
/// is against the worktree's own index.
#[gpui_kit::test]
fn a_worktree_file_here_follows_the_agent(cx: &mut TestAppContext) {
    let project = Project::new(&[("README.md", "committed\n")]);
    project.commit();
    let readme = format!("{}/README.md", worktree(&project));
    let folder = Project::new(&[]);
    let watched = WorkspaceOptions {
        watch: true,
        ..options()
    };
    let mut here = AppWindow::with(watched, &folder, cx);
    here.chat_of(project.root());
    let document = here.open(&project.path(&readme));
    let item = active_editor(&here.workspace, &mut here.cx);
    assert!(cx.update(|cx| item.read(cx).worktree().is_some()));
    project.write(&readme, "written by the agent\n");
    until(&mut here.cx, "the agent's text", |cx| {
        cx.executor().advance_clock(Duration::from_millis(100));
        text(&document, cx) == "written by the agent\n"
    });
    let diff = here.diff(OpenMode::Permanent, &project.path(&readme));
    until(&mut here.cx, "the diff", |cx| {
        let old = cx.update(|_, cx| {
            let view = diff.read(cx).view().read(cx);
            view.model().old_text().to_string()
        });
        old == "committed\n"
    });
}

/// A changed setting reaches the tabs that are open, a guest's too: an editor's option, how a diff
/// is laid out, and whether a click in Files opens a preview.
#[gpui_kit::test]
fn open_tabs_follow_changed_settings(cx: &mut TestAppContext) {
    let guest = changed();
    let own = Project::new(&[("a.txt", ""), ("b.txt", "")]);
    let mut here = AppWindow::of(&own, cx);
    here.chat_of(guest.root());
    here.open(&guest.path("README.md"));
    let editor = active_text(&here.workspace, &mut here.cx);
    let diff = here.diff(OpenMode::Permanent, &guest.path("README.md"));
    here.show(ToolId::Files);
    let state = |file: usize, here: &mut AppWindow| {
        click(("files-row", file), &mut here.cx);
        here.cx.update(|_, cx| {
            let pane = here.workspace.read(cx).active_pane().read(cx);
            (
                editor.read(cx).options().tab_size,
                diff.read(cx).view().read(cx).is_side_by_side(),
                pane.preview_index() == Some(pane.active_index()),
            )
        })
    };
    assert_eq!(state(1, &mut here), (4, false, true));
    let changed = r#"{ "editor.tabSize": 7, "diffEditor.renderSideBySide": true,
        "workbench.editor.enablePreview": false }"#;
    settings(changed, &mut here.cx);
    assert_eq!(state(2, &mut here), (7, true, false));
}

/// The menu of a guest file has the rows of the window's own, and acts on its line.
#[gpui_kit::test]
fn the_editor_menu_here(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", "fn main() {\n    // FIXME\n}\n")]);
    let folder = Project::new(&[]);
    let mut here = AppWindow::of(&folder, cx);
    let chat = here.chat_of(project.root());
    servers(FakeOptions::default(), &project, cx);
    let document = here.open(&project.path("src/main.rs"));
    until(&mut here.cx, "the server's problem", |cx| {
        !problems(&document, cx).is_empty()
    });
    let editor = active_text(&here.workspace, &mut here.cx);
    caret_in("main", &editor, &mut here.cx);
    open_menu(&mut here);
    let rows = cx.update(|cx| here.workspace.read(cx).editor_menu_rows());
    let rows = rows.expect("the menu");
    for row in [
        "Quick Fix…",
        "Change All Occurrences",
        "Go to Definition",
        "Go to References",
        "Rename Symbol",
        "Cut",
        "Copy",
        "Paste",
        "Command Palette…",
    ] {
        assert!(rows.contains(&Some(row)), "{row} in {rows:?}");
    }
    choose("Add Line to Chat", &mut here.cx);
    let draft = cx.update(|cx| chat.read(cx).draft(cx));
    assert!(draft.contains("main.rs#L1"), "{draft}");
}

/// Opens the menu of the editor in front, as a right click in its text does.
fn open_menu(window: &mut AppWindow) {
    let item = active_editor(&window.workspace, &mut window.cx).entity_id();
    window.cx.update(|window_, cx| {
        let place = point(px(200.), px(200.));
        window
            .workspace
            .update(cx, |ws, cx| ws.open_editor_menu(item, place, window_, cx))
    });
    window.cx.run_until_parked();
}

/// Two windows never hold two texts of one file, whichever opened it first: a file of a folder that
/// was not open yet, and files of an agent's worktree, which has a chat here and lies in the
/// project there. The file that was open here first has its project's linter from then on.
#[gpui_kit::test]
fn a_file_is_one_document_whoever_opened_it(cx: &mut TestAppContext) {
    let project = javascript();
    project.commit();
    let worktree = worktree(&project);
    trust_folder(project.root()).expect("trusted");
    let folder = Project::new(&[]);
    let mut here = AppWindow::of(&folder, cx);
    let app = project.path("app.js");
    let first = here.open(&app);
    let mut there = AppWindow::of(&project, cx);
    attend(&project, cx);
    assert_eq!(there.open(&app), first);
    until(&mut there.cx, "the linter's finding", |cx| {
        problems(&first, cx) == [UNUSED]
    });

    here.chat_of(&project.path(worktree));
    let [app, settings] =
        ["app.js", ".prettierrc"].map(|file| project.path(&format!("{worktree}/{file}")));
    assert_eq!(here.open(&app), there.open(&app));
    assert_eq!(there.open(&settings), here.open(&settings));
}

/// A file that only a window of another folder shows, saved there under a new name, is that file in
/// the project's own window too, and its old name opens a text of its own.
#[gpui_kit::test]
fn a_file_saved_elsewhere_under_a_new_name_is_that_file_here(cx: &mut TestAppContext) {
    let project = Project::new(&[("main.txt", "")]);
    let [main, copy] = ["main.txt", "copy.txt"].map(|file| project.path(file));
    let mut there = AppWindow::of(&project, cx);
    let mut here = AppWindow::elsewhere(&project, cx);
    let document = here.open(&main);
    let saved = cx.update(|cx| {
        document.update(cx, |document, cx| {
            document.save_as(copy.clone(), Default::default(), cx)
        })
    });
    cx.run_until_parked();
    drop(saved);
    assert_eq!(there.open(&copy), document);
    assert!(there.open(&main) != document);
}

/// What a folder's host says is said in the window in front, if that has the folder in a tab.
#[gpui_kit::test]
fn a_hosts_notice_goes_to_the_window_in_front(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut there = AppWindow::of(&project, cx);
    let mut here = AppWindow::elsewhere(&project, cx);
    let host = host(&project, cx).expect("the project's host");
    let says = |title: &'static str| {
        cx.update(|cx| {
            host.update(cx, |_, cx| {
                cx.emit(HostEvent::Notify(Notification::info(title)))
            })
        });
        cx.run_until_parked();
    };
    here.bring_to_front();
    says("here");
    assert_eq!(said(&here.workspace, &mut here.cx), ["here"]);
    assert!(said(&there.workspace, &mut there.cx).is_empty());
    there.bring_to_front();
    says("there");
    assert_eq!(said(&there.workspace, &mut there.cx), ["there"]);
    assert_eq!(said(&here.workspace, &mut here.cx), ["here"]);
}

/// Files shows the file whose tab comes to the front (`autoReveal`), and the keyboard stays in the
/// text. The tab's menu shows it there with the setting off too, and ⌘S with the keyboard in Files
/// saves it.
#[gpui_kit::test]
fn files_follows_the_file_in_front_and_saves_it(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/deep/a.txt", ""), ("src/deep/b.txt", "")]);
    let [a, b] = ["a", "b"].map(|name| project.path(&format!("src/deep/{name}.txt")));
    let mut there = AppWindow::of(&project, cx);
    there.show(ToolId::Files);
    let files = there.items::<FilesItem>().remove(0);
    let selected = |cx: &mut VisualTestContext| {
        frame(cx);
        cx.update(|_, cx| files.read(cx).tool().read(cx).selected_path())
    };
    there.open(&a);
    let editor = active_text(&there.workspace, &mut there.cx);
    until(&mut there.cx, "a.txt", |cx| selected(cx) == Some(a.clone()));
    assert!(there.has_keyboard(&editor));

    settings(r#"{ "explorer.autoReveal": false }"#, &mut there.cx);
    let document = there.open(&b);
    settle(&mut there.cx);
    assert_eq!(selected(&mut there.cx), Some(a));
    let tab = active_editor(&there.workspace, &mut there.cx).entity_id();
    right_click(("tab-slot", tab.as_u64()), &mut there.cx);
    choose("Reveal in Files", &mut there.cx);
    until(&mut there.cx, "b.txt", |cx| selected(cx) == Some(b.clone()));

    edit(&document, "mine\n", &mut there.cx);
    there.show(ToolId::Files);
    assert!(there.has_keyboard(&files));
    there.keys("cmd-s");
    until(&mut there.cx, "saved", |_| {
        project.read("src/deep/b.txt") == "mine\n"
    });
}

/// The menu of a guest Markdown file opens its preview beside it, in this window, and the keyboard
/// stays in the text. A preview let to follow goes to a file of another folder, and a link from the
/// root is of that folder then.
#[gpui_kit::test]
fn a_guests_markdown_preview_opens_from_the_menu_and_resolves_in_its_folder(
    cx: &mut TestAppContext,
) {
    let first = Project::new(&[("a.md", "# Alpha\n"), ("linked.txt", "")]);
    let second = Project::new(&[("b.md", "# Beta\n"), ("linked.txt", "")]);
    let mut here = AppWindow::elsewhere(&first, cx);
    here.open(&first.path("a.md"));
    let editor = active_text(&here.workspace, &mut here.cx);
    open_menu(&mut here);
    choose("Open Preview to the Side", &mut here.cx);
    let preview = here.items::<MarkdownPreview>().remove(0);
    let shows = |heading: &str, project: &Project, here: &mut AppWindow| {
        until(&mut here.cx, heading, |cx| {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.update(|_, cx| preview.read(cx).prepared().text.contains(heading))
        });
        let root = here.cx.update(|_, cx| preview.read(cx).base(cx).root);
        assert_eq!(root.as_deref(), Some(project.root()));
    };
    shows("# Alpha", &first, &mut here);
    assert_eq!(
        cx.update(|cx| preview.read(cx).tab_title(cx).to_string()),
        "Preview a.md"
    );
    assert_eq!(
        cx.update(|cx| here.workspace.read(cx).center().panes().len()),
        2,
        "beside it"
    );
    assert!(here.has_keyboard(&editor));
    assert_eq!(cx.windows().len(), 1);

    here.cx
        .update(|_, cx| preview.update(cx, |preview, cx| preview.set_follows(true, cx)));
    here.chat_of(second.root());
    here.open(&second.path("b.md"));
    shows("# Beta", &second, &mut here);
    here.cx
        .update(|_, cx| preview.update(cx, |preview, cx| preview.follow_link("/linked.txt", cx)));
    settle(&mut here.cx);
    let item = active_editor(&here.workspace, &mut here.cx);
    let opened = document(&item, &mut here.cx);
    let path = cx.update(|cx| opened.read(cx).path().map(Path::to_path_buf));
    assert_eq!(path, Some(second.path("linked.txt")));
}

/// Don't Save throws the text away though a preview in another window still shows it.
#[gpui_kit::test]
fn dont_save_discards_what_a_preview_shows(cx: &mut TestAppContext) {
    let project = Project::new(&[("notes.md", "# Notes\n")]);
    let notes = project.path("notes.md");
    let mut there = AppWindow::of(&project, cx);
    there.open(&notes);
    let mut here = AppWindow::elsewhere(&project, cx);
    let document = here.open(&notes);
    run("markdown.showPreviewToSide", &here.workspace, &mut here.cx);
    let preview = here.items::<MarkdownPreview>().remove(0);
    here.keys("cmd-w");
    edit(&document, "# Thrown away\n", &mut here.cx);
    there.keys("cmd-shift-w");
    answer("Don't Save", &mut here.cx);
    until(&mut here.cx, "thrown away", |cx| {
        cx.executor().advance_clock(Duration::from_millis(200));
        let shown = cx.update(|_, cx| preview.read(cx).prepared().text.contains("# Notes"));
        shown && !dirty(&document, cx)
    });
    assert_eq!(text(&document, &mut here.cx), "# Notes\n");
}

/// An open document is found by its file's inode only while its file has that inode. Another file
/// that has it now, here what the program that wrote a new `a.txt` left under a second name, is not
/// that document: a save would write one's text over the other's.
#[gpui_kit::test]
fn an_inode_the_open_file_left_is_not_its_document(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", "old\n"), ("a.tmp", "new\n")]);
    let [a, b] = ["a.txt", "b.txt"].map(|file| project.path(file));
    let mut there = AppWindow::of(&project, cx);
    there.open(&a);
    std::fs::hard_link(&a, &b).expect("a second name");
    std::fs::rename(project.path("a.tmp"), &a).expect("saved over");
    let document = there.open(&b);
    let path = cx.update(|cx| document.read(cx).path().map(Path::to_path_buf));
    assert_eq!(path, Some(b));
}

/// The Git tool's menu acts on the window's folder, wherever the keyboard is.
#[gpui_kit::test]
fn the_git_menu_acts_here(cx: &mut TestAppContext) {
    let project = changed();
    let mut there = AppWindow::of(&project, cx);
    there.show(ToolId::Git);
    there.chat_of(project.root());
    click("git-more", &mut there.cx);
    there.cx.update(|window, cx| {
        // Changes ▸ Stage All Changes.
        window.within("popup-menu").hover(6_usize, cx);
        window.render_frame(cx);
        window.within("submenu").click(0_usize, cx);
    });
    until(&mut there.cx, "staged", |_| {
        project.git(&["diff", "--cached", "--name-only"]) == "README.md\n"
    });
}

/// Enable in the notice about a guest file turns the extension on for the file's own folder and runs
/// the format that asked. What another folder gets meanwhile does not run it.
#[gpui_kit::test]
fn a_format_waits_for_its_own_folders_enable(cx: &mut TestAppContext) {
    let tools = Tools::new(false);
    tools.install("ruff");
    let off = r#"{ "glint.extensions.disabled": ["ruff"] }"#;
    let project = Project::new(&[(".glint/settings.json", off), ("app.py", "x=1\n")]);
    trust_folder(project.root()).expect("trusted");
    let mut here = AppWindow::elsewhere(&project, cx);
    attend(&project, cx);
    cx.update(|cx| tools.give(cx));
    let ruff = r#"{ "[python]": { "editor.defaultFormatter": "ruff" } }"#;
    settings(ruff, &mut here.cx);
    let document = here.open(&project.path("app.py"));
    here.keys("shift-alt-f");
    let workspace = here.workspace.clone();
    until(&mut here.cx, "the notice", |cx| {
        said(&workspace, cx) == ["Ruff is disabled"]
    });
    tools.install("biome");
    cx.update(extensions::reload_glint_extensions);
    settle(&mut here.cx);
    assert_eq!(text(&document, &mut here.cx), "x=1\n");
    press("Ruff is disabled", &here.workspace, &mut here.cx);
    until(&mut here.cx, "in order", |cx| {
        text(&document, cx) == "x = 1\n"
    });
    assert!(!project.read(".glint/settings.json").contains("ruff"));
}

/// Save All saves the unsaved files of every split, and Revert File throws away what is typed in the
/// one in front.
#[gpui_kit::test]
fn file_commands_act_on_the_tab_here(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.txt", ""), ("b.txt", "")]);
    let mut here = AppWindow::elsewhere(&project, cx);
    let a = here.open(&project.path("a.txt"));
    here.keys("cmd-\\");
    let b = here.open(&project.path("b.txt"));
    for document in [&a, &b] {
        edit(document, "saved\n", &mut here.cx);
    }
    here.keys("alt-cmd-s");
    until(&mut here.cx, "both saved", |_| {
        ["a.txt", "b.txt"].map(|file| project.read(file)) == ["saved\n", "saved\n"]
    });
    for document in [&a, &b] {
        edit(document, "typed\n", &mut here.cx);
    }
    run(
        "workbench.action.files.revert",
        &here.workspace,
        &mut here.cx,
    );
    assert_eq!(text(&b, &mut here.cx), "saved\n");
    assert_eq!(text(&a, &mut here.cx), "typed\n");
}
