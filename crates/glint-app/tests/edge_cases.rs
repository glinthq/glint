//! Edge cases of the shell: the Files tree's keys, ⇧⌘T after ⌘W, the first run and its setup, tabs
//! moved to a panel never shown, odd files, tiny windows, Go to without a folder, broken
//! configuration files, dropped paths and ⌘K in the terminal.

extern crate gpui_kit as gpui;

use glint_app::workspace::{IslandRef, Workspace, WorkspaceOptions};
use glint_base::item::{ItemHandle, OpenMode};
use glint_base::tools::{Dock, ToolDescriptor, ToolId};
use glint_pickers::popup::PopupMode;
use glint_settings::keymap::KeymapPreset;
use glint_tabs::items::terminal::TerminalTool;
use glint_tabs::items::tools::{OnboardingItem, SettingsItem};
use glint_tools::onboarding::{OnboardingView, Placement, Step};
use gpui_kit::{AppContext as _, Entity, Focusable, TestAppContext, VisualTestContext, px, size};

use crate::common::*;

/// A window as the app opens it the first time ever.
fn first_run() -> WorkspaceOptions {
    WorkspaceOptions {
        first_run: true,
        ..options()
    }
}

fn is_first_run(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| workspace.read(cx).is_first_run())
}

/// The setup in the window's page, if the window shows it.
fn setup_page(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<OnboardingView>> {
    cx.update(|_, cx| {
        let page = workspace.read(cx).setup_page();
        page.map(|item| item.read(cx).view().clone())
    })
}

/// The setup in a tab.
fn setup_tab(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<OnboardingView> {
    cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<OnboardingItem>(cx);
        assert_eq!(
            items.len(),
            1,
            "one tab, however many times it is asked for"
        );
        items[0].read(cx).view().clone()
    })
}

fn focus_files(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Files, window, cx));
    });
    cx.run_until_parked();
}

/// Arrows and Enter open a file. ⌘X and ⌘V are Files' own there, not the text's, and the open tab
/// of the moved file goes with it, unsaved text and all.
#[gpui_kit::test]
fn files_keys_open_and_move_a_file(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    focus_files(&workspace, cx);
    // Rows: the folder, src, README.md; → opens src.
    keys("down down right", cx);
    keys("down enter", cx);
    assert_eq!(tabs(&workspace, cx), ["lib.rs"]);
    let item = active_editor(&workspace, cx);
    focus(&item, cx);
    typed("x", cx);
    // Files follows the file in front: its row is the selected one.
    focus_files(&workspace, cx);
    keys("cmd-x", cx);
    let cut = cx.update(|_, cx| glint_tools::files::file_clipboard(cx));
    assert_eq!(cut, Some((vec![project.path("src/lib.rs")], true)));
    // The folder's row: into the top level.
    keys("home cmd-v", cx);
    assert!(!project.path("src/lib.rs").exists());
    assert_eq!(project.read("lib.rs"), "pub fn lib() {}\n");
    let document = document(&item, cx);
    cx.update(|_, cx| {
        let document = document.read(cx);
        assert_eq!(document.path(), Some(project.path("lib.rs").as_path()));
        assert_eq!(document.text().to_string(), "xpub fn lib() {}\n");
    });
}

#[gpui_kit::test]
fn reopen_closed_editor_after_cmd_w(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    for name in ["src/main.rs", "src/lib.rs"] {
        open(&project.path(name), OpenMode::Permanent, &workspace, cx);
    }
    keys("cmd-w", cx);
    assert_eq!(tabs(&workspace, cx), ["main.rs"]);
    keys("shift-cmd-t", cx);
    assert_eq!(tabs(&workspace, cx), ["main.rs", "lib.rs"]);
}

/// The first launch without a folder: one page with the setup instead of the welcome page; Escape
/// skips it and ends the first run. Import Settings brings the page back, never a tab that a window
/// without a folder cannot draw.
#[gpui_kit::test]
fn the_first_run_without_a_folder_is_one_setup_page(cx: &mut TestAppContext) {
    let (workspace, cx) = window(None, first_run(), cx);
    let page = setup_page(&workspace, cx).expect("the setup page");
    let placement = cx.update(|_, cx| page.read(cx).placement());
    assert_eq!(placement, Placement::Page);
    assert!(tabs(&workspace, cx).is_empty(), "no hidden tab");
    keys("escape", cx);
    assert!(setup_page(&workspace, cx).is_none());
    assert!(!is_first_run(&workspace, cx));
    run("glint.importSettings", &workspace, cx);
    assert!(setup_page(&workspace, cx).is_some());
    assert!(tabs(&workspace, cx).is_empty());
}

/// A folder opened from the setup page: the setup goes on in a tab of the folder with what was
/// chosen, at the import, and the first run ends with the tab. Later the commands open it again.
/// The first launch with a folder at once begins in the tab.
#[gpui_kit::test]
fn the_setup_goes_on_in_a_folders_tab(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(None, first_run(), cx);
    let page = setup_page(&workspace, cx).expect("the setup page");
    page.update(cx, |page, cx| page.set_preset(KeymapPreset::Jetbrains, cx));
    let root = project.root().to_path_buf();
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.open_workspace(root, window, cx));
    });
    cx.run_until_parked();
    assert!(setup_page(&workspace, cx).is_none());
    assert_eq!(tabs(&workspace, cx), ["Get Started"]);
    let tab = setup_tab(&workspace, cx);
    assert!(tab == page, "the same setup, not a new one");
    let state = |setup: &Entity<OnboardingView>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let setup = setup.read(cx);
            (setup.placement(), setup.step(), setup.preset())
        })
    };
    let at_the_import = (Placement::Tab, Step::Import, KeymapPreset::Jetbrains);
    assert_eq!(state(&tab, cx), at_the_import);
    assert!(is_first_run(&workspace, cx));
    keys("cmd-w", cx);
    assert!(tabs(&workspace, cx).is_empty());
    assert!(!is_first_run(&workspace, cx));

    run("glint.showOnboarding", &workspace, cx);
    run("glint.showOnboarding", &workspace, cx);
    let tab = setup_tab(&workspace, cx);
    // A tab in a folder has no step that offers to open one.
    assert_eq!(state(&tab, cx).0, Placement::Tab);
    keys("cmd-w", cx);
    run("glint.importSettings", &workspace, cx);
    let tab = setup_tab(&workspace, cx);
    assert_eq!(state(&tab, cx).1, Step::Import);
    tab.update(cx, |tab, cx| tab.start_fresh(cx));
    cx.run_until_parked();
    assert!(tabs(&workspace, cx).is_empty(), "the tab closed");
    assert_eq!(notifications(&workspace, cx)[0], "Glint is set up");

    let (workspace, cx) = window(Some(project.root()), first_run(), cx);
    assert_eq!(tabs(&workspace, cx), ["Get Started"]);
}

/// The titles of the notifications, the newest first.
fn notifications(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let entries = workspace.read(cx).notifications().entries();
        let titles = entries.iter().map(|e| e.notification.title.to_string());
        titles.collect()
    })
}

/// The welcome page's New File and Settings, clicked: a click moves no focus, so no view of the
/// window has the keyboard. Each still opens its tab, and the welcome page is back once the tabs
/// are closed.
#[gpui_kit::test]
fn the_welcome_page_opens_new_files_and_settings(cx: &mut TestAppContext) {
    let (workspace, cx) = window(None, options(), cx);
    let welcome =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).shows_welcome(cx));
    assert!(welcome(cx));
    for (command, open) in [
        ("workbench.action.files.newUntitledFile", 1),
        ("workbench.action.openSettings", 2),
        // Its page is open already.
        ("workbench.action.openSettings", 2),
    ] {
        cx.update(|window, cx| window.blur(cx));
        run(command, &workspace, cx);
        assert_eq!(tabs(&workspace, cx).len(), open, "{command}");
        assert!(!welcome(cx), "{command}");
        let held = cx.update(|window, cx| {
            let front = workspace.read(cx).active_item(cx).expect("a tab");
            front.focus_handle(cx).contains_focused(window, cx)
        });
        assert!(held, "{command}: its tab has the keyboard");
    }
    let settings = cx.update(|_, cx| workspace.read(cx).items_of::<SettingsItem>(cx));
    assert_eq!(settings.len(), 1);
    keys("cmd-w cmd-w", cx);
    assert!(tabs(&workspace, cx).is_empty());
    assert!(welcome(cx));
}

#[gpui_kit::test]
fn moving_a_tab_into_a_never_shown_panel_keeps_its_tools(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    open(
        &project.path("src/main.rs"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    cx.dispatch_action(glint_base::actions::MoveItemToBottomPanel);
    cx.run_until_parked();
    let panel = |cx: &mut VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            let bottom = workspace.read(cx).island(IslandRef::Dock(Dock::Bottom));
            let bottom = bottom.expect("the panel").read(cx);
            let titles = bottom.tabs().iter().map(|t| t.item.title(cx).to_string());
            titles.collect()
        })
    };
    let moved = panel(cx);
    for title in ["main.rs", "Terminal", "Problems"] {
        assert!(moved.iter().any(|t| t == title), "{title}: {moved:?}");
    }
    // The next start finds the same.
    let layout = cx.update(|_, cx| workspace.read(cx).serialize_layout(cx));
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_project(project.root(), window, cx);
            ws.apply_layout(&layout, project.root(), window, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(panel(cx), moved);
}

#[gpui_kit::test]
fn odd_files_open_render_and_navigate(cx: &mut TestAppContext) {
    let long_line = format!("let x = \"{}\";\n", "é".repeat(400_000));
    let files: [(&str, &[u8]); 6] = [
        ("empty.rs", b""),
        ("binary.bin", b"\x00\x01\x02garbage\x00"),
        ("crlf.rs", b"fn a() {}\r\nfn b() {}\r\n"),
        ("wide.rs", "fn 你好() { let 🎉 = 1; }\n".as_bytes()),
        ("invalid.txt", b"ok \xff\xfe bytes\n"),
        ("long.rs", long_line.as_bytes()),
    ];
    let project = Project::new(&[]);
    for (name, bytes) in files {
        project.write(name, bytes);
    }
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let go_to = |name: &str, line, column, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_path(&project.path(name), OpenMode::Permanent, None, window, cx);
            });
        });
        settle(cx);
        cx.update(|window, cx| {
            let item = workspace.read(cx).active_item(cx).expect("a tab");
            item.navigate_to(line, column, window, cx);
        });
        frame(cx);
    };
    for (name, _) in files {
        // Far past the end, then the usual movement keys.
        go_to(name, u32::MAX, u32::MAX, cx);
        keys("up down left right home end pageup pagedown", cx);
        frame(cx);
    }
    // The bytes before 🎉: a column of the disk's text, as a compiler gives it.
    go_to("wide.rs", 0, 18, cx);
    let item = active_editor(&workspace, cx);
    let editor = cx.update(|_, cx| item.read(cx).editor().clone());
    assert_eq!(
        glint_editor::test_support::shown(&editor, cx),
        "fn 你好() { let ˇ🎉 = 1; }\n"
    );
    let first = cx.update(|_, cx| {
        let outline = ItemHandle::outline(&item, cx);
        outline.first().map(|symbol| (symbol.line, symbol.column))
    });
    assert_eq!(first, Some((0, 3)), "你好 in the outline");
    go_to("crlf.rs", 0, 0, cx);
    let status = cx.update(|_, cx| {
        let item = workspace.read(cx).active_item(cx).expect("a tab");
        item.status(cx)
    });
    assert_eq!(status.line_ending.as_deref(), Some("CRLF"));
}

#[gpui_kit::test]
fn tiny_windows_do_not_break_the_layout(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    open(
        &project.path("src/main.rs"),
        OpenMode::Permanent,
        &workspace,
        cx,
    );
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.toggle_dock(Dock::Bottom, window, cx);
            ws.toggle_dock(Dock::Right, window, cx);
        })
    });
    for (width, height) in [(1., 1.), (120., 80.), (400., 300.), (3000., 2000.)] {
        cx.simulate_resize(size(px(width), px(height)));
        frame(cx);
        let layout = cx.update(|window, cx| workspace.read(cx).resolved_layout(window));
        let (width, height) = layout.editor;
        assert!(width.is_finite() && height.is_finite());
    }
}

#[gpui_kit::test]
fn goto_without_a_folder_lists_recent_workspaces(cx: &mut TestAppContext) {
    isolate();
    let project = Project::rust();
    glint_base::persistence::touch_recent(project.root(), None).expect("recent.json");
    let (workspace, cx) = window(None, options(), cx);
    // `app::open_target` focuses the workspace of a new window.
    cx.update(|window, cx| {
        let focus = workspace.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    keys("cmd-p", cx);
    let rows = cx.update(|_, cx| {
        let popup = workspace.read(cx).popup().expect("the popup");
        popup.read(cx).delegate.row_labels()
    });
    let name = project.root().file_name().expect("a name");
    let name = format!("workspace:{}", name.to_string_lossy());
    let position = rows.iter().position(|row| *row == name).expect("listed");
    for _ in 1..position {
        keys("down", cx);
    }
    keys("enter", cx);
    let root = cx.update(|_, cx| workspace.read(cx).root(cx));
    assert_eq!(root.as_deref(), Some(project.root()));
}

/// The last good keymap and settings stay.
#[gpui_kit::test]
fn broken_configuration_files_are_reported_not_fatal(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| {
        glint_base::config::set_keymap_text("[{ \"key\": \"cmd+\", \"command\": ", cx);
    });
    settings(
        r#"{ "editor.fontSize": 9999, "workbench.colorTheme": 42, "#,
        cx,
    );
    frame(cx);
    let said = notifications(&workspace, cx);
    for file in ["keymap.json", "settings.json"] {
        assert!(said.iter().any(|title| title.contains(file)), "{said:?}");
    }
    keys("cmd-p", cx);
    let popup = cx.update(|_, cx| {
        let popup = workspace.read(cx).popup();
        popup.map(|popup| popup.read(cx).delegate.mode())
    });
    assert_eq!(popup, Some(PopupMode::All));
}

/// A file dropped on the welcome page opens its repository and itself; a path that is not there
/// opens nothing.
#[gpui_kit::test]
fn dropped_paths_open_a_folder_or_a_file(cx: &mut TestAppContext) {
    let project = Project::rust();
    std::fs::create_dir_all(project.path(".git")).expect("git's folder");
    let (workspace, cx) = window(None, options(), cx);
    for dropped in ["src/main.rs", "nope"] {
        let paths = [project.path(dropped)];
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.open_paths(&paths, window, cx));
        });
        cx.run_until_parked();
        let root = cx.update(|_, cx| workspace.read(cx).root(cx));
        assert_eq!(root.as_deref(), Some(project.root()));
        assert_eq!(tabs(&workspace, cx), ["main.rs"]);
    }
}

#[gpui_kit::test]
fn cmd_k_clears_the_terminal_without_waiting_for_a_chord(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| {
        glint_base::tools::register(
            ToolDescriptor::new(ToolId::Terminal, |ctx, window, cx| {
                let settings = ctx.settings.clone();
                Box::new(cx.new(|cx| {
                    TerminalTool::display_only(b"old output\r\n$ ", &settings, window, cx)
                })) as Box<dyn ItemHandle>
            }),
            cx,
        )
    });
    keys("ctrl-`", cx);
    let terminal: Entity<TerminalTool> = cx.update(|_, cx| {
        let bottom = workspace.read(cx).island(IslandRef::Dock(Dock::Bottom));
        let item = bottom.expect("the panel").read(cx).active_item();
        let item = item.expect("the terminal").to_any_entity();
        item.downcast().expect("the terminal")
    });
    let text = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = terminal.read(cx).view().expect("its view").clone();
            view.update(cx, |view, _| view.terminal_mut().visible_text())
        })
    };
    assert!(text(cx).contains("old output"));
    // No time passes: a chord that ⌘K begins would leave the screen as it is.
    keys("cmd-k", cx);
    assert!(!text(cx).contains("old output"), "{:?}", text(cx));
}
