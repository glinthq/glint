//! The editor and the tools of one window together: what a change on the disk does to an open
//! file, what the gutter, Structure and Search take from the editor, the palette, the info bar's
//! menus, git's questions, and which of its files a folder shows. The editor, the tools and the
//! pickers by themselves are tested in their own crates.

use std::sync::Arc;

use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::askpass::{Kind, Request};
use glint_base::item::OpenMode;
use glint_base::project::{ProjectState, ProjectUpdate};
use glint_base::tools::Dock;
use glint_editor::{Encoding, GutterHunk, HunkKind};
use glint_project::{IndexStatus, ProjectEvent};
use glint_syntax::LanguageId;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::{FilesItem, GitItem, SearchItem, StructureItem};
use glint_tools::files::FilesTool;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};

use crate::common::{self, Project};

/// The text of an editor's file, as it is in the editor.
fn text(item: &Entity<EditorItem>, cx: &mut VisualTestContext) -> String {
    let document = common::document(item, cx);
    document.read_with(cx, |document, _| document.text().to_string())
}

/// Opens a file of the project, with the keyboard in its text.
fn open(
    rel: &str,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<EditorItem> {
    common::open(&project.path(rel), OpenMode::Permanent, workspace, cx)
}

/// Clicks what is drawn under this name: a button of a notice, an item of the info bar.
fn click(name: &'static str, cx: &mut VisualTestContext) {
    common::frame(cx);
    let place = cx.debug_bounds(name).expect(name);
    cx.simulate_click(place.center(), Modifiers::none());
    common::settle(cx);
}

fn project_state(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<ProjectState> {
    workspace.read_with(cx, |ws, _| ws.project().cloned().expect("a project"))
}

fn files(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<FilesTool> {
    workspace.read_with(cx, |ws, cx| {
        ws.items_of::<FilesItem>(cx)[0].read(cx).tool().clone()
    })
}

/// Whether the Files tree has a row of this name.
fn listed(name: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    let rows = files(workspace, cx).read_with(cx, |files, _| files.row_labels());
    rows.iter().any(|(_, row)| row == name)
}

/// A file that changed on the disk is read again. One with unsaved text keeps it and asks: Reload
/// takes what is on the disk, Keep Mine leaves the text, and the next save writes it.
#[gpui_kit::test]
fn disk_changes_reload_clean_files_and_flag_dirty_ones(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let readme = open("README.md", &project, &workspace, cx);
    let changes = |text: &str, cx: &mut VisualTestContext| {
        project.write("README.md", text);
        let document = common::document(&readme, cx);
        document.update(cx, |document, cx| document.check_disk(cx));
        common::settle(cx);
    };
    changes("# from the disk\n", cx);
    assert_eq!(text(&readme, cx), "# from the disk\n");

    common::keys("cmd-up", cx);
    common::typed("mine ", cx);
    changes("# another, longer\n", cx);
    assert_eq!(text(&readme, cx), "mine # from the disk\n");
    let question = common::notification("README.md changed on disk", &workspace, cx);
    let buttons = [question.action, question.secondary];
    let labels = buttons.map(|button| button.map(|button| button.label.to_string()));
    assert_eq!(
        labels,
        ["Reload", "Keep Mine"].map(|label| Some(label.to_string()))
    );
    click("toast-action", cx);
    assert_eq!(text(&readme, cx), "# another, longer\n");

    common::focus(&readme, cx);
    common::keys("cmd-up", cx);
    common::typed("mine ", cx);
    changes("# a third, longer still\n", cx);
    click("toast-secondary", cx);
    common::run("workbench.action.files.save", &workspace, cx);
    assert_eq!(project.read("README.md"), "mine # another, longer\n");
}

/// The bars beside the lines say what changed since the last commit, and follow what is typed.
#[gpui_kit::test]
fn the_gutter_shows_changes_against_head(cx: &mut TestAppContext) {
    let project = Project::new(&[("notes.txt", "one\ntwo\nthree\n")]);
    project.commit();
    project.write("notes.txt", "one\n2\nthree\nfour\n");
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let notes = open("notes.txt", &project, &workspace, cx);
    let bars = |cx: &mut VisualTestContext| {
        let document = common::document(&notes, cx);
        document.read_with(cx, |document, _| document.diff_hunks().to_vec())
    };
    let changed = |line| GutterHunk::new(HunkKind::Modified, line..line + 1);
    let added = |line| GutterHunk::new(HunkKind::Added, line..line + 1);
    assert_eq!(bars(cx), [changed(1), added(3)]);
    common::keys("cmd-up enter", cx);
    common::settle(cx);
    assert_eq!(bars(cx), [added(0), changed(2), added(4)]);
}

/// Structure lists what the file in front declares, and marks what the caret is in.
#[gpui_kit::test]
fn structure_follows_the_active_editor(cx: &mut TestAppContext) {
    let project = Project::new(&[
        (
            "src/main.rs",
            "fn main() {\n    helper();\n}\n\nfn helper() {}\n",
        ),
        ("src/lib.rs", "pub struct Buffer {\n    text: String,\n}\n"),
    ]);
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    workspace.update_in(cx, |ws, window, cx| ws.toggle_dock(Dock::Right, window, cx));
    open("src/main.rs", &project, &workspace, cx);
    let structure = workspace.read_with(cx, |ws, cx| {
        ws.items_of::<StructureItem>(cx)[0].read(cx).tool().clone()
    });
    let shown = |cx: &mut VisualTestContext| {
        structure.read_with(cx, |tool, _| {
            let marked = tool.active_symbol().map(|symbol| symbol.name.to_string());
            (tool.visible_names(), marked.unwrap_or_default())
        })
    };
    let names = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
    };
    let both = names(&["main", "helper"]);
    assert_eq!(shown(cx), (both.clone(), "main".to_string()));
    let main = common::active_text(&workspace, cx);
    common::caret_in("helper() {}", &main, cx);
    common::settle(cx);
    assert_eq!(shown(cx), (both, "helper".to_string()));
    open("src/lib.rs", &project, &workspace, cx);
    assert_eq!(
        shown(cx),
        (names(&["Buffer", "  text"]), "Buffer".to_string())
    );
}

/// Find in Files reads the text that is in the editor, not the older one on the disk. Replace All
/// leaves a file with unsaved text alone, on the disk and in its tab.
#[gpui_kit::test]
fn search_reads_unsaved_buffers(cx: &mut TestAppContext) {
    let project = Project::new(&[("open.txt", "a zebra\n"), ("other.txt", "a zebra\n")]);
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let item = open("open.txt", &project, &workspace, cx);
    common::keys("cmd-up", cx);
    common::typed("zebra, ", cx);
    workspace.update_in(cx, |ws, window, cx| ws.search_in_tool("zebra", window, cx));
    let search = workspace.read_with(cx, |ws, cx| {
        ws.items_of::<SearchItem>(cx)[0].read(cx).tool().clone()
    });
    common::until(cx, "every match", |cx| {
        common::settle(cx);
        search.read_with(cx, |tool, _| tool.match_count()) == 3
    });
    search.update_in(cx, |tool, window, cx| {
        tool.set_replacement("horse", window, cx)
    });
    common::keys("alt-cmd-enter", cx);
    common::click("glint-confirm-ok", cx);
    common::until(cx, "the other file is written", |cx| {
        common::settle(cx);
        project.read("other.txt") == "a horse\n"
    });
    assert_eq!(project.read("open.txt"), "a zebra\n");
    assert_eq!(text(&item, cx), "zebra, a zebra\n");
}

/// ⇧⌘P lists what every part of Glint can do with its keys, ten rows in sight, and a tool's
/// command brings that tool to the front.
#[gpui_kit::test]
fn the_palette_lists_every_crate_with_vscode_keys(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    common::keys("shift-cmd-p", cx);
    common::frame(cx);
    cx.update(|window, _| assert!(window.find(("glint-picker-row", 9_usize)).visible()));
    let commands = workspace.read_with(cx, |ws, cx| {
        ws.popup()
            .expect("the palette")
            .read(cx)
            .delegate
            .commands()
            .to_vec()
    });
    for (label, key) in [
        ("Edit: Toggle Line Comment", Some("cmd-/")),
        ("Edit: Fold All", Some("cmd-k cmd-0")),
        ("Files: New File...", None),
        ("Git: Commit", Some("cmd-enter")),
        ("Terminal: Clear", Some("cmd-k")),
        ("View: Maximize Island", Some("shift-cmd-'")),
    ] {
        let mut found = commands.iter().filter(|command| command.label == label);
        let command = found.next().expect(label);
        assert_eq!(command.key.as_deref(), key, "{label}");
        assert!(command.available, "{label}");
    }
    common::keys("escape", cx);
    common::run("git.refresh", &workspace, cx);
    cx.update(|window, cx| {
        let git = workspace.read(cx).items_of::<GitItem>(cx)[0].clone();
        assert!(git.read(cx).focus_handle(cx).contains_focused(window, cx));
    });
}

/// The info bar's items open their menus, as in VS Code: every choice for the indentation, the end
/// of line that the next save writes, and the encoding a file is read again or saved in. A file
/// with unsaved text is not read again.
#[gpui_kit::test]
fn the_info_bar_menus_change_indentation_line_endings_and_encoding(cx: &mut TestAppContext) {
    const CODE: &str = "fn main() {\n    run();  \n}\n";
    let cyrillic = Encoding::from_id("windows1251").expect("an encoding");
    let project = Project::new(&[("main.rs", CODE)]);
    project.write("old.txt", cyrillic.encode("Привет\n").bytes);
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let main = open("main.rs", &project, &workspace, cx);
    let rows = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |ws, cx| {
            let menu = ws.status_picker()?;
            Some(menu.read(cx).delegate.row_labels())
        })
    };
    // The labels of the three items.
    let bar = |cx: &mut VisualTestContext| {
        let editor = common::active_text(&workspace, cx);
        editor.read_with(cx, |editor, cx| {
            let labels = [
                editor.indentation_label(cx),
                editor.line_ending_label(cx),
                editor.encoding_label(cx),
            ];
            labels.map(|label| label.to_string())
        })
    };
    assert_eq!(bar(cx), ["4 spaces", "LF", "UTF-8"]);

    // Backspace in the empty field goes back from the widths to the actions.
    click("info-indent", cx);
    common::keys("enter", cx);
    let widths = rows(cx).expect("the widths");
    assert_eq!((widths.len(), widths[3].as_str()), (8, "4 [current]"));
    common::keys("backspace", cx);
    assert_eq!(rows(cx).expect("the actions")[1], "Indent Using Spaces");
    common::keys("escape", cx);
    let [to_tabs, to_spaces, detect] = [
        "editor.action.indentationToTabs",
        "editor.action.indentationToSpaces",
        "editor.action.detectIndentation",
    ];
    // What is typed into the menu, and into the widths if it asks for one, or the command that does
    // the same with no menu; the item and the second line after it.
    for (action, width, label, line) in [
        ("using tabs", "2", "Tabs: 2", "    run();  "),
        ("convert to tabs", "", "Tabs: 2", "\t\trun();  "),
        ("tab display", "8", "Tabs: 8", "\t\trun();  "),
        ("using spaces", "3", "3 spaces", "\t\trun();  "),
        ("detect", "", "Tabs: 4", "\t\trun();  "),
        ("convert to spaces", "", "4 spaces", "        run();  "),
        ("trim", "", "4 spaces", "        run();"),
        (to_tabs, "", "Tabs: 4", "\t\trun();"),
        ("using spaces", "3", "3 spaces", "\t\trun();"),
        (detect, "", "Tabs: 4", "\t\trun();"),
        (to_spaces, "", "4 spaces", "        run();"),
    ] {
        if action.starts_with("editor.action.") {
            common::run(action, &workspace, cx);
        } else {
            click("info-indent", cx);
            common::typed(action, cx);
            common::keys("enter", cx);
        }
        if !width.is_empty() {
            common::typed(width, cx);
            common::keys("enter", cx);
        }
        common::settle(cx);
        assert_eq!(rows(cx), None, "{action}");
        assert_eq!(bar(cx)[0], label, "{action}");
        assert_eq!(
            text(&main, cx),
            format!("fn main() {{\n{line}\n}}\n"),
            "{action}"
        );
    }

    click("info-eol", cx);
    assert_eq!(
        rows(cx).expect("the ends of line"),
        ["LF [current]", "CRLF"]
    );
    common::keys("down enter", cx);
    assert_eq!(bar(cx)[1], "CRLF");
    common::run("workbench.action.files.save", &workspace, cx);
    assert_eq!(
        project.read("main.rs"),
        "fn main() {\r\n        run();\r\n}\r\n"
    );

    let old = open("old.txt", &project, &workspace, cx);
    let encoding = |action: &str, name: &str, cx: &mut VisualTestContext| {
        click("info-encoding", cx);
        common::typed(action, cx);
        common::keys("enter", cx);
        common::typed(name, cx);
        common::keys("enter", cx);
        common::settle(cx);
    };
    assert_eq!(bar(cx)[2], "UTF-8 (lossy)");
    encoding("reopen", "windows1251", cx);
    assert_eq!(text(&old, cx), "Привет\n");
    assert_eq!(bar(cx)[2], "Cyrillic (Windows 1251)");
    common::keys("cmd-up", cx);
    common::typed("О, ", cx);
    assert_eq!(text(&old, cx), "О, Привет\n");
    encoding("reopen", "utf8", cx);
    assert_eq!(common::said(&workspace, cx), ["Save the file first"]);
    assert_eq!(text(&old, cx), "О, Привет\n");
    common::run("workbench.action.files.save", &workspace, cx);
    let bytes = |cx: &mut VisualTestContext| {
        common::settle(cx);
        std::fs::read(project.path("old.txt")).expect("the file")
    };
    assert_eq!(bytes(cx), cyrillic.encode("О, Привет\n").bytes);
    // Saving in another encoding writes the file at once.
    encoding("save", "utf8", cx);
    assert_eq!(bytes(cx), "О, Привет\n".as_bytes());
    assert_eq!(bar(cx)[2], "UTF-8");
}

/// Installation, the language picker and removal all affect the same open file.
#[gpui_kit::test]
fn grammar_pack_follows_the_open_editor(cx: &mut TestAppContext) {
    use glint_base::extensions;
    let project = Project::new(&[("test.demo", "word 23"), ("other.example", "word")]);
    let source = Project::new(&[
        (
            "pack/glint-extension.json",
            r#"{"id":"sample-pack","name":"Sample pack","publisher":"sample",
          "version":"1.0.0","license":"MIT","repository":"https://example.com/sample","glint":">=0.5.0",
          "description":"Test language.","contributes":{"grammars":[
          {"language":"demo","label":"Demo language","path":"language.json","scopeName":"source.demo","extensions":[".demo"]}
          ]}}"#,
        ),
        (
            "pack/language.json",
            r#"{"scopeName":"source.demo","patterns":[{"match":"word","name":"keyword"}]}"#,
        ),
    ]);
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let editor = open("test.demo", &project, &workspace, cx);
    let doc = common::document(&editor, cx);
    let current = |doc: &Entity<glint_editor::Document>, cx: &mut VisualTestContext| {
        common::settle(cx);
        doc.read_with(cx, |d, _| {
            (d.language_name().to_owned(), d.is_highlighted())
        })
    };
    let pick = |keys: &str, query: &str, cx: &mut VisualTestContext| {
        click("info-language", cx);
        common::keys(keys, cx);
        common::typed(query, cx);
        common::keys("enter", cx);
        common::settle(cx);
    };
    let root = source.path("store");
    assert_eq!(current(&doc, cx), ("Plain Text".into(), false));
    glint_extensions::glint::link_folder(&source.path("pack"), &root, &extensions::host()).unwrap();
    cx.update(|_, cx| extensions::set_glint_extensions_dir(root.clone(), cx));
    assert_eq!(current(&doc, cx), ("Demo language".into(), true));
    pick("", "plaintext", cx);
    assert_eq!(current(&doc, cx), ("Plain Text".into(), false));
    pick("", "demo", cx);
    assert_eq!(current(&doc, cx), ("Demo language".into(), true));
    let other = open("other.example", &project, &workspace, cx);
    let linked = common::document(&other, cx);
    pick("down enter", "demo", cx);
    assert_eq!(current(&linked, cx), ("Demo language".into(), true));
    assert!(
        cx.update(|_, cx| glint_base::config::user_settings_text(cx).unwrap())
            .contains(r#""*.example": "demo""#)
    );
    glint_extensions::glint::uninstall("sample-pack", &root).unwrap();
    cx.update(|_, cx| extensions::reload_glint_extensions(cx));
    for document in [&doc, &linked] {
        assert_eq!(current(document, cx), ("Plain Text".into(), false));
    }
}

/// The language picked for a file stays its own, also when the file is read again, until Auto
/// Detect forgets it. An association is written to the settings and is for every file of the kind;
/// the language's own settings open at their block.
#[gpui_kit::test]
fn the_language_picker_changes_a_files_language(cx: &mut TestAppContext) {
    let project = Project::new(&[("app.example", "{ \"a\": 1 }\n"), ("b.example", "b: 2\n")]);
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let app = open("app.example", &project, &workspace, cx);
    let language = |cx: &mut VisualTestContext| {
        let editor = common::active_editor(&workspace, cx);
        let document = common::document(&editor, cx);
        document.read_with(cx, |document, _| document.language())
    };
    let pick = |keys: &str, typed: &str, cx: &mut VisualTestContext| {
        click("info-language", cx);
        common::keys(keys, cx);
        common::typed(typed, cx);
        common::keys("enter", cx);
        common::settle(cx);
        workspace.read_with(cx, |ws, _| assert!(ws.language_picker().is_none()));
    };
    let settings = |cx: &mut VisualTestContext| {
        let text = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
        text.unwrap_or_default()
    };
    assert_eq!(language(cx), None);
    pick("", "json", cx);
    assert_eq!(language(cx), Some(LanguageId::Json));
    project.write("app.example", "{ \"a\": 2 }\n");
    let document = common::document(&app, cx);
    document.update(cx, |document, cx| document.check_disk(cx));
    common::settle(cx);
    assert_eq!(text(&app, cx), "{ \"a\": 2 }\n");
    assert_eq!(language(cx), Some(LanguageId::Json), "read again");
    // Auto Detect is the first row, Configure File Association the second, and the language's own
    // settings the third.
    pick("", "", cx);
    assert_eq!(language(cx), None, "detected");
    pick("down enter", "yaml", cx);
    assert_eq!(language(cx), Some(LanguageId::Yaml), "associated");
    let kept = settings(cx);
    assert!(kept.contains(r#""*.example": "yaml""#), "{kept}");
    open("b.example", &project, &workspace, cx);
    assert_eq!(
        language(cx),
        Some(LanguageId::Yaml),
        "another file of the kind"
    );
    pick("down down", "", cx);
    let kept = settings(cx);
    assert!(kept.contains(r#""[yaml]""#), "{kept}");
    // The tests' settings are in no file: opening it is tried, and says so.
    let said = common::said(&workspace, cx);
    assert!(
        said.contains(&"No configuration directory".to_string()),
        "{said:?}"
    );
}

/// Git's questions show as a dialog over the window: the field takes the passphrase, Enter
/// answers and the keyboard goes back where it was; Esc cancels; a question that comes meanwhile
/// waits its turn; a host seen for the first time gets Yes on Enter.
#[gpui_kit::test]
fn git_asks_for_a_passphrase_in_a_dialog(cx: &mut TestAppContext) {
    const HOST: &str = "The authenticity of host 'example.com' can't be established.\n\
                        Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
    let project = Project::rust();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let editor = open("src/main.rs", &project, &workspace, cx);
    let question = |cx: &mut VisualTestContext| {
        common::frame(cx);
        let drawn = cx.debug_bounds("git-prompt").is_some();
        let asked = workspace.read_with(cx, |ws, cx| ws.git_question(cx));
        assert_eq!(drawn, asked.is_some(), "the dialog");
        asked.unwrap_or_default()
    };
    let passphrase = "Enter passphrase for key '/Users/me/.ssh/id_ed25519': ";
    let name = "Username for 'https://example.com': ";
    let (first, passphrase_answer) = Request::new(passphrase, Kind::Secret);
    let (second, name_answer) = Request::new(name, Kind::Text);
    workspace.update_in(cx, |ws, window, cx| {
        ws.ask_git(first, window, cx);
        ws.ask_git(second, window, cx);
    });
    common::settle(cx);
    assert_eq!(question(cx), passphrase);
    common::typed("open sesame", cx);
    common::keys("enter", cx);
    common::settle(cx);
    assert_eq!(passphrase_answer.try_recv(), Ok(Some("open sesame".into())));
    assert_eq!(question(cx), name);
    common::keys("escape", cx);
    common::settle(cx);
    assert_eq!(name_answer.try_recv(), Ok(None));
    assert_eq!(question(cx), "");
    cx.update(|window, cx| {
        let handle = editor.read(cx).focus_handle(cx);
        assert!(
            handle.contains_focused(window, cx),
            "the editor has the keyboard"
        );
    });
    let (host, host_answer) = Request::new(HOST, Kind::Confirm);
    workspace.update_in(cx, |ws, window, cx| ws.ask_git(host, window, cx));
    common::settle(cx);
    common::keys("enter", cx);
    common::settle(cx);
    assert_eq!(host_answer.try_recv(), Ok(Some("yes".into())));
}

/// A change to what git ignores (a log that grows, a build) reaches the tree, which lists it, and
/// the open tab of such a file, and the tree asks git nothing. For any other change it asks.
/// `glint-base` tests which of the two a change on the disk is.
#[gpui_kit::test]
fn ignored_changes_reach_the_tree_alone_and_run_no_git(cx: &mut TestAppContext) {
    let project = Project::new(&[(".gitignore", "*.log\n")]);
    project.commit();
    project.write("open.log", "started\n");
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let log = open("open.log", &project, &workspace, cx);
    let state = project_state(&workspace, cx);
    let tree = files(&workspace, cx);
    let asked = |cx: &mut VisualTestContext| tree.read_with(cx, |files, _| files.git_refreshes());
    let before = asked(cx);
    let created = |rel: &str| {
        project.write(rel, "new\n");
        let path = project.path(rel);
        ProjectEvent::Created {
            path,
            is_dir: false,
        }
    };

    project.write("open.log", "started\ngoing on\n");
    let grown = ProjectEvent::Modified {
        path: project.path("open.log"),
    };
    let update = ProjectUpdate::IgnoredFiles(Arc::new(vec![grown, created("new.log")]));
    state.update(cx, |_, cx| cx.emit(update));
    common::settle(cx);
    assert!(listed("new.log", &workspace, cx));
    assert_eq!(text(&log, cx), "started\ngoing on\n");
    assert_eq!(asked(cx), before);

    let update = ProjectUpdate::Files(Arc::new(vec![created("notes.md")]));
    state.update(cx, |_, cx| cx.emit(update));
    common::settle(cx);
    assert!(listed("notes.md", &workspace, cx));
    assert_eq!(asked(cx), before + 1);
}

/// What the tree lists and Go to File finds follows the settings: at once when they change, and
/// for a folder's own from the moment it opens. The folder stays watched, and a mistyped glob
/// changes nothing and is said once.
#[gpui_kit::test]
fn a_folders_filters_follow_its_settings_from_the_start_and_on_change(cx: &mut TestAppContext) {
    // The index is built, and the folder watched, on threads of their own.
    cx.executor().allow_parking();
    const FILES: [(&str, &str); 3] = [
        (".gitignore", ".env\n"),
        (".env", "TOKEN=standin\n"),
        ("scratch.tmp", "notes\n"),
    ];
    let project = Project::new(&FILES);
    project.commit();
    let watched = WorkspaceOptions {
        watch: true,
        ..common::options()
    };
    let (workspace, cx) = common::window(Some(project.root()), watched, cx);
    // Of the two files: those the tree lists, and those Go to File finds.
    let shown = |cx: &mut VisualTestContext| {
        let state = project_state(&workspace, cx);
        common::until(cx, "the index is ready", |cx| {
            common::settle(cx);
            let status = state.read_with(cx, |state, _| state.index().status());
            matches!(status, IndexStatus::Ready { .. })
        });
        let mut shown = [Vec::new(), Vec::new()];
        for name in [".env", "scratch.tmp"] {
            if listed(name, &workspace, cx) {
                shown[0].push(name);
            }
            if state.read_with(cx, |state, _| !state.index().query(name, 1).is_empty()) {
                shown[1].push(name);
            }
        }
        shown
    };
    let refusals = |cx: &mut VisualTestContext| {
        let said = common::said(&workspace, cx);
        said.iter()
            .filter(|title| title.contains("files.exclude"))
            .count()
    };
    const HIDDEN: &str = r#""explorer.showExcluded": false, "files.exclude": { "**/*.tmp": true"#;
    for (settings, tree, found, said) in [
        (
            "{}".to_string(),
            &[".env", "scratch.tmp"][..],
            &["scratch.tmp"][..],
            0,
        ),
        (
            r#"{ "explorer.excludeGitIgnore": true }"#.into(),
            &["scratch.tmp"],
            &["scratch.tmp"],
            0,
        ),
        // The tree lists what is excluded too, until it is told not to.
        (
            r#"{ "files.exclude": { "**/*.tmp": true } }"#.into(),
            &[".env", "scratch.tmp"],
            &[],
            0,
        ),
        (format!("{{ {HIDDEN} }} }}"), &[".env"], &[], 0),
        // A mistake, another change beside it, the mistake put right, and made again.
        (
            format!(r#"{{ {HIDDEN}, "a[": true }} }}"#),
            &[".env"],
            &[],
            1,
        ),
        (
            format!(r#"{{ "editor.fontSize": 15, {HIDDEN}, "a[": true }} }}"#),
            &[".env"],
            &[],
            1,
        ),
        (format!("{{ {HIDDEN} }} }}"), &[".env"], &[], 1),
        (
            format!(r#"{{ {HIDDEN}, "a[": true }} }}"#),
            &[".env"],
            &[],
            2,
        ),
    ] {
        common::settings(&settings, cx);
        assert_eq!(shown(cx), [tree, found], "{settings}");
        assert_eq!(refusals(cx), said, "{settings}");
    }
    // A watcher may start late: files are made until one is heard of.
    let mut made = 0;
    common::until(cx, "a new file is listed", |cx| {
        made += 1;
        project.write(&format!("new-{made}.md"), "new\n");
        common::settle(cx);
        (1..=made).any(|n| listed(&format!("new-{n}.md"), &workspace, cx))
    });

    common::settings("{}", cx);
    let own = Project::new(&FILES);
    own.write(
        ".glint/settings.json",
        format!(r#"{{ "explorer.excludeGitIgnore": true, {HIDDEN} }} }}"#),
    );
    own.commit();
    // Read before anything that follows a change of settings has run.
    let options = cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.open_project(own.root(), window, cx));
        let state = workspace.read(cx).project().cloned().expect("a project");
        state.read(cx).project().options().clone()
    });
    assert!(
        !options.tree_show_ignored && !options.tree_show_excluded,
        "{options:?}"
    );
    assert!(
        options.exclude.iter().any(|glob| glob == "**/*.tmp"),
        "{options:?}"
    );
    assert_eq!(shown(cx), [[""; 0]; 2]);
}
