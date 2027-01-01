//! The window itself: its tabs, islands and panels, the popup and the keys that lead to them, and
//! below them the windows of the extensions, their store and the MCP servers. All of it runs on
//! GPUI's test platform, on folders of the tests' own.

extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::pane::{DropTarget, Pane};
use glint_app::workspace::split::Direction;
use glint_app::workspace::{IslandRef, Overlay, Workspace, WorkspaceOptions};
use glint_base::item::OpenMode;
use glint_base::tools::{Dock, ToolId};
use glint_pickers::popup::PopupMode;
use glint_platform::timing::HANG_GUARD;
use glint_tabs::items::terminal::TerminalTool;
use glint_tabs::items::tools::{AgentItem, FilesItem};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point,
    px, size,
};

use crate::common::{self, Project, keys, typed, until};

/// The project of these tests.
fn demo() -> Project {
    Project::new(&[
        (
            "src/main.rs",
            "fn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n\nfn helper() {}\n",
        ),
        (
            "src/lib.rs",
            "pub mod util;\n\npub struct Buffer {\n    text: String,\n}\n",
        ),
        (
            "src/util.rs",
            "pub fn visible_rows() -> usize {\n    10\n}\n",
        ),
        ("README.md", "# demo\n"),
        ("Cargo.toml", "[package]\nname = \"demo\"\n"),
    ])
}

fn setup<'a>(
    cx: &'a mut TestAppContext,
    root: Option<&Path>,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    common::window(root, common::options(), cx)
}

fn open_file(workspace: &Entity<Workspace>, path: &Path, cx: &mut VisualTestContext) {
    common::open(path, OpenMode::Permanent, workspace, cx);
}

/// The tabs of the editor island with the keyboard; a preview's is marked.
fn editor_tabs(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().read(cx);
        let tabs = pane.tabs().iter().map(|tab| {
            let title = tab.item.title(cx);
            format!("{title}{}", if tab.preview { " (preview)" } else { "" })
        });
        tabs.collect()
    })
}

fn active_pane(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<Pane> {
    cx.update(|_, cx| workspace.read(cx).active_pane().clone())
}

fn dock_pane(
    workspace: &Entity<Workspace>,
    dock: Dock,
    cx: &mut VisualTestContext,
) -> Entity<Pane> {
    cx.update(|_, cx| workspace.read(cx).dock(dock).pane.clone())
}

/// Which panels are open: left, bottom, right.
fn open_panels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> [bool; 3] {
    cx.update(|_, cx| Dock::ALL.map(|dock| workspace.read(cx).dock(dock).open))
}

/// The titles of an island's tabs.
fn titles(island: &Entity<Pane>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let tabs = island.read(cx).tabs().iter();
        tabs.map(|tab| tab.item.title(cx).to_string()).collect()
    })
}

/// Whether the tab that an island shows has the keyboard.
fn has_keyboard(island: &Entity<Pane>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        let shown = island.read(cx).active_item();
        shown.is_some_and(|tab| tab.focus_handle(cx).contains_focused(window, cx))
    })
}

fn popup_mode(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<PopupMode> {
    cx.update(|_, cx| {
        let popup = workspace.read(cx).popup();
        popup.map(|popup| popup.read(cx).delegate.mode())
    })
}

fn popup_rows(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let popup = workspace.read(cx).popup().expect("the popup");
        popup.read(cx).delegate.row_labels()
    })
}

/// Opens the popup anew on a tab, with a text, and returns its rows.
fn ask(
    mode: PopupMode,
    text: &str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.close_popup(window, cx);
            ws.toggle_popup(mode, text, window, cx);
        })
    });
    common::settle(cx);
    popup_rows(workspace, cx)
}

/// Types over what the popup's field holds. Nothing has answered yet when it returns.
fn type_over(text: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let popup = workspace.read(cx).popup().expect("the popup").clone();
        popup.update(cx, |popup, cx| popup.set_query(text, window, cx));
    });
}

/// The file of the tab in front.
fn file_in_front(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<PathBuf> {
    cx.update(|_, cx| workspace.read(cx).active_item(cx)?.project_path(cx))
}

/// Whether the rows have this one.
fn lists(rows: &[String], row: &str) -> bool {
    rows.iter().any(|shown| shown == row)
}

/// Waits for the list of the folder's files.
fn wait_index(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let index = cx.update(|_, cx| {
        let project = workspace.read(cx).project().expect("a folder");
        project.read(cx).index().clone()
    });
    assert!(index.wait_ready(HANG_GUARD), "index ready");
    cx.run_until_parked();
}

/// Clicks a control of an island.
fn click_in(island: &Entity<Pane>, id: &'static str, cx: &mut VisualTestContext) {
    let pane = cx.update(|_, cx| island.read(cx).id());
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.within(("pane", pane)).click(id, cx);
        window.render_frame(cx);
    });
    cx.run_until_parked();
}

/// A length in rem is on the kit's scale in every window of Glint, 14 px to one.
#[gpui_kit::test]
fn a_rem_is_fourteen_pixels(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, None);
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.rem_size(), px(14.));
    });
}

/// A folder opens with its files in the left panel, in front of Git, Work and Chats. The other
/// panels are closed.
#[gpui_kit::test]
fn opens_a_folder_with_its_tools_on_the_left(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    assert_eq!(open_panels(&ws, cx), [true, false, false]);
    let left = dock_pane(&ws, Dock::Left, cx);
    cx.update(|_, cx| {
        let left = left.read(cx);
        let tools = left.tabs().iter().filter_map(|tab| tab.item.tool_id(cx));
        let tools = tools.collect::<Vec<_>>();
        assert_eq!(
            tools,
            [ToolId::Files, ToolId::Git, ToolId::Work, ToolId::Chats]
        );
        let front = left.active_item().expect("a tool in front").to_any_entity();
        let files = front.downcast::<FilesItem>().expect("Files in front");
        let files = files.read(cx).tool().read(cx);
        let rows = files.tree().expect("the folder's tree").visible_rows();
        let names = rows.iter().map(|row| row.name.to_string());
        let names = names.collect::<Vec<_>>();
        assert_eq!(names, ["src", "Cargo.toml", "README.md"]);
    });
}

/// A file opened as a preview takes the place of the preview before it. Opened to stay, it is no
/// preview any more. What the info bar and Structure show comes with it.
#[gpui_kit::test]
fn preview_tabs_are_replaced_and_pinned(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    for (file, mode, tabs) in [
        ("src/main.rs", OpenMode::Preview, &["main.rs (preview)"][..]),
        ("src/lib.rs", OpenMode::Preview, &["lib.rs (preview)"]),
        ("src/lib.rs", OpenMode::Permanent, &["lib.rs"]),
        (
            "README.md",
            OpenMode::Preview,
            &["lib.rs", "README.md (preview)"],
        ),
        (
            "src/main.rs",
            OpenMode::Permanent,
            &["lib.rs", "README.md (preview)", "main.rs"],
        ),
    ] {
        common::open(&project.path(file), mode, &ws, cx);
        assert_eq!(editor_tabs(&ws, cx), tabs);
    }
    cx.update(|_, cx| {
        let item = ws.read(cx).active_item(cx).expect("the file in front");
        let status = item.status(cx);
        assert_eq!(status.cursor, Some((1, 1)));
        assert_eq!(status.language.as_deref(), Some("Rust"));
        assert_eq!(status.line_ending.as_deref(), Some("LF"));
        let names = item
            .outline(cx)
            .iter()
            .map(|symbol| symbol.name.to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, ["main", "helper"]);
    });
}

/// ⌘P opens the popup on All (the owner, 2026-12-16), and so does an island's + (2026-12-22); other
/// keys open it on their own tab. Its text can lead to another one: ? lists what to type, > leads
/// to the actions, and Backspace then back to All. ⌘T asks for a symbol of any file, also in a
/// popup that is open already.
#[gpui_kit::test]
fn the_popup_opens_in_the_mode_asked_for(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    open_file(&ws, &project.path("src/main.rs"), cx);
    for (key, mode) in [
        ("cmd-p", PopupMode::All),
        ("shift-cmd-p", PopupMode::Actions),
        ("shift-cmd-f", PopupMode::Search),
        ("cmd-t", PopupMode::GoTo),
    ] {
        keys(key, cx);
        assert_eq!(popup_mode(&ws, cx), Some(mode), "{key}");
        keys("escape", cx);
        assert_eq!(popup_mode(&ws, cx), None, "{key}, Esc");
    }

    let island = active_pane(&ws, cx);
    click_in(&island, "pane-add", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::All));
    typed("?", cx);
    let help = popup_rows(&ws, cx);
    assert!(
        lists(&help, "prefix:>") && lists(&help, "prefix::"),
        "{help:?}"
    );
    keys("backspace", cx);
    typed(">", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::Actions));
    keys("backspace", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::All));

    for (text, symbol) in [("help", "helper"), ("mai", "main")] {
        // All is in sight, so ⌘T changes what the open popup asks for.
        assert_eq!(popup_mode(&ws, cx), Some(PopupMode::All));
        keys("cmd-t", cx);
        typed(text, cx);
        let found = popup_rows(&ws, cx);
        assert!(lists(&found, symbol), "{found:?}");
        keys("escape", cx);
        keys("cmd-p", cx);
    }
}

/// ⌘B, ⌘J and ⌥⌘B show and hide their panel at once, as in VS Code and Cursor. The editor keeps the
/// keyboard, or has it back from a hidden panel. Only a terminal takes it as it is shown (the
/// owner: ⌘J should focus the terminal right away). ⌃` does the same as ⌘J, and ⌃⇧` opens one
/// more terminal.
#[gpui_kit::test]
fn panel_keys_toggle_at_once_and_leave_focus_alone(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    open_file(&ws, &project.path("src/main.rs"), cx);
    let editor = active_pane(&ws, cx);
    let is_open = |dock: Dock, cx: &mut VisualTestContext| open_panels(&ws, cx)[dock.index()];
    let bottom = dock_pane(&ws, Dock::Bottom, cx);
    // The first time makes the terminal, the second finds it.
    for (key, terminals) in [("cmd-j", 1), ("ctrl-`", 1), ("ctrl-shift-`", 2)] {
        keys(key, cx);
        assert!(
            is_open(Dock::Bottom, cx) && has_keyboard(&bottom, cx),
            "{key}"
        );
        cx.update(|_, cx| {
            let tools = bottom
                .read(cx)
                .tabs()
                .iter()
                .map(|tab| tab.item.tool_id(cx));
            let found = tools.filter(|tool| *tool == Some(ToolId::Terminal)).count();
            assert_eq!(found, terminals, "{key}");
            let front = bottom
                .read(cx)
                .active_item()
                .and_then(|tab| tab.tool_id(cx));
            assert_eq!(front, Some(ToolId::Terminal), "{key}");
        });
        keys(if key == "cmd-j" { key } else { "ctrl-`" }, cx);
        assert!(
            !is_open(Dock::Bottom, cx) && has_keyboard(&editor, cx),
            "{key}"
        );
    }
    for (key, dock, shown) in [
        ("cmd-b", Dock::Left, false),
        ("cmd-b", Dock::Left, true),
        ("alt-cmd-b", Dock::Right, true),
    ] {
        keys(key, cx);
        assert_eq!(is_open(dock, cx), shown, "{key}");
        assert!(has_keyboard(&editor, cx), "{key}");
    }

    // Shows a panel, if it is hidden, and puts the keyboard into it.
    let enter = |dock: Dock, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                if !ws.dock(dock).open {
                    ws.toggle_dock(dock, window, cx);
                }
            });
            let panel = ws.read(cx).dock(dock).pane.read(cx).focus_target(cx);
            window.focus(&panel, cx);
        });
        cx.run_until_parked();
    };
    let click_bell = |cx: &mut VisualTestContext| {
        let bell = cx.debug_bounds("title-bell").expect("the bell").center();
        cx.simulate_click(bell, Modifiers::none());
    };
    let overlay = |cx: &mut VisualTestContext| cx.update(|_, cx| ws.read(cx).overlay());

    // Every way to hide the panel that has the keyboard gives it back, also with the bell's
    // list open, which stays: a hidden panel that keeps the keyboard leaves no key working.
    for (dock, key) in [
        (Dock::Left, "cmd-b"),
        (Dock::Left, "shift-escape"),
        (Dock::Left, "shift-cmd-escape"),
        (Dock::Bottom, "cmd-j"),
        (Dock::Bottom, "ctrl-`"),
        (Dock::Bottom, "cmd-w"),
    ] {
        enter(dock, cx);
        click_bell(cx);
        assert!(!has_keyboard(&editor, cx), "{key}");
        // ⌘W closes the panel's tabs one by one, and the panel with the last.
        let tabs = titles(&dock_pane(&ws, dock, cx), cx).len();
        for _ in 0..if key == "cmd-w" { tabs } else { 1 } {
            assert!(is_open(dock, cx), "{key}");
            keys(key, cx);
        }
        assert!(!is_open(dock, cx) && has_keyboard(&editor, cx), "{key}");
        assert_eq!(overlay(cx), Some(Overlay::Notifications), "{key}");
        click_bell(cx);
    }

    // ⇧⌘A in Chats goes back to the editor the same way; the panel stays too.
    keys("shift-cmd-a", cx);
    assert!(is_open(Dock::Left, cx) && !has_keyboard(&editor, cx));
    click_bell(cx);
    keys("shift-cmd-a", cx);
    assert!(is_open(Dock::Left, cx) && has_keyboard(&editor, cx));
    assert_eq!(overlay(cx), Some(Overlay::Notifications));
    click_bell(cx);

    // A popup or a menu gives the keyboard back to the panel it was opened from. The editor has
    // it when that panel was hidden meanwhile, which leaves the popup its own keys.
    for (dock, opens, hides) in [
        (Dock::Left, "cmd-p", "cmd-b"),
        (Dock::Left, "ctrl-r", "cmd-b"),
        (Dock::Left, "ctrl-r", "shift-cmd-escape"),
        (Dock::Bottom, "cmd-p", "cmd-j"),
    ] {
        enter(dock, cx);
        keys(opens, cx);
        keys(hides, cx);
        let shows =
            |cx: &mut VisualTestContext| popup_mode(&ws, cx).is_some() || overlay(cx).is_some();
        assert!(shows(cx) && !is_open(dock, cx), "{opens}, {hides}");
        assert!(!has_keyboard(&editor, cx), "{opens}, {hides}");
        keys("escape", cx);
        assert!(
            !shows(cx) && has_keyboard(&editor, cx),
            "{opens}, {hides}, Esc"
        );
    }
}

/// Esc in a panel gives the keyboard back to the editor. ⇧⌘Esc hides every panel, and again brings
/// back those that were open. ⇧⌘' lets the island with the keyboard fill the window, and again
/// puts the others back.
#[gpui_kit::test]
fn keys_leave_hide_and_maximize_an_island(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    open_file(&ws, &project.path("src/main.rs"), cx);
    let editor = active_pane(&ws, cx);
    let (left, bottom) = (
        dock_pane(&ws, Dock::Left, cx),
        dock_pane(&ws, Dock::Bottom, cx),
    );
    // ⌃` makes the first terminal too.
    keys("ctrl-`", cx);
    assert!(has_keyboard(&bottom, cx));
    keys("shift-cmd-e", cx);
    assert!(has_keyboard(&left, cx));
    keys("escape", cx);
    assert!(has_keyboard(&editor, cx));

    for (pressed, open) in [
        (0, [true, true, false]),
        (1, [false; 3]),
        (2, [true, true, false]),
    ] {
        assert_eq!(open_panels(&ws, cx), open, "pressed {pressed} times");
        keys("shift-cmd-escape", cx);
    }

    keys("escape", cx);
    let island = cx.update(|_, cx| IslandRef::Editor(editor.read(cx).id()));
    for (pressed, expected) in [(0, None), (1, Some(island)), (2, None)] {
        let maximized = cx.update(|_, cx| ws.read(cx).maximized());
        assert_eq!(maximized, expected, "pressed {pressed} times");
        keys("shift-cmd-'", cx);
    }
}

/// What a command gives the keyboard to is in sight, and so is what the person opens: an island
/// maximized over it gives way. ⌘B shows the panel behind one and leaves the keyboard where it is,
/// and ⇧⌘Esc, which hides the panels, shows them when a maximized editor hid them.
#[gpui_kit::test]
fn a_maximized_island_gives_way_to_what_is_asked_for(cx: &mut TestAppContext) {
    let project = demo();
    // ⌘L opens a chat, which looks for its agent on a thread of its own.
    cx.executor().allow_parking();
    let (ws, cx) = setup(cx, Some(project.root()));
    open_file(&ws, &project.path("src/main.rs"), cx);
    let editor = active_pane(&ws, cx);
    let editor = cx.update(|_, cx| IslandRef::Editor(editor.read(cx).id()));
    let maximized = |cx: &mut VisualTestContext| cx.update(|_, cx| ws.read(cx).maximized());
    let focus_editor = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_editor(window, cx)));
        cx.run_until_parked();
    };
    for (key, dock, takes_it) in [
        ("cmd-l", Dock::Right, true),
        ("shift-cmd-e", Dock::Left, true),
        ("ctrl-`", Dock::Bottom, true),
        ("cmd-j", Dock::Bottom, true),
        ("cmd-b", Dock::Left, false),
    ] {
        let panel = dock_pane(&ws, dock, cx);
        let is_open = |cx: &mut VisualTestContext| open_panels(&ws, cx)[dock.index()];
        // First the panel is closed, then it is open behind the maximized editor.
        for behind in [false, true] {
            if is_open(cx) != behind {
                cx.update(|window, cx| ws.update(cx, |ws, cx| ws.toggle_dock(dock, window, cx)));
            }
            focus_editor(cx);
            keys("shift-cmd-'", cx);
            assert_eq!(maximized(cx), Some(editor), "{key}, {behind}");
            assert_eq!(is_open(cx), behind, "{key}, {behind}");
            keys(key, cx);
            assert_eq!(maximized(cx), None, "{key}, {behind}");
            assert!(is_open(cx), "{key}, {behind}");
            assert_eq!(has_keyboard(&panel, cx), takes_it, "{key}, {behind}");
        }
    }

    // Behind the editor nothing is in sight. ⇧⌘Esc shows the panels as they were, then hides them.
    let chat = cx.update(|_, cx| ws.read(cx).items_of::<AgentItem>(cx)[0].entity_id());
    let sees_chat =
        |cx: &mut VisualTestContext| cx.update(|_, cx| ws.read(cx).is_in_sight(chat, cx));
    focus_editor(cx);
    assert_eq!(open_panels(&ws, cx), [true; 3]);
    assert!(sees_chat(cx));
    keys("shift-cmd-'", cx);
    assert!(!sees_chat(cx));
    keys("shift-cmd-escape", cx);
    assert_eq!(maximized(cx), None);
    assert_eq!(open_panels(&ws, cx), [true; 3]);
    assert!(sees_chat(cx));
    keys("shift-cmd-escape", cx);
    assert_eq!(open_panels(&ws, cx), [false; 3]);

    // From a maximized panel: Esc, a file that opens, and one that is only looked at.
    let files = dock_pane(&ws, Dock::Left, cx);
    for leaves in ["Esc", "a file", "a file looked at"] {
        keys("shift-cmd-e shift-cmd-'", cx);
        let left = Some(IslandRef::Dock(Dock::Left));
        assert_eq!(maximized(cx), left, "{leaves}");
        match leaves {
            "Esc" => keys("escape", cx),
            "a file" => open_file(&ws, &project.path("src/lib.rs"), cx),
            _ => {
                let row = cx.debug_bounds("files-row-README.md").expect("its row");
                cx.simulate_click(row.center(), Modifiers::none());
            }
        }
        assert_eq!(maximized(cx), None, "{leaves}");
        let keeps_it = leaves == "a file looked at";
        assert_eq!(has_keyboard(&files, cx), keeps_it, "{leaves}");
    }
    let tabs = editor_tabs(&ws, cx);
    assert_eq!(tabs.last().expect("a tab"), "README.md (preview)");
}

/// A command of ⇧⌘P that a tool or the editor does itself reaches it, also when its panel was
/// closed or another island was maximized over it.
#[gpui_kit::test]
fn a_command_reaches_its_owner_out_of_sight(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    open_file(&ws, &project.path("src/main.rs"), cx);
    let runs = |command: &str, cx: &mut VisualTestContext| {
        keys("shift-cmd-p", cx);
        typed(command, cx);
        keys("enter", cx);
    };

    // The terminal is maximized over the editor.
    let editor = common::active_text(&ws, cx);
    let commented = |cx: &mut VisualTestContext| {
        let text = cx.update(|_, cx| editor.read(cx).document().read(cx).text().to_string());
        text.starts_with("//")
    };
    keys("ctrl-` shift-cmd-'", cx);
    assert!(!commented(cx));
    runs("Toggle Line Comment", cx);
    assert!(commented(cx));

    // Files is closed. What is typed next names the new file, beside the one in front.
    keys("cmd-b", cx);
    assert!(!open_panels(&ws, cx)[Dock::Left.index()]);
    runs("New File...", cx);
    typed("notes.md", cx);
    keys("enter", cx);
    assert!(project.path("src/notes.md").is_file());
}

/// A tab dropped on an island's edge has a split of its own there, and ⌘\ shows the file in one
/// more. An island whose last tab leaves or closes goes. A tab moved to a panel opens the panel.
#[gpui_kit::test]
fn tabs_split_move_and_drag_between_islands(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    for file in ["src/main.rs", "src/lib.rs"] {
        open_file(&ws, &project.path(file), cx);
    }
    let islands = |cx: &mut VisualTestContext| {
        let panes = cx.update(|_, cx| {
            let ws = ws.read(cx);
            let panes = ws.center().panes().into_iter();
            panes
                .map(|id| ws.pane(id).expect("an island").clone())
                .collect::<Vec<_>>()
        });
        panes
            .iter()
            .map(|pane| titles(pane, cx))
            .collect::<Vec<_>>()
    };
    let shown = |island: &Entity<Pane>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let island = island.read(cx);
            let tab = island.active_item().expect("a tab");
            (tab.item_id(), island.id())
        })
    };
    let first = active_pane(&ws, cx);
    cx.update(|window, cx| {
        window.render_frame(cx);
        let (pane, tab) = (first.read(cx).id(), first.read(cx).tabs()[0].item.item_id());
        let tab = window.find(("tab-slot", tab.as_u64())).bounds().center();
        let island = window.find(("pane", pane)).bounds();
        window.drag(tab, point(island.right() - px(30.), island.center().y), cx);
    });
    cx.run_until_parked();
    assert_eq!(islands(cx), [["lib.rs"], ["main.rs"]]);

    // The tab that was dropped has the keyboard.
    keys("cmd-\\", cx);
    assert_eq!(islands(cx), [["lib.rs"], ["main.rs"], ["main.rs"]]);
    let last = active_pane(&ws, cx);
    let move_tab = |from: &Entity<Pane>,
                    to: IslandRef,
                    at: DropTarget,
                    cx: &mut VisualTestContext| {
        let (tab, from) = shown(from, cx);
        cx.update(|window, cx| ws.update(cx, |ws, cx| ws.move_item(tab, from, to, at, window, cx)));
        cx.run_until_parked();
    };
    let to = IslandRef::Editor(shown(&last, cx).1);
    move_tab(&first, to, DropTarget::Split(Direction::Down), cx);
    assert_eq!(islands(cx), [["main.rs"], ["main.rs"], ["lib.rs"]]);
    keys("cmd-w", cx);
    assert_eq!(islands(cx), [["main.rs"], ["main.rs"]]);

    let from = active_pane(&ws, cx);
    move_tab(&from, IslandRef::Dock(Dock::Right), DropTarget::Center, cx);
    assert_eq!(islands(cx), [["main.rs"]]);
    assert_eq!(open_panels(&ws, cx), [true, false, true]);
    let right = dock_pane(&ws, Dock::Right, cx);
    assert!(lists(&titles(&right, cx), "main.rs"));
}

/// The popup opens on All, the first tab (the owner, 2026-12-16, as JetBrains' Search Everywhere):
/// one text lists files, tools, actions and the text of files, a short group of each. A group with
/// more ends in a row that opens its own tab with the same text, and the last row is the full text
/// search. Tab goes on to Go to, whose prefixes work here too.
#[gpui_kit::test]
fn all_is_the_first_tab_and_finds_every_kind(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    wait_index(&ws, cx);
    // No text: the project's files, as Go to lists them. Nothing is recent yet.
    keys("cmd-p", cx);
    let rows = popup_rows(&ws, cx);
    assert!(lists(&rows, "src/util.rs"), "{rows:?}");
    keys("tab", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::GoTo));
    keys("escape", cx);

    // The rows follow the text while it is typed. The search in the files waits for a pause.
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("util");
    cx.run_until_parked();
    let rows = popup_rows(&ws, cx);
    assert_eq!(rows[..2], ["FILES", "src/util.rs"], "{rows:?}");
    cx.executor().advance_clock(Duration::from_millis(300));
    until(cx, "the text group", |cx| {
        lists(&popup_rows(&ws, cx), "TEXT")
    });
    let rows = popup_rows(&ws, cx);
    assert_eq!(rows[..2], ["FILES", "src/util.rs"], "{rows:?}");
    let text = rows.iter().position(|row| row == "TEXT").expect("the text");
    assert_eq!(rows[text + 1], "pub mod util;", "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("search:util"));
    assert!(
        !lists(&rows, "IN OTHER TABS"),
        "All counts nothing elsewhere"
    );
    keys("enter", cx);
    assert_eq!(editor_tabs(&ws, cx), ["util.rs"]);

    // Five actions of many, and a row for the others. ↵ on it opens Actions with the same text.
    let rows = ask(PopupMode::All, "terminal", &ws, cx);
    assert!(lists(&rows, "TOOLS"), "{rows:?}");
    let actions = rows
        .iter()
        .position(|row| row == "ACTIONS")
        .expect("the actions");
    assert!(rows[actions + 6].starts_with("in Actions: "), "{rows:?}");
    cx.update(|window, cx| {
        let popup = ws.read(cx).popup().expect("the popup").clone();
        popup.update(cx, |popup, cx| popup.set_selected(actions + 6, window, cx))
    });
    keys("enter", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::Actions));
    let rows = popup_rows(&ws, cx);
    assert!(rows.iter().any(|row| row.contains("Terminal")), "{rows:?}");

    assert_eq!(ask(PopupMode::All, ":2", &ws, cx), [":2"]);
}

/// Each tab searches its own kind, and says what the text matches in the others: a tab that finds
/// nothing says so and lists the tabs that would, ↵ goes there with the same text; a tab that finds
/// something lists them under its own rows. A Go to prefix (`#`, `@`, `:`) is that tab's alone.
#[gpui_kit::test]
fn every_tab_points_at_what_the_others_found(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    wait_index(&ws, cx);
    let rows = ask(PopupMode::Tools, "split editor", &ws, cx);
    assert_eq!(
        rows[..2],
        ["No tools match 'split editor'", "IN OTHER TABS"]
    );
    assert!(rows[2].starts_with("in Actions: "), "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("search:split editor"));
    keys("enter", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::Actions));
    let rows = popup_rows(&ws, cx);
    assert!(rows[0].contains("Split Editor"), "{rows:?}");

    // The files are counted in the background, and stand before the actions as their tab does.
    let rows = ask(PopupMode::Tools, "main", &ws, cx);
    let go_to = rows.iter().position(|row| row == "in Go to: 1");
    let actions = rows.iter().position(|row| row.starts_with("in Actions: "));
    assert!(go_to.is_some() && go_to < actions, "{rows:?}");

    // The Terminal tool is listed under the commands. The text search is offered only by a tab
    // that finds nothing.
    let rows = ask(PopupMode::Actions, "terminal", &ws, cx);
    let others = rows.iter().position(|row| row == "IN OTHER TABS");
    let others = &rows[others.expect("the other tabs")..];
    assert!(others.len() < rows.len(), "{rows:?}");
    assert!(
        others.iter().any(|row| row.starts_with("in Tools: ")),
        "{rows:?}"
    );
    for start in ["No ", "search:"] {
        assert!(!rows.iter().any(|row| row.starts_with(start)), "{rows:?}");
    }

    for text in ["#main", "@main", ":3"] {
        let rows = ask(PopupMode::GoTo, text, &ws, cx);
        assert!(!lists(&rows, "IN OTHER TABS"), "{text}: {rows:?}");
    }
}

/// ⌘P is as high with nothing found as with many rows, in each tab; the rows of the last query stay
/// until the new ones are there; ↵ waits for them.
#[gpui_kit::test]
fn the_popup_does_not_jump_while_one_types(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    wait_index(&ws, cx);
    keys("cmd-p", cx);
    let bounds = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.find("glint-picker").bounds()
        })
    };
    let at_first = bounds(cx);
    for query in ["l", "lib", "libzzzz"] {
        let before = popup_rows(&ws, cx);
        type_over(query, &ws, cx);
        // The files are still being looked for.
        assert_eq!(popup_rows(&ws, cx), before, "{query}");
        assert_eq!(bounds(cx), at_first, "{query}");
        cx.run_until_parked();
        assert_ne!(popup_rows(&ws, cx), before, "{query}");
        assert_eq!(bounds(cx), at_first, "{query}");
    }
    for tabs in 1..5 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert_eq!(bounds(cx), at_first, "{tabs} tabs on");
    }

    keys("escape cmd-p", cx);
    type_over("util.rs", &ws, cx);
    cx.update(|window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(file_in_front(&ws, cx), Some(project.path("src/util.rs")));
}

/// The same of the Search tab, whatever the last query left in it: here, that it found nothing
/// and that another tab has a match.
#[gpui_kit::test]
fn enter_in_the_search_tab_waits_for_the_first_find(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    wait_index(&ws, cx);
    // A search waits for a pause in the typing, and reads the files on a thread.
    let pass = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    };
    keys("cmd-shift-f", cx);
    type_over("util.rs", &ws, cx);
    until(cx, "the match in Go to", |cx| {
        pass(cx);
        let rows = popup_rows(&ws, cx);
        rows.iter().any(|row| row.starts_with("in Go to"))
    });
    // Onto the row that goes to the other tab.
    cx.simulate_keystrokes("down");

    let before = popup_rows(&ws, cx);
    type_over("answer = 42", &ws, cx);
    assert_eq!(popup_rows(&ws, cx), before, "the rows stay");
    cx.simulate_keystrokes("enter");
    until(cx, "the file with the find", |cx| {
        pass(cx);
        file_in_front(&ws, cx) == Some(project.path("src/main.rs"))
    });
}

/// Tools lists what is open, also in a closed panel, then what can be opened. ↵ on a tool of a
/// closed panel opens the panel with its tools in their order, none of them twice.
#[gpui_kit::test]
fn the_tools_tab_lists_open_and_new_tools_and_opens_one(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    let rows = ask(PopupMode::Tools, "", &ws, cx);
    assert_eq!(rows[0], "ACTIVE", "{rows:?}");
    let new = rows
        .iter()
        .position(|row| row == "NEW")
        .expect("other tools");
    assert!(lists(&rows[new..], "Structure"), "{rows:?}");
    typed("term", cx);
    assert_eq!(popup_rows(&ws, cx)[0], "ACTIVE");
    keys("enter", cx);
    let bottom = dock_pane(&ws, Dock::Bottom, cx);
    assert_eq!(titles(&bottom, cx), ["Terminal", "Problems"]);
    assert!(has_keyboard(&bottom, cx));
}

/// What a window keeps for the next start is read back as it was: splits along both axes, their
/// tabs with the line and the preview's mark, the panels and their sizes.
#[gpui_kit::test]
fn layout_round_trips_through_serialization(cx: &mut TestAppContext) {
    use glint_base::persistence::{SerializedItem, SerializedMember, SerializedPane};
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let main = project.path("src/main.rs");
            ws.open_path(&main, OpenMode::Permanent, Some((2, 0)), window, cx);
            ws.split(Direction::Right, window, cx);
            let readme = project.path("README.md");
            ws.open_path(&readme, OpenMode::Preview, None, window, cx);
            ws.split(Direction::Down, window, cx);
            ws.toggle_dock(Dock::Bottom, window, cx);
            ws.set_dock_size(Dock::Left, 300., cx);
        })
    });
    cx.run_until_parked();
    let saved = cx.update(|_, cx| ws.read(cx).serialize_layout(cx));
    let file = |path: &str, line: u32, preview: bool| SerializedItem::File {
        path: path.into(),
        preview,
        line,
        column: 0,
    };
    let island = |tabs: Vec<SerializedItem>| {
        let active = tabs.len() - 1;
        SerializedMember::Pane(SerializedPane { tabs, active })
    };
    let split = |axis: &str, members: Vec<SerializedMember>| SerializedMember::Split {
        axis: axis.into(),
        flexes: vec![1.; members.len()],
        members,
    };
    // Each editor of a file has a caret of its own.
    let beside = vec![
        island(vec![
            file("src/main.rs", 0, false),
            file("README.md", 0, true),
        ]),
        island(vec![file("README.md", 0, false)]),
    ];
    let first = island(vec![file("src/main.rs", 2, false)]);
    let center = split("horizontal", vec![first, split("vertical", beside)]);
    assert_eq!(saved.center, center);
    assert_eq!((saved.left.size, saved.left.open), (300., true));
    assert!(saved.bottom.open && !saved.right.open);

    glint_base::persistence::save_layout(project.root(), &saved).expect("it is kept");
    let next_start = WorkspaceOptions {
        persist: true,
        ..common::options()
    };
    let (ws, cx) = common::window(Some(project.root()), next_start, cx);
    let again = cx.update(|_, cx| ws.read(cx).serialize_layout(cx));
    assert_eq!(again, saved);
}

#[gpui_kit::test]
fn dragging_the_left_gutter_resizes_the_panel(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    let width = |cx: &mut VisualTestContext| cx.update(|_, cx| ws.read(cx).dock(Dock::Left).size);
    let before = width(cx);
    cx.update(|window, cx| {
        window.render_frame(cx);
        let gutter = window.find("gutter-left").bounds().center();
        window.drag(gutter, point(gutter.x + px(80.), gutter.y), cx);
    });
    cx.run_until_parked();
    let after = width(cx);
    assert!((after - before - 80.).abs() < 2., "{before} → {after}");
}

/// A key rebound in keymap.json and a theme set in settings.json act at once.
#[gpui_kit::test]
fn keymap_and_settings_changes_apply_live(cx: &mut TestAppContext) {
    use glint_base::config::set_keymap_text;
    use glint_theme::Appearance;
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    let moved = r#"[
        { "key": "cmd+e", "command": "workbench.action.quickOpen" },
        { "key": "cmd+p", "command": "-workbench.action.quickOpen" }
    ]"#;
    cx.update(|_, cx| set_keymap_text(moved, cx));
    keys("cmd-p", cx);
    assert_eq!(popup_mode(&ws, cx), None, "⌘P was removed");
    keys("cmd-e", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::All));
    keys("escape", cx);
    let in_terminal = r#"[{ "key": "cmd+e", "command": "workbench.action.showCommands",
                            "when": "terminalFocus" }]"#;
    cx.update(|_, cx| set_keymap_text(in_terminal, cx));
    keys("cmd-e", cx);
    assert_eq!(popup_mode(&ws, cx), None, "not bound outside a terminal");

    for (text, appearance) in [
        (
            r#"{ "workbench.colorTheme": "Nova Emerald Light" }"#,
            Appearance::Light,
        ),
        ("{}", Appearance::Dark),
    ] {
        common::settings(text, cx);
        let shown = cx.update(|_, cx| glint_theme::theme(cx).appearance);
        assert_eq!(shown, appearance);
    }
}

/// ⌃1 … ⌃9 open the tab at that place in the island with the keyboard, ⌃0 its last one, ⌥⌘→ and
/// ⌥⌘← the next and the previous one round the ends. A number past the last tab changes nothing.
#[gpui_kit::test]
fn ctrl_digits_open_the_tab_at_that_place_in_the_focused_island(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    for file in ["src/main.rs", "src/lib.rs", "README.md"] {
        open_file(&ws, &project.path(file), cx);
    }
    // The title of the tab an island shows, which has the keyboard.
    let shown = |island: &Entity<Pane>, cx: &mut VisualTestContext| {
        assert!(has_keyboard(island, cx));
        cx.update(|_, cx| {
            let tab = island.read(cx).active_item().expect("a tab");
            tab.title(cx).to_string()
        })
    };
    let editor = active_pane(&ws, cx);
    for (key, title) in [
        ("ctrl-1", "main.rs"),
        ("ctrl-3", "README.md"),
        ("ctrl-2", "lib.rs"),
        ("ctrl-9", "lib.rs"),
        ("ctrl-0", "README.md"),
        ("alt-cmd-right", "main.rs"),
        ("alt-cmd-left", "README.md"),
        ("alt-cmd-left", "lib.rs"),
        ("alt-cmd-right", "README.md"),
    ] {
        keys(key, cx);
        assert_eq!(shown(&editor, cx), title, "{key}");
    }

    let left = dock_pane(&ws, Dock::Left, cx);
    for (key, title) in [
        ("shift-cmd-e", "Files"),
        ("ctrl-2", "Git"),
        ("ctrl-1", "Files"),
        ("alt-cmd-right", "Git"),
    ] {
        keys(key, cx);
        assert_eq!(shown(&left, cx), title, "{key}");
    }
    keys("escape", cx);
    assert_eq!(shown(&editor, cx), "README.md");

    // A tab that comes in front by itself (a dev server's, a file an agent opens) has not the
    // keyboard: the window has it, so its keys work and nothing is typed into that tab.
    editor.update(cx, |editor, cx| editor.activate(1, cx));
    cx.run_until_parked();
    typed("x", cx);
    keys("cmd-p", cx);
    assert_eq!(popup_mode(&ws, cx), Some(PopupMode::All));
    cx.update(|_, cx| {
        let lib = ws.read(cx).active_item(cx).expect("an editor's tab");
        assert_eq!(lib.title(cx), "lib.rs");
        assert!(!lib.is_dirty(cx), "nothing was typed");
    });
}

/// A project that configures ESLint gets ESLint, in a trusted folder: what it says about a file
/// shows in the editor and in Problems, typing sends it the unsaved text, and "Fix All" takes its
/// fixed text. A file it does not read has no linter.
#[cfg(unix)]
#[gpui_kit::test]
fn a_projects_linter_runs_on_its_files(cx: &mut TestAppContext) {
    use glint_tabs::items::tools::ProblemsItem;
    // It writes down what it was run with and its input, and answers one finding on the first
    // line or, asked to fix, the text upper-cased.
    const ESLINT: &str = r#"#!/bin/sh
echo "$@" >> eslint-args.txt
cat > eslint-stdin.txt
case "$*" in
  *--fix-dry-run*)
    printf '[{"messages":[],"output":"%s"}]' "$(tr a-z A-Z < eslint-stdin.txt | sed 's/$/\\n/' | tr -d '\n')"
    ;;
  *)
    echo '[{"messages":[{"ruleId":"no-unused-vars","severity":1,"message":"unused","line":1,"column":5,"endLine":1,"endColumn":6}]}]'
    exit 1
    ;;
esac
"#;
    cx.executor().allow_parking();
    let project = demo();
    project.write("eslint.config.js", "export default [];\n");
    project.write("src/app.js", "let a = 1\n");
    project.program("node_modules/.bin/eslint", ESLINT);
    let (ws, cx) = setup(cx, Some(project.root()));
    let app = project.path("src/app.js");
    let findings = |cx: &mut VisualTestContext| cx.update(|_, cx| ws.read(cx).lint_findings(&app));
    let ran = || std::fs::read_to_string(project.path("eslint-args.txt")).unwrap_or_default();

    // Not trusted: its linter does not run. Trusted, the open file is linted at once.
    cx.update(|_, cx| ws.update(cx, |ws, cx| ws.lint_unattended(cx)));
    open_file(&ws, &app, cx);
    assert!(findings(cx).is_empty() && ran().is_empty());
    cx.update(|_, cx| ws.update(cx, |ws, cx| ws.trust_workspace(cx)));
    until(cx, "ESLint's finding", |cx| !findings(cx).is_empty());
    let found = findings(cx);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].linter, glint_lint::Linter::Eslint);
    assert_eq!(found[0].code.as_deref(), Some("no-unused-vars"));
    let document = cx.update(|_, cx| ws.read(cx).document(&app).expect("open"));
    let shown = document.read_with(cx, |document, _| {
        let shown = document.diagnostics().iter();
        shown
            .map(|it| (it.range.clone(), it.message.to_string()))
            .collect::<Vec<_>>()
    });
    assert_eq!(shown, [(4..5, "unused eslint(no-unused-vars)".to_string())]);
    let linters = |file: &Path, cx: &mut VisualTestContext| {
        let status = cx.update(|_, cx| ws.update(cx, |ws, cx| ws.linters_of(file, cx)));
        status
            .iter()
            .map(|it| it.linter.name().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(linters(&app, cx), ["ESLint"]);
    assert!(ran().contains("--stdin --stdin-filename"));

    cx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_tool(ToolId::Problems, window, cx)));
    cx.run_until_parked();
    let rows = cx.update(|_, cx| {
        let problems = ws.read(cx).items_of::<ProblemsItem>(cx);
        problems[0].read(cx).tool().read(cx).visible_rows()
    });
    assert!(rows.iter().any(|row| row.contains("unused")), "{rows:?}");

    // Once typing pauses, ESLint reads the unsaved text.
    let edited = "let a = 1\nlet b = 2\n";
    document.update(cx, |document, cx| document.set_text(edited, cx));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(600));
    until(cx, "the unsaved text is read", |_| {
        std::fs::read_to_string(project.path("eslint-stdin.txt")).is_ok_and(|text| text == edited)
    });
    until(cx, "the run ends", |cx| {
        cx.update(|_, cx| !ws.read(cx).is_linting())
    });

    cx.update(|window, cx| ws.update(cx, |ws, cx| ws.fix_all(window, cx)));
    until(cx, "the fix", |cx| {
        document.read_with(cx, |document, _| {
            *document.text() == "LET A = 1\nLET B = 2\n"
        })
    });
    assert!(ran().contains("--fix-dry-run"));

    let readme = project.path("README.md");
    open_file(&ws, &readme, cx);
    assert!(linters(&readme, cx).is_empty());
}

/// ⌘P with nothing typed lists eight recent files; once an action is recent too, fewer, so that
/// the actions are among the ten rows seen without scrolling. Go to still lists eight. A file
/// deleted outside Glint is left out.
#[gpui_kit::test]
fn the_recent_files_leave_room_for_the_recent_actions(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    let recent = |names: &[usize]| {
        let files = names.iter().map(|n| format!("src/recent_{n}.rs"));
        std::iter::once("RECENT".to_string())
            .chain(files)
            .collect::<Vec<_>>()
    };
    for n in 0..9 {
        project.write(&format!("src/recent_{n}.rs"), "");
        open_file(&ws, &project.path(&format!("src/recent_{n}.rs")), cx);
    }
    let eight = recent(&[8, 7, 6, 5, 4, 3, 2, 1]);
    assert_eq!(ask(PopupMode::All, "", &ws, cx)[..9], eight);

    common::run("workbench.action.toggleSidebarVisibility", &ws, cx);
    let all = ask(PopupMode::All, "", &ws, cx);
    assert_eq!(all[..6], recent(&[8, 7, 6, 5, 4]));
    assert_eq!(
        (all[6].as_str(), all.len()),
        ("RECENT ACTIONS", 8),
        "{all:?}"
    );
    assert_eq!(ask(PopupMode::GoTo, "", &ws, cx)[..9], eight);

    std::fs::remove_file(project.path("src/recent_6.rs")).expect("the file is deleted");
    let all = ask(PopupMode::All, "", &ws, cx);
    assert_eq!(all[..6], recent(&[8, 7, 5, 4, 3]));
}

/// Tabs of the same name say as much of their folders as it takes to tell them apart.
#[gpui_kit::test]
fn tabs_with_the_same_name_show_their_folder(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    for file in [
        "crates/a/src/lib.rs",
        "crates/b/src/lib.rs",
        "x/mod.rs",
        "y/mod.rs",
        "src/main.rs",
    ] {
        project.write(file, "\n");
        open_file(&ws, &project.path(file), cx);
    }
    let island = active_pane(&ws, cx);
    let details = island.read_with(cx, |island, cx| {
        glint_app::workspace::pane::tab_details(island.tabs(), cx)
    });
    let shown = details.iter().map(|it| it.as_deref()).collect::<Vec<_>>();
    let folders = [Some("a/src"), Some("b/src"), Some("x"), Some("y"), None];
    assert_eq!(shown, folders);
}

/// Tabs that do not fit an island's strip are listed by a button beside it. They fade out at the
/// side where they are hidden, and the tab in front never does, also in a strip that the button
/// itself makes too narrow.
#[gpui_kit::test]
fn tabs_past_the_strip_are_listed_and_the_shown_one_is_clear(cx: &mut TestAppContext) {
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    // The editor's strip alone: the left panel's tabs may scroll too.
    keys("cmd-b", cx);
    let open = |tabs: std::ops::Range<usize>, cx: &mut VisualTestContext| {
        for n in tabs {
            let file = format!("src/a_rather_long_module_name_{n:02}.rs");
            project.write(&file, "\n");
            open_file(&ws, &project.path(&file), cx);
        }
    };
    // Whether the button is there, and a fade on the left and on the right.
    let strip = |width: f32, cx: &mut VisualTestContext| {
        cx.simulate_resize(size(px(width), px(700.)));
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            });
        }
        ["pane-hidden-tabs", "pane-fade-left", "pane-fade-right"]
            .map(|part| cx.debug_bounds(part).is_some())
    };
    open(0..3, cx);
    assert_eq!(strip(1400., cx), [false; 3]);
    // The widest window that is too narrow for them, however much they shrink.
    let (mut fits, mut narrow) = (1400., 300.);
    while fits - narrow > 1. {
        let width = (fits + narrow) / 2.;
        strip(1400., cx);
        if strip(width, cx) == [false; 3] {
            fits = width;
        } else {
            narrow = width;
        }
    }
    let past_the_left = [true, true, false];
    for by in [0., 5., 10., 20., 30., 60., 100.] {
        strip(1400., cx);
        assert_eq!(strip(narrow - by, cx), past_the_left, "{by} px narrower");
    }
    open(3..30, cx);
    assert_eq!(strip(1400., cx), past_the_left);
}

/// Color Theme…, Base Color… and Theme Style… show each row on the window as the selection comes to
/// it: Esc puts back what there was, and ↵ keeps it. The theme, the grays and the style are apart:
/// a change of one leaves the others, and so does the switch between light and dark.
#[gpui_kit::test]
fn themes_base_colors_and_styles_are_shown_as_they_are_picked(cx: &mut TestAppContext) {
    use glint_extensions_ui::themes::{base_color, style};
    use glint_theme::{AccentColor, Appearance, BaseColor, Style};
    const THEME: &str = "workbench.action.selectTheme";
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    // The theme on the window, its canvas, its style and the corners of a panel.
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let theme = glint_theme::theme(cx);
            let (name, corner) = (theme.name.to_string(), f32::from(theme.radius.panel));
            (name, theme.surface.canvas, theme.style, corner)
        })
    };
    let theme = |cx: &mut VisualTestContext| shown(cx).0;
    let look = |cx: &mut VisualTestContext| (shown(cx).2, shown(cx).3);
    let kept = |cx: &mut VisualTestContext| {
        let settings = cx.update(|_, cx| glint_base::config::settings(cx));
        let theme = settings.workbench.color_theme.clone();
        (theme, base_color(&settings), style(&settings))
    };
    // How many rows the picker has, if one is open.
    let rows = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let picker = ws.read(cx).theme_picker();
            picker.map(|picker| picker.read(cx).delegate.row_labels().len())
        })
    };
    let nova = |theme: &str| (theme.to_string(), BaseColor::Neutral, Style::Nova);
    let gray = |shade: usize| glint_theme::hex(BaseColor::Zinc.shades()[shade]);

    // The theme in use is selected: ↓ is the next one.
    common::run(THEME, &ws, cx);
    keys("down", cx);
    assert_eq!(theme(cx), "Nova Fuchsia Dark");
    assert_eq!(kept(cx), nova("Nova Emerald Dark"));
    keys("escape", cx);
    assert_eq!((rows(cx), theme(cx).as_str()), (None, "Nova Emerald Dark"));
    common::run(THEME, &ws, cx);
    typed("blue dark", cx);
    assert_eq!(theme(cx), "Nova Blue Dark");
    keys("enter", cx);
    assert_eq!((rows(cx), kept(cx)), (None, nova("Nova Blue Dark")));
    let accent = cx.update(|_, cx| glint_theme::theme(cx).accent.primary);
    assert_eq!(accent, AccentColor::Blue.swatch(Appearance::Dark));

    common::run("glint.theme.selectBaseColor", &ws, cx);
    typed("zinc", cx);
    keys("enter", cx);
    assert_eq!(kept(cx).1, BaseColor::Zinc);
    assert_eq!(shown(cx).1, gray(10));
    // The list of themes leads to the grays too, and Backspace back.
    common::run(THEME, &ws, cx);
    let themes = rows(cx);
    typed("base color", cx);
    keys("enter", cx);
    assert_eq!(rows(cx), Some(5));
    keys("backspace", cx);
    assert_eq!(rows(cx), themes);
    keys("escape", cx);

    common::run("glint.theme.selectStyle", &ws, cx);
    typed("lyra", cx);
    assert_eq!(look(cx), (Style::Lyra, 0.));
    keys("escape", cx);
    assert_eq!(look(cx), (Style::Nova, 14.));
    common::run("glint.theme.selectStyle", &ws, cx);
    typed("mira", cx);
    keys("enter", cx);
    let mira = ("Nova Blue Dark".to_string(), BaseColor::Zinc, Style::Mira);
    assert_eq!(kept(cx), mira);

    common::run(THEME, &ws, cx);
    typed("rose light", cx);
    keys("enter", cx);
    let light = ("Nova Rose Light".to_string(), gray(1), Style::Mira, 10.);
    assert_eq!(shown(cx), light);
    // The same accent on the same grays. The tests keep no settings file: it is switched in memory.
    common::run("workbench.action.toggleLightDarkThemes", &ws, cx);
    let (theme, canvas, ..) = shown(cx);
    assert_eq!((theme.as_str(), canvas), ("Nova Rose Dark", gray(10)));
}

/// A terminal runs the shell that is picked for it: in the Tools list, which a command opens at the
/// shells, or in the menu beside an island's +, for that island. Its tab is named by the shell, and
/// it comes back with it. The shell of a plain new terminal is picked in the same places, and is
/// the first of the list from then on.
#[cfg(unix)]
#[gpui_kit::test]
fn terminals_open_with_a_chosen_shell(cx: &mut TestAppContext) {
    use glint_base::item::TabItem as _;
    use glint_base::persistence::SerializedItem;
    use glint_tabs::items::terminal::spawn_options;
    // The shells run on threads of their own.
    cx.executor().allow_parking();
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    // Profiles are read under this machine's keys (`.osx`, `.linux`).
    let machine = glint_platform::Platform::native();
    let profiles = serde_json::json!({
        "plain sh": { "path": ["/nowhere/sh", "/bin/sh"], "args": [] },
        "second sh": { "path": "/bin/sh", "args": ["-l"] }
    });
    let key = format!("terminal.integrated.profiles.{}", machine.settings_suffix());
    cx.update(|_, cx| glint_base::config::write_user_setting(&key, profiles, cx))
        .expect("the setting");
    let bottom = dock_pane(&ws, Dock::Bottom, cx);
    // The terminals of the bottom panel by the shell they were picked for.
    let shells = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let terminals = ws.read(cx).items_of::<TerminalTool>(cx).into_iter();
            let here = terminals.filter(|it| bottom.read(cx).index_of(it.entity_id()).is_some());
            here.filter_map(|it| it.read(cx).profile().map(str::to_string))
                .collect::<Vec<_>>()
        })
    };

    common::run("workbench.action.terminal.newWithProfile", &ws, cx);
    let rows = popup_rows(&ws, cx);
    for name in ["Terminal: plain sh", "Terminal: second sh"] {
        assert!(lists(&rows, name), "{rows:?}");
    }
    typed("plain", cx);
    keys("enter", cx);
    assert_eq!(shells(cx), ["plain sh"]);
    cx.update(|_, cx| {
        let terminals = ws.read(cx).items_of::<TerminalTool>(cx);
        let picked = terminals.iter().find(|it| it.read(cx).profile().is_some());
        let picked = picked.expect("the new terminal").read(cx);
        assert_eq!(picked.tab_title(cx), "plain sh");
        let saved = SerializedItem::Tool {
            tool: "terminal".into(),
            state: Some(serde_json::json!({ "profile": "plain sh" })),
        };
        assert_eq!(picked.serialize(cx), Some(saved));
    });

    // The menu is only where a terminal is.
    let menus = cx.update(|window, cx| {
        window.render_frame(cx);
        window.find_all("pane-add-terminal").len()
    });
    assert_eq!(menus, 1);
    click_in(&bottom, "pane-add-terminal", cx);
    common::choose("second sh", cx);
    assert_eq!(shells(cx), ["plain sh", "second sh"]);

    // A shell that is gone from the settings opens nothing.
    cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.new_terminal_with_profile("no such", window, cx)
        })
    });
    assert_eq!(common::said(&ws, cx)[0], "Cannot open the terminal");
    assert_eq!(shells(cx).len(), 2);

    common::run("workbench.action.terminal.selectDefaultShell", &ws, cx);
    let rows = popup_rows(&ws, cx);
    assert!(lists(&rows, "DEFAULT TERMINAL"), "{rows:?}");
    typed("second", cx);
    keys("enter", cx);
    let settings = cx.update(|_, cx| glint_base::config::settings(cx));
    assert_eq!(
        settings.terminal.default_profile(machine),
        Some("second sh")
    );
    let plain = spawn_options(None, &settings).shell.expect("a shell");
    assert_eq!(plain.program, "/bin/sh");
    assert_eq!(plain.args, ["-l"]);

    // Only shells, but for what the other tabs have for the same text.
    let rows = ask(PopupMode::Tools, "Terminal: ", &ws, cx);
    assert_eq!(rows[..2], ["NEW", "Terminal: second sh"], "{rows:?}");
    let own = rows.iter().position(|row| row == "IN OTHER TABS");
    let own = &rows[1..own.unwrap_or(rows.len())];
    assert!(
        own.iter().all(|row| row.starts_with("Terminal: ")),
        "{own:?}"
    );
    keys("enter", cx);
    assert_eq!(shells(cx), ["plain sh", "second sh", "second sh"]);
    ask(PopupMode::Tools, "Terminal: ", &ws, cx);
    keys("cmd-a backspace", cx);
    let rows = popup_rows(&ws, cx);
    assert!(
        lists(&rows, "ACTIVE") && lists(&rows, "Problems"),
        "{rows:?}"
    );
    keys("escape", cx);

    // They work in the project's folder, and a plain new one does, which runs a shell from here on.
    cx.update(|_, cx| {
        let mut tools = glint_tabs::items::default_tools();
        tools.retain(|tool| tool.id == ToolId::Terminal);
        glint_base::tools::register(tools.remove(0), cx);
    });
    common::run("workbench.action.terminal.new", &ws, cx);
    let folders: Vec<_> = cx.update(|_, cx| {
        let terminals = ws.read(cx).items_of::<TerminalTool>(cx).into_iter();
        terminals
            .map(|it| it.read(cx).cwd().map(Path::to_path_buf))
            .collect()
    });
    let folders: Vec<_> = folders.into_iter().flatten().collect();
    assert_eq!(folders, [(); 4].map(|()| project.root().to_path_buf()));
}

/// An empty editor island has a row for ⌘P, ⇧⌘P and ⇧⌘F, with the keys that the keymap has for
/// them now. A click opens the popup there: Esc gives the keyboard to that island, wherever it was
/// (docs/DESIGN.md, "Empty states"), and a file picked opens in it.
#[gpui_kit::test]
fn the_empty_islands_rows_run_their_commands_there(cx: &mut TestAppContext) {
    const FILE: &str = "workbench.action.quickOpen";
    const COMMANDS: &str = "workbench.action.showCommands";
    const FIND: &str = "workbench.action.findInFiles";
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    wait_index(&ws, cx);
    let island = active_pane(&ws, cx);
    // The keyboard is in the text of the popup, which is on this tab.
    let asks = |mode: PopupMode, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let popup = ws.read(cx).popup().expect("the popup").read(cx);
            assert_eq!(popup.delegate.mode(), mode);
            assert!(popup.focus_handle(cx).is_focused(window));
        })
    };
    // The keys a row shows. The tests run with the Mac's keymap.
    let row_keys = |command: &'static str, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.find(command).description().map(str::to_string)
        })
    };
    let shown = |keys: &str| Some(glint_ui::format_keystroke(keys, glint_ui::KeyStyle::Mac));
    let rebind = |text: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| glint_base::config::set_keymap_text(text, cx));
        cx.run_until_parked();
    };
    for (command, chord, mode) in [
        (FILE, "cmd-p", PopupMode::All),
        (COMMANDS, "shift-cmd-p", PopupMode::Actions),
        (FIND, "shift-cmd-f", PopupMode::Search),
    ] {
        assert_eq!(row_keys(command, cx), shown(chord));
        // Files has the keyboard.
        keys("shift-cmd-e", cx);
        click_in(&island, command, cx);
        asks(mode, cx);
        keys("escape", cx);
        assert_eq!(popup_mode(&ws, cx), None, "{command}, Esc");
        let back = cx.update(|window, cx| {
            island
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        });
        assert!(back, "{command}, Esc");
    }
    // Nothing has the keyboard, so the command starts at the window.
    cx.update(|window, cx| {
        window.blur(cx);
        assert!(window.focused(cx).is_none());
        ws.update(cx, |ws, cx| ws.run_workspace_command(FIND, window, cx));
    });
    cx.run_until_parked();
    asks(PopupMode::Search, cx);
    keys("escape", cx);

    let moved = r#"[{ "key": "alt+cmd+o", "command": "workbench.action.quickOpen" },
                    { "key": "cmd+p", "command": "-workbench.action.quickOpen" }]"#;
    rebind(moved, cx);
    assert_eq!(row_keys(FILE, cx), shown("alt-cmd-o"));
    let gone = r#"[{ "key": "cmd+p", "command": "-workbench.action.quickOpen" }]"#;
    rebind(gone, cx);
    assert_eq!(row_keys(FILE, cx), None);

    // The island beside it has a file and the keyboard.
    cx.update(|window, cx| ws.update(cx, |ws, cx| ws.split(Direction::Right, window, cx)));
    open_file(&ws, &project.path("src/main.rs"), cx);
    let beside = active_pane(&ws, cx);
    click_in(&island, FILE, cx);
    asks(PopupMode::All, cx);
    typed("util.rs", cx);
    keys("enter", cx);
    assert_eq!(titles(&island, cx), ["util.rs"]);
    assert_eq!(titles(&beside, cx), ["main.rs"]);
}

/// ⌥Z wraps the lines of every editor, and again no more. Markdown wraps by itself
/// (`"[markdown]": { "editor.wordWrap": "on" }`).
#[gpui_kit::test]
fn alt_z_toggles_word_wrap(cx: &mut TestAppContext) {
    use glint_editor::SoftWrap;
    let project = demo();
    let (ws, cx) = setup(cx, Some(project.root()));
    let wrap = |cx: &mut VisualTestContext| {
        let editor = common::active_text(&ws, cx);
        editor.read_with(cx, |editor, _| editor.options().soft_wrap)
    };
    open_file(&ws, &project.path("README.md"), cx);
    assert_eq!(wrap(cx), SoftWrap::Viewport);
    open_file(&ws, &project.path("src/main.rs"), cx);
    for expected in [SoftWrap::Off, SoftWrap::Viewport, SoftWrap::Off] {
        assert_eq!(wrap(cx), expected);
        keys("alt-z", cx);
    }
}

/// A folder has one window however it is asked for: twice before its window is there, for a window
/// opens on a later turn of the event loop, again under another spelling, or from another window's
/// list of recent folders, which brings it to the front.
#[gpui_kit::test]
fn a_folder_has_one_window(cx: &mut TestAppContext) {
    use glint_app::app::open_window;
    use glint_ui::testing::finish;
    let (a, b) = (demo(), demo());
    let (_welcome, cx) = setup(cx, None);
    let windows = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.windows().len());
    let before = windows(cx);
    let asked = [a.root().to_path_buf(), a.path("src/..")]
        .map(|root| cx.update(|_, cx| open_window(Some(root), cx)));
    let [first, again] = asked.map(|asked| finish(cx, asked).expect("A's window").0);
    assert_eq!(first, again);
    assert_eq!(windows(cx), before + 1);
    let asked = cx.update(|_, cx| open_window(Some(a.path("src/..")), cx));
    assert_eq!(finish(cx, asked).expect("A's window").0, first);
    assert_eq!(windows(cx), before + 1);

    let asked = cx.update(|_, cx| open_window(Some(b.root().to_path_buf()), cx));
    let (window, _) = finish(cx, asked).expect("B's window");
    assert_eq!(windows(cx), before + 2);
    let (window, workspace) = cx
        .update(|_, cx| glint_app::app::window_with_root(b.root(), None, cx))
        .filter(|(found, _)| *found == window)
        .expect("B's window");
    cx.update(|_, cx| {
        let opened = window.update(cx, |_, window, cx| {
            let opened = workspace.update(cx, |ws, cx| {
                ws.open_workspace(a.root().to_path_buf(), window, cx)
            });
            opened.expect("B's workspace")
        });
        opened.expect("B's window")
    });
    cx.run_until_parked();
    assert_eq!(windows(cx), before + 2);
    assert_eq!(cx.update(|_, cx| cx.active_window()), Some(first));
}

// ----- Glint's own extensions -----

mod glint_extensions_019 {
    use super::*;
    use glint_app::workspace::extension_commands::{
        DISABLE_COMMAND, ENABLE_COMMAND, INSTALL_FROM_LOCATION_COMMAND, NODE_GUIDE_COMMAND,
        RETRY_COMMAND, UNINSTALL_COMMAND,
    };
    use glint_base::extensions::{self, ExtensionSources};
    use glint_extensions::glint::System;
    use glint_extensions::glint::stand_in::GlintStandIn;
    use glint_extensions::store::{NoKey, Store};
    use glint_extensions::tools::stand_in::Checksum;
    use glint_lsp::fake::{FakeLauncher, FakeOptions};
    use std::sync::Arc;

    /// This machine, as an extension's download names it.
    fn this_system() -> System {
        System::native().expect("a system Glint has builds for")
    }

    /// A folder of this test's own, empty.
    fn fresh(name: &str) -> PathBuf {
        // Not `glint-app-test-…`: that is where `Project` writes its files.
        let dir = glint_platform::temp::run_dir(&format!("glint-app-extensions-019-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::canonicalize(&dir).expect("canonical")
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    /// 2.5 MB that do not compress: a download big enough to show its
    /// progress in megabytes.
    fn program_bytes() -> Vec<u8> {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        (0..2_500_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect()
    }

    /// The program of the download `{id}-ls` in its package.
    fn program_file(id: &str, node: bool) -> String {
        if node {
            "server.js".into()
        } else if cfg!(windows) {
            format!("bin/{id}-ls.exe")
        } else {
            format!("bin/{id}-ls")
        }
    }

    /// Publishes the npm package of `id`'s download for this system on
    /// `registry`; returns the integrity to pin (another's for
    /// [`Checksum::Wrong`]).
    fn publish(registry: &GlintStandIn, id: &str, node: bool, checksum: Checksum) -> String {
        let system = this_system();
        let package = format!("glint-test-{id}-{}-{}", system.npm_os(), system.npm_cpu());
        let bytes = program_bytes();
        registry
            .publish_npm(
                &package,
                "1.2.0",
                &[(&program_file(id, node), &bytes)],
                checksum,
            )
            .expect("published")
    }

    /// A Glint extension `id` called `name` in `dir`, with a language server
    /// for `language`. `pins` are its download's systems and integrities
    /// (none: the server has no download); `contributes` adds to its
    /// `contributes`.
    fn extension(
        dir: &Path,
        id: &str,
        name: &str,
        language: &str,
        pins: &[(String, String)],
        node: bool,
        contributes: &str,
    ) -> PathBuf {
        let folder = dir.join(id);
        let download = if pins.is_empty() {
            String::new()
        } else {
            format!(r#", "download": {{ "from": "{id}-ls", "args": ["--stdio"] }}"#)
        };
        let downloads = if pins.is_empty() {
            String::new()
        } else {
            let integrity: Vec<String> = pins
                .iter()
                .map(|(system, value)| format!(r#""{system}": "{value}""#))
                .collect();
            format!(
                r#", "downloads": {{ "{id}-ls": {{ "npm": "glint-test-{id}-{{npm-os}}-{{npm-cpu}}",
                    "version": "1.2.0", "program": "{}"{}, "integrity": {{ {} }} }} }}"#,
                program_file(id, node).trim_end_matches(".exe"),
                if node { r#", "runsWith": "node""# } else { "" },
                integrity.join(", ")
            )
        };
        write(
            &folder.join("glint-extension.json"),
            &format!(
                r#"{{ "id": "{id}", "name": "{name}", "version": "0.1.0", "publisher": "me",
                     "description": "{name} for the tests.", "license": "MIT",
                     "repository": "https://example.com/{id}", "glint": ">=0.5.0",
                     "contributes": {{
                       "languageServers": [{{ "id": "{id}-ls", "name": "{name}",
                         "languages": ["{language}"],
                         "programs": [{{ "path": "tools/{id}-ls" }}]{download} }}]{contributes}
                     }}{downloads} }}"#
            ),
        );
        folder
    }

    /// Links `folders` into the extensions folder `root`, in this order.
    fn link(root: &Path, folders: &[&Path]) {
        for folder in folders {
            glint_extensions::glint::link_folder(folder, root, &extensions::host())
                .unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
        }
    }

    /// A workspace on `project` with Glint's extensions in `root`, their
    /// downloads from `registry`, servers started by `launcher`.
    fn extensions_setup<'a>(
        cx: &'a mut TestAppContext,
        project: &Project,
        root: &Path,
        registry: Option<&GlintStandIn>,
        launcher: Arc<FakeLauncher>,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.executor().allow_parking();
        let (workspace, cx) = setup(cx, Some(project.root()));
        let sources = registry.map(GlintStandIn::sources);
        let root = root.to_path_buf();
        cx.update(|_, cx| {
            if let Some(sources) = sources {
                cx.set_global(ExtensionSources(sources));
            }
            // A store without a key is never asked: these tests are not about it.
            let store = Store {
                key: Err(NoKey::Missing),
                ..Store::glint()
            };
            glint_extensions_ui::extensions_store::use_store(store, cx);
            extensions::set_glint_extensions_dir(root, cx);
        });
        let launcher: Arc<dyn glint_lsp::Launcher> = launcher;
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_unattended(Some(launcher), cx)));
        cx.run_until_parked();
        (workspace, cx)
    }

    /// A launcher that looks for the programs as Glint does (with an empty
    /// `PATH`) and starts the stand-in server in their place.
    fn searching_launcher() -> Arc<FakeLauncher> {
        let mut launcher = FakeLauncher::new(FakeOptions::default());
        launcher.search_path = Some(std::ffi::OsString::new());
        Arc::new(launcher)
    }

    fn open(workspace: &Entity<Workspace>, path: &Path, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_path(path, OpenMode::Permanent, None, window, cx);
            })
        });
        cx.run_until_parked();
    }

    fn trust(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.trust_workspace(cx)));
        cx.run_until_parked();
    }

    /// The ⚡ tooltip's line for the active file.
    fn server_line(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.language_server_line(cx)))
    }

    /// A notification: its title, message, and its button's command and
    /// argument.
    type Said = (String, String, Option<(String, Option<String>)>);

    /// What the notifications said.
    fn said(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Said> {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .notifications()
                .entries()
                .iter()
                .map(|entry| {
                    let n = &entry.notification;
                    (
                        n.title.to_string(),
                        n.message
                            .as_ref()
                            .map(|m| m.to_string())
                            .unwrap_or_default(),
                        n.action.as_ref().map(|a| {
                            (
                                a.command.to_string(),
                                a.argument.as_ref().map(|arg| arg.to_string()),
                            )
                        }),
                    )
                })
                .collect()
        })
    }

    /// What was said of the servers that could not start, the newest first.
    fn failures(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Said> {
        let mut said = said(workspace, cx);
        said.retain(|(title, ..)| title.ends_with("could not start"));
        said
    }

    fn command(
        workspace: &Entity<Workspace>,
        command: &str,
        id: Option<&str>,
        scope: Option<&str>,
        cx: &mut VisualTestContext,
    ) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                assert!(ws.run_extension_command(command, id, scope, window, cx));
            })
        });
        cx.run_until_parked();
    }

    /// Nothing downloads or starts in an untrusted folder, with `glint.smartMode` off or with
    /// `glint.lsp.enabled` off, and the ⚡ tooltip says which it is. Then the server's program
    /// downloads with its progress in the title bar, and the server gets every open file of its
    /// languages; the tooltip names the program and where it comes from. A program of the project's
    /// own comes first.
    #[gpui_kit::test]
    fn an_extensions_server_waits_for_trust_then_downloads_and_runs(cx: &mut TestAppContext) {
        let project = demo();
        let a = project.path("notes/a.md");
        let b = project.path("notes/b.md");
        write(&a, "# A\n");
        write(&b, "# B\n");
        let registry = GlintStandIn::start().expect("stand-in");
        let integrity = publish(&registry, "notes", false, Checksum::Right);
        let dir = fresh("download");
        let folder = extension(
            &dir.join("src"),
            "notes",
            "Notes",
            "markdown",
            &[(this_system().name().to_string(), integrity)],
            false,
            "",
        );
        let root = dir.join("extensions");
        link(&root, &[&folder]);
        let launcher = searching_launcher();
        let (workspace, cx) =
            extensions_setup(cx, &project, &root, Some(&registry), launcher.clone());
        let set = |key: &str, on: bool, cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                glint_base::config::write_user_setting(key, serde_json::json!(on), cx)
                    .expect("setting");
            });
        };
        let says = |line: &str, cx: &mut VisualTestContext| {
            until(cx, line, |cx| {
                server_line(&workspace, cx).as_deref() == Some(line)
            });
        };
        open(&workspace, &a, cx);
        open(&workspace, &b, cx);
        says("Notes · waits for Trust Folder", cx);
        set("glint.smartMode", false, cx);
        trust(&workspace, cx);
        says("Notes · Off (glint.smartMode)", cx);
        set("glint.lsp.enabled", false, cx);
        set("glint.smartMode", true, cx);
        says("Notes · Off (glint.lsp.enabled)", cx);
        // A pause in which nothing may happen (no download, no start), which a busy
        // machine only makes easier to pass; what must happen is waited for.
        for _ in 0..5 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(registry.requests().is_empty(), "nothing downloaded");
        assert!(launcher.started().is_empty());

        // On. Held half-way: the title bar says how far the download is.
        registry.hold_downloads();
        set("glint.lsp.enabled", true, cx);
        until(cx, "the download's progress in the title bar", |cx| {
            cx.update(|_, cx| workspace.read(cx).lsp_activity())
                .is_some_and(|text| {
                    text.starts_with("Notes · Downloading ")
                        && text.ends_with(" of 2.5 MB")
                        && !text.starts_with("Notes · Downloading 0.0 ")
                })
        });
        assert!(
            server_line(&workspace, cx).is_some_and(|line| line.contains("Downloading")),
            "{:?}",
            server_line(&workspace, cx)
        );
        assert!(launcher.started().is_empty(), "it waits for its download");
        registry.release();
        says("Notes · notes-ls 1.2.0 (Notes extension) · Running", cx);
        let started = launcher.started();
        assert_eq!(started.len(), 1);
        until(cx, "both open files reach it", |_| {
            started[0].text(&a).is_some() && started[0].text(&b).is_some()
        });
        let located = launcher.located();
        let downloads = root.join("notes/folder-downloads/notes-ls/1.2.0");
        assert!(
            located[0].program.starts_with(&downloads),
            "{}",
            located[0].program.display()
        );
        assert_eq!(located[0].args, ["--stdio"]);
        assert_eq!(cx.update(|_, cx| workspace.read(cx).lsp_activity()), None);
        assert_eq!(failures(&workspace, cx), []);

        let own = project.path(if cfg!(windows) {
            "tools/notes-ls.exe"
        } else {
            "tools/notes-ls"
        });
        write(&own, "#!/bin/sh\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_restart(cx)));
        says("Notes · notes-ls (project) · Running", cx);
    }

    /// A failed download (Try Again downloads again), a checksum that does not match, a system with
    /// no build and a missing Node.js are each said once.
    #[gpui_kit::test]
    fn server_download_failures_are_said_once(cx: &mut TestAppContext) {
        let project = demo();
        let registry = GlintStandIn::start().expect("stand-in");
        let here = this_system().name();
        let elsewhere = System::ALL
            .into_iter()
            .find(|system| *system != this_system())
            .expect("another system")
            .name();
        let dir = fresh("failures");
        let root = dir.join("extensions");
        for (id, name, language, checksum, system, node) in [
            ("notes", "Notes", "markdown", Checksum::Right, here, false),
            ("yams", "Yams", "yaml", Checksum::Wrong, here, false),
            ("toms", "Toms", "toml", Checksum::Right, elsewhere, false),
            ("jays", "Jays", "json", Checksum::Right, here, true),
        ] {
            let pin = (system.to_string(), publish(&registry, id, node, checksum));
            let folder = extension(&dir.join("src"), id, name, language, &[pin], node, "");
            link(&root, &[&folder]);
        }
        let launcher = searching_launcher();
        let (workspace, cx) =
            extensions_setup(cx, &project, &root, Some(&registry), launcher.clone());
        trust(&workspace, cx);

        let no_build = format!("Toms has no build for this system ({here}).");
        let mut want: Vec<Said> = Vec::new();
        for (files, title, message, button) in [
            (
                ["a.md", "b.md"],
                "Notes could not start",
                "Could not download Notes 1.2.0 from 127.0.0.1: answered 503.",
                Some((RETRY_COMMAND, Some("notes"))),
            ),
            (
                ["a.yaml", "b.yaml"],
                "Yams could not start",
                "The download of Yams 1.2.0 did not match its published checksum and was deleted.",
                Some((RETRY_COMMAND, Some("yams"))),
            ),
            (
                ["a.toml", "b.toml"],
                "Toms could not start",
                &no_build,
                None,
            ),
            (
                ["a.json", "b.json"],
                "Jays could not start",
                "Jays needs Node.js.",
                Some((NODE_GUIDE_COMMAND, None)),
            ),
        ] {
            // The source does not answer for the first.
            registry.set_offline(title.starts_with("Notes"));
            let button = button.map(|(command, id)| (command.to_string(), id.map(String::from)));
            want.insert(0, (title.into(), message.into(), button));
            for file in files {
                write(&project.path(file), "x\n");
                open(&workspace, &project.path(file), cx);
                until(cx, title, |cx| failures(&workspace, cx).len() >= want.len());
                assert_eq!(failures(&workspace, cx), want, "{file}");
            }
        }
        assert!(
            !root.join("yams/folder-downloads/yams-ls/1.2.0").exists(),
            "the mismatched download was deleted"
        );
        assert!(launcher.started().is_empty());
        // Try Again: the source answers now, and Notes starts.
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.run_notification_action(RETRY_COMMAND, Some("notes"), window, cx)
            })
        });
        until(cx, "Notes starts after Try Again", |_| {
            launcher.started().len() == 1
        });
        assert_eq!(failures(&workspace, cx), want, "nothing more was said");
    }

    /// A theme, an icon theme and snippets in a Glint extension.
    const THEMED: &str = r#", "themes": [{ "label": "Dusk", "uiTheme": "vs-dark", "path": "themes/dusk.json" }],
        "iconThemes": [{ "id": "dusk-icons", "label": "Dusk Icons", "path": "icons/theme.json" }],
        "snippets": [{ "language": "rust", "path": "snippets/rust.json" }]"#;

    fn themed(
        dir: &Path,
        id: &str,
        name: &str,
        language: &str,
        pins: &[(String, String)],
    ) -> PathBuf {
        let folder = extension(
            dir,
            id,
            name,
            language,
            pins,
            false,
            &THEMED.replace("Dusk", name),
        );
        write(
            &folder.join("themes/dusk.json"),
            r##"{ "colors": { "editor.background": "#141018" } }"##,
        );
        write(
            &folder.join("icons/theme.json"),
            r#"{ "iconDefinitions": { "f": { "iconPath": "./f.svg" } }, "file": "f" }"#,
        );
        write(
            &folder.join("snippets/rust.json"),
            &format!(r#"{{ "{name} hello": {{ "prefix": "hello", "body": "hello()" }} }}"#),
        );
        folder
    }

    fn theme_labels(cx: &mut VisualTestContext) -> Vec<(String, String)> {
        cx.update(|_, cx| {
            extensions::rescan(cx);
            extensions::color_themes(cx)
                .into_iter()
                .map(|theme| (theme.label, theme.extension.to_string()))
                .collect()
        })
    }

    fn snippet_names(cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| {
            glint_editor::snippets_for("rust", cx)
                .iter()
                .map(|snippet| snippet.name.clone())
                .collect()
        })
    }

    /// Install Extension from Location… installs a folder and starts its server, says the first
    /// error of a wrong one with its line and column, and running it again reads the folder again
    /// and restarts its servers; Uninstall Extension with and without an id.
    #[gpui_kit::test]
    fn install_from_location_and_uninstall(cx: &mut TestAppContext) {
        let project = demo();
        let a = project.path("a.md");
        write(&a, "# A\n");
        let dir = fresh("location");
        let folder = extension(
            &dir.join("src"),
            "notes",
            "Notes",
            "markdown",
            &[],
            false,
            "",
        );
        let wrong = dir.join("src").join("wrong");
        write(
            &wrong.join("glint-extension.json"),
            "{\n  \"glint\": \">=0.5.0\",\n  \"languageServer\": []\n}\n",
        );
        let root = dir.join("extensions");
        let launcher = Arc::new(FakeLauncher::new(FakeOptions::default()));
        let (workspace, cx) = extensions_setup(cx, &project, &root, None, launcher.clone());
        trust(&workspace, cx);
        open(&workspace, &a, cx);
        assert!(launcher.started().is_empty(), "no server for Markdown yet");
        let install = |folder: &Path, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                workspace.update(cx, |ws, cx| {
                    ws.run_command(INSTALL_FROM_LOCATION_COMMAND, window, cx)
                })
            });
            cx.run_until_parked();
            assert!(cx.did_prompt_for_paths(), "it asks for a folder");
            let folder = folder.to_path_buf();
            cx.simulate_path_prompt_response(move |options| {
                assert!(options.directories && !options.files);
                Some(vec![folder])
            });
            cx.run_until_parked();
        };
        install(&folder, cx);
        until(cx, "installed", |cx| {
            said(&workspace, cx)
                .iter()
                .any(|(title, ..)| title == "Installed Notes 0.1.0")
        });
        until(cx, "its server starts", |_| launcher.started().len() == 1);
        // A wrong folder: its first error, with its line and column.
        install(&wrong, cx);
        until(cx, "the error said", |cx| {
            said(&workspace, cx).iter().any(|(title, message, _)| {
                title == "Cannot install the extension"
                    && message == "glint-extension.json:3:3: unknown field `languageServer`"
            })
        });
        // Again, after an edit: read again, its server started again.
        install(&folder, cx);
        until(cx, "its server starts again", |_| {
            launcher.started().len() == 2
        });
        // Uninstall with an id: its server stops; the author's folder stays.
        command(&workspace, UNINSTALL_COMMAND, Some("notes"), None, cx);
        until(cx, "uninstalled", |cx| {
            said(&workspace, cx)
                .iter()
                .any(|(title, ..)| title == "Uninstalled Notes")
        });
        assert!(cx.update(|_, cx| extensions::glint_extensions(cx).is_empty()));
        assert_eq!(
            server_line(&workspace, cx),
            None,
            "no server for Markdown now"
        );
        assert!(folder.join("glint-extension.json").is_file());
        // Without an id: the view with what is installed.
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.run_command(UNINSTALL_COMMAND, window, cx))
        });
        cx.run_until_parked();
        let text = cx.update(|_, cx| {
            workspace
                .read(cx)
                .extensions_view(cx)
                .map(|view| view.read(cx).text(cx).to_string())
        });
        assert_eq!(text.as_deref(), Some("@installed "));
    }

    /// Disable and Enable, for the user and for a project: a disabled extension's server stops and
    /// its themes and snippets are gone; the project's list adds to the user's; enabling it again
    /// asks the network for nothing.
    #[gpui_kit::test]
    fn disabled_extensions_give_nothing(cx: &mut TestAppContext) {
        let project = demo();
        let a = project.path("a.md");
        write(&a, "# A\n");
        let registry = GlintStandIn::start().expect("stand-in");
        let pin = (
            this_system().name().to_string(),
            publish(&registry, "dusk", false, Checksum::Right),
        );
        let dir = fresh("disable");
        let dusk = themed(&dir.join("src"), "dusk", "Dusk", "markdown", &[pin]);
        let dawn = themed(&dir.join("src"), "dawn", "Dawn", "markdown", &[]);
        let root = dir.join("extensions");
        link(&root, &[&dusk, &dawn]);
        let launcher = searching_launcher();
        let (workspace, cx) = extensions_setup(cx, &project, &root, Some(&registry), launcher);
        trust(&workspace, cx);
        open(&workspace, &a, cx);
        let dusk_runs = |cx: &mut VisualTestContext| {
            server_line(&workspace, cx).as_deref()
                == Some("Dusk · dusk-ls 1.2.0 (Dusk extension) · Running")
        };
        until(cx, "Dusk's server is downloaded and runs", dusk_runs);
        // What this window's Color Theme… offers.
        let has_theme = |name: &str, cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                extensions::rescan(cx);
                workspace.update(cx, |ws, cx| ws.offered_color_themes(cx))
            })
            .iter()
            .any(|label| label == name)
        };
        assert!(has_theme("Dusk", cx) && has_theme("Dawn", cx));
        until(cx, "its snippets", |cx| {
            snippet_names(cx).contains(&"Dusk hello".to_string())
        });
        let disabled = |cx: &mut VisualTestContext| cx.update(|_, cx| extensions::disabled(cx));

        // Disabled for every project: its server stops (the next extension's
        // takes Markdown), its theme and snippets go.
        command(&workspace, DISABLE_COMMAND, Some("dusk"), Some("user"), cx);
        assert_eq!(disabled(cx).user, ["dusk"]);
        until(cx, "Dawn serves Markdown now", |cx| {
            server_line(&workspace, cx).is_some_and(|line| line.starts_with("Dawn · "))
        });
        assert!(!has_theme("Dusk", cx) && has_theme("Dawn", cx));
        until(cx, "its snippets go", |cx| {
            !snippet_names(cx).contains(&"Dusk hello".to_string())
        });
        // Enabled again without a network: its download is still in place.
        let asked = registry.requests().len();
        registry.set_offline(true);
        command(&workspace, ENABLE_COMMAND, Some("dusk"), None, cx);
        assert!(disabled(cx).user.is_empty());
        until(cx, "Dusk's server again", dusk_runs);
        assert_eq!(registry.requests().len(), asked, "nothing was asked for");
        assert!(has_theme("Dusk", cx));

        // For this project: written to its .glint/settings.json.
        command(
            &workspace,
            DISABLE_COMMAND,
            Some("dusk"),
            Some("project"),
            cx,
        );
        assert_eq!(disabled(cx).project, ["dusk"]);
        let file = std::fs::read_to_string(project.path(".glint/settings.json")).expect("file");
        assert!(file.contains("glint.extensions.disabled"), "{file}");
        assert!(!has_theme("Dusk", cx));
        // The user's list adds to it: both off.
        command(&workspace, DISABLE_COMMAND, Some("dawn"), None, cx);
        assert_eq!(disabled(cx).user, ["dawn"]);
        assert!(!has_theme("Dusk", cx) && !has_theme("Dawn", cx));
        until(cx, "no server for Markdown", |cx| {
            server_line(&workspace, cx).is_none()
        });
        // Enable takes it out of the project's list too.
        command(&workspace, ENABLE_COMMAND, Some("dusk"), None, cx);
        assert!(disabled(cx).project.is_empty());
        assert!(has_theme("Dusk", cx) && !has_theme("Dawn", cx));
    }

    /// A second window, on the project at `root`, in the same app (the
    /// settings follow it: it is the project opened last).
    fn second_window(root: &Path, cx: &mut VisualTestContext) -> gpui::WindowHandle<Workspace> {
        let root = root.to_path_buf();
        let window = cx.update(|_, cx| {
            cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
                cx.new(|cx| {
                    Workspace::new(
                        Some(root),
                        WorkspaceOptions {
                            watch: false,
                            persist: false,
                            fake_traffic_lights: false,
                            chrome: None,
                            animate: false,
                            first_run: false,
                        },
                        window,
                        cx,
                    )
                })
            })
        });
        glint_ui::testing::finish(cx, window).expect("a second window")
    }

    /// Two windows on two projects, the Glint extension Dusk (a theme, icon
    /// theme and snippets) installed. The second window's project is the
    /// one the settings follow (it opened last).
    fn two_projects<'a>(
        name: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        Project,
        PathBuf,
        Entity<Workspace>,
        gpui::WindowHandle<Workspace>,
        &'a mut VisualTestContext,
    ) {
        let project = demo();
        let dir = fresh(name);
        let dusk = themed(&dir.join("src"), "dusk", "Dusk", "markdown", &[]);
        let root = dir.join("extensions");
        link(&root, &[&dusk]);
        let launcher = Arc::new(FakeLauncher::new(FakeOptions::default()));
        let (workspace, cx) = extensions_setup(cx, &project, &root, None, launcher);
        let other = dir.join("project-b");
        std::fs::create_dir_all(&other).expect("project b");
        let window_b = second_window(&other, cx);
        (project, other, workspace, window_b, cx)
    }

    /// Disables Dusk for the first window's project, from that window.
    fn disable_in_project_a(
        project: &Project,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) {
        command(
            workspace,
            DISABLE_COMMAND,
            Some("dusk"),
            Some("project"),
            cx,
        );
        let file = std::fs::read_to_string(project.path(".glint/settings.json")).expect("file");
        assert!(file.contains("dusk"), "{file}");
    }

    /// The rows of Color Theme… (`icons`: File Icon Theme…) as `ws`'s
    /// window lists them, the picker closed again.
    fn picker_rows(
        ws: &mut Workspace,
        icons: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Workspace>,
    ) -> Vec<String> {
        use glint_pickers::theme_picker::ThemeList;
        let list = if icons {
            ThemeList::IconThemes
        } else {
            ThemeList::Themes
        };
        ws.open_theme_picker(list, window, cx);
        let rows = ws
            .theme_picker()
            .map(|picker| picker.read(cx).delegate.row_labels())
            .unwrap_or_default();
        ws.close_theme_picker(window, cx);
        rows
    }

    /// A project's Disable acts in that project's window, though the settings follow the project of
    /// the window opened last: its server stops, its row says so, and its themes leave that
    /// window's lists alone. The user's Disable takes them out of every window.
    #[gpui_kit::test]
    fn a_projects_disable_acts_in_its_own_window(cx: &mut TestAppContext) {
        let (project, other, workspace, window_b, cx) = two_projects("own-window", cx);
        let a = project.path("a.md");
        write(&a, "# A\n");
        trust(&workspace, cx);
        open(&workspace, &a, cx);
        until(cx, "Dusk's server runs", |cx| {
            server_line(&workspace, cx).is_some_and(|line| line.starts_with("Dusk · "))
        });
        // Whether Color Theme… and File Icon Theme… list Dusk's: in the project's window, and
        // in the other one.
        let listed =
            |ws: &mut Workspace, window: &mut gpui::Window, cx: &mut gpui::Context<Workspace>| {
                [(false, "Dusk"), (true, "Dusk Icons")].map(|(icons, name)| {
                    picker_rows(ws, icons, window, cx)
                        .iter()
                        .any(|row| row.contains(name))
                })
            };
        let lists = |cx: &mut VisualTestContext| {
            let here =
                cx.update(|window, cx| workspace.update(cx, |ws, cx| listed(ws, window, cx)));
            let there = cx.update(|_, cx| window_b.update(cx, listed).expect("window b"));
            (here, there)
        };
        assert_eq!(lists(cx), ([true; 2], [true; 2]));
        disable_in_project_a(&project, &workspace, cx);
        assert!(
            !other.join(".glint").exists(),
            "the other project is not written"
        );
        until(cx, "Dusk's server stops", |cx| {
            server_line(&workspace, cx).is_none()
        });
        let rows = cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                glint_extensions_ui::extensions_picker::glint_rows(ws.root(cx).as_deref(), cx)
            })
        });
        assert_eq!(
            rows[0].disabled,
            Some(glint_extensions_ui::extensions_picker::DisabledIn::Project)
        );
        assert_eq!(lists(cx), ([false; 2], [true; 2]));

        command(&workspace, DISABLE_COMMAND, Some("dusk"), Some("user"), cx);
        assert_eq!(lists(cx), ([false; 2], [false; 2]));
        // Enable takes it out of both lists.
        command(&workspace, ENABLE_COMMAND, Some("dusk"), None, cx);
        assert_eq!(lists(cx), ([true; 2], [true; 2]));

        // One theme is in use for the whole app, so a window whose project turns its
        // extension off lists it all the same, rather than show one its picker has not.
        cx.update(|_, cx| {
            glint_base::config::set_user_settings_text(
                r#"{ "workbench.colorTheme": "Dusk", "workbench.iconTheme": "dusk-icons" }"#,
                cx,
            )
        });
        cx.run_until_parked();
        disable_in_project_a(&project, &workspace, cx);
        let in_use = cx.update(|_, cx| glint_theme::theme(cx).name.to_string());
        assert_eq!(in_use, "Dusk");
        assert_eq!(lists(cx), ([true; 2], [true; 2]));
    }

    /// A project's Disable takes the extension's snippets away in that project's window — Tab after
    /// its prefix does not expand it, Insert Snippet does not list it — and a window on another
    /// project still offers them.
    #[gpui_kit::test]
    fn a_projects_disable_hides_snippets_in_its_window(cx: &mut TestAppContext) {
        let (project, other, workspace, window_b, cx) = two_projects("snippets-per-window", cx);
        let names = |snippets: Vec<std::sync::Arc<glint_editor::Snippet>>| -> Vec<String> {
            snippets
                .iter()
                .map(|snippet| snippet.name.clone())
                .collect()
        };
        until(cx, "the snippets are read", |cx| {
            cx.update(|_, cx| glint_editor::snippets_for("rust", cx).len()) > 0
        });
        let has_dusk = |names: Vec<String>| names.contains(&"Dusk hello".to_string());
        let offered_a = |cx: &mut VisualTestContext| {
            has_dusk(names(
                cx.update(|_, cx| workspace.read(cx).offered_snippets("rust", cx)),
            ))
        };
        let offered_b = |cx: &mut VisualTestContext| {
            has_dusk(names(cx.update(|_, cx| {
                window_b
                    .read_with(cx, |ws, cx| ws.offered_snippets("rust", cx))
                    .expect("window b")
            })))
        };
        // A file open in each window before the Disable, "hello" in it.
        let main = project.path("src/main.rs");
        std::fs::write(&main, "hello").expect("file");
        open(&workspace, &main, cx);
        let editor_a = common::active_text(&workspace, cx);
        let file_b = other.join("lib.rs");
        std::fs::write(&file_b, "hello").expect("file");
        let editor_b = cx.update(|_, cx| {
            window_b
                .update(cx, |ws, window, cx| {
                    ws.open_path(&file_b, OpenMode::Permanent, None, window, cx);
                    ws.active_editor(cx)
                        .map(|item| item.read(cx).editor().clone())
                })
                .expect("window b")
                .expect("an editor in window b")
        });
        cx.run_until_parked();
        // Tab after "hello" in an editor of `window`: "hello" is put back
        // first; the text afterwards.
        let tab = |editor: &Entity<glint_editor::Editor>,
                   window: gpui::AnyWindowHandle,
                   cx: &mut VisualTestContext| {
            use std::ops::DerefMut as _;
            cx.deref_mut()
                .update_window(window, |_, window, cx| {
                    editor.update(cx, |e, cx| {
                        e.focus(window, cx);
                        let end = e.document().read(cx).text().to_string().len();
                        e.select_range(0..end, cx);
                        e.handle_text_input("hello", cx);
                    })
                })
                .expect("window");
            cx.deref_mut().simulate_keystrokes(window, "tab");
            cx.run_until_parked();
            cx.update(|_, cx| editor.read(cx).document().read(cx).text().to_string())
        };
        let window_a = cx.update(|window, _| window.window_handle());
        let expands = |text: String| text.contains("hello()");
        // Before: both expand it, both list it.
        assert!(
            expands(tab(&editor_a, window_a, cx)),
            "Tab reaches the snippet"
        );
        assert!(expands(tab(&editor_b, window_b.into(), cx)));
        assert!(offered_a(cx) && offered_b(cx));
        // Disabled for the first window's project (the settings follow the
        // second's): its open editor stops expanding it, Insert Snippet
        // stops listing it; the second window's go on.
        disable_in_project_a(&project, &workspace, cx);
        assert!(
            !expands(tab(&editor_a, window_a, cx)),
            "hidden in its window"
        );
        assert!(!offered_a(cx));
        assert!(
            expands(tab(&editor_b, window_b.into(), cx)),
            "not in the other"
        );
        assert!(offered_b(cx));
        // Enabled again: the open editor expands it again.
        command(&workspace, ENABLE_COMMAND, Some("dusk"), None, cx);
        assert!(expands(tab(&editor_a, window_a, cx)));
        assert!(offered_a(cx));
    }

    /// Manifests are read off the UI thread at start; a broken extension is skipped with a note on
    /// its Installed row and never stops Glint from starting.
    #[gpui_kit::test]
    fn a_broken_extension_never_stops_glint(cx: &mut TestAppContext) {
        let project = demo();
        let dir = fresh("broken");
        let good = themed(&dir.join("src"), "good", "Good", "markdown", &[]);
        let broken = themed(&dir.join("src"), "broken", "Broken", "yaml", &[]);
        let future = themed(&dir.join("src"), "future", "Future", "toml", &[]);
        let root = dir.join("extensions");
        link(&root, &[&broken, &future, &good]);
        write(&broken.join("glint-extension.json"), "{ not json");
        let manifest = std::fs::read_to_string(future.join("glint-extension.json")).expect("read");
        write(
            &future.join("glint-extension.json"),
            &manifest.replace(">=0.5.0", ">=99.0.0"),
        );
        let launcher = Arc::new(FakeLauncher::new(FakeOptions::default()));
        let (workspace, cx) = extensions_setup(cx, &project, &root, None, launcher);
        // The start's read, in the background.
        let before = cx.update(|_, cx| cx.global::<extensions::GlintExtensions>().generation);
        cx.update(|_, cx| extensions::load_glint_extensions(cx));
        until(cx, "read at start", |cx| {
            cx.update(|_, cx| cx.global::<extensions::GlintExtensions>().generation) > before
        });
        assert!(theme_labels(cx).contains(&("Good".to_string(), "Good".to_string())));
        let rows = cx.update(|_, cx| glint_extensions_ui::extensions_picker::glint_rows(None, cx));
        let notes: Vec<(String, Option<String>)> = rows
            .iter()
            .map(|row| (row.id.clone(), row.broken.clone()))
            .collect();
        assert_eq!(notes.len(), 3);
        assert!(
            notes[0]
                .1
                .as_deref()
                .is_some_and(|why| why.starts_with("glint-extension.json:1:")),
            "{notes:?}"
        );
        assert_eq!(notes[1].1.as_deref(), Some("Needs Glint 99.0.0 or newer"));
        assert_eq!(notes[2], ("good".to_string(), None));
        // The window works.
        let main = project.path("src/main.rs");
        open(&workspace, &main, cx);
        assert_eq!(editor_tabs(&workspace, cx).len(), 1);
    }
}

/// Glint's extension store — the offer to install TypeScript, installing from the store, when Glint
/// goes online, updates, permissions that wait, withdrawn versions. Each test runs a stand-in store
/// and a stand-in npm on this machine, with a key of their own.
mod extension_store_020 {
    use super::*;
    use glint_app::workspace::store_commands::{
        IGNORE_RECOMMENDATION_COMMAND, INSTALL_COMMAND, RETRY_STORE_COMMAND, STOP_INSTALL_COMMAND,
    };
    use glint_base::extensions::{self, ExtensionSources};
    use glint_extensions::glint::System;
    use glint_extensions::glint::stand_in::GlintStandIn;
    use glint_extensions::store::stand_in::StoreStandIn;
    use glint_extensions::tools::stand_in::Checksum;
    use glint_extensions_ui::extensions_store;
    use glint_lsp::fake::{FakeLauncher, FakeOptions};
    use std::sync::Arc;

    /// This machine, as an extension's download names it.
    fn this_system() -> System {
        System::native().expect("a system Glint has builds for")
    }

    /// A folder of this test's own, empty.
    fn fresh(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-app-store-020-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::canonicalize(&dir).expect("canonical")
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    /// 2.5 MB that do not compress: a download big enough to show its
    /// progress in megabytes.
    fn big_program() -> Vec<u8> {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        (0..2_500_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect()
    }

    /// The program of the download in its package.
    fn program_file(name: &str) -> String {
        if cfg!(windows) {
            format!("lib/{name}.exe")
        } else {
            format!("lib/{name}")
        }
    }

    /// The npm package of the download `name` for this system.
    fn package(name: &str) -> String {
        let system = this_system();
        format!("glint-test-{name}-{}-{}", system.npm_os(), system.npm_cpu())
    }

    /// Publishes the program `name` at `version` on `registry`; returns its
    /// integrity to pin and its tarball's size.
    fn publish_program(
        registry: &GlintStandIn,
        name: &str,
        version: &str,
        bytes: &[u8],
    ) -> (String, u64) {
        let integrity = registry
            .publish_npm(
                &package(name),
                version,
                &[(&program_file(name), bytes)],
                Checksum::Right,
            )
            .expect("published");
        let size = registry
            .npm_size(&package(name), version)
            .expect("its size");
        (integrity, size)
    }

    /// An extension's manifest: `id`, `name` and `version`, by Glint, with
    /// one language server (`server`, called `server_name`) for `languages`
    /// that downloads `download` (`program`, its version and integrity for
    /// this system), and `contributes` added.
    #[allow(clippy::too_many_arguments)]
    fn manifest(
        id: &str,
        name: &str,
        version: &str,
        server: &str,
        server_name: &str,
        languages: &[&str],
        download: (&str, &str, &str),
        contributes: &str,
    ) -> String {
        let (program, program_version, integrity) = download;
        let languages: Vec<String> = languages.iter().map(|l| format!("\"{l}\"")).collect();
        format!(
            r#"{{ "id": "{id}", "name": "{name}", "version": "{version}", "publisher": "glint",
                 "description": "{name} for the tests.", "license": "Apache-2.0",
                 "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
                 "keywords": ["tsx"],
                 "contributes": {{
                   "languageServers": [{{ "id": "{server}", "name": "{server_name}",
                     "languages": [{}],
                     "download": {{ "from": "{program}", "args": ["--lsp", "--stdio"] }} }}]{contributes}
                 }},
                 "downloads": {{ "{program}": {{ "npm": "glint-test-{program}-{{npm-os}}-{{npm-cpu}}",
                   "version": "{program_version}", "program": "lib/{program}",
                   "integrity": {{ "{}": "{integrity}" }} }} }} }}"#,
            languages.join(", "),
            this_system().name(),
        )
    }

    /// The TypeScript extension at `version`: its server is `download` (the program, its version
    /// and its integrity).
    fn typescript(version: &str, download: (&str, &str, &str)) -> String {
        let languages = [
            "typescript",
            "typescriptreact",
            "javascript",
            "javascriptreact",
        ];
        manifest(
            "typescript",
            "TypeScript and JavaScript",
            version,
            "typescript",
            "TypeScript",
            &languages,
            download,
            "",
        )
    }

    /// Publishes `manifest` in `store` with its download's size.
    fn publish(store: &StoreStandIn, manifest: &str, download: &str, size: u64) {
        store
            .publish_sized(
                &[("glint-extension.json", manifest.as_bytes())],
                &[(download, this_system().name(), size)],
            )
            .expect("published");
    }

    /// A launcher that looks for the programs as Glint does (with an empty
    /// `PATH`) and starts the stand-in server in their place.
    fn searching_launcher() -> Arc<FakeLauncher> {
        let mut launcher = FakeLauncher::new(FakeOptions::default());
        launcher.search_path = Some(std::ffi::OsString::new());
        Arc::new(launcher)
    }

    /// A workspace on `project` with Glint's extensions in `root`, downloads
    /// from `registry`, the store `store`, servers started by `launcher`.
    fn store_setup<'a>(
        cx: &'a mut TestAppContext,
        project: &Project,
        root: &Path,
        registry: &GlintStandIn,
        store: &StoreStandIn,
        launcher: Arc<FakeLauncher>,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.executor().allow_parking();
        // The window draws the system the tests run on, as the app does: the
        // Glint tab's sizes, permission sentences and new marks are for the
        // system it draws, and the stand-in npm has builds for this one only.
        // (`config::init_static` would draw a Mac, which on Linux and Windows
        // left the detail with no build and no sentences.)
        cx.update(|cx| glint_theme::set_platform(glint_platform::Platform::native(), cx));
        let (workspace, cx) = setup(cx, Some(project.root()));
        let sources = registry.sources();
        let source = store.store();
        let root = root.to_path_buf();
        cx.update(|_, cx| {
            cx.set_global(ExtensionSources(sources));
            extensions::set_glint_extensions_dir(root, cx);
            extensions_store::use_store(source, cx);
        });
        let launcher: Arc<dyn glint_lsp::Launcher> = launcher;
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_unattended(Some(launcher), cx)));
        cx.run_until_parked();
        (workspace, cx)
    }

    /// What a test of the store stands on: a project, the store, the registry the extensions
    /// download their programs from, and the folder where Glint keeps its extensions.
    struct Stand {
        project: Project,
        registry: GlintStandIn,
        store: StoreStandIn,
        root: PathBuf,
    }

    impl Stand {
        fn new(name: &str) -> Self {
            Self {
                project: demo(),
                registry: GlintStandIn::start().expect("npm"),
                store: StoreStandIn::start().expect("store"),
                root: fresh(name).join("extensions"),
            }
        }

        /// Publishes `version` of the TypeScript extension, which downloads `program`.
        fn typescript(&self, version: &str, program: &str, program_version: &str) {
            self.typescript_of(version, program, program_version, b"#!/bin/sh\n");
        }

        /// The same, with the bytes of its program.
        fn typescript_of(&self, version: &str, program: &str, program_version: &str, bytes: &[u8]) {
            let (integrity, size) =
                publish_program(&self.registry, program, program_version, bytes);
            let manifest = typescript(version, (program, program_version, &integrity));
            publish(&self.store, &manifest, program, size);
        }

        fn window<'a>(
            &self,
            launcher: Arc<FakeLauncher>,
            cx: &'a mut TestAppContext,
        ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
            let Self {
                project,
                registry,
                store,
                root,
            } = self;
            store_setup(cx, project, root, registry, store, launcher)
        }

        /// The version of `id` installed from the store.
        fn installed(&self, id: &str) -> Option<String> {
            store_version(&self.root, id)
        }

        /// The downloads of the TypeScript extension's program, by version.
        fn downloads(&self) -> PathBuf {
            self.root.join("typescript").join("downloads").join("tsc")
        }
    }

    fn open(workspace: &Entity<Workspace>, path: &Path, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_path(path, OpenMode::Permanent, None, window, cx);
            })
        });
        cx.run_until_parked();
    }

    fn trust(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.trust_workspace(cx)));
        cx.run_until_parked();
    }

    /// The ⚡ tooltip's line for the active file.
    fn server_line(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.language_server_line(cx)))
    }

    /// A notification: its title, message, and its buttons' commands and
    /// arguments.
    #[derive(Clone, Debug)]
    struct Said {
        title: String,
        message: String,
        action: Option<(String, Option<String>)>,
        secondary: Option<(String, Option<String>)>,
    }

    /// What the notifications said, newest first.
    fn said(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Said> {
        cx.update(|_, cx| {
            let button = |a: &glint_base::notifications::NotificationAction| {
                (
                    a.command.to_string(),
                    a.argument.as_ref().map(|arg| arg.to_string()),
                )
            };
            workspace
                .read(cx)
                .notifications()
                .entries()
                .iter()
                .map(|entry| {
                    let n = &entry.notification;
                    Said {
                        title: n.title.to_string(),
                        message: n
                            .message
                            .as_ref()
                            .map(|m| m.to_string())
                            .unwrap_or_default(),
                        action: n.action.as_ref().map(button),
                        secondary: n.secondary.as_ref().map(button),
                    }
                })
                .collect()
        })
    }

    fn command(
        workspace: &Entity<Workspace>,
        command: &str,
        id: Option<&str>,
        cx: &mut VisualTestContext,
    ) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                assert!(ws.run_extension_command(command, id, None, window, cx));
            })
        });
        cx.run_until_parked();
    }

    const OFFER: &str = "The TypeScript extension gives TypeScript and JavaScript files completions, problems, go to definition and rename.";

    fn offers(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
        said(workspace, cx)
            .iter()
            .filter(|said| said.title == OFFER)
            .count()
    }

    /// A `.tsx` file with no server, in a trusted folder, shows the offer once, in place of "No
    /// TypeScript language server was found"; Install installs the extension, downloads its program
    /// with the title bar's progress and starts the server for the open files.
    #[gpui_kit::test]
    fn typescript_is_offered(cx: &mut TestAppContext) {
        let stand = Stand::new("offer");
        let button = stand.project.path("src/Button.tsx");
        let page = stand.project.path("src/page.tsx");
        write(&button, "export const Button = () => <button />;\n");
        write(
            &page,
            "import { Button } from './Button';\nexport default () => <Button />;\n",
        );
        stand.typescript_of("1.0.0", "tsc", "7.0.2", &big_program());
        let launcher = searching_launcher();
        let (workspace, cx) = stand.window(launcher.clone(), cx);

        // Untrusted: no server runs, so nothing is offered.
        open(&workspace, &page, cx);
        assert_eq!(offers(&workspace, cx), 0, "not in an untrusted folder");
        assert_eq!(stand.store.index_requests(), 0);

        trust(&workspace, cx);
        open(&workspace, &button, cx);
        until(cx, "the offer", |cx| offers(&workspace, cx) == 1);
        let offer = said(&workspace, cx)
            .into_iter()
            .find(|said| said.title == OFFER)
            .expect("the offer");
        assert_eq!(
            offer.action,
            Some((INSTALL_COMMAND.to_string(), Some("typescript".to_string())))
        );
        assert_eq!(
            offer.secondary,
            Some((
                IGNORE_RECOMMENDATION_COMMAND.to_string(),
                Some("typescript".to_string())
            ))
        );
        assert!(
            said(&workspace, cx).iter().all(|said| !said
                .message
                .contains("No TypeScript language server was found")),
            "the offer is said in its place: {:?}",
            said(&workspace, cx)
        );
        assert!(launcher.started().is_empty());
        assert_eq!(
            stand.store.index_requests(),
            0,
            "the offer needs no network"
        );

        // Install: from the store, with the title bar's progress.
        stand.registry.hold_downloads();
        let buttons = |cx: &mut VisualTestContext| {
            common::open_bell(&workspace, cx);
            common::row_buttons(OFFER, &workspace, cx)
        };
        assert_eq!(buttons(cx), ["Install", "Don't Show Again"]);
        common::click_in_row("Install", OFFER, &workspace, cx);
        until(cx, "the install's progress in the title bar", |cx| {
            cx.update(|_, cx| workspace.read(cx).lsp_activity())
                .is_some_and(|text| {
                    text.starts_with("TypeScript · Downloading ")
                        && text.ends_with(" MB")
                        && !text.starts_with("TypeScript · Downloading 0.0 ")
                })
        });
        assert!(buttons(cx).is_empty(), "it is being installed");
        stand.registry.release();
        until(cx, "the server runs for the open files", |cx| {
            server_line(&workspace, cx).as_deref()
                == Some("TypeScript · tsc 7.0.2 (TypeScript and JavaScript extension) · Running")
        });
        let started = launcher.started();
        assert_eq!(started.len(), 1);
        let fake = started[0].clone();
        until(cx, "both open files reach it", |cx| {
            cx.run_until_parked();
            fake.text(&button).is_some() && fake.text(&page).is_some()
        });
        until(cx, "it says it is installed", |cx| {
            said(&workspace, cx)
                .iter()
                .any(|said| said.title == "TypeScript and JavaScript 1.0.0 is installed.")
        });
        assert_eq!(cx.update(|_, cx| workspace.read(cx).lsp_activity()), None);
        assert!(buttons(cx).is_empty(), "it is installed");
        assert!(stand.downloads().join("7.0.2").is_dir());
        assert_eq!(
            stand.store.index_requests(),
            1,
            "Install asked the store once"
        );
    }

    /// What keeps the offer away, so that the server's own words stay: a Glint without the store's
    /// key (Install could not work), `extensions.ignoreRecommendations`, an offer answered before,
    /// and a server that was found. With none of them it is offered, and Don't Show Again closes
    /// the offer and writes `glint.extensions.ignoredRecommendations`.
    #[gpui_kit::test]
    fn typescript_is_not_offered_when_off_answered_served_or_without_a_key(
        cx: &mut TestAppContext,
    ) {
        const NOT_FOUND: &str = "No TypeScript language server was found";
        const IGNORED: &str = "glint.extensions.ignoredRecommendations";
        let stand = Stand::new("offer-off");
        let file = stand.project.path("app.js");
        write(&file, "export const a = 1;\n");
        let nothing_found = searching_launcher();
        let (workspace, cx) = stand.window(nothing_found.clone(), cx);
        open(&workspace, &file, cx);
        // The servers start again; the server's own words are said, not the offer.
        let says = |words: &str, cx: &mut VisualTestContext| {
            let before = said(&workspace, cx).len();
            cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_restart(cx)));
            until(cx, words, |cx| said(&workspace, cx).len() > before);
            let now = said(&workspace, cx);
            assert_eq!(now.len(), before + 1, "it is said once: {now:?}");
            assert_eq!(now[0].title, "TypeScript could not start");
            assert!(now[0].message.contains(words), "{now:?}");
            assert_eq!(offers(&workspace, cx), 0);
        };

        let keyless = glint_extensions::store::Store {
            url: stand.store.url().to_string(),
            key: Err("this Glint has no store key yet".into()),
            sign_in: None,
        };
        cx.update(|_, cx| extensions_store::use_store(keyless, cx));
        trust(&workspace, cx);
        says(NOT_FOUND, cx);
        // The window has not read yet that a server failed when they are started again: that one is
        // gone, and only the new one's failure is said.
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_restart(cx)));
        let deadline = std::time::Instant::now() + HANG_GUARD;
        while !server_line(&workspace, cx).is_some_and(|line| line.contains(NOT_FOUND)) {
            assert!(std::time::Instant::now() < deadline, "no failure");
            std::thread::sleep(Duration::from_millis(1));
        }
        says(NOT_FOUND, cx);
        assert!(stand.store.requests().is_empty());
        cx.update(|_, cx| extensions_store::use_store(stand.store.store(), cx));

        set("extensions.ignoreRecommendations", true.into(), cx);
        says(NOT_FOUND, cx);
        set("extensions.ignoreRecommendations", false.into(), cx);

        set(IGNORED, serde_json::json!(["typescript"]), cx);
        says(NOT_FOUND, cx);
        set(IGNORED, serde_json::json!([]), cx);

        // Found, but it ends at once.
        let ends = Arc::new(FakeLauncher::new(FakeOptions {
            crash_on: Some("initialize".into()),
            ..FakeOptions::default()
        }));
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_unattended(Some(ends), cx)));
        says("TypeScript stopped", cx);

        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                ws.lsp_unattended(Some(nothing_found), cx);
                ws.lsp_restart(cx);
            })
        });
        until(cx, "the offer", |cx| offers(&workspace, cx) == 1);
        command(
            &workspace,
            IGNORE_RECOMMENDATION_COMMAND,
            Some("typescript"),
            cx,
        );
        assert_eq!(offers(&workspace, cx), 0, "the answered offer closes");
        let ignored = cx.update(|_, cx| {
            glint_base::config::settings(cx)
                .glint
                .extensions_ignored_recommendations
                .clone()
        });
        assert_eq!(ignored, ["typescript"]);
    }

    /// A mismatch or a stop leaves nothing. What each failure says: `store_install.rs`.
    #[gpui_kit::test]
    fn installs_from_the_store(cx: &mut TestAppContext) {
        let stand = Stand::new("install");
        stand.typescript_of("1.0.0", "tsc", "7.0.2", &big_program());
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        let extension = stand.root.join("typescript");

        // A store out of reach, then an archive that is not the one the index vouches for.
        let store = &stand.store;
        let again = (
            RETRY_STORE_COMMAND.to_string(),
            Some("typescript".to_string()),
        );
        store.serve_other_archive("typescript", "1.0.0", b"other bytes".to_vec());
        for (offline, says) in [
            (true, "Glint could not reach the extension store: "),
            (
                false,
                "The archive of TypeScript and JavaScript did not match the store's published \
                 checksum and was deleted.",
            ),
        ] {
            store.set_offline(offline);
            command(&workspace, INSTALL_COMMAND, Some("typescript"), cx);
            settle(cx);
            let refused = said(&workspace, cx).remove(0);
            assert!(refused.title.starts_with(says), "{refused:?}");
            assert_eq!(refused.action.as_ref(), Some(&again), "{says}");
            assert!(!extension.exists(), "{says}");
        }

        // Try Again finds the right one, and is stopped half-way through the download.
        stand.typescript_of("1.0.0", "tsc", "7.0.2", &big_program());
        let told = said(&workspace, cx).len();
        let activity =
            |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).lsp_activity());
        stand.registry.hold_downloads();
        command(&workspace, RETRY_STORE_COMMAND, Some("typescript"), cx);
        until(cx, "the download is under way", |cx| {
            activity(cx).is_some_and(|text| text.starts_with("TypeScript · Downloading "))
        });
        command(&workspace, STOP_INSTALL_COMMAND, Some("typescript"), cx);
        assert_eq!(activity(cx), None);
        stand.registry.release();
        until(cx, "nothing is left", |_| !extension.exists());
        assert_eq!(stand.installed("typescript"), None);
        assert_eq!(said(&workspace, cx).len(), told, "a stop is not said");

        install(
            &workspace,
            "typescript",
            "TypeScript and JavaScript",
            "1.0.0",
            cx,
        );
        assert_eq!(stand.installed("typescript").as_deref(), Some("1.0.0"));
        assert!(stand.downloads().join("7.0.2").is_dir());
        let listed = cx.update(|_, cx| extensions::glint_extensions(cx));
        assert!(listed.iter().any(|listed| listed.record.id == "typescript"));
    }

    #[gpui_kit::test]
    fn automatic_language_stays_uninstalled_when_removed_by_the_user(cx: &mut TestAppContext) {
        let stand = Stand::new("uninstall-language");
        let pack=br#"{"id":"demo-syntax","name":"Demo","version":"1.0.0","publisher":"glint",
            "description":"Test pack.","license":"MIT","repository":"https://github.com/glinthq/extensions",
            "glint":">=0.5.0","contributes":{"grammars":[
            {"language":"demo","label":"Demo","scopeName":"source.demo","extensions":[".demo"],"path":"demo.json"}]}}"#;
        stand.store.publish(&[("glint-extension.json",pack),
            ("demo.json",br#"{"scopeName":"source.demo","patterns":[{"match":"item","name":"keyword"}]}"#)]).unwrap();
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        install(&workspace, "demo-syntax", "Demo", "1.0.0", cx);
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                ws.uninstall_glint_extension("demo-syntax".into(), cx)
            })
        });
        until(cx, "removal", |cx| {
            cx.update(|_, cx| {
                extensions::glint_extensions(cx).is_empty() && extensions::removing(cx).is_empty()
            })
        });
        assert!(cx.update(|_, cx| {
            glint_base::config::settings(cx)
                .glint
                .extensions_ignored_recommendations
                .iter()
                .any(|id| id == "demo-syntax")
        }));
    }

    #[gpui_kit::test]
    fn automatic_language_uninstall_remembers_a_damaged_pack(cx: &mut TestAppContext) {
        let stand = Stand::new("uninstall-damaged");
        let pack=br#"{"id":"broken-pack","name":"Broken","version":"1.0.0","publisher":"glint",
            "description":"Test pack.","license":"MIT","repository":"https://github.com/glinthq/extensions",
            "glint":">=0.5.0","contributes":{"grammars":[
            {"language":"demo","label":"Demo","scopeName":"source.demo","extensions":[".demo"],"path":"demo.json"}]}}"#;
        stand.store.publish(&[("glint-extension.json",pack),
            ("demo.json",br#"{"scopeName":"source.demo","patterns":[{"match":"item","name":"keyword"}]}"#)]).unwrap();
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        install(&workspace, "broken-pack", "Broken", "1.0.0", cx);
        std::fs::remove_file(stand.root.join("broken-pack/1.0.0/demo.json")).unwrap();
        cx.update(|_, cx| extensions::reload_glint_extensions(cx));
        assert!(cx.update(|_, cx| extensions::glint_extensions(cx)[0].extension.is_err()));
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                ws.uninstall_glint_extension("broken-pack".into(), cx)
            })
        });
        until(cx, "removed", |cx| {
            cx.update(|_, cx| {
                extensions::glint_extensions(cx).is_empty() && extensions::removing(cx).is_empty()
            })
        });
        let saved =
            cx.update(|_, cx| glint_base::config::user_settings_text(cx).unwrap_or_default());
        assert!(saved.contains("broken-pack"), "{saved}");
    }

    /// Installs `id` from the store through its command and waits for it to
    /// say so.
    fn install(
        workspace: &Entity<Workspace>,
        id: &str,
        name: &str,
        version: &str,
        cx: &mut VisualTestContext,
    ) {
        command(workspace, INSTALL_COMMAND, Some(id), cx);
        let said_now = format!("{name} {version} is installed.");
        until(cx, &said_now, |cx| {
            said(workspace, cx)
                .iter()
                .any(|said| said.title == said_now)
        });
    }

    /// The version of `id` the record says is installed from the store.
    fn store_version(root: &Path, id: &str) -> Option<String> {
        glint_extensions::glint::installed::records(root)
            .into_iter()
            .find(|record| {
                record.id == id
                    && record.origin == glint_extensions::glint::installed::Origin::Store
            })
            .map(|record| record.version)
    }

    /// The daily check, now; waits until it and what it started are done.
    fn check_now(cx: &mut VisualTestContext) {
        cx.update(|_, cx| glint_extensions_ui::extension_updates::check(false, cx));
        settle(cx);
    }

    /// Waits until no look at the store and no install runs.
    fn settle(cx: &mut VisualTestContext) {
        until(cx, "the store's work ends", |cx| {
            cx.update(|_, cx| {
                extensions_store::peek(cx)
                    .is_none_or(|state| !state.loading && state.installing.is_empty())
            })
        });
        cx.run_until_parked();
    }

    fn set(key: &str, value: serde_json::Value, cx: &mut VisualTestContext) {
        cx.update(|_, cx| glint_base::config::write_user_setting(key, value, cx))
            .expect("written");
    }

    fn open_store_tab(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                if ws.extensions_picker().is_some() {
                    ws.close_extensions_picker(window, cx);
                }
                ws.open_extensions_picker("@store ", window, cx);
            })
        });
        settle(cx);
    }

    fn close_picker(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.close_extensions_picker(window, cx))
        });
        cx.run_until_parked();
    }

    /// The Glint tab's rows of the open Extensions window: id, note, action.
    fn store_rows(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<(String, String, Option<String>)> {
        cx.update(|_, cx| {
            let picker = workspace
                .read(cx)
                .extensions_picker()
                .cloned()
                .expect("open");
            picker
                .read(cx)
                .content()
                .store_rows()
                .iter()
                .map(|row| (row.id.clone(), row.state.note(), row.state.action()))
                .collect()
        })
    }

    /// Never by itself with nothing of the store installed, else once a day.
    /// `coming_back_asks_what_is_old_or_failed` has the looks of the list.
    #[gpui_kit::test]
    fn the_store_goes_online_only_when_needed(cx: &mut TestAppContext) {
        let stand = Stand::new("online");
        stand.typescript("1.0.0", "tsc", "7.0.2");
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        let asked_after = |hours: u64, cx: &mut VisualTestContext| {
            let clock = cx.executor();
            clock.advance_clock(Duration::from_secs(hours * 60 * 60));
            settle(cx);
            stand.store.index_requests()
        };
        assert_eq!(asked_after(25, cx), 0);
        install(
            &workspace,
            "typescript",
            "TypeScript and JavaScript",
            "1.0.0",
            cx,
        );
        assert_eq!(asked_after(1, cx), 1, "for Install alone");
        assert_eq!(asked_after(24, cx), 2);
        assert_eq!(asked_after(24, cx), 3);
        set("extensions.autoCheckUpdates", serde_json::json!(false), cx);
        assert_eq!(asked_after(24, cx), 3);
    }

    /// `updates.rs` has which version each extension goes to.
    #[gpui_kit::test]
    fn extensions_update_by_themselves(cx: &mut TestAppContext) {
        use glint_app::workspace::store_commands::{UPDATE_ALL_COMMAND, UPDATE_COMMAND};
        let stand = Stand::new("update");
        stand.typescript("1.0.0", "tsc", "7.0.2");
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        install(
            &workspace,
            "typescript",
            "TypeScript and JavaScript",
            "1.0.0",
            cx,
        );
        let told = said(&workspace, cx).len();
        let version = || stand.installed("typescript").expect("installed");

        stand.typescript("1.1.0", "tsc", "7.0.3");
        check_now(cx);
        assert_eq!(version(), "1.1.0");
        assert_eq!(said(&workspace, cx).len(), told, "without a word");
        let listed = cx.update(|_, cx| {
            let rows =
                glint_extensions_ui::extensions_picker::glint_rows(Some(stand.project.root()), cx);
            rows.into_iter().find(|row| row.id == "typescript")
        });
        assert_eq!(listed.expect("listed").version, "1.1.0");

        // Off: the row says Update, and Update Extension updates.
        set("extensions.autoUpdate", serde_json::json!(false), cx);
        stand.typescript("1.2.0", "tsc", "7.0.4");
        check_now(cx);
        assert_eq!(version(), "1.1.0");
        open_store_tab(&workspace, cx);
        assert_eq!(
            store_rows(&workspace, cx),
            [(
                "typescript".to_string(),
                "✓ 1.1.0".to_string(),
                Some("Update to 1.2.0".to_string())
            )]
        );
        close_picker(&workspace, cx);
        command(&workspace, UPDATE_COMMAND, Some("typescript"), cx);
        settle(cx);
        assert_eq!(version(), "1.2.0");

        stand.typescript("1.3.0", "tsc", "7.0.5");
        check_now(cx);
        assert_eq!(version(), "1.2.0");
        command(&workspace, UPDATE_ALL_COMMAND, None, cx);
        settle(cx);
        assert_eq!(version(), "1.3.0");
    }

    /// The ⚡ line of the TypeScript extension's server, running `version` of its program.
    fn running(version: &str) -> Option<String> {
        Some(format!(
            "TypeScript · tsc {version} (TypeScript and JavaScript extension) · Running"
        ))
    }

    /// Installs the TypeScript extension's 1.0.0 in a trusted window, with its server running for
    /// an open file.
    fn served<'a>(
        stand: &Stand,
        launcher: Arc<FakeLauncher>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let file = stand.project.path("app.ts");
        write(&file, "export const a = 1;\n");
        stand.typescript("1.0.0", "tsc", "7.0.2");
        let (workspace, cx) = stand.window(launcher, cx);
        install(
            &workspace,
            "typescript",
            "TypeScript and JavaScript",
            "1.0.0",
            cx,
        );
        trust(&workspace, cx);
        open(&workspace, &file, cx);
        until(cx, "7.0.2 runs", |cx| {
            server_line(&workspace, cx) == running("7.0.2")
        });
        (workspace, cx)
    }

    /// Until its next start (Restart Language Servers); the old files go when nothing uses them.
    #[gpui_kit::test]
    fn a_running_server_keeps_its_version(cx: &mut TestAppContext) {
        let stand = Stand::new("keeps");
        let launcher = searching_launcher();
        let (workspace, cx) = served(&stand, launcher.clone(), cx);
        stand.typescript("1.1.0", "tsc", "7.0.3");
        check_now(cx);
        assert_eq!(stand.installed("typescript").as_deref(), Some("1.1.0"));
        let there = |version: &str| stand.downloads().join(version).is_dir();
        assert!(there("7.0.3") && there("7.0.2"));
        assert_eq!(server_line(&workspace, cx), running("7.0.2"));
        assert_eq!(launcher.started().len(), 1);

        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_restart(cx)));
        until(cx, "7.0.3 runs", |cx| {
            server_line(&workspace, cx) == running("7.0.3")
        });
        until(cx, "the old version's files go", |_| !there("7.0.2"));
        assert!(there("7.0.3"));
    }

    /// Presses Review in the notification of `id`; the sentences marked new in the view that
    /// opens on it.
    fn review_of(
        id: &str,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<String> {
        use glint_app::workspace::store_commands::SHOW_STORE_COMMAND;
        let review = Some((SHOW_STORE_COMMAND.to_string(), Some(id.to_string())));
        let told = said(workspace, cx);
        assert!(told.iter().any(|said| said.action == review), "{told:?}");
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.run_notification_action(SHOW_STORE_COMMAND, Some(id), window, cx)
            })
        });
        settle(cx);
        cx.update(|_, cx| {
            let view = workspace.read(cx).extensions_view(cx).expect("open");
            let content = view.read(cx).content();
            assert_eq!(content.selected_store().map(|row| &*row.id), Some(id));
            let permissions = content.store_detail().expect("its detail").permissions;
            let new = permissions.into_iter().filter(|marked| marked.new);
            new.map(|marked| marked.sentence.text(glint_l10n::Locale::En))
                .collect()
        })
    }

    /// What a version asks for is compared in no language, and said in the interface's.
    #[gpui_kit::test]
    fn a_new_permission_waits(cx: &mut TestAppContext) {
        use glint_app::workspace::store_commands::{SHOW_STORE_COMMAND, UPDATE_COMMAND};
        let stand = Stand::new("permission");
        stand.typescript("1.0.0", "tsc", "7.0.2");
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        install(
            &workspace,
            "typescript",
            "TypeScript and JavaScript",
            "1.0.0",
            cx,
        );
        let version = || stand.installed("typescript").expect("installed");

        // Installed in English, updated in Russian: a newer version of the same download is
        // nothing new.
        set("locale", serde_json::json!("ru"), cx);
        cx.run_until_parked();
        stand.typescript("1.0.1", "tsc", "7.0.3");
        check_now(cx);
        assert_eq!(version(), "1.0.1");

        // Another package is: the update waits, and is told once.
        stand.typescript("1.1.0", "tscx", "7.0.3");
        let review = (
            SHOW_STORE_COMMAND.to_string(),
            Some("typescript".to_string()),
        );
        for look in ["the first look", "the second"] {
            check_now(cx);
            assert_eq!(version(), "1.0.1", "{look}");
            let notes = said(&workspace, cx);
            let told = notes.iter().filter(|said| {
                let wants = "TypeScript and JavaScript 1.1.0 также хочет: ";
                let package = format!("скачивать {}", package("tscx"));
                said.title.starts_with(wants) && said.title.contains(&package)
            });
            let actions: Vec<_> = told.map(|said| said.action.clone()).collect();
            assert_eq!(actions, [Some(review.clone())], "{look}: {notes:?}");
        }

        // Review: the store on it, with what is new marked: the download and what runs from it.
        assert_eq!(review_of("typescript", &workspace, cx).len(), 2);
        let enter = cx.update(|_, cx| {
            let view = workspace.read(cx).extensions_view(cx).expect("open");
            let row = view.read(cx).content().selected_store().expect("its row");
            row.state.action()
        });
        assert_eq!(enter.as_deref(), Some("Update to 1.1.0 · asks for more"));

        command(&workspace, UPDATE_COMMAND, Some("typescript"), cx);
        settle(cx);
        assert_eq!(version(), "1.1.0");
        let records = glint_extensions::glint::installed::records(&stand.root);
        let accepted = &records[0].accepted;
        assert!(
            accepted.iter().any(|id| id.contains(&package("tscx"))),
            "{accepted:?}"
        );
    }

    /// With auto-update off: Glint moves to a newer version that asks for nothing new, else
    /// uninstalls; a folder extension of the same id stays.
    #[gpui_kit::test]
    fn withdrawn_versions_are_left(cx: &mut TestAppContext) {
        const NAMES: [(&str, &str); 5] = [
            ("moves", "Moves"),
            ("goes", "Goes"),
            ("asks", "Asks"),
            ("fails", "Fails"),
            ("kept", "Kept"),
        ];
        let stand = Stand::new("withdrawn");
        let (ls, size) = publish_program(&stand.registry, "notes-ls", "1.0.0", b"#!/bin/sh\n");
        let (other, _) = publish_program(&stand.registry, "other-ls", "1.0.0", b"#!/bin/sh\n");
        let program = program_file("notes-ls");
        let files: [(&str, &[u8]); 1] = [(&program, b"#!/bin/sh\n")];
        let npm = &stand.registry;
        let wrong = npm.publish_npm(&package("notes-ls"), "1.0.1", &files, Checksum::Wrong);
        let wrong = wrong.expect("published");
        let same = ("notes-ls", "1.0.0", &*ls);
        let version = |id: &str, version: &str, download: (&str, &str, &str)| {
            let name = NAMES.iter().find(|(of, _)| *of == id).expect(id).1;
            let server = format!("{id}-ls");
            manifest(
                id,
                name,
                version,
                &server,
                name,
                &["markdown"],
                download,
                "",
            )
        };
        for (id, _) in NAMES {
            publish(&stand.store, &version(id, "1.0.0", same), same.0, size);
        }
        let (workspace, cx) = stand.window(searching_launcher(), cx);
        for (id, name) in NAMES {
            install(&workspace, id, name, "1.0.0", cx);
        }
        // The author's own folder extension of `kept`.
        let author = stand.root.with_file_name("author").join("kept");
        write(
            &author.join("glint-extension.json"),
            &version("kept", "9.0.0", same),
        );
        let linked =
            glint_extensions::glint::link_folder(&author, &stand.root, &extensions::host());
        linked.expect("linked");

        set("extensions.autoUpdate", serde_json::json!(false), cx);
        for (id, download) in [
            ("moves", same),
            ("asks", ("other-ls", "1.0.0", &*other)),
            ("fails", ("notes-ls", "1.0.1", &*wrong)),
        ] {
            publish(
                &stand.store,
                &version(id, "1.1.0", download),
                download.0,
                size,
            );
        }
        let store = &stand.store;
        store.withdraw("moves", &["1.0.0"], "It broke Glint.");
        store.withdraw("goes", &["*"], "It sent the person's tokens to a server.");
        store.withdraw("asks", &["1.0.0"], "It deleted files.");
        store.withdraw("fails", &["1.0.0"], "It lost files.");
        store.withdraw("kept", &["*"], "It stole.");
        check_now(cx);
        until(cx, "the withdrawn versions are left", |_| {
            let gone = |id: &str| stand.installed(id).is_none();
            stand.installed("moves").as_deref() == Some("1.1.0")
                && NAMES[1..].iter().all(|(id, _)| gone(id))
                && ["goes", "asks", "fails"]
                    .iter()
                    .all(|id| !stand.root.join(id).exists())
        });
        cx.run_until_parked();
        let told = said(&workspace, cx);
        let mut titles: Vec<&str> = told.iter().map(|said| &*said.title).collect();
        titles.retain(|title| title.starts_with("Glint "));
        titles.sort_unstable();
        assert_eq!(
            titles,
            [
                "Glint moved Moves from 1.0.0 to 1.1.0: It broke Glint.",
                "Glint removed Asks: It deleted files.",
                "Glint removed Fails: It lost files.",
                "Glint removed Goes: It sent the person's tokens to a server.",
                "Glint removed Kept: It stole.",
            ]
        );
        let records = glint_extensions::glint::installed::records(&stand.root);
        let origin = &records
            .iter()
            .find(|record| record.id == "kept")
            .expect("stays")
            .origin;
        // A linked folder is recorded without the `\\?\` that Windows puts before a resolved path.
        let folder = glint_extensions::glint::installed::without_verbatim(&author);
        let folder = glint_extensions::glint::installed::Origin::Folder(folder);
        assert_eq!(*origin, folder);
        assert!(author.join("glint-extension.json").is_file());

        // Review on the newer one marks what it asks for beyond the removed version's.
        let new = review_of("asks", &workspace, cx);
        assert!(new[0].contains(&package("other-ls")), "{new:?}");
    }

    /// At once, whether the newer version is there already or comes now.
    #[gpui_kit::test]
    fn a_withdrawn_versions_server_stops(cx: &mut TestAppContext) {
        let stand = Stand::new("withdrawn-server");
        let (workspace, cx) = served(&stand, searching_launcher(), cx);
        stand.typescript("1.1.0", "tsc", "7.0.3");
        check_now(cx);
        assert_eq!(
            server_line(&workspace, cx),
            running("7.0.2"),
            "an ordinary update"
        );

        stand
            .store
            .withdraw("typescript", &["1.0.0"], "It sent tokens to a server.");
        check_now(cx);
        until(cx, "7.0.3 runs", |cx| {
            server_line(&workspace, cx) == running("7.0.3")
        });

        stand.typescript("1.2.0", "tsc", "7.0.4");
        stand
            .store
            .withdraw("typescript", &["1.1.0"], "It deleted files.");
        check_now(cx);
        until(cx, "7.0.4 runs", |cx| {
            server_line(&workspace, cx) == running("7.0.4")
        });
        until(cx, "the withdrawn version's files go", |_| {
            !stand.downloads().join("7.0.3").exists()
        });
    }

    // ----- counts, ratings and reviews -----

    use glint_app::workspace::store_reviews::{
        DELETE_REVIEW_COMMAND, MORE_REVIEWS_COMMAND, REPORT_REVIEW_COMMAND, RETRY_REVIEW_COMMAND,
        SHOW_REVIEWS_COMMAND, SIGN_IN_COMMAND, SIGN_OUT_COMMAND, StoreDialog, WRITE_REVIEW_COMMAND,
    };
    use glint_base::github as app_github;
    use glint_extensions::store::reviews::Reason;
    use glint_extensions_ui::store_reviews::{self, KEYCHAIN_ITEM};
    use glint_tabs::items::extension_page::PageTab;

    /// An extension of a publisher whose GitHub login is `maker`.
    const NOTES: &str = r#"{ "id": "notes", "name": "Notes", "version": "1.0.0", "publisher": "maker",
        "description": "Notes.", "license": "MIT", "repository": "https://github.com/maker/notes",
        "glint": ">=0.5.0" }"#;

    /// GitHub's tokens kept beside the store's session: neither may reach the store.
    const ACTIONS_TOKEN: &str = "github_pat_actions";
    const CLI_TOKEN: &str = "ghp_of_the_cli";

    /// A folder with a GitHub CLI that is signed in with [`CLI_TOKEN`], as a `PATH`.
    fn gh_path(name: &str) -> std::ffi::OsString {
        let bin = fresh(&format!("reviews-{name}-gh"));
        std::fs::create_dir_all(&bin).expect("bin");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let gh = bin.join("gh");
            std::fs::write(&gh, format!("#!/bin/sh\necho {CLI_TOKEN}\n")).expect("gh");
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        std::env::join_paths([bin]).expect("a PATH")
    }

    /// A window with `notes` in the store and an empty keychain, but for Actions' token.
    fn reviews_setup<'a>(
        cx: &'a mut TestAppContext,
        name: &str,
        store: &StoreStandIn,
    ) -> (
        Entity<Workspace>,
        app_github::MemoryKeychain,
        &'a mut VisualTestContext,
    ) {
        store
            .publish(&[("glint-extension.json", NOTES.as_bytes())])
            .expect("published");
        let project = demo();
        let registry = GlintStandIn::start().expect("npm");
        let root = fresh(&format!("reviews-{name}")).join("extensions");
        let (workspace, cx) =
            store_setup(cx, &project, &root, &registry, store, searching_launcher());
        let keychain = app_github::MemoryKeychain::default();
        keychain.insert(
            app_github::KEYCHAIN_URL,
            "someone",
            ACTIONS_TOKEN.as_bytes(),
        );
        cx.update(|_, cx| {
            app_github::install(
                app_github::GitHubEnv {
                    keychain: app_github::Keychain::Memory(keychain.clone()),
                    path: Some(gh_path(name)),
                    ..app_github::GitHubEnv::default()
                },
                cx,
            )
        });
        (workspace, keychain, cx)
    }

    fn dialog(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Option<Entity<StoreDialog>> {
        cx.update(|_, cx| workspace.read(cx).store_dialog().cloned())
    }

    /// The open dialog, which is the one named `kind`.
    fn dialog_of(
        workspace: &Entity<Workspace>,
        kind: &str,
        cx: &mut VisualTestContext,
    ) -> Entity<StoreDialog> {
        until(cx, kind, |cx| {
            dialog(workspace, cx)
                .is_some_and(|dialog| cx.update(|_, cx| dialog.read(cx).kind() == kind))
        });
        dialog(workspace, cx).expect("open")
    }

    fn no_dialog(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        until(cx, "the dialog closes", |cx| {
            dialog(workspace, cx).is_none()
        });
    }

    /// Approves the open sign-in as `login`, `days` days old, and waits for its end.
    fn approve(
        workspace: &Entity<Workspace>,
        store: &StoreStandIn,
        login: &str,
        days: u64,
        cx: &mut VisualTestContext,
    ) {
        let open = dialog_of(workspace, "sign-in", cx);
        until(cx, "the code", |cx| {
            cx.update(|_, cx| open.read(cx).code().is_some())
        });
        store.approve(login, days);
        until(cx, "signed in", |cx| {
            cx.executor().advance_clock(Duration::from_secs(5));
            cx.update(|_, cx| store_reviews::session(cx).is_some())
        });
    }

    fn problem(open: &Entity<StoreDialog>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| open.read(cx).problem(glint_l10n::Locale::En))
    }

    fn shows(selector: &'static str, cx: &mut VisualTestContext) {
        until(cx, selector, |cx| cx.debug_bounds(selector).is_some());
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        shows(selector, cx);
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, gpui_kit::Modifiers::default());
        cx.run_until_parked();
    }

    /// Shows the reviews of `notes` and waits for them.
    fn show_reviews(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        command(workspace, SHOW_REVIEWS_COMMAND, Some("notes"), cx);
        settle(cx);
        shows("store-reviews", cx);
    }

    /// What the page of `notes` read of its reviews.
    fn read(cx: &mut VisualTestContext) -> glint_extensions::store::reviews::Page {
        cx.update(|_, cx| {
            let read = store_reviews::read_of("notes", cx);
            read.and_then(|read| read.page.clone()).expect("read")
        })
    }

    /// Opens the editor of the person's own review, signed in as `someone`.
    fn write_as_someone(
        workspace: &Entity<Workspace>,
        store: &StoreStandIn,
        cx: &mut VisualTestContext,
    ) -> Entity<StoreDialog> {
        command(workspace, WRITE_REVIEW_COMMAND, Some("notes"), cx);
        approve(workspace, store, "someone", 400, cx);
        dialog_of(workspace, "write", cx)
    }

    fn stars(open: &Entity<StoreDialog>, cx: &mut VisualTestContext) -> u8 {
        cx.update(|_, cx| open.read(cx).stars())
    }

    fn can_submit(open: &Entity<StoreDialog>, cx: &mut VisualTestContext) -> bool {
        cx.update(|_, cx| open.read(cx).can_submit(cx))
    }

    /// `reason=install` for a new install and `reason=update` for an update; nothing about the
    /// person unless signed in; never the GitHub CLI's or Actions' token.
    #[gpui_kit::test]
    fn the_store_learns_only_what_it_needs(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, _, cx) = reviews_setup(cx, "learns", &store);
        command(&workspace, INSTALL_COMMAND, Some("notes"), cx);
        settle(cx);
        store
            .publish(&[(
                "glint-extension.json",
                NOTES.replace("1.0.0", "1.1.0").as_bytes(),
            )])
            .expect("published");
        cx.executor().advance_clock(Duration::from_secs(61 * 60));
        command(&workspace, "glint.extensions.update", Some("notes"), cx);
        settle(cx);
        show_reviews(&workspace, cx);
        let archives: Vec<_> = store
            .requests()
            .into_iter()
            .filter(|line| line.contains("/a/"))
            .collect();
        assert_eq!(
            archives,
            [
                "GET /a/notes-1.0.0.tar.gz?reason=install",
                "GET /a/notes-1.1.0.tar.gz?reason=update"
            ]
        );
        for asked in store.asked() {
            assert_eq!(asked.authorization, None, "{}", asked.line);
            assert_eq!(asked.body, "", "{}", asked.line);
        }

        command(&workspace, SIGN_IN_COMMAND, None, cx);
        approve(&workspace, &store, "someone", 400, cx);
        command(&workspace, WRITE_REVIEW_COMMAND, Some("notes"), cx);
        dialog_of(&workspace, "write", cx);
        for asked in store.asked() {
            let sent = format!("{:?} {}", asked.authorization, asked.body);
            assert!(!sent.contains(ACTIONS_TOKEN), "{}", asked.line);
            assert!(!sent.contains(CLI_TOKEN), "{}", asked.line);
            // GitHub's token of the store's own app goes to the store once.
            assert_eq!(
                sent.contains("gho_"),
                asked.line == "POST /session",
                "{}",
                asked.line
            );
        }
    }

    /// The sign-in's words about the store's own app, its code, the session in the keychain; Esc
    /// closes it; signing out forgets the session.
    #[gpui_kit::test]
    fn sign_in_to_the_store(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, keychain, cx) = reviews_setup(cx, "sign-in", &store);
        command(&workspace, SIGN_IN_COMMAND, None, cx);
        dialog_of(&workspace, "sign-in", cx);
        cx.simulate_keystrokes("escape");
        no_dialog(&workspace, cx);

        command(&workspace, SIGN_IN_COMMAND, None, cx);
        let open = dialog_of(&workspace, "sign-in", cx);
        shows("store-sign-in-code", cx);
        assert_eq!(
            cx.update(|_, cx| open.read(cx).code().map(str::to_owned))
                .as_deref(),
            Some("WDJB-MJHT")
        );
        assert_eq!(
            cx.update(|_, cx| open.read(cx).description(glint_l10n::Locale::En)),
            "This sign-in is for the extension store only, apart from GitHub Actions. GitHub \
             gives Glint a token that can only read your public profile. Glint sends it once to \
             extensions.tryglint.dev, which reads your login and discards it."
        );
        click("store-dialog-submit", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("WDJB-MJHT".to_string())
        );
        assert_eq!(
            cx.opened_url(),
            Some(format!("{}/login/device", store.url()))
        );

        // Refused on GitHub: said, and Try Again gets another code.
        store.deny_sign_in();
        until(cx, "the refusal", |cx| {
            cx.executor().advance_clock(Duration::from_secs(5));
            problem(&open, cx).as_deref() == Some("GitHub was told no.")
        });
        // GitHub gives no code: said, with Try Again.
        store.set_offline(true);
        click("store-dialog-retry", cx);
        until(cx, "no code", |cx| {
            problem(&open, cx).is_some_and(|why| why.contains("could not reach"))
        });
        store.set_offline(false);
        click("store-dialog-retry", cx);
        approve(&workspace, &store, "someone", 400, cx);
        no_dialog(&workspace, cx);
        let (login, session) = keychain.get(KEYCHAIN_ITEM).expect("kept");
        assert_eq!(login, "someone");
        assert_eq!(session, b"session-someone");

        // The next run reads it from the keychain, and signs nobody in again.
        cx.update(|_, cx| cx.set_global(store_reviews::ReviewsState::default()));
        show_reviews(&workspace, cx);
        shows("store-reviews-write", cx);

        command(&workspace, SIGN_OUT_COMMAND, None, cx);
        assert!(keychain.get(KEYCHAIN_ITEM).is_none());
        assert!(keychain.get(app_github::KEYCHAIN_URL).is_some());
        shows("store-reviews-sign-in", cx);

        // A session the store does not take any more is forgotten.
        command(&workspace, SIGN_IN_COMMAND, None, cx);
        approve(&workspace, &store, "someone", 400, cx);
        shows("store-reviews-write", cx);
        store.end_sessions();
        command(&workspace, WRITE_REVIEW_COMMAND, Some("notes"), cx);
        dialog_of(&workspace, "sign-in", cx);
        assert!(keychain.get(KEYCHAIN_ITEM).is_none());
    }

    /// The newest twenty, then the rest, by the command and the button.
    #[gpui_kit::test]
    fn reviews_are_read_a_page_at_a_time(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let add = |n: u64| store.add_review("notes", &format!("person-{n}"), 4, "Fine.");
        let ids: Vec<String> = (1..=23).map(add).collect();
        let (workspace, _, cx) = reviews_setup(cx, "read", &store);
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(4000.)));
        show_reviews(&workspace, cx);
        let tab = cx.update(|_, cx| workspace.read(cx).extension_pages(cx)[0].read(cx).tab());
        assert_eq!(tab, PageTab::Reviews);
        shows("store-reviews-rating", cx);
        shows("store-reviews-sign-in", cx);
        let newest: Vec<&String> = ids.iter().rev().collect();
        let shown = |cx: &mut VisualTestContext| -> Vec<String> {
            read(cx)
                .reviews
                .into_iter()
                .map(|review| review.id)
                .collect()
        };
        assert_eq!(shown(cx).iter().collect::<Vec<_>>(), newest[..20]);
        command(&workspace, MORE_REVIEWS_COMMAND, None, cx);
        until(cx, "the rest", |cx| {
            shown(cx).iter().collect::<Vec<_>>() == newest
        });
        command(&workspace, RETRY_REVIEW_COMMAND, None, cx);
        until(cx, "read again", |cx| shown(cx).len() == 20);
        click("store-reviews-more", cx);
        until(cx, "the rest again", |cx| shown(cx).len() == 23);
    }

    /// The keys, the stars and the buttons of the editor, from the first review to Delete, which
    /// asks first.
    #[gpui_kit::test]
    fn a_review_is_written_edited_and_deleted(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, _, cx) = reviews_setup(cx, "written", &store);
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(1400.)));
        show_reviews(&workspace, cx);
        let open = write_as_someone(&workspace, &store, cx);
        assert!(!can_submit(&open, cx), "no star");
        cx.simulate_keystrokes("4");
        assert_eq!(stars(&open, cx), 4);
        for (text, fits) in [
            ("й".repeat(1001), false),
            ("й".repeat(1000), true),
            ("Does what it says.".to_string(), true),
        ] {
            cx.update(|window, cx| open.update(cx, |open, cx| open.set_text(&text, window, cx)));
            cx.run_until_parked();
            assert_eq!(
                can_submit(&open, cx),
                fits,
                "{} letters",
                text.chars().count()
            );
        }
        click("store-dialog-submit", cx);
        no_dialog(&workspace, cx);
        let own = |cx: &mut VisualTestContext| read(cx).you.and_then(|you| you.review);
        let mine = own(cx).expect("written");
        assert_eq!((mine.stars, &*mine.text), (4, "Does what it says."));
        assert!(read(cx).reviews.iter().any(|review| review.id == mine.id));

        // Edit Your Review starts from it. The star clicked is the rating, a filled one too.
        click("store-reviews-edit", cx);
        let edit = dialog_of(&workspace, "write", cx);
        assert_eq!(stars(&edit, cx), 4);
        for star in [3_u8, 5, 5, 1, 1, 2] {
            shows("store-review-stars", cx);
            let row = cx.debug_bounds("store-review-stars").expect("the stars");
            let x = row.left() + row.size.width * ((f32::from(star) - 0.5) / 5.);
            let at = gpui_kit::point(x, row.center().y);
            cx.simulate_click(at, gpui_kit::Modifiers::default());
            cx.run_until_parked();
            assert_eq!(stars(&edit, cx), star);
        }
        cx.simulate_keystrokes("5 enter");
        no_dialog(&workspace, cx);
        until(cx, "the edit", |cx| {
            own(cx).is_some_and(|review| review.stars == 5 && review.edited)
        });

        // Closed while it is sent: the review is posted all the same, and the page says so.
        click("store-reviews-edit", cx);
        let sent = dialog_of(&workspace, "write", cx);
        cx.simulate_keystrokes("1");
        cx.update(|_, cx| {
            sent.update(cx, |dialog, cx| {
                dialog.submit(cx);
                dialog.cancel(cx);
            })
        });
        no_dialog(&workspace, cx);
        until(cx, "what was sent", |cx| {
            own(cx).is_some_and(|review| review.stars == 1)
        });

        command(&workspace, DELETE_REVIEW_COMMAND, None, cx);
        dialog_of(&workspace, "delete", cx);
        assert!(
            cx.debug_bounds("dialog-close").is_none(),
            "a question has no ×"
        );
        click("store-dialog-submit", cx);
        no_dialog(&workspace, cx);
        until(cx, "deleted", |cx| own(cx).is_none());
        shows("store-reviews-write", cx);
    }

    /// A reason first, and once for each account.
    #[gpui_kit::test]
    fn a_review_is_reported_with_a_reason_once(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let id = store.add_review("notes", "person", 4, "Fine.");
        let (workspace, _, cx) = reviews_setup(cx, "reported", &store);
        show_reviews(&workspace, cx);
        command(&workspace, SIGN_IN_COMMAND, None, cx);
        approve(&workspace, &store, "someone", 400, cx);
        no_dialog(&workspace, cx);
        let report = |reason: Reason, cx: &mut VisualTestContext| {
            command(&workspace, REPORT_REVIEW_COMMAND, Some(&id), cx);
            let open = dialog_of(&workspace, "report", cx);
            assert!(!can_submit(&open, cx));
            cx.update(|_, cx| open.update(cx, |open, cx| open.set_reason(reason, cx)));
            click("store-dialog-submit", cx);
            open
        };
        report(Reason::Spam, cx);
        no_dialog(&workspace, cx);
        let again = report(Reason::Abuse, cx);
        until(cx, "the refusal", |cx| {
            problem(&again, cx).as_deref() == Some("You reported this review already.")
        });
        assert!(!cx.update(|_, cx| again.read(cx).may_try_again()));
    }

    /// The line why in place of the button; the command says it too.
    #[gpui_kit::test]
    fn who_may_not_rate_is_told_why(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, _, cx) = reviews_setup(cx, "may-not", &store);
        show_reviews(&workspace, cx);
        for (login, days, why) in [
            (
                "maker",
                400,
                "You publish this extension, so you cannot rate it.",
            ),
            (
                "young",
                12,
                "GitHub accounts can rate once they are 30 days old (yours: 12 days).",
            ),
        ] {
            command(&workspace, SIGN_OUT_COMMAND, None, cx);
            command(&workspace, SIGN_IN_COMMAND, None, cx);
            approve(&workspace, &store, login, days, cx);
            shows("store-reviews-refused", cx);
            assert!(cx.debug_bounds("store-reviews-write").is_none());
            command(&workspace, WRITE_REVIEW_COMMAND, Some("notes"), cx);
            until(cx, why, |cx| {
                said(&workspace, cx).iter().any(|said| said.title == why)
            });
            assert!(dialog(&workspace, cx).is_none());
        }
    }

    /// What stands in the way of a review is said in its editor, with the button that helps, and
    /// nothing typed is lost.
    #[gpui_kit::test]
    fn the_editor_keeps_what_was_typed_and_says_why(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, _, cx) = reviews_setup(cx, "why", &store);
        show_reviews(&workspace, cx);
        let types = |stars: &str, text: &str, cx: &mut VisualTestContext| {
            let open = dialog_of(&workspace, "write", cx);
            cx.update(|window, cx| open.update(cx, |open, cx| open.set_text(text, window, cx)));
            // Without a redraw after the stars Post would still be dimmed.
            cx.simulate_keystrokes(stars);
            open
        };
        let posted = |stars: u8, text: &str, cx: &mut VisualTestContext| {
            no_dialog(&workspace, cx);
            until(cx, text, |cx| {
                let mine = read(cx).you.and_then(|you| you.review);
                mine.is_some_and(|mine| (mine.stars, &*mine.text) == (stars, text))
            });
        };
        write_as_someone(&workspace, &store, cx);
        let open = types("3", "Does what it says.", cx);

        // The network fails: Try Again posts what was typed.
        store.set_offline(true);
        click("store-dialog-submit", cx);
        until(cx, "the failure", |cx| problem(&open, cx).is_some());
        assert!(cx.update(|_, cx| open.read(cx).may_try_again()));
        store.set_offline(false);
        click("store-dialog-retry", cx);
        posted(3, "Does what it says.", cx);

        // The session ends: after the new sign-in the editor has what was typed, not the review
        // that is posted.
        let signs_in_again = |open: &Entity<StoreDialog>, cx: &mut VisualTestContext| {
            store.end_sessions();
            click("store-dialog-submit", cx);
            until(cx, "the end of the session", |cx| {
                let over = "Your sign-in to the extension store is over.";
                problem(open, cx).as_deref() == Some(over)
            });
            click("store-dialog-sign-in", cx);
        };
        click("store-reviews-edit", cx);
        let open = types("2", "Not any more.", cx);
        signs_in_again(&open, cx);
        approve(&workspace, &store, "someone", 400, cx);
        let open = dialog_of(&workspace, "write", cx);
        assert_eq!(stars(&open, cx), 2);
        click("store-dialog-submit", cx);
        posted(2, "Not any more.", cx);

        // The same, and the store cannot be reached right after the new sign-in.
        click("store-reviews-edit", cx);
        let open = types("4", "Better now.", cx);
        signs_in_again(&open, cx);
        let sign_in = dialog_of(&workspace, "sign-in", cx);
        store.approve("someone", 400);
        store.set_offline(true);
        cx.update(|_, cx| {
            let session = glint_extensions::store::reviews::Session {
                login: "someone".into(),
                token: "session-someone".into(),
            };
            let signed = glint_app::workspace::store_reviews::StoreDialogEvent::SignedIn(session);
            sign_in.update(cx, |_, cx| cx.emit(signed));
        });
        let open = dialog_of(&workspace, "write", cx);
        assert_eq!(stars(&open, cx), 4);
        assert!(problem(&open, cx).is_some());

        // The account is not the one the page read about any more: nothing to try again.
        store.set_offline(false);
        store.approve("someone", 3);
        command(&workspace, RETRY_REVIEW_COMMAND, None, cx);
        until(cx, "the refusal", |cx| {
            problem(&open, cx).as_deref()
                == Some("GitHub accounts can rate once they are 30 days old (yours: 3 days).")
        });
        assert!(!can_submit(&open, cx));
        assert!(!cx.update(|_, cx| open.read(cx).may_try_again()));
        until(cx, "no Try Again", |cx| {
            cx.debug_bounds("store-dialog-retry").is_none()
        });
    }

    /// A review the team hid shows to its author alone, with a line that says so; its editor and
    /// Delete do not promise what will not be.
    #[gpui_kit::test]
    fn a_hidden_review_says_so_to_its_author(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, _, cx) = reviews_setup(cx, "hidden", &store);
        write_as_someone(&workspace, &store, cx);
        cx.simulate_keystrokes("5 enter");
        no_dialog(&workspace, cx);
        let mine = read(cx).you.and_then(|you| you.review).expect("written");
        store.hide_review(&mine.id);
        show_reviews(&workspace, cx);
        shows("store-review-hidden", cx);
        for (kind, run, says) in [
            (
                "write",
                WRITE_REVIEW_COMMAND,
                "The store's team hid this review. Only you see it.",
            ),
            (
                "delete",
                DELETE_REVIEW_COMMAND,
                "Its stars and text go from the store. The store's team hid it, so you cannot \
                 post another in its place.",
            ),
        ] {
            command(&workspace, run, Some("notes"), cx);
            let open = dialog_of(&workspace, kind, cx);
            let said = cx.update(|_, cx| open.read(cx).description(glint_l10n::Locale::En));
            assert_eq!(said, says);
            cx.simulate_keystrokes("escape");
            no_dialog(&workspace, cx);
        }
        command(&workspace, SIGN_OUT_COMMAND, None, cx);
        until(cx, "nobody else sees it", |cx| {
            cx.debug_bounds("store-review-hidden").is_none()
        });
    }

    /// A store without reviews (its worker has no database, this Glint no client id) shows no
    /// Reviews tab, and the commands say why.
    #[gpui_kit::test]
    fn no_reviews_where_the_store_has_none(cx: &mut TestAppContext) {
        let store = StoreStandIn::start().expect("store");
        let (workspace, _, cx) = reviews_setup(cx, "none", &store);
        let without = glint_extensions::store::Store {
            sign_in: None,
            ..store.store()
        };
        store.serve_no_reviews();
        cx.update(|_, cx| extensions_store::use_store(without, cx));
        command(&workspace, SHOW_REVIEWS_COMMAND, Some("notes"), cx);
        settle(cx);
        shows("extension-page-details", cx);
        assert!(cx.debug_bounds("store-reviews").is_none());
        until(cx, "why there are none", |cx| {
            said(&workspace, cx)
                .iter()
                .any(|said| said.title == "The extension store has no reviews yet")
        });
        // One that the store does not have, and so nobody can review.
        command(&workspace, WRITE_REVIEW_COMMAND, Some("elsewhere"), cx);
        assert!(said(&workspace, cx).iter().any(|said| {
            said.title == "elsewhere is not in the extension store, so it has no reviews"
        }));
        command(&workspace, SIGN_IN_COMMAND, None, cx);
        assert!(dialog(&workspace, cx).is_none());
        assert!(
            said(&workspace, cx)
                .iter()
                .any(|said| said.title
                    == "This build of Glint cannot sign in to the extension store.")
        );
    }
}
/// The Open VSX tab shows the answer Glint already has at once, with no
/// "Searching…",
/// and asks Open VSX again in the background only for one over an hour old.
mod open_vsx_cache {
    use super::*;
    use std::sync::{Arc, Mutex};

    use glint_extensions::openvsx::{Answer, Listing};
    use glint_extensions::store::Time;
    use glint_extensions_ui::extensions_picker::SearchOverride;
    use glint_tabs::items::extensions::ExtensionsList;

    type Found = Result<Vec<Listing>, &'static str>;

    /// A stand-in for Open VSX: what it answers, and the queries it was asked.
    #[derive(Clone)]
    struct Registry {
        answer: Arc<Mutex<Found>>,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Registry {
        fn new(found: Found, cx: &mut VisualTestContext) -> Self {
            let registry = Self {
                answer: Arc::new(Mutex::new(found)),
                asked: Arc::default(),
            };
            let (answer, asked) = (registry.answer.clone(), registry.asked.clone());
            cx.update(|_, cx| {
                cx.set_global(SearchOverride(Arc::new(move |query: &str| {
                    asked.lock().expect("asked").push(query.to_string());
                    answer
                        .lock()
                        .expect("answer")
                        .clone()
                        .map_err(anyhow::Error::msg)
                })))
            });
            registry
        }

        fn answers(&self, found: Found) {
            *self.answer.lock().expect("answer") = found;
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().expect("asked").clone()
        }
    }

    fn listing(name: &str, downloads: u64) -> Listing {
        Listing {
            namespace: "acme".into(),
            name: name.into(),
            version: "1.0.0".into(),
            display_name: format!("Acme {name}"),
            description: format!("The {name} theme."),
            downloads,
        }
    }

    fn listings(names: &[&str]) -> Vec<Listing> {
        names
            .iter()
            .enumerate()
            .map(|(ix, name)| listing(name, 1000 - ix as u64))
            .collect()
    }

    /// Two hours ago: past the hour an answer stays fresh.
    fn two_hours_ago() -> Time {
        Time(Time::now().0 - 2 * 60 * 60)
    }

    fn keep(query: &str, names: &[&str], asked: Time, cx: &mut VisualTestContext) {
        let answer = Answer {
            listings: listings(names),
            asked,
        };
        cx.update(|_, cx| glint_extensions_ui::open_vsx::keep(query, answer, cx));
    }

    /// Opens the Extensions window on Open VSX and runs nothing after: what
    /// it holds now is what the first frame draws.
    fn open_tab(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                if ws.extensions_picker().is_some() {
                    ws.close_extensions_picker(window, cx);
                }
                ws.open_extensions_picker("@openvsx ", window, cx);
            })
        });
    }

    /// The open window's view.
    fn window_view(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Entity<ExtensionsList> {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .extensions_picker()
                .expect("open")
                .clone()
        })
    }

    fn close(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.close_extensions_picker(window, cx))
        });
        cx.run_until_parked();
    }

    fn type_query(workspace: &Entity<Workspace>, query: &str, cx: &mut VisualTestContext) {
        let view = window_view(workspace, cx);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.set_text(&format!("@openvsx {query}"), window, cx)
            });
        });
    }

    /// Selects the row at `ix` of what [`shown`] lists (0 is the heading).
    fn select(workspace: &Entity<Workspace>, ix: usize, cx: &mut VisualTestContext) {
        let target = shown(workspace, cx).rows[ix].clone();
        for _ in 0..40 {
            if shown(workspace, cx).selected.as_ref() == Some(&target) {
                return;
            }
            cx.simulate_keystrokes("down");
        }
        panic!("no row {target}: {:?}", shown(workspace, cx).rows);
    }

    /// Past the pause in typing, and Open VSX answered.
    fn settle(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }

    /// What the open window shows: its headings and extensions (none while it has no extension),
    /// what its group says, and the selected row.
    struct Shown {
        rows: Vec<String>,
        status: Option<String>,
        selected: Option<String>,
    }

    fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Shown {
        let view = window_view(workspace, cx);
        cx.update(|_, cx| {
            let content = view.read(cx).content();
            assert!(content.query().openvsx, "on Open VSX");
            let (notes, mut rows): (Vec<String>, Vec<String>) = content
                .row_labels()
                .into_iter()
                .partition(|label| label.starts_with("~ "));
            if rows.iter().all(|row| row.starts_with("# ")) {
                rows.clear();
            }
            let said = notes.first().map(|note| note[2..].to_string());
            Shown {
                rows,
                status: said,
                selected: content
                    .has_selection()
                    .then(|| content.selected_label())
                    .flatten(),
            }
        })
    }

    fn rows(names: &[&str]) -> Vec<String> {
        std::iter::once("# Popular Themes on Open VSX".to_string())
            .chain(names.iter().map(|name| format!("Acme {name}")))
            .collect()
    }

    /// Within the hour nothing is asked again. Later the rows still show at once, and are asked
    /// for behind them: the selection stays on its row, and the list where the wheel left it.
    #[gpui_kit::test]
    fn a_kept_answer_shows_at_once_and_refreshes_when_stale(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px};
        let (workspace, cx) = setup(cx, None);
        let registry = Registry::new(Ok(listings(&["nord", "dracula"])), cx);
        open_tab(&workspace, cx);
        let first = shown(&workspace, cx);
        assert_eq!(first.rows, [] as [String; 0]);
        assert_eq!(first.status.as_deref(), Some("Searching…"));
        settle(cx);
        open_tab(&workspace, cx);
        assert_eq!(shown(&workspace, cx).rows, rows(&["nord", "dracula"]));
        settle(cx);
        assert_eq!(registry.asked(), [""]);

        registry.answers(Ok(listings(&["dracula"])));
        type_query(&workspace, "dracula", cx);
        settle(cx);
        open_tab(&workspace, cx);
        type_query(&workspace, "dracula", cx);
        assert_eq!(shown(&workspace, cx).rows, ["# Open VSX", "Acme dracula"]);
        settle(cx);
        assert_eq!(registry.asked(), ["", "dracula"]);

        let themes: Vec<String> = (0..30).map(|n| format!("theme{n:02}")).collect();
        let mut themes: Vec<&str> = themes.iter().map(String::as_str).collect();
        keep("", &themes, two_hours_ago(), cx);
        open_tab(&workspace, cx);
        assert_eq!(shown(&workspace, cx).rows, rows(&themes));
        select(&workspace, 2, cx);
        frame(cx);
        let row = cx.debug_bounds("open-vsx-acme.theme00").expect("drawn");
        assert!(!drawn("open-vsx-acme.theme29", cx));
        cx.simulate_event(ScrollEvent {
            position: row.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-4000.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: Default::default(),
        });
        frame(cx);
        assert!(drawn("open-vsx-acme.theme29", cx));
        themes.insert(1, "gruvbox");
        themes.remove(6);
        registry.answers(Ok(listings(&themes)));
        settle(cx);
        frame(cx);
        assert_eq!(registry.asked(), ["", "dracula", ""]);
        let refreshed = shown(&workspace, cx);
        assert_eq!(refreshed.rows, rows(&themes));
        assert_eq!(refreshed.selected.as_deref(), Some("Acme theme01"));
        assert!(drawn("open-vsx-acme.theme29", cx) && !drawn("open-vsx-acme.theme00", cx));
        open_tab(&workspace, cx);
        settle(cx);
        assert_eq!(registry.asked().len(), 3, "fresh again");
    }

    /// With no store list ever kept, the tab asks the store for it, off the UI thread, so its rows
    /// point to Glint's extensions, and the selection stays. Offline, the rows say their downloads,
    /// and the next opening asks again.
    #[gpui_kit::test]
    fn the_tab_reads_the_stores_list_to_point_to_glint(cx: &mut TestAppContext) {
        use glint_extensions::store::stand_in::StoreStandIn;
        use glint_extensions_ui::extensions_store;
        let (workspace, cx) = setup(cx, None);
        cx.executor().allow_parking();
        let store = StoreStandIn::start().expect("store");
        let manifest = br#"{ "id": "nordic", "name": "Nordic", "version": "1.0.0",
            "publisher": "glint", "description": "Nord.", "license": "MIT",
            "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
            "standsInFor": ["acme.dracula"],
            "contributes": { "themes": [{ "label": "Nordic", "uiTheme": "vs-dark",
                "path": "nordic.json" }] } }"#;
        store
            .publish(&[("glint-extension.json", manifest), ("nordic.json", b"{}")])
            .expect("published");
        let root = glint_platform::temp::run_dir("glint-app-open-vsx-store-list");
        std::fs::remove_dir_all(&root).ok();
        cx.update(|_, cx| {
            glint_base::extensions::set_glint_extensions_dir(root.clone(), cx);
            extensions_store::use_store(store.store(), cx);
        });
        keep("", &["nord", "dracula"], Time::now(), cx);
        let _registry = Registry::new(Ok(listings(&["nord", "dracula"])), cx);
        let note = |cx: &mut VisualTestContext| {
            let view = window_view(&workspace, cx);
            cx.update(|_, cx| view.read(cx).content().selected_note())
        };
        let asked = |cx: &mut VisualTestContext| {
            let looking = cx.update(|_, cx| extensions_store::peek(cx).is_some_and(|s| s.loading));
            (store.index_requests(), looking)
        };

        store.set_offline(true);
        open_tab(&workspace, cx);
        select(&workspace, 2, cx);
        until(cx, "the store did not answer", |cx| asked(cx) == (1, false));
        assert_eq!(note(cx).as_deref(), Some("\u{2193} 999"));
        close(&workspace, cx);

        store.set_offline(false);
        open_tab(&workspace, cx);
        select(&workspace, 2, cx);
        until(cx, "the pointer", |cx| {
            note(cx).as_deref() == Some("Glint's Nordic extension does this")
        });
        assert_eq!(
            shown(&workspace, cx).selected.as_deref(),
            Some("Acme dracula")
        );
        assert_eq!(asked(cx), (2, false));
        close(&workspace, cx);

        // A later start reads the list kept on disk: nothing is asked.
        close(&workspace, cx);
        cx.update(|_, cx| extensions_store::use_store(store.store(), cx));
        open_tab(&workspace, cx);
        select(&workspace, 2, cx);
        until(cx, "the pointer from the kept list", |cx| {
            note(cx).as_deref() == Some("Glint's Nordic extension does this")
        });
        assert_eq!(asked(cx), (2, false));
        close(&workspace, cx);

        // Kept now: opening again asks nothing.
        open_tab(&workspace, cx);
        select(&workspace, 2, cx);
        settle(cx);
        assert_eq!(asked(cx), (2, false));
        assert_eq!(
            note(cx).as_deref(),
            Some("Glint's Nordic extension does this")
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// Draws the window twice: a wheel scroll shows on the frame after it.
    fn frame(cx: &mut VisualTestContext) {
        use gpui_kit::test::TestWindowExt as _;
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }

    /// Whether the row of `acme.<name>` is drawn.
    fn drawn(name: &'static str, cx: &mut VisualTestContext) -> bool {
        cx.debug_bounds(name).is_some()
    }

    /// They are never really none: an empty answer is a fault of the moment, and the next opening
    /// asks again.
    #[gpui_kit::test]
    fn an_empty_answer_keeps_the_most_downloaded_themes(cx: &mut TestAppContext) {
        let (workspace, cx) = setup(cx, None);
        keep("", &["nord", "dracula"], two_hours_ago(), cx);
        let registry = Registry::new(Ok(Vec::new()), cx);
        for asked in [1, 2] {
            open_tab(&workspace, cx);
            settle(cx);
            assert_eq!(shown(&workspace, cx).rows, rows(&["nord", "dracula"]));
            assert_eq!(registry.asked().len(), asked);
        }
    }
}

// ----- the Extensions view -----

mod extensions_view {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use glint_base::extensions;
    use glint_extensions_ui::extensions_picker::{
        DownloadOverride, ExtensionRef, ExtensionsOutcome, SearchOverride,
    };
    use glint_extensions_ui::extensions_store;
    use glint_tabs::items::extension_page::{Documents, DocumentsOverride, ExtensionPage, PageTab};
    use glint_tabs::items::extensions::{ExtensionsItem, ExtensionsList};

    use glint_app::workspace::markdown_preview::Placement;
    use glint_extensions::openvsx::Listing;
    use glint_extensions::store::stand_in::StoreStandIn;
    use gpui_kit::Modifiers;

    const VIEW: &str = "workbench.view.extensions";

    /// A folder of this test's own, empty.
    fn fresh(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-app-extensions-view-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::canonicalize(&dir).expect("canonical")
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    fn theme_manifest(id: &str, name: &str, description: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "name": "{name}", "version": "1.0.0", "publisher": "me",
                 "description": "{description}", "license": "MIT",
                 "repository": "https://example.com/{id}", "glint": ">=0.5.0",
                 "contributes": {{ "themes": [{{ "label": "{name}", "uiTheme": "vs-dark",
                     "path": "theme.json" }}] }} }}"#
        )
    }

    /// Links a Glint extension with a color theme into `root`.
    fn linked(root: &Path, dir: &Path, id: &str, name: &str, description: &str) {
        let folder = dir.join(id);
        write(
            &folder.join("glint-extension.json"),
            &theme_manifest(id, name, description),
        );
        write(
            &folder.join("theme.json"),
            r##"{ "colors": { "editor.background": "#141018" } }"##,
        );
        glint_extensions::glint::link_folder(&folder, root, &extensions::host())
            .unwrap_or_else(|error| panic!("{id}: {error}"));
    }

    /// An extension of another editor, or one Glint installed, in `dir`, with
    /// a color theme (`themed`) or code only.
    fn editor_extension(
        name: &str,
        source: glint_extensions::Source,
        themed: bool,
        dir: PathBuf,
    ) -> glint_extensions::Extension {
        let contributes = if themed {
            format!(
                r#""contributes": {{ "themes": [{{ "label": "{name}", "uiTheme": "vs-dark",
                     "path": "./a.json" }}] }}"#
            )
        } else {
            r#""main": "./main.js""#.to_string()
        };
        let id = name.to_lowercase().replace(' ', "-");
        glint_extensions::Extension {
            manifest: glint_extensions::Manifest::parse(
                Path::new("ext"),
                &format!(
                    r#"{{ "publisher": "acme", "name": "{id}", "displayName": "{name}",
                         "version": "2.0.0", {contributes} }}"#
                ),
                None,
            )
            .expect("manifest"),
            dir,
            source,
        }
    }

    /// Another editor's extension that gives Rust snippets and nothing else.
    fn snippets_extension(name: &str) -> glint_extensions::Extension {
        let mut extension = editor_extension(
            name,
            glint_extensions::Source::VsCode,
            false,
            PathBuf::from("ext"),
        );
        extension.manifest = glint_extensions::Manifest::parse(
            Path::new("ext"),
            r#"{ "publisher": "acme", "name": "snips", "displayName": "Acme Snips",
                 "version": "1.0.0", "contributes": { "snippets": [
                   { "language": "rust", "path": "./rust.json" } ] } }"#,
            None,
        )
        .expect("manifest");
        extension
    }

    fn listing(title: &str) -> Listing {
        Listing {
            namespace: "acme".into(),
            name: title.to_lowercase().replace(' ', "-"),
            version: "1.0.0".into(),
            display_name: title.to_string(),
            description: "A theme.".into(),
            downloads: 1200,
        }
    }

    struct Fixture {
        /// The folder Glint's extensions are in.
        root: PathBuf,
        store: StoreStandIn,
        /// What Open VSX was asked.
        asked: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl Fixture {
        fn asked(&self) -> Vec<String> {
            self.asked.lock().expect("asked").clone()
        }

        /// How often the store and Open VSX were asked.
        fn asks(&self) -> (usize, usize) {
            (self.store.index_requests(), self.asked().len())
        }
    }

    /// A workspace on `project` with the Glint extensions Dusk and Nord
    /// linked, three of another editor's kind, a stand-in store with
    /// Borealis and Quartz, and an Open VSX that answers two themes
    /// without a README.
    fn view_setup<'a>(
        cx: &'a mut TestAppContext,
        project: &Project,
        name: &str,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext, Fixture) {
        cx.executor().allow_parking();
        let (workspace, cx) = setup(cx, Some(project.root()));
        let dir = fresh(name);
        let root = dir.join("extensions");
        linked(&root, &dir, "dusk", "Dusk", "A dusk theme.");
        linked(&root, &dir, "nord", "Nord", "A north theme.");
        let store = StoreStandIn::start().expect("stand-in store");
        for (id, title) in [("borealis", "Borealis"), ("quartz", "Quartz")] {
            store
                .publish(&[
                    (
                        "glint-extension.json",
                        theme_manifest(id, title, "From the store.").as_bytes(),
                    ),
                    ("theme.json", b"{}"),
                ])
                .expect("published");
        }
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        let source = store.store();
        let at = root.clone();
        cx.update(|_, cx| {
            extensions::set_glint_extensions_dir(at, cx);
            extensions::set_extensions(
                vec![
                    editor_extension(
                        "Acme Own",
                        glint_extensions::Source::Glint,
                        true,
                        PathBuf::from("ext"),
                    ),
                    editor_extension(
                        "Acme Palette",
                        glint_extensions::Source::VsCode,
                        true,
                        PathBuf::from("ext"),
                    ),
                    editor_extension(
                        "Acme Code",
                        glint_extensions::Source::Cursor,
                        false,
                        PathBuf::from("ext"),
                    ),
                ],
                cx,
            );
            extensions_store::use_store(source, cx);
            cx.set_global(SearchOverride(Arc::new(move |query: &str| {
                seen.lock().expect("asked").push(query.to_string());
                Ok(vec![listing("Acme Sepia"), listing("Acme Slate")])
            })));
            cx.set_global(DocumentsOverride(Arc::new(|_: &str, _: &str| {
                Ok(Documents::default())
            })));
        });
        until(cx, "Glint's extensions are read", |cx| {
            cx.update(|_, cx| extensions::glint_extensions(cx).len() == 2)
        });
        let fixture = Fixture { root, store, asked };
        (workspace, cx, fixture)
    }

    fn frame(cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.render_frame(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }

    /// Lets a search wait out its pause in typing and answer.
    fn let_it_ask(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        frame(cx);
    }

    fn run(workspace: &Entity<Workspace>, command: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
        frame(cx);
    }

    fn view(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ExtensionsList> {
        cx.update(|_, cx| workspace.read(cx).extensions_view(cx))
            .expect("the Extensions view")
    }

    fn labels(view: &Entity<ExtensionsList>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| view.read(cx).content().row_labels())
    }

    /// The extensions listed, headings and notes aside.
    fn names(view: &Entity<ExtensionsList>, cx: &mut VisualTestContext) -> Vec<String> {
        labels(view, cx)
            .into_iter()
            .filter(|label| !label.starts_with("# ") && !label.starts_with("~ "))
            .collect()
    }

    fn selected(view: &Entity<ExtensionsList>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| view.read(cx).content().selected_label())
    }

    fn typed(view: &Entity<ExtensionsList>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| view.read(cx).text(cx).to_string())
    }

    fn set_text(view: &Entity<ExtensionsList>, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| view.update(cx, |view, cx| view.set_text(text, window, cx)));
        frame(cx);
    }

    fn searching(view: &Entity<ExtensionsList>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| view.read(cx).search_focused(window, cx))
    }

    fn keys(cx: &mut VisualTestContext, keystrokes: &str) {
        cx.simulate_keystrokes(keystrokes);
        frame(cx);
    }

    /// Selects the row labelled `label` with the keys.
    fn select(view: &Entity<ExtensionsList>, label: &str, cx: &mut VisualTestContext) {
        for key in ["down", "up"] {
            for _ in 0..30 {
                if selected(view, cx).as_deref() == Some(label) {
                    return;
                }
                keys(cx, key);
            }
        }
        panic!("no row {label}: {:?}", labels(view, cx));
    }

    /// The view open, with the store's rows and Open VSX's.
    fn opened(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ExtensionsList> {
        run(workspace, VIEW, cx);
        let view = view(workspace, cx);
        let_it_ask(cx);
        until(cx, "the store's and Open VSX's rows", |cx| {
            let names = names(&view, cx);
            names.contains(&"Borealis".to_string()) && names.contains(&"Acme Sepia".to_string())
        });
        frame(cx);
        view
    }

    /// The place of the row labelled `label`.
    fn row(view: &Entity<ExtensionsList>, label: &str, cx: &mut VisualTestContext) -> usize {
        labels(view, cx)
            .iter()
            .position(|row| row == label)
            .unwrap_or_else(|| panic!("no row {label}"))
    }

    fn bounds(selector: String, cx: &mut VisualTestContext) -> gpui_kit::Bounds<gpui_kit::Pixels> {
        let selector: &'static str = Box::leak(selector.into_boxed_str());
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    /// The id of the row labelled `label`, to click it by.
    fn row_id(
        view: &Entity<ExtensionsList>,
        label: &str,
        cx: &mut VisualTestContext,
    ) -> (&'static str, usize) {
        ("extensions-row", row(view, label, cx))
    }

    /// Clicks what is drawn as `id`.
    fn click(id: impl Into<gpui_kit::ElementId>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.click(id, cx));
        frame(cx);
    }

    fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
        cx.debug_bounds(selector).is_some()
    }

    /// Waits until `selector` is drawn.
    fn wait_drawn(selector: &'static str, cx: &mut VisualTestContext) {
        until(cx, selector, |cx| {
            frame(cx);
            drawn(selector, cx)
        });
    }

    /// Turns the wheel over the middle of `at`, `by` pixels down.
    fn wheel(at: gpui_kit::Bounds<gpui_kit::Pixels>, by: f32, cx: &mut VisualTestContext) {
        use gpui_kit::{ScrollDelta, point, px};
        cx.simulate_event(gpui_kit::ScrollEvent {
            position: at.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
            ..Default::default()
        });
        frame(cx);
    }

    /// The Extensions window opened with `text` in its field.
    fn opened_window(
        workspace: &Entity<Workspace>,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> Entity<ExtensionsList> {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.open_extensions_picker(text, window, cx))
        });
        let_it_ask(cx);
        cx.update(|_, cx| workspace.read(cx).extensions_picker().cloned())
            .expect("the window")
    }

    fn write_setting(key: &str, value: bool, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            glint_base::config::write_user_setting(key, serde_json::Value::Bool(value), cx)
        })
        .expect("written");
        frame(cx);
    }

    fn pages(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Entity<ExtensionPage>> {
        cx.update(|_, cx| workspace.read(cx).extension_pages(cx))
    }

    /// Another window, on `root`; `persist`: it saves and restores its layout.
    fn another_window(
        root: Option<&Path>,
        persist: bool,
        cx: &mut VisualTestContext,
    ) -> gpui_kit::WindowHandle<Workspace> {
        let root = root.map(Path::to_path_buf);
        let options = WorkspaceOptions {
            watch: false,
            persist,
            fake_traffic_lights: false,
            chrome: None,
            animate: false,
            first_run: false,
        };
        let opening = cx.update(|_, cx| {
            cx.open_window(gpui_kit::WindowOptions::default(), move |window, cx| {
                cx.new(|cx| Workspace::new(root, options, window, cx))
            })
        });
        let window = glint_ui::testing::finish(cx, opening).expect("a window");
        cx.run_until_parked();
        window
    }

    type Change<'a> =
        &'a dyn Fn(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>);

    /// Does `change` in `window`, then draws it.
    fn change_in(
        window: gpui_kit::WindowHandle<Workspace>,
        change: Change,
        cx: &mut VisualTestContext,
    ) {
        window
            .update(cx, |ws, window, cx| change(ws, window, cx))
            .expect("window");
        cx.run_until_parked();
        cx.update(|_, cx| cx.update_window(window.into(), |_, window, cx| window.render_frame(cx)))
            .expect("window");
        cx.run_until_parked();
    }

    /// ⇧⌘X opens the left panel with the one Extensions tool in front and the keyboard in its
    /// field. Pressed again, it keeps the keyboard there and hides nothing.
    #[gpui_kit::test]
    fn the_key_opens_the_view(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "open");
        let press = |cx: &mut VisualTestContext| {
            keys(cx, "shift-cmd-x");
            assert!(searching(&view(&workspace, cx), cx));
            let left = dock_pane(&workspace, Dock::Left, cx);
            cx.update(|_, cx| {
                assert!(workspace.read(cx).panel_geometry()[Dock::Left.index()].open);
                let left = left.read(cx);
                let front = &left.tabs()[left.active_index()];
                assert_eq!(front.item.tool_id(cx), Some(ToolId::Extensions));
            });
        };
        cx.update(|_, cx| assert!(workspace.read(cx).extensions_view(cx).is_none()));
        open_file(&workspace, &project.path("README.md"), cx);
        press(cx);
        press(cx);
        open_file(&workspace, &project.path("README.md"), cx);
        press(cx);
        assert_eq!(editor_tabs(&workspace, cx), ["README.md"]);
        // Asked for in another panel, it is still the one.
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.new_tool(ToolId::Extensions, Some(Dock::Right), window, cx)
            })
        });
        frame(cx);
        let tools = cx.update(|_, cx| workspace.read(cx).items_of::<ExtensionsItem>(cx).len());
        assert_eq!(tools, 1);
    }

    /// After a restart the view is back with its groups collapsed as left. Glint's own extensions
    /// are read after it, and its first row is selected once they are.
    #[gpui_kit::test]
    fn a_restored_view_keeps_its_groups_and_first_row(cx: &mut TestAppContext) {
        use glint_extensions_ui::extensions_picker::Group;
        let project = demo();
        let (_workspace, cx, fixture) = view_setup(cx, &project, "restore");
        let first = another_window(Some(project.root()), true, cx);
        first
            .update(cx, |ws, window, cx| {
                ws.show_extensions(Some("@installed "), window, cx);
                let view = ws.extensions_view(cx).expect("open");
                view.update(cx, |view, cx| view.toggle_group(Group::Store, cx));
                ws.save_now(cx);
                window.remove_window();
            })
            .expect("window");
        cx.run_until_parked();
        // As at a start of the app: the folder known, its extensions not read.
        let aside = fixture.root.with_file_name("aside");
        std::fs::rename(&fixture.root, &aside).expect("aside");
        cx.update(|_, cx| {
            extensions::set_glint_extensions_dir(fixture.root.clone(), cx);
            extensions::set_extensions(Vec::new(), cx);
        });
        std::fs::rename(&aside, &fixture.root).expect("back");
        cx.update(|_, cx| {
            extensions::load_glint_extensions(cx);
            assert!(extensions::glint_extensions_pending(cx));
        });
        let again = another_window(Some(project.root()), true, cx);
        until(cx, "the read", |cx| {
            cx.update(|_, cx| !extensions::glint_extensions_pending(cx))
        });
        cx.run_until_parked();
        again
            .update(cx, |ws, window, cx| {
                window.refresh();
                let view = ws.extensions_view(cx).expect("restored").read(cx);
                let collapsed: Vec<_> = view.content().collapsed().iter().copied().collect();
                assert_eq!(collapsed, [Group::Store]);
                assert_eq!(view.content().selected_label().as_deref(), Some("Dusk"));
            })
            .expect("window");
    }

    /// Typed text narrows Installed and the store, and asks Open VSX that text once, after the
    /// pause. The filters over what is here ask it nothing.
    #[gpui_kit::test]
    fn typed_text_asks_open_vsx_once_and_local_filters_never(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "search");
        let view = opened(&workspace, cx);
        cx.simulate_input("qu");
        frame(cx);
        assert_eq!(fixture.asked(), [""], "not before the pause");
        let_it_ask(cx);
        let found = ["Quartz", "Acme Sepia", "Acme Slate"];
        until(cx, "Open VSX answers", |cx| names(&view, cx) == found);
        for filter in [
            "@installed ac",
            "@enabled du",
            "@disabled no",
            "@updates x",
            "@store ",
        ] {
            set_text(&view, filter, cx);
            let_it_ask(cx);
        }
        assert_eq!(fixture.asked(), ["", "qu"]);
    }

    /// `@` suggests the filters; ↵ and ⇥ take one; Esc closes them, then clears, and never closes
    /// the view.
    #[gpui_kit::test]
    fn typing_at_suggests_filters(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "suggest");
        let view = opened(&workspace, cx);
        let suggested =
            |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).suggestions(cx));
        cx.simulate_input("@in");
        frame(cx);
        assert_eq!(suggested(cx), ["@installed"]);
        assert!(cx.debug_bounds("extensions-suggestions").is_some());
        keys(cx, "enter");
        assert_eq!(typed(&view, cx), "@installed ");
        assert!(suggested(cx).is_empty());

        set_text(&view, "", cx);
        cx.simulate_input("@d");
        frame(cx);
        keys(cx, "tab");
        assert_eq!(typed(&view, cx), "@disabled ");

        set_text(&view, "", cx);
        cx.simulate_input("@");
        frame(cx);
        keys(cx, "down");
        keys(cx, "enter");
        assert_eq!(typed(&view, cx), "@enabled ", "the second one");

        set_text(&view, "", cx);
        cx.simulate_input("@u");
        frame(cx);
        keys(cx, "escape");
        assert!(suggested(cx).is_empty());
        assert_eq!(typed(&view, cx), "@u");
        keys(cx, "escape");
        assert_eq!(typed(&view, cx), "");
        keys(cx, "escape");
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            assert!(ws.extensions_view(cx).is_some(), "the view stays");
            assert!(ws.panel_geometry()[Dock::Left.index()].open);
        });
    }

    /// Each command of the table does what its line says.
    #[gpui_kit::test]
    fn every_command_opens_its_filter(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "commands");
        let _ = opened(&workspace, cx);
        for (command, text) in [
            (
                "workbench.extensions.action.showInstalledExtensions",
                "@installed ",
            ),
            (
                "workbench.extensions.action.showEnabledExtensions",
                "@enabled ",
            ),
            (
                "workbench.extensions.action.showDisabledExtensions",
                "@disabled ",
            ),
            ("workbench.extensions.action.extensionUpdates", "@updates "),
            (
                "workbench.extensions.action.clearExtensionsSearchResults",
                "",
            ),
            ("glint.extensions.showStore", "@store "),
            ("glint.extensions.showTools", "@store "),
            ("workbench.extensions.installExtension", "@store "),
            ("glint.tools.install", "@store "),
            ("glint.extensions.update", "@updates "),
            ("glint.tools.update", "@updates "),
            ("workbench.extensions.uninstallExtension", "@installed "),
            ("glint.tools.uninstall", "@installed "),
            ("glint.extensions.disable", "@enabled "),
            ("glint.extensions.enable", "@disabled "),
        ] {
            open_file(&workspace, &project.path("README.md"), cx);
            run(&workspace, command, cx);
            let view = view(&workspace, cx);
            assert_eq!(typed(&view, cx), text, "{command}");
        }
        // View: Show Extensions leaves the field as it was.
        run(&workspace, VIEW, cx);
        let shown = view(&workspace, cx);
        assert_eq!(typed(&shown, cx), "@disabled ");

        run(
            &workspace,
            "workbench.extensions.action.installExtensions",
            cx,
        );
        cx.update(|_, cx| {
            let window = workspace.read(cx).extensions_picker().expect("the window");
            assert_eq!(window.read(cx).text(cx).as_ref(), "@openvsx ");
        });
    }

    /// A click previews the page and keeps the keyboard in the list; ↵ and a double click keep the
    /// page and move to it. What is saved with the window is without the preview: the tab in front
    /// before it is in front again.
    #[gpui_kit::test]
    fn a_click_previews_enter_and_a_double_click_pin(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "pages");
        for file in ["src/util.rs", "README.md"] {
            open_file(&workspace, &project.path(file), cx);
        }
        let view = opened(&workspace, cx);
        let pages = |cx: &mut VisualTestContext| editor_tabs(&workspace, cx).split_off(2);
        let saved = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| format!("{:?}", workspace.read(cx).serialize_layout(cx).center))
        };
        let before = saved(cx);
        // The next preview takes the last one's place.
        for name in ["Dusk", "Borealis", "Nord"] {
            click(row_id(&view, name, cx), cx);
            assert_eq!(pages(cx), [format!("{name} (preview)")]);
            assert!(searching(&view, cx), "the focus stays in the list");
            assert_eq!(saved(cx), before);
        }
        keys(cx, "enter");
        assert_eq!(pages(cx), ["Nord"]);
        assert!(!searching(&view, cx), "the focus moved to the page");

        run(&workspace, VIEW, cx);
        let dusk = row_id(&view, "Dusk", cx);
        cx.update(|window, cx| window.double_click(dusk, cx));
        frame(cx);
        assert_eq!(pages(cx), ["Nord", "Dusk"]);
        assert!(!searching(&view, cx));
    }

    /// The page's buttons act. A page not listed yet says that it is loading, or why it cannot be
    /// listed. One uninstalled says so, and nothing of what is not there any more, until its
    /// listing offers it again.
    #[gpui_kit::test]
    fn the_page_acts_and_says_when_it_is_gone(cx: &mut TestAppContext) {
        use glint_extensions::Source;
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "page");
        let open = |extension: ExtensionRef, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                workspace.update(cx, |ws, cx| {
                    ws.open_extension_page(extension, false, window, cx)
                })
            });
            cx.update(|window, cx| window.render_frame(cx));
        };
        fixture.store.set_offline(true);
        open(ExtensionRef::Glint("borealis".into()), cx);
        assert!(drawn("extension-page-loading", cx));
        wait_drawn("store-try-again", cx);
        assert!(!drawn("extension-page-gone", cx));
        fixture.store.set_offline(false);
        click("store-try-again", cx);
        wait_drawn("extension-page-install", cx);
        let page = pages(&workspace, cx).remove(0);
        let head = cx.update(|_, cx| page.read(cx).head().cloned());
        let head = head.expect("a head");
        assert_eq!(
            (&*head.name, &*head.description),
            ("Borealis", "From the store.")
        );
        click("extension-page-install", cx);
        wait_drawn("extension-page-uninstall", cx);
        assert!(fixture.root.join("borealis").is_dir());
        assert!(drawn("glint-detail-last", cx));
        click("extension-page-uninstall", cx);
        wait_drawn("extension-page-install", cx);
        assert!(!fixture.root.join("borealis").exists());

        // Glint's own from Open VSX, and in front VS Code's.
        for (source, id) in [
            (Source::Glint, "acme.acme-own"),
            (Source::VsCode, "acme.acme-palette"),
        ] {
            let id = id.to_string();
            open(ExtensionRef::Installed { source, id }, cx);
        }
        let stale = ["extension-page-uses", "extension-page-folder"];
        assert_eq!(stale.map(|line| drawn(line, cx)), [true, true]);
        cx.update(|_, cx| extensions::set_extensions(Vec::new(), cx));
        wait_drawn("extension-page-gone", cx);
        assert_eq!(stale.map(|line| drawn(line, cx)), [false, false]);
        open(ExtensionRef::OpenVsx(listing("Acme Own")), cx);
        frame(cx);
        assert_eq!(pages(&workspace, cx).len(), 3, "the same page");
        assert!(drawn("extension-page-install", cx));
    }

    /// The README and the changelog come from the extension's folder or, once its page is open,
    /// from Open VSX; a page says which it has not. A theme change draws again what was read,
    /// without asking for it again: offline, the page keeps what it had.
    #[gpui_kit::test]
    fn the_page_shows_its_documents(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "readme");
        let folder = fresh("readme-folder");
        write(&folder.join("readme.md"), "# From the folder\n");
        write(&folder.join("CHANGELOG.md"), "## 2.0.0\n");
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        cx.update(|_, cx| {
            let palette = editor_extension(
                "Acme Palette",
                glint_extensions::Source::VsCode,
                true,
                folder,
            );
            extensions::set_extensions(vec![palette], cx);
            cx.set_global(DocumentsOverride(Arc::new(
                move |namespace: &str, name: &str| {
                    assert_eq!((namespace, name), ("acme", "acme-sepia"));
                    if count.fetch_add(1, Ordering::SeqCst) > 0 {
                        anyhow::bail!("offline");
                    }
                    Ok(Documents {
                        readme: Some("# From Open VSX".into()),
                        ..Documents::default()
                    })
                },
            )));
        });
        let view = opened(&workspace, cx);
        // What `tab` of the page opened last shows.
        let shown = |tab: PageTab, cx: &mut VisualTestContext| {
            let page = pages(&workspace, cx).pop().expect("a page");
            cx.update(|_, cx| page.update(cx, |page, cx| page.set_tab(tab, cx)));
            until(cx, "it is read", |cx| {
                frame(cx);
                !drawn("extension-page-reading", cx)
            });
            if drawn("extension-page-markdown", cx) {
                let text = cx.update(|_, cx| page.read(cx).document().map(str::to_string));
                return text.expect("a document");
            }
            let none = ["extension-page-no-readme", "extension-page-no-changelog"];
            let none = none.into_iter().filter(|line| drawn(line, cx));
            none.collect::<String>()
        };
        for (extension, readme, changelog, asks) in [
            ("Acme Palette", "# From the folder\n", "## 2.0.0\n", 0),
            (
                "Dusk",
                "extension-page-no-readme",
                "extension-page-no-changelog",
                0,
            ),
            (
                "Acme Sepia",
                "# From Open VSX",
                "extension-page-no-changelog",
                1,
            ),
        ] {
            run(&workspace, VIEW, cx);
            select(&view, extension, cx);
            keys(cx, "enter");
            assert_eq!(shown(PageTab::Changelog, cx), changelog, "{extension}");
            assert_eq!(shown(PageTab::Readme, cx), readme, "{extension}");
            assert_eq!(asked.load(Ordering::SeqCst), asks, "{extension}");
        }
        let dark =
            |cx: &mut VisualTestContext| cx.update(|_, cx| glint_theme::theme(cx).appearance);
        let before = dark(cx);
        run(&workspace, "workbench.action.toggleLightDarkThemes", cx);
        assert_ne!(dark(cx), before, "the theme changed");
        assert_eq!(shown(PageTab::Readme, cx), "# From Open VSX");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    /// A row's button acts without opening a page, and an Open VSX install says "Installing…" and
    /// is not repeated.
    #[gpui_kit::test]
    fn a_rows_button_acts_in_place(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "button");
        let asked = Arc::new(AtomicUsize::new(0));
        let into = fresh("button-into");
        let count = asked.clone();
        cx.update(|_, cx| {
            cx.set_global(DownloadOverride {
                // Not an archive: the install ends with an error.
                download: Arc::new(move |_| {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(b"not a vsix".to_vec())
                }),
                into,
            });
        });
        let view = opened(&workspace, cx);
        select(&view, "Acme Sepia", cx);
        let install = |cx: &mut VisualTestContext| {
            let button = format!("extensions-row-{}-install", row(&view, "Acme Sepia", cx));
            cx.update(|window, cx| window.click(gpui_kit::SharedString::from(button), cx));
        };
        let note =
            |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).content().selected_note());
        install(cx);
        // Its button is gone meanwhile, and asked for from elsewhere it is not downloaded again.
        assert_eq!(note(cx).as_deref(), Some("Installing…"));
        cx.update(|window, cx| {
            assert!(view.read(cx).content().detail_actions().is_empty());
            workspace.update(cx, |ws, cx| {
                let again = ExtensionsOutcome::Install(listing("Acme Sepia"));
                ws.apply_extensions_outcome(again, window, cx);
            })
        });
        until(cx, "the install ends", |cx| {
            note(cx).as_deref() == Some("↓ 1K")
        });
        assert_eq!(asked.load(Ordering::SeqCst), 1, "one download");
        install(cx);
        until(cx, "asked again", |_| asked.load(Ordering::SeqCst) == 2);
        assert!(pages(&workspace, cx).is_empty(), "no page opened");
    }

    /// In the view and the window at once: the selection stays on its row when a setting is written
    /// elsewhere, when extensions are installed around it, and when its own is installed and
    /// uninstalled; an installed one is listed once. 0.7.0 moved the window's selection to its
    /// first row, and went on showing what was uninstalled as installed.
    #[gpui_kit::test]
    fn the_selection_follows_its_row_in_view_and_window(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "follow");
        let panel = opened(&workspace, cx);
        // The view and the window, each with the row `label` selected by the keys.
        let on = |label: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                workspace.update(cx, |ws, cx| ws.close_extensions_picker(window, cx))
            });
            run(&workspace, VIEW, cx);
            select(&panel, label, cx);
            let window = opened_window(&workspace, "", cx);
            select(&window, label, cx);
            [panel.clone(), window]
        };
        let follows = |lists: &[Entity<ExtensionsList>; 2], label, cx: &mut VisualTestContext| {
            for (list, of) in lists.iter().zip(["the view", "the window"]) {
                assert_eq!(selected(list, cx).as_deref(), Some(label), "{of}");
                let rows = names(list, cx);
                let listed = rows.iter().filter(|row| *row == label).count();
                assert_eq!(listed, 1, "{of}");
            }
        };

        let lists = on("Acme Slate", cx);
        write_setting("editor.minimap.enabled", false, cx);
        follows(&lists, "Acme Slate", cx);
        // One more installed ahead of it, and one that Open VSX lists too.
        let lists = on("Acme Palette", cx);
        cx.update(|_, cx| {
            let mut installed = extensions::extensions(cx).to_vec();
            installed.extend(["Acme Aaa", "Acme Sepia"].map(|name| {
                let source = glint_extensions::Source::Glint;
                editor_extension(name, source, true, PathBuf::from("ext"))
            }));
            extensions::set_extensions(installed, cx);
        });
        frame(cx);
        follows(&lists, "Acme Palette", cx);
        let lists = on("Acme Sepia", cx);
        follows(&lists, "Acme Sepia", cx);

        let lists = on("Quartz", cx);
        let says = |end: &str, cx: &mut VisualTestContext| {
            until(cx, end, |cx| {
                frame(cx);
                cx.update(|_, cx| {
                    let mut notes = lists
                        .iter()
                        .map(|list| list.read(cx).content().selected_note());
                    notes.all(|note| note.is_some_and(|note| note.ends_with(end)))
                })
            });
            follows(&lists, "Quartz", cx);
        };
        says("Install", cx);
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.install_from_store("quartz", true, cx)));
        says("1.0.0", cx);
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                ws.uninstall_glint_extension("quartz".into(), cx)
            })
        });
        says("Install", cx);
    }

    /// What happens elsewhere leaves a list scrolled with the wheel where it is.
    #[gpui_kit::test]
    fn a_background_change_does_not_scroll_the_list(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "scroll");
        cx.update(|_, cx| {
            let many: Vec<_> = (0..60)
                .map(|n| {
                    editor_extension(
                        &format!("Many {n:02}"),
                        glint_extensions::Source::VsCode,
                        true,
                        PathBuf::from("ext"),
                    )
                })
                .collect();
            extensions::set_extensions(many, cx);
        });
        let view = opened(&workspace, cx);
        set_text(&view, "@installed ", cx);
        let at = bounds("extensions-list-rows".into(), cx);
        wheel(at, 900., cx);
        assert!(
            cx.debug_bounds("extensions-row-1").is_none(),
            "scrolled away"
        );
        write_setting("editor.minimap.enabled", false, cx);
        cx.update(|_, cx| {
            let again = extensions::extensions(cx).to_vec();
            extensions::set_extensions(again, cx);
        });
        frame(cx);
        assert!(cx.debug_bounds("extensions-row-1").is_none(), "still there");
    }

    /// Opening the view and coming back to it ask the store at most hourly, and Open VSX when its
    /// answer never came or is over an hour old. A click on the tool's tab asks nothing.
    #[gpui_kit::test]
    fn coming_back_asks_what_is_old_or_failed(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "return");
        let seen = fixture.asked.clone();
        cx.update(|_, cx| {
            cx.set_global(SearchOverride(Arc::new(move |query: &str| {
                let mut seen = seen.lock().expect("asked");
                seen.push(query.to_string());
                anyhow::ensure!(seen.len() > 1, "offline");
                Ok(vec![listing("Acme Sepia"), listing("Acme Slate")])
            })))
        });
        run(&workspace, VIEW, cx);
        let view = view(&workspace, cx);
        let_it_ask(cx);
        let failed = "~ Open VSX did not answer";
        until(cx, failed, |cx| {
            labels(&view, cx)
                .iter()
                .any(|label| label.starts_with(failed))
        });
        assert_eq!(fixture.asks(), (1, 1));
        let away = |cx: &mut VisualTestContext| run(&workspace, "workbench.view.scm", cx);
        let back = |cx: &mut VisualTestContext| {
            away(cx);
            run(&workspace, VIEW, cx);
            let_it_ask(cx);
        };
        let hours_pass = |cx: &mut VisualTestContext| {
            cx.executor()
                .advance_clock(Duration::from_secs(2 * 60 * 60));
            cx.update(|_, cx| {
                let mut answer = glint_extensions_ui::open_vsx::cached("", cx).expect("kept");
                answer.asked.0 -= 2 * 60 * 60;
                glint_extensions_ui::open_vsx::keep("", answer, cx);
            });
        };
        back(cx);
        until(cx, "the rows", |cx| {
            names(&view, cx).contains(&"Acme Slate".to_string())
        });
        assert_eq!(fixture.asks(), (1, 2));
        back(cx);
        assert_eq!(fixture.asks(), (1, 2), "within the hour");

        hours_pass(cx);
        away(cx);
        // Maximized, the panel has room for all its tabs.
        run(&workspace, "glint.maximizeIsland", cx);
        let tab = cx.update(|_, cx| workspace.read(cx).items_of::<ExtensionsItem>(cx).remove(0));
        click(("tab-slot", tab.entity_id().as_u64()), cx);
        let_it_ask(cx);
        assert_eq!(fixture.asks(), (1, 2), "a click asks nothing");
        select(&view, "Acme Slate", cx);
        back(cx);
        until(cx, "both asked again", |_| fixture.asks() == (2, 3));
        assert_eq!(selected(&view, cx).as_deref(), Some("Acme Slate"));

        // The Installed group shows the store's updates, whatever is listed beside it.
        set_text(&view, "@installed @openvsx ", cx);
        hours_pass(cx);
        back(cx);
        until(cx, "the store asked", |_| fixture.asks().0 == 3);
    }

    /// A restored view in sight asks the store at start; one behind another tool, and a restored
    /// page, when first shown.
    #[gpui_kit::test]
    fn restored_views_and_pages_ask_when_seen(cx: &mut TestAppContext) {
        let project = demo();
        let (_workspace, cx, fixture) = view_setup(cx, &project, "restore-asks");
        // `window` saved after `change` and closed, then the app's next start: a new window with
        // its layout, and nothing known of the store. How often that asked the store.
        let restart = |window, change: Change, cx: &mut VisualTestContext| {
            change_in(window, change, cx);
            window
                .update(cx, |ws, window, cx| {
                    ws.save_now(cx);
                    window.remove_window();
                })
                .expect("window");
            cx.run_until_parked();
            cx.update(|_, cx| {
                let source = extensions_store::state(cx).store.clone();
                extensions_store::use_store(source, cx);
            });
            let before = fixture.asks().0;
            let again = another_window(Some(project.root()), true, cx);
            change_in(again, &|_, _, _| {}, cx);
            (again, fixture.asks().0 - before)
        };
        // How often `change` in `window` asked the store.
        let asks = |window, change: Change, cx: &mut VisualTestContext| {
            let before = fixture.asks().0;
            change_in(window, change, cx);
            fixture.asks().0 - before
        };

        let window = another_window(Some(project.root()), true, cx);
        let (window, asked) = restart(
            window,
            &|ws, window, cx| ws.show_extensions(None, window, cx),
            cx,
        );
        assert_eq!(asked, 1, "in sight");
        let (window, asked) = restart(
            window,
            &|ws, window, cx| ws.focus_tool(ToolId::Files, window, cx),
            cx,
        );
        assert_eq!(asked, 0, "behind Files");
        let shown = asks(
            window,
            &|ws, window, cx| ws.focus_tool(ToolId::Extensions, window, cx),
            cx,
        );
        assert_eq!(shown, 1);

        change_in(
            window,
            &|ws, window, cx| {
                for item in ws.items_of::<ExtensionsItem>(cx) {
                    ws.close_item(item.entity_id(), window, cx);
                }
            },
            cx,
        );
        let (window, asked) = restart(
            window,
            &|ws, window, cx| {
                assert!(ws.extensions_view(cx).is_none());
                ws.open_extension_page(ExtensionRef::Glint("dusk".into()), false, window, cx);
                let readme = project.path("README.md");
                ws.open_path(&readme, OpenMode::Permanent, None, window, cx);
            },
            cx,
        );
        assert_eq!(asked, 0, "the page is behind the file");
        let shown = asks(
            window,
            &|ws, window, cx| {
                let page = ws.extension_pages(cx).remove(0);
                ws.focus_item(page.entity_id(), window, cx);
            },
            cx,
        );
        assert_eq!(shown, 1);
    }

    /// The tool's count is the updates waiting, absent at zero and with the setting off.
    #[gpui_kit::test]
    fn the_count_shows_waiting_updates(cx: &mut TestAppContext) {
        use glint_base::item::TabItem as _;
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "count");
        let _ = opened(&workspace, cx);
        let badge = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let item = workspace.read(cx).items_of::<ExtensionsItem>(cx).remove(0);
                item.read(cx).tab_badge(cx).map(|badge| badge.to_string())
            })
        };
        assert_eq!(badge(cx), None);
        update_waits("dusk", cx);
        assert_eq!(badge(cx).as_deref(), Some("1"));
        write_setting("glint.extensions.countBadge", false, cx);
        assert_eq!(badge(cx), None);
    }

    /// The window draws the view's groups and rows and takes its filters; ↵ acts there; Install
    /// from Open VSX… opens it with `@openvsx `.
    #[gpui_kit::test]
    fn the_window_draws_the_views_rows(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "window");
        let view = opened(&workspace, cx);
        let panel = labels(&view, cx);
        let shown = opened_window(&workspace, "", cx);
        assert_eq!(labels(&shown, cx), panel);
        set_text(&shown, "@installed du", cx);
        assert_eq!(names(&shown, cx), ["Dusk"]);
        // ↵ does what the row's button says and closes the window.
        keys(cx, "enter");
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            assert!(ws.extensions_picker().is_none());
            assert!(ws.theme_picker().is_some());
        });
        assert!(pages(&workspace, cx).is_empty());
    }

    /// Among Open VSX's rows an installed extension is marked and opens as installed, one that a
    /// Glint extension stands in for leads to Glint's, and the rest offer Install.
    #[gpui_kit::test]
    fn open_vsx_rows_lead_to_what_is_installed_or_to_glints(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "marked");
        let manifest = br#"{ "id": "sepia", "name": "Sepia", "version": "1.0.0",
            "publisher": "glint", "description": "Sepia.", "license": "MIT",
            "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
            "standsInFor": ["acme.acme-sepia"],
            "contributes": { "themes": [{ "label": "Sepia", "uiTheme": "vs-dark",
                "path": "sepia.json" }] } }"#;
        fixture
            .store
            .publish(&[("glint-extension.json", manifest), ("sepia.json", b"{}")])
            .expect("published");
        cx.update(|_, cx| {
            cx.set_global(SearchOverride(Arc::new(|_: &str| {
                Ok(["Acme Own", "Acme Sepia", "Acme Slate"]
                    .map(listing)
                    .to_vec())
            })))
        });
        run(&workspace, VIEW, cx);
        let view = view(&workspace, cx);
        set_text(&view, "@openvsx ", cx);
        let_it_ask(cx);
        // What is drawn on the row labelled `label`.
        let on = |label: &str, cx: &mut VisualTestContext| {
            let ix = row(&view, label, cx);
            let mut parts = vec!["installed", "gear", "showglintextension", "install"];
            parts.retain(|part| {
                let name = match *part {
                    "gear" => format!("extensions-row-gear-{ix}"),
                    part => format!("extensions-row-{ix}-{part}"),
                };
                cx.debug_bounds(Box::leak(name.into_boxed_str())).is_some()
            });
            parts
        };
        until(cx, "the store's list", |cx| {
            frame(cx);
            names(&view, cx).len() == 3 && on("Acme Sepia", cx) == ["showglintextension"]
        });
        assert_eq!(on("Acme Own", cx), ["installed", "gear"]);
        assert_eq!(on("Acme Slate", cx), ["install"]);

        let front = |cx: &mut VisualTestContext| {
            let page = pages(&workspace, cx).pop().expect("a page");
            cx.update(|_, cx| page.read(cx).extension().clone())
        };
        click(row_id(&view, "Acme Own", cx), cx);
        let own = ExtensionRef::Installed {
            source: glint_extensions::Source::Glint,
            id: "acme.acme-own".into(),
        };
        assert_eq!(front(cx), own);
        let ix = row(&view, "Acme Sepia", cx);
        let button = format!("extensions-row-{ix}-showglintextension");
        click(gpui_kit::SharedString::from(button), cx);
        assert_eq!(front(cx), ExtensionRef::Glint("sepia".into()));
    }

    /// A page's Insert Snippet brings the editor active last to the front;
    /// with none, "No editor".
    #[gpui_kit::test]
    fn snippets_go_to_the_last_editor(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "snippets");
        cx.update(|_, cx| extensions::set_extensions(vec![snippets_extension("Acme Snips")], cx));
        let view = opened(&workspace, cx);
        select(&view, "Acme Snips", cx);
        keys(cx, "enter");
        let insert = |cx: &mut VisualTestContext| {
            wait_drawn("extension-page-insertsnippet", cx);
            click("extension-page-insertsnippet", cx);
        };
        insert(cx);
        assert!(common::said(&workspace, cx).contains(&"No editor".to_string()));
        cx.update(|_, cx| assert!(workspace.read(cx).snippet_picker().is_none()));

        open_file(&workspace, &project.path("src/util.rs"), cx);
        run(&workspace, VIEW, cx);
        select(&view, "Acme Snips", cx);
        keys(cx, "enter");
        insert(cx);
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            assert!(ws.snippet_picker().is_some(), "Insert Snippet");
            assert_eq!(
                ws.active_item(cx).and_then(|item| item.project_path(cx)),
                Some(project.path("src/util.rs"))
            );
        });
    }

    /// Has an update of `id` wait, which asks for more.
    fn update_waits(id: &str, cx: &mut VisualTestContext) {
        use glint_extensions::glint::permissions::{Said, Sentence};
        let waiting = extensions_store::Waiting {
            to: "1.1.0".into(),
            new: vec![Sentence {
                identity: "x".into(),
                said: Said::ColorThemes(vec!["X".into()]),
            }],
            accepted: Vec::new(),
        };
        cx.update(|_, cx| {
            extensions_store::state(cx)
                .waiting
                .insert(id.into(), waiting);
            extensions_store::changed(cx);
        });
        frame(cx);
    }

    /// The panel's list, in the window.
    fn list_area(cx: &mut VisualTestContext) -> gpui_kit::Bounds<gpui_kit::Pixels> {
        bounds("extensions-list-rows".into(), cx)
    }

    /// DESIGN, narrow panels: at every width Try Again and a row's button stay inside the panel,
    /// the row keeps its name, and an update that asks for more says so. A new width is followed at
    /// once, without waiting for something else to redraw the window.
    #[gpui_kit::test]
    fn a_narrow_panel_keeps_what_acts(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "narrow");
        let set_width = |width: f32, cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                workspace.update(cx, |ws, cx| ws.set_dock_size(Dock::Left, width, cx))
            });
            cx.run_until_parked();
        };
        fixture.store.set_offline(true);
        run(&workspace, VIEW, cx);
        set_width(200., cx);
        wait_drawn("store-try-again", cx);
        let button = bounds("store-try-again".into(), cx);
        assert!(button.right() <= list_area(cx).right(), "{button:?}");
        fixture.store.set_offline(false);
        click("store-try-again", cx);

        let view = view(&workspace, cx);
        until(cx, "the store's rows", |cx| {
            names(&view, cx).contains(&"Borealis".to_string())
        });
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| ws.install_from_store("borealis", true, cx))
        });
        // The window lists it a moment after its folder is there.
        until(cx, "installed", |cx| {
            cx.update(|_, cx| extensions::glint_extensions(cx).len() == 3)
        });
        update_waits("borealis", cx);
        set_text(&view, "@updates ", cx);
        let ix = row(&view, "Borealis", cx);
        let mut buttons = Vec::new();
        for width in [340., 300., 279., 200.] {
            set_width(width, cx);
            let right = list_area(cx).right();
            let [name, asks, button] = [
                format!("extensions-row-name-{ix}"),
                format!("extensions-row-{ix}-asks-more"),
                format!("extensions-row-{ix}-update"),
            ]
            .map(|part| bounds(part, cx));
            for said in [name, asks] {
                assert!(said.size.width >= px(60.), "{width}: {said:?}");
            }
            let row = bounds(format!("extensions-row-{ix}"), cx);
            assert_eq!(row.size.height, px(46.), "{width}: two lines");
            assert!(asks.right() <= right, "{width}: {asks:?}");
            assert!(button.right() <= right, "{width}: {button:?}");
            buttons.push(button.size.width);
        }
        assert!(buttons[3] < buttons[0], "shorter words: {buttons:?}");

        // Off as well, and one that does not load, whose reason is a sentence: each says so in the
        // room its name leaves.
        let user = Some(glint_app::workspace::extension_commands::Scope::User);
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| ws.set_extension_disabled("borealis", user, cx))
        });
        let sources = fixture.root.parent().expect("parent");
        std::fs::write(sources.join("nord/glint-extension.json"), "{ not json").expect("broken");
        cx.update(|_, cx| extensions::reload_glint_extensions(cx));
        set_text(&view, "@installed ", cx);
        until(cx, "it does not load", |cx| {
            let rows =
                cx.update(|_, cx| glint_extensions_ui::extensions_picker::glint_rows(None, cx));
            rows.iter().any(|row| row.broken.is_some())
        });
        let [off, broken] = ["Borealis", "nord"].map(|name| row(&view, name, cx));
        for width in [340., 300., 279., 240.] {
            set_width(width, cx);
            let right = list_area(cx).right();
            for ix in [off, broken] {
                let name = bounds(format!("extensions-row-name-{ix}"), cx);
                assert!(name.size.width >= px(60.), "{width}: {name:?}");
                let state = bounds(format!("extensions-row-{ix}-state"), cx);
                assert!(state.size.width >= px(50.), "{width}: {state:?}");
                assert!(state.right() <= right, "{width}: {state:?}");
            }
            let asks = bounds(format!("extensions-row-{off}-asks-more"), cx);
            assert!(asks.right() <= right, "{width}: {asks:?}");
        }
    }

    /// A store row has two lines: its name with its button, then its stars and installs, whole, before
    /// the description. Who made it and its version are in the tooltip.
    #[gpui_kit::test]
    fn an_extension_row_has_two_lines(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "two-lines");
        fixture.store.set_installs("borealis", 1_200);
        for (login, stars) in [("ann", 5), ("ben", 5), ("cat", 4)] {
            fixture.store.add_review("borealis", login, stars, "Fine.");
        }
        let view = opened(&workspace, cx);
        let ix = row(&view, "Borealis", cx);
        let said = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| view.read(cx).content().row_about(ix, cx))
                .expect("an extension's row")
        };
        until(cx, "its stars", |cx| said(cx).0.contains('★'));
        let (line, tooltip) = said(cx);
        assert_eq!(line, "★ 4.7 · ↓ 1.2k · From the store.");
        assert!(tooltip.starts_with("me · 1.0.0"), "{tooltip}");
        frame(cx);
        let place = bounds(format!("extensions-row-{ix}"), cx);
        assert_eq!(place.size.height, px(46.));
        let [name, about, button] = [
            format!("extensions-row-name-{ix}"),
            format!("extensions-row-about-{ix}"),
            format!("extensions-row-{ix}-install"),
        ]
        .map(|part| bounds(part, cx));
        assert_eq!(name.left(), about.left());
        assert!(about.top() >= name.bottom() && about.bottom() <= place.bottom());
        assert!(button.left() >= name.right() && button.bottom() <= about.top() + px(8.));
    }

    /// The gear's menu acts on its row's extension though the rows moved while
    /// it was open: the one it was opened on is uninstalled.
    #[gpui_kit::test]
    fn the_gear_acts_on_its_own_extension(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "gear");
        let sources = fixture.root.parent().expect("parent").to_path_buf();
        linked(&fixture.root, &sources, "zeta", "Zeta", "A last theme.");
        cx.update(|_, cx| extensions::reload_glint_extensions(cx));
        until(cx, "three", |cx| {
            cx.update(|_, cx| extensions::glint_extensions(cx).len() == 3)
        });
        let view = opened(&workspace, cx);
        set_text(&view, "@installed ", cx);
        let ix = row(&view, "Nord", cx);
        let gear = bounds(format!("extensions-row-gear-{ix}"), cx);
        cx.simulate_click(gear.center(), Modifiers::none());
        frame(cx);
        // The row above goes while the menu is open: the rows move up.
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| ws.uninstall_glint_extension("dusk".into(), cx))
        });
        until(cx, "Dusk is gone", |cx| {
            cx.update(|_, cx| extensions::glint_extensions(cx).len() == 2)
        });
        frame(cx);
        // The menu: Choose Theme, Uninstall, Disable.
        keys(cx, "down");
        keys(cx, "down");
        keys(cx, "enter");
        until(cx, "one uninstalled", |cx| {
            cx.update(|_, cx| extensions::glint_extensions(cx).len() == 1)
        });
        let left: Vec<String> = cx.update(|_, cx| {
            extensions::glint_extensions(cx)
                .iter()
                .map(|listed| listed.record.id.clone())
                .collect()
        });
        assert_eq!(left, ["zeta"], "Nord, not the row that took its place");
    }

    /// How many frames the changelog's `#[perf]` tests draw: timed, enough that opening the
    /// page is a small part of the number; once, a few.
    const CHANGELOG_FRAMES: usize = if cfg!(perf_enabled) { 200 } else { 3 };

    /// The text of a 100 KB changelog: 2,000 releases.
    fn long_changelog() -> String {
        (0..2000)
            .map(|n| format!("## 1.{n}.0\n\n- Fixed a thing, and *another* one in `code`.\n\n"))
            .collect()
    }

    /// Opens the Changelog tab of an extension whose changelog is `long`, kept in a folder named
    /// for `name`, read and drawn.
    fn open_long_changelog(
        workspace: &Entity<Workspace>,
        name: &str,
        long: &str,
        cx: &mut VisualTestContext,
    ) {
        let folder = fresh(&format!("{name}-folder"));
        write(&folder.join("CHANGELOG.md"), long);
        cx.update(|_, cx| {
            extensions::set_extensions(
                vec![editor_extension(
                    "Acme Palette",
                    glint_extensions::Source::VsCode,
                    true,
                    folder.clone(),
                )],
                cx,
            )
        });
        let view = opened(workspace, cx);
        select(&view, "Acme Palette", cx);
        keys(cx, "enter");
        let page = pages(workspace, cx).remove(0);
        cx.update(|_, cx| page.update(cx, |page, cx| page.set_tab(PageTab::Changelog, cx)));
        until(cx, "read", |cx| {
            frame(cx);
            cx.update(|_, cx| page.read(cx).document().is_some())
        });
        frame(cx);
    }

    /// Draws `count` frames of the window, everything in it drawn again.
    fn draw_frames(count: usize, cx: &mut VisualTestContext) {
        for _ in 0..count {
            cx.update(|window, cx| {
                window.refresh();
                window.render_frame(cx)
            });
        }
    }

    /// A long changelog does not make each frame parse it again and draw every block (that
    /// cost 127 ms a frame at 100 KB on a Mac). What a frame still costs at this size is
    /// the text view's own, which the Markdown preview pays too.
    ///
    /// Budget (`cargo perf-test`): a frame of the page costs no more than twice a frame of the same
    /// text in the Markdown preview (`a_long_markdown_preview_draws`, read beside it in the table),
    /// and never under 20 ms. One number cannot serve every machine: the page took 32 ms on a Mac
    /// and 108 ms on the two-core Linux runner. Each iteration opens the page and draws 200 frames,
    /// so opening it is a small part of the number. One iteration a process: the window is the
    /// test's own.
    #[glint_perf_macros::perf(iterations = 1)]
    #[gpui_kit::test]
    fn a_long_changelog_draws_fast(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "long-fast");
        open_long_changelog(&workspace, "long-fast", &long_changelog(), cx);
        draw_frames(CHANGELOG_FRAMES, cx);
    }

    /// The same text as `a_long_changelog_draws_fast` in the Markdown preview, in front on
    /// its own, 200 frames: the cost that test is read against.
    #[glint_perf_macros::perf(iterations = 1)]
    #[gpui_kit::test]
    fn a_long_markdown_preview_draws(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "long-preview");
        write(&project.path("LONG.md"), &long_changelog());
        open_file(&workspace, &project.path("LONG.md"), cx);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.show_markdown_preview(Placement::Here, window, cx)
            })
        });
        // It parses in the background and measures what it shows.
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(200));
            frame(cx);
        }
        cx.update(|_, cx| {
            let preview = workspace.read(cx).markdown_previews(cx).remove(0);
            assert!(preview.read(cx).top_row(cx).is_some(), "drawn");
        });
        draw_frames(CHANGELOG_FRAMES, cx);
    }

    /// The window's details box grows to 400px with what an extension says and leaves the list
    /// room. None of its lines is squeezed or drawn over another, and it scrolls to the last. The
    /// next row's details start at their top.
    #[gpui_kit::test]
    fn the_windows_details_box_grows_and_keeps_its_lines(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "box");
        // A build for every system: the tests' app is set to macOS whatever runs them, and an
        // extension with no build for it has little to say.
        let systems = glint_extensions::glint::System::ALL.map(|system| system.name());
        let integrity = format!("sha512-{}==", "A".repeat(86));
        let integrity = systems
            .map(|system| format!(r#""{system}": "{integrity}""#))
            .join(", ");
        for id in ["many", "more"] {
            let servers: Vec<String> = (0..14)
                .map(|n| {
                    format!(
                        r#"{{ "id": "{id}-{n}", "name": "Server {n}", "languages": ["python"],
                            "download": {{ "from": "{id}", "args": ["--n{n}"] }} }}"#
                    )
                })
                .collect();
            let manifest = format!(
                r#"{{ "id": "{id}", "name": "{id}", "version": "1.0.0", "publisher": "glint",
                     "description": "Runs with Node.js.", "license": "MIT",
                     "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
                     "contributes": {{ "languageServers": [{}] }},
                     "downloads": {{ "{id}": {{ "npm": "{id}-ls", "version": "1.0.0",
                         "program": "server.js", "runsWith": "node",
                         "integrity": {{ {integrity} }} }} }} }}"#,
                servers.join(","),
            );
            fixture
                .store
                .publish_sized(
                    &[("glint-extension.json", manifest.as_bytes())],
                    &systems.map(|system| (id, system, 1000)),
                )
                .expect("published");
        }
        cx.update(|_, cx| glint_extensions_ui::dev_tools::preview(false, cx));
        let shown = opened_window(&workspace, "@store ", cx);
        until(cx, "the rows", |cx| {
            names(&shown, cx).contains(&"more".to_string())
        });
        select(&shown, "many", cx);
        frame(cx);
        let place = |name: &str, cx: &mut VisualTestContext| bounds(name.into(), cx);
        let details = place("extensions-window-detail", cx);
        let height = details.size.height;
        assert!(height > px(300.) && height <= px(400.), "{details:?}");
        let rows = list_area(cx);
        assert!(rows.size.height >= px(120.), "{rows:?}");
        let folder = place("store-detail-folder", cx);
        let node = place("store-node-card", cx);
        assert!(folder.size.height >= px(12.), "squeezed: {folder:?}");
        assert!(node.top() >= folder.bottom(), "{node:?} over {folder:?}");
        wheel(details, 20_000., cx);
        let last = place("store-detail-permission", cx);
        assert!(last.top() >= details.top(), "{last:?} in {details:?}");
        assert!(last.bottom() <= details.bottom(), "{last:?} in {details:?}");

        select(&shown, "more", cx);
        frame(cx);
        let folder = place("store-detail-folder", cx);
        let details = place("extensions-window-detail", cx);
        assert!(folder.top() >= details.top(), "{folder:?} in {details:?}");

        // So do those of an installed one.
        let words = "A very long description of what this theme does to every color. ".repeat(60);
        let sources = fresh("box-source");
        for (id, name) in [("amber", "Amber"), ("beryl", "Beryl")] {
            linked(&fixture.root, &sources, id, name, &words);
        }
        cx.update(|_, cx| extensions::reload_glint_extensions(cx));
        set_text(&shown, "@installed ", cx);
        until(cx, "listed", |cx| {
            names(&shown, cx).contains(&"Beryl".to_string())
        });
        select(&shown, "Amber", cx);
        frame(cx);
        wheel(place("extensions-window-detail", cx), 20_000., cx);
        let details = place("extensions-window-detail", cx);
        let last = place("glint-detail-last", cx);
        assert!(last.bottom() <= details.bottom(), "{last:?} in {details:?}");
        select(&shown, "Beryl", cx);
        frame(cx);
        let details = place("extensions-window-detail", cx);
        let last = place("glint-detail-last", cx);
        assert!(last.top() >= details.bottom(), "{last:?} in {details:?}");
    }

    /// Review opens the collapsed group its extension is in and selects its row. An id the store
    /// does not list leaves the selection the person made, and its page says so.
    #[gpui_kit::test]
    fn review_shows_a_listed_extension_and_leaves_an_unlisted_one(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "review");
        let view = opened(&workspace, cx);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.toggle_group(glint_extensions_ui::extensions_picker::Group::Store, cx)
            })
        });
        for id in ["quartz", "gone"] {
            cx.update(|window, cx| {
                workspace.update(cx, |ws, cx| ws.show_store(Some(id), window, cx))
            });
            cx.update(|_, cx| extensions_store::changed(cx));
            frame(cx);
            assert_eq!(selected(&view, cx).as_deref(), Some("Quartz"), "{id}");
        }
        wait_drawn("extension-page-unknown", cx);
    }

    const DISABLE_COMMAND_ID: &str = glint_app::workspace::extension_commands::DISABLE_COMMAND;

    /// An Open VSX install that outlives the window that asked for it still ends with the
    /// extensions read again.
    #[gpui_kit::test]
    fn an_install_outlives_its_window(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (_workspace, cx) = setup(cx, None);
        let into = fresh("outlives-into");
        let vsix = glint_extensions::tools::stand_in::zip(&[
            (
                "extension/package.json",
                br#"{ "name": "acme-sepia", "publisher": "acme", "version": "1.0.0",
                     "contributes": { "themes": [
                       { "label": "Sepia", "uiTheme": "vs-dark", "path": "./x.json" } ] } }"#,
            ),
            ("extension/x.json", br#"{ "type": "dark" }"#),
        ]);
        let target = into.clone();
        cx.update(|_, cx| {
            cx.set_global(DownloadOverride {
                download: Arc::new(move |_| Ok(vsix.clone())),
                into: target,
            });
        });
        let asking = another_window(None, false, cx);
        let read_again = Arc::new(AtomicUsize::new(0));
        let count = read_again.clone();
        cx.update(|_, cx| {
            cx.observe_global::<extensions::Extensions>(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
            })
            .detach();
        });
        asking
            .update(cx, |ws, window, cx| {
                ws.apply_extensions_outcome(
                    ExtensionsOutcome::Install(listing("Acme Sepia")),
                    window,
                    cx,
                );
                window.remove_window();
            })
            .expect("window");
        until(cx, "it is installed", |_| {
            into.join("acme.acme-sepia-1.0.0").is_dir()
        });
        until(cx, "the extensions are read again", |_| {
            read_again.load(Ordering::SeqCst) > 0
        });
    }

    /// In the view ⌥↵ turns the row off and on and ⌘↵ uninstalls it, a click below the rows keeps
    /// the keys, and each change shows at once.
    #[gpui_kit::test]
    fn keys_act_and_the_view_stays(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "keys");
        let view = opened(&workspace, cx);
        set_text(&view, "@installed ", cx);
        select(&view, "Dusk", cx);
        let off = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| view.read(cx).content().selected_note())
                .is_some_and(|note| note.contains("Disabled"))
        };
        keys(cx, "alt-enter");
        until(cx, "turned off", |cx| off(cx));
        keys(cx, "alt-enter");
        until(cx, "turned on", |cx| !off(cx));
        let list = list_area(cx);
        cx.simulate_click(
            gpui_kit::point(list.center().x, list.bottom() - gpui_kit::px(8.)),
            Modifiers::none(),
        );
        frame(cx);
        assert!(searching(&view, cx));
        assert!(pages(&workspace, cx).is_empty());
        keys(cx, "secondary-enter");
        until(cx, "uninstalled", |cx| {
            !names(&view, cx).contains(&"Dusk".to_string())
        });
        assert!(common::said(&workspace, cx).contains(&"Uninstalled Dusk".to_string()));
        assert!(searching(&view, cx));

        // The window has the same keys.
        let shown = opened_window(&workspace, "@installed ", cx);
        select(&shown, "Nord", cx);
        keys(cx, "alt-enter");
        until(cx, "turned off in the window", |cx| {
            cx.update(|_, cx| shown.read(cx).content().selected_note())
                .is_some_and(|note| note.contains("Disabled"))
        });
    }

    /// The view closed and opened again
    /// while the window lives comes back as left, shows what changed meanwhile
    /// and asks as an opening does.
    #[gpui_kit::test]
    fn a_closed_view_comes_back_as_left(cx: &mut TestAppContext) {
        use glint_extensions_ui::extensions_picker::Group;
        let project = demo();
        let (workspace, cx, fixture) = view_setup(cx, &project, "closed");
        let first = opened(&workspace, cx);
        set_text(&first, "@installed ", cx);
        select(&first, "Nord", cx);
        cx.update(|_, cx| first.update(cx, |view, cx| view.toggle_group(Group::Store, cx)));
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                for item in ws.items_of::<ExtensionsItem>(cx) {
                    ws.close_item(item.entity_id(), window, cx);
                }
            })
        });
        frame(cx);
        assert!(
            cx.update(|_, cx| workspace.read(cx).extensions_view(cx))
                .is_none()
        );
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.run_extension_command(DISABLE_COMMAND_ID, Some("dusk"), Some("user"), window, cx)
            })
        });
        cx.executor()
            .advance_clock(Duration::from_secs(2 * 60 * 60));
        let asked = fixture.asks().0;

        run(&workspace, VIEW, cx);
        let again = view(&workspace, cx);
        assert_eq!(typed(&again, cx), "@installed ");
        assert_eq!(selected(&again, cx).as_deref(), Some("Nord"));
        assert!(searching(&again, cx));
        let collapsed = cx.update(|_, cx| again.read(cx).content().collapsed().clone());
        assert_eq!(collapsed.into_iter().collect::<Vec<_>>(), [Group::Store]);
        until(cx, "Dusk says it is off", |cx| {
            let ix = row(&again, "Dusk", cx);
            cx.update(|_, cx| again.read(cx).content().row_note(ix))
                .is_some_and(|note| note.contains("Disabled"))
        });
        set_text(&again, "", cx);
        until(cx, "asked again", |_| fixture.asks().0 == asked + 1);
    }

    /// In a short editor area the page scrolls, so that its body keeps room.
    #[gpui_kit::test]
    fn a_short_page_scrolls_to_its_body(cx: &mut TestAppContext) {
        use gpui_kit::px;
        let project = demo();
        let (workspace, cx, _fixture) = view_setup(cx, &project, "short");
        let view = opened(&workspace, cx);
        select(&view, "Dusk", cx);
        keys(cx, "enter");
        cx.simulate_resize(gpui_kit::size(px(900.), px(320.)));
        frame(cx);
        frame(cx);
        let body = bounds("extension-page-body".into(), cx);
        assert!(body.size.height >= px(200.), "{body:?}");
        let head = bounds("extension-page-head".into(), cx);
        wheel(head, 2000., cx);
        let after = bounds("extension-page-body".into(), cx);
        assert!(after.origin.y < body.origin.y, "{after:?} was {body:?}");
    }
}

// ----- MCP servers -----

/// What the tests of MCP servers share.
mod mcp {
    use super::*;
    use glint_agent::mcp::McpServer;
    use glint_agent_ui::agent::AgentView;
    use glint_base::github::{GitHubEnv, Keychain, MemoryKeychain};
    use glint_extensions_ui::extensions_picker::ExtensionsOutcome;
    use glint_extensions_ui::mcp_form::McpDialog;
    use glint_pickers::mcp_picker::{McpEntry, McpOutcome};
    use glint_tabs::items::tools::AgentItem;
    use glint_tools::agents::Pick;

    /// A window on `root` with `settings` as the person's, and its keychain, in memory.
    pub fn open<'a>(
        cx: &'a mut TestAppContext,
        root: Option<&Path>,
        settings: &str,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext, MemoryKeychain) {
        // A chat asks its CLI whether it is signed in, on a thread of its own.
        cx.executor().allow_parking();
        let (workspace, cx) = setup(cx, root);
        let keychain = MemoryKeychain::default();
        let env = GitHubEnv {
            keychain: Keychain::Memory(keychain.clone()),
            ..GitHubEnv::default()
        };
        cx.update(|_, cx| {
            glint_base::github::install(env, cx);
            glint_base::config::set_user_settings_text(settings, cx);
        });
        settle(cx);
        (workspace, cx, keychain)
    }

    /// Lets what runs in the background end and reach the chats, and draws.
    pub fn settle(cx: &mut VisualTestContext) {
        for _ in 0..5 {
            cx.update(|window, cx| window.render_frame(cx));
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
    }

    pub fn run(workspace: &Entity<Workspace>, command: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
        settle(cx);
    }

    /// Does what a button of the MCP Servers window asks for.
    pub fn act(workspace: &Entity<Workspace>, asked: McpOutcome, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.apply_mcp_outcome(asked, window, cx))
        });
        settle(cx);
    }

    /// Does what a button of the Extensions view asks for.
    pub fn act_on_extension(
        workspace: &Entity<Workspace>,
        asked: ExtensionsOutcome,
        cx: &mut VisualTestContext,
    ) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.apply_extensions_outcome(asked, window, cx))
        });
        settle(cx);
    }

    /// Clicks what is drawn as `id`.
    pub fn click(id: impl Into<gpui_kit::ElementId>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.click(id, cx));
        settle(cx);
    }

    /// The open dialog: Add Server…, Use a Token…, a connector's form or a registry's review.
    pub fn dialog(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Option<Entity<McpDialog>> {
        cx.update(|_, cx| workspace.read(cx).mcp_dialog().cloned())
    }

    /// Types `fields` into the open dialog and presses its Add, Save or Install.
    pub fn fill(
        workspace: &Entity<Workspace>,
        fields: &[(&str, &str)],
        cx: &mut VisualTestContext,
    ) {
        let form = dialog(workspace, cx).expect("a dialog is open");
        cx.update(|window, cx| {
            form.update(cx, |form, cx| {
                for (field, text) in fields {
                    form.set_text(field, text, window, cx);
                }
            })
        });
        click("mcp-dialog-submit", cx);
    }

    /// `glint.mcp.servers` as the person's settings file has it; null without it.
    pub fn written(cx: &mut VisualTestContext) -> serde_json::Value {
        let text = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
        let settings: serde_json::Value =
            serde_json::from_str(&text.unwrap_or_default()).expect("settings");
        settings["glint.mcp.servers"].clone()
    }

    /// The secret `name` of `server`, as the keychain has it.
    pub fn secret(keychain: &MemoryKeychain, server: &str, name: &str) -> Option<String> {
        let (_, secret) =
            keychain.get(&glint_extensions_ui::mcp_secrets::secret_item(server, name))?;
        Some(String::from_utf8(secret).expect("text"))
    }

    /// The rows of the MCP Servers window.
    pub fn rows(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<McpEntry> {
        cx.update(|_, cx| workspace.read(cx).mcp_entries(cx))
    }

    pub fn row(workspace: &Entity<Workspace>, name: &str, cx: &mut VisualTestContext) -> McpEntry {
        rows(workspace, cx)
            .into_iter()
            .find(|row| row.server.name == name)
            .unwrap_or_else(|| panic!("no row {name}"))
    }

    /// A new chat with `pick`, beside the others.
    pub fn chat(
        workspace: &Entity<Workspace>,
        pick: Option<Pick>,
        cx: &mut VisualTestContext,
    ) -> Entity<AgentView> {
        let chats = |cx: &mut VisualTestContext| -> Vec<Entity<AgentView>> {
            cx.update(|_, cx| {
                let items = workspace.read(cx).items_of::<AgentItem>(cx);
                let chats = items.iter().map(|item| item.read(cx).tool().clone());
                chats.collect()
            })
        };
        let before = chats(cx);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_agent_chat_beside_as(None, None, pick, None, window, cx)
            })
        });
        settle(cx);
        let mut new = chats(cx);
        new.retain(|chat| !before.contains(chat));
        assert_eq!(new.len(), 1, "a new chat");
        new.remove(0)
    }

    /// The servers the chat's agent is given now, by name.
    pub fn given(chat: &Entity<AgentView>, cx: &mut VisualTestContext) -> Vec<McpServer> {
        let mut servers = cx.update(|_, cx| chat.read(cx).session().mcp().servers.clone());
        servers.sort_by(|a, b| a.name.cmp(&b.name));
        servers
    }

    pub fn given_names(chat: &Entity<AgentView>, cx: &mut VisualTestContext) -> Vec<String> {
        given(chat, cx)
            .into_iter()
            .map(|server| server.name)
            .collect()
    }
}

mod mcp_025 {
    use super::mcp::*;
    use super::*;
    use glint_agent::mcp::status::{Scope, ServerStatus, State, Tool};
    use glint_agent_ui::agent::mcp::{ProjectChoice, SignInStatus};
    use glint_agent_ui::agent::{AgentView, SignInCard};
    use glint_pickers::mcp_picker::McpOutcome;
    use serde_json::json;

    /// What an agent says of the server `name`.
    fn status(name: &str, state: State, tools: Vec<Tool>) -> ServerStatus {
        ServerStatus {
            name: name.into(),
            state,
            scope: Scope::Glint,
            tools,
        }
    }

    /// A project's server reaches no agent in an untrusted folder, before Allow, once its entry
    /// changes, after Don't Allow, once the answers are reset, or with `glint.mcp.projectServers`
    /// off.
    #[gpui_kit::test]
    fn mcp_project_servers_wait_for_trust_and_a_yes(cx: &mut TestAppContext) {
        use ProjectChoice::{Allowed, NotAllowed, Waiting};
        // The app's trust rule, for the whole process.
        glint_base::project::use_agent_trust();
        let project = demo();
        let write = |team: &str| {
            let sentry = json!({ "type": "http", "url": "https://mcp.sentry.invalid/mcp",
                "headers": { "X-Team": team } });
            let text = json!({ "mcpServers": { "sentry": sentry } }).to_string();
            std::fs::write(project.path(".mcp.json"), text).expect(".mcp.json");
        };
        write("one");
        let (workspace, cx, _) = open(cx, Some(project.root()), "{}");
        let first = chat(&workspace, None, cx);
        // The person's answer about the server, and whether the chat's agent is given it.
        let sees = |cx: &mut VisualTestContext| {
            settle(cx);
            let servers = cx.update(|_, cx| first.read(cx).project_mcp_servers(cx));
            let choice = servers.into_iter().map(|(_, choice)| choice).next();
            (choice, given_names(&first, cx) == ["sentry"])
        };
        let allow = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                first.update(cx, |chat, cx| {
                    chat.answer_project_server("sentry", true, cx)
                })
            })
        };
        assert_eq!(sees(cx), (None, false), "untrusted: not even read");
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.trust_workspace(cx)));
        assert_eq!(sees(cx), (Some(Waiting), false), "trusted");
        allow(cx);
        assert_eq!(sees(cx), (Some(Allowed), true), "Allow");
        let other = chat(&workspace, None, cx);
        assert_eq!(
            given_names(&other, cx),
            ["sentry"],
            "the project's next chat"
        );

        write("two");
        cx.update(|_, cx| first.update(cx, |chat, cx| chat.reread_project_servers(cx)));
        assert_eq!(sees(cx), (Some(Waiting), false), "another header");
        run(&workspace, "glint.mcp.showServers", cx);
        act(&workspace, McpOutcome::Answer("sentry".into(), false), cx);
        assert_eq!(sees(cx), (Some(NotAllowed), false), "Don't Allow");
        run(&workspace, "glint.mcp.resetProjectChoices", cx);
        assert_eq!(sees(cx), (Some(Waiting), false), "reset");

        allow(cx);
        assert_eq!(sees(cx), (Some(Allowed), true));
        let off = r#"{"glint.mcp.projectServers": false}"#;
        cx.update(|_, cx| glint_base::config::set_user_settings_text(off, cx));
        assert_eq!(sees(cx), (None, false), "the setting off");
    }

    /// Add Server… keeps a ticked secret in the keychain and writes `${secret:…}` in its place. An
    /// unticked one stays as typed.
    #[gpui_kit::test]
    fn mcp_secrets_stay_in_the_keychain(cx: &mut TestAppContext) {
        use glint_settings::import::mcp::SecretPlace;
        let (workspace, cx, keychain) = open(cx, None, "{}");
        run(&workspace, "glint.mcp.addServer", cx);
        let form = dialog(&workspace, cx).expect("Add Server…");
        cx.update(|window, cx| {
            form.update(cx, |form, cx| {
                let env = "GITHUB_TOKEN=ghp_kept\nOTHER_API_KEY=typed\nREGION=eu";
                form.set_text("env", env, window, cx);
                form.set_kept(
                    "github",
                    SecretPlace::Env("OTHER_API_KEY".into()),
                    false,
                    cx,
                )
            })
        });
        // The name has the keyboard first; Enter in any field adds the server.
        for (keys, text) in [
            ("tab", "npx"),
            ("tab", "-y @modelcontextprotocol/server-github"),
            ("shift-tab shift-tab", "github"),
        ] {
            cx.simulate_keystrokes(keys);
            cx.simulate_input(text);
        }
        cx.simulate_keystrokes("enter");
        settle(cx);
        assert!(dialog(&workspace, cx).is_none(), "closed");
        assert_eq!(
            written(cx),
            json!({ "github": {
                "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"],
                "env": { "GITHUB_TOKEN": "${secret:GITHUB_TOKEN}", "OTHER_API_KEY": "typed",
                         "REGION": "eu" },
                "enabled": true } })
        );
        let kept = |name| secret(&keychain, "github", name);
        assert_eq!(kept("GITHUB_TOKEN").as_deref(), Some("ghp_kept"));
        assert_eq!(kept("OTHER_API_KEY"), None);
    }

    /// A server switched off in a chat stays off in it after a restart, and a new chat starts with
    /// every server. Not Now puts a sign-in's card away in its chat alone. The window's switch is
    /// for every chat.
    #[gpui_kit::test]
    fn mcp_chat_switches(cx: &mut TestAppContext) {
        let settings = r#"{"glint.mcp.servers": {
            "linear": {"url": "https://mcp.linear.invalid/mcp"},
            "notion": {"url": "https://mcp.notion.invalid/mcp"}
        }}"#;
        let (workspace, cx, _) = open(cx, None, settings);
        let first = chat(&workspace, None, cx);
        cx.update(|_, cx| first.update(cx, |chat, cx| chat.toggle_mcp_for_chat("linear", cx)));
        assert_eq!(given_names(&first, cx), ["notion"]);
        let state = cx.update(|_, cx| first.read(cx).saved_state());
        let restored = chat(&workspace, None, cx);
        assert_eq!(
            given_names(&restored, cx),
            ["linear", "notion"],
            "a new chat"
        );
        cx.update(|_, cx| restored.update(cx, |chat, cx| chat.restore_state(&state, cx)));
        settle(cx);
        assert_eq!(given_names(&restored, cx), ["notion"], "after a restart");

        let asks = |chat: &Entity<AgentView>, cx: &mut VisualTestContext| match cx
            .update(|_, cx| chat.read(cx).mcp_sign_in_card(cx))
        {
            Some(SignInCard::Needs { server, .. }) => server.name,
            other => format!("{other:?}"),
        };
        for chat in [&first, &restored] {
            let needs = vec![status("notion", State::NeedsSignIn, Vec::new())];
            cx.update(|_, cx| chat.update(cx, |chat, cx| chat.stand_in_mcp(needs, None, None, cx)));
            assert_eq!(asks(chat, cx), "notion");
        }
        cx.update(|_, cx| first.update(cx, |chat, cx| chat.not_now_mcp("notion", cx)));
        assert_eq!(asks(&first, cx), "None", "Not Now");
        assert_eq!(asks(&restored, cx), "notion", "the other chat still asks");

        let fresh = chat(&workspace, None, cx);
        act(&workspace, McpOutcome::Toggle("notion".into()), cx);
        assert_eq!(given_names(&fresh, cx), ["linear"]);
        assert!(given_names(&first, cx).is_empty());
    }

    /// With no chat open, and after a restart, the window shows what agents last reported of a
    /// server: its tools, with when they came, or that it needs a sign-in. Remove takes a server's
    /// entry and its secret. Import copies an agent's own server, marked where it came from, and
    /// never replaces one of yours.
    #[gpui_kit::test]
    fn mcp_window_shows_removes_and_imports(cx: &mut TestAppContext) {
        let settings = r#"{"glint.mcp.servers": {
            "linear": {"url": "https://mcp.linear.invalid/mcp"},
            "sentry": {"url": "https://mcp.sentry.invalid/mcp"},
            "taken": {"command": "mine"}
        }}"#;
        let (workspace, cx, keychain) = open(cx, None, settings);
        let tool = Tool {
            name: "list_issues".into(),
            description: Some("Lists issues".into()),
        };
        let report = [
            status("linear", State::Connected, vec![tool]),
            status("sentry", State::NeedsSignIn, Vec::new()),
        ];
        cx.update(|_, cx| {
            glint_agent_ui::agent::mcp::update_kept(cx, |kept| {
                kept.report("Claude Code", &report, 1_765_000_000);
                let saved = serde_json::to_string(kept).expect("saved");
                *kept = serde_json::from_str(&saved).expect("read again");
            })
        });
        let linear = row(&workspace, "linear", cx);
        let tools = [("list_issues".to_owned(), Some("Lists issues".to_owned()))];
        assert_eq!(linear.tools, tools);
        assert_eq!(linear.tools_read, Some(1_765_000_000));
        assert_eq!(linear.sign_in, None);
        let sentry = row(&workspace, "sentry", cx);
        assert_eq!(sentry.state, "Needs sign-in in Claude Code");
        assert_eq!(sentry.sign_in, Some(SignInStatus::NeedsSignIn));
        act(&workspace, McpOutcome::Remove("sentry".into()), cx);

        act(&workspace, McpOutcome::UseToken("linear".into()), cx);
        fill(&workspace, &[("token", "lin_secret")], cx);
        assert_eq!(
            written(cx)["linear"]["headers"],
            json!({ "Authorization": "Bearer ${secret:token}" })
        );
        let kept = || secret(&keychain, "linear", "token");
        assert_eq!(kept().as_deref(), Some("lin_secret"));
        act(&workspace, McpOutcome::Remove("linear".into()), cx);
        assert_eq!(written(cx), json!({ "taken": { "command": "mine" } }));
        assert_eq!(kept(), None);

        let home = demo();
        let theirs = json!({ "mcpServers": {
            "notes": { "command": "notes-mcp", "args": ["--stdio"] },
            "taken": { "command": "theirs" } } });
        std::fs::write(home.path(".claude.json"), theirs.to_string()).expect(".claude.json");
        cx.update(|_, cx| workspace.update(cx, |ws, _| ws.set_mcp_home(home.root().to_path_buf())));
        for name in ["notes", "taken"] {
            let import = McpOutcome::Import(name.into(), "Claude Code".into());
            act(&workspace, import, cx);
        }
        assert_eq!(
            written(cx),
            json!({
                "notes": { "command": "notes-mcp", "args": ["--stdio"], "enabled": true,
                           "from": "import:claude-code" },
                "taken": { "command": "mine" } })
        );
    }
}

/// Connectors, store extensions that give MCP servers.
mod mcp_026 {
    use super::mcp::*;
    use super::*;
    use glint_app::workspace::store_commands::INSTALL_COMMAND;
    use glint_base::github::MemoryKeychain;
    use glint_extensions::store::stand_in::StoreStandIn;
    use glint_extensions_ui::extensions_picker::{ExtensionRef, ExtensionsOutcome, StoreAction};
    use glint_extensions_ui::extensions_store;
    use glint_pickers::mcp_picker::{McpOrigin, McpOutcome};
    use serde_json::json;

    /// OAuth or an API key, with its tools listed.
    const LINEAR: &str = r#"{ "name": "linear", "remote": { "url": "https://mcp.linear.invalid/mcp" },
        "signIn": { "oauth": true, "token": { "header": "Authorization", "value": "Bearer {token}",
            "label": "Linear API key", "create": "https://linear.invalid/settings/api" } },
        "tools": [{ "name": "list_issues", "description": "Lists issues." },
                  { "name": "create_issue", "description": "Makes an issue." }] }"#;
    /// OAuth only.
    const NOTION: &str = r#"{ "name": "notion", "remote": { "url": "https://mcp.notion.invalid/mcp" },
        "signIn": { "oauth": true } }"#;
    /// A token only, sent as the vendor says.
    const SENTRY: &str = r#"{ "name": "sentry", "remote": { "url": "https://mcp.sentry.invalid/mcp" },
        "signIn": { "token": { "header": "Authorization", "value": "Sentry-Bearer {token}",
            "label": "Sentry auth token", "create": "https://sentry.invalid/settings/tokens" } } }"#;
    /// A local one with settings: a required one with a default, a required secret, an
    /// optional one.
    const ACME: &str = r#"{ "name": "acme", "local": { "npx": "acme-mcp@1.2.3" },
        "settings": [
            { "id": "region", "label": "Region", "required": true, "default": "eu", "env": "ACME_REGION" },
            { "id": "api-key", "label": "Acme API key", "required": true, "secret": true, "env": "ACME_KEY" },
            { "id": "team", "label": "Team", "env": "ACME_TEAM" } ] }"#;

    struct Stand {
        _project: Project,
        _store: StoreStandIn,
        keychain: MemoryKeychain,
        /// The folder Glint's extensions go to.
        root: PathBuf,
    }

    impl Drop for Stand {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    /// A window with `settings` whose Extensions view shows the connectors above, from a stand-in
    /// store that has a theme too.
    fn browse<'a>(
        settings: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext, Stand) {
        let project = demo();
        let (workspace, cx, keychain) = open(cx, Some(project.root()), settings);
        let store = StoreStandIn::start().expect("store");
        let publish = |id: &str, name: &str, contributes: String| {
            let manifest = format!(
                r#"{{ "id": "{id}", "name": "{name}", "version": "1.0.0", "publisher": "glint",
                   "description": "{name} for the tests.", "license": "MIT",
                   "repository": "https://github.com/glinthq/extensions", "glint": ">=0.7.0",
                   "contributes": {{ {contributes} }} }}"#
            );
            store
                .publish(&[
                    ("glint-extension.json", manifest.as_bytes()),
                    ("theme.json", b"{}"),
                ])
                .expect("published");
        };
        for (id, name, server) in [
            ("linear", "Linear", LINEAR),
            ("notion", "Notion", NOTION),
            ("sentry", "Sentry", SENTRY),
            ("acme", "Acme", ACME),
        ] {
            publish(id, name, format!(r#""mcpServers": [{server}]"#));
        }
        let theme =
            r#""themes": [{ "label": "Nordic", "uiTheme": "vs-dark", "path": "theme.json" }]"#;
        publish("nordic", "Nordic", theme.into());
        let root = glint_platform::temp::run_dir("glint-app-026");
        let source = store.store();
        cx.update(|_, cx| {
            glint_base::extensions::set_glint_extensions_dir(root.clone(), cx);
            extensions_store::use_store(source, cx);
        });
        run(&workspace, "glint.mcp.showStore", cx);
        until(cx, "the store's list", |cx| {
            cx.update(|_, cx| {
                extensions_store::peek(cx)
                    .and_then(|state| state.lookup.as_ref())
                    .is_some_and(|lookup| lookup.index.is_some())
            })
        });
        let stand = Stand {
            _project: project,
            _store: store,
            keychain,
            root,
        };
        (workspace, cx, stand)
    }

    fn installed(id: &str, cx: &mut VisualTestContext) -> bool {
        cx.update(|_, cx| glint_extensions_ui::connectors::is_installed(id, cx))
    }

    /// The install command of `id`.
    fn ask(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                assert!(ws.run_extension_command(INSTALL_COMMAND, Some(id), None, window, cx));
            })
        });
        settle(cx);
    }

    fn install(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
        ask(workspace, id, cx);
        until(cx, "it is installed", |cx| installed(id, cx));
        settle(cx);
    }

    fn uninstall(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
        act_on_extension(workspace, ExtensionsOutcome::UninstallGlint(id.into()), cx);
        until(cx, "it is uninstalled", |cx| !installed(id, cx));
        settle(cx);
    }

    /// An installed connector's server is in MCP Servers and goes to the agents. The person's
    /// switch is an entry with that change alone. Disabling the extension takes the server out,
    /// uninstalling it its entry and secret too.
    #[gpui_kit::test]
    fn mcp_connector_install_disable_uninstall(cx: &mut TestAppContext) {
        let (workspace, cx, stand) = browse("{}", cx);
        install(&workspace, "notion", cx);
        // The window's rows from the store, `-` before one that is off | what the agents get | the
        // problems said.
        let seen = |cx: &mut VisualTestContext| {
            let rows = rows(&workspace, cx)
                .into_iter()
                .map(|row| match row.origin {
                    McpOrigin::Store { enabled, extension } => {
                        format!("{}{extension}", if enabled { "" } else { "-" })
                    }
                    other => format!("{other:?}"),
                });
            let rows: Vec<String> = rows.collect();
            let config = cx.update(|_, cx| glint_agent_ui::agent::mcp::config(cx));
            let agents: Vec<String> = config.servers.into_iter().map(|s| s.name).collect();
            let seen = [rows.join(" "), agents.join(" "), config.notes.join(" ")];
            seen.join(" | ")
        };
        assert_eq!(seen(cx), "notion | notion | ");
        act(&workspace, McpOutcome::Toggle("notion".into()), cx);
        assert_eq!(seen(cx), "-notion |  | ");
        assert_eq!(written(cx), json!({ "notion": { "enabled": false } }));
        act(&workspace, McpOutcome::Toggle("notion".into()), cx);
        assert_eq!(seen(cx), "notion | notion | ");

        // The entry stays, a change to a server that is not there.
        let alone = " |  | notion: no installed connector gives this server";
        for (disabled, then) in [(true, alone), (false, "notion | notion | ")] {
            let id = "notion".to_owned();
            let set = ExtensionsOutcome::SetDisabled { id, disabled };
            act_on_extension(&workspace, set, cx);
            assert_eq!(seen(cx), then, "disabled: {disabled}");
        }

        act(&workspace, McpOutcome::UseToken("notion".into()), cx);
        fill(&workspace, &[("token", "ntn_secret")], cx);
        let kept = || secret(&stand.keychain, "notion", "token");
        assert_eq!(kept().as_deref(), Some("ntn_secret"));
        uninstall(&workspace, "notion", cx);
        assert_eq!(seen(cx), " |  | ");
        assert_eq!(kept(), None);
        assert_eq!(written(cx), json!({}));
    }

    /// Uninstalling a connector leaves a whole server of the person's own of that name, and its
    /// secret.
    #[gpui_kit::test]
    fn mcp_connector_uninstall_keeps_yours(cx: &mut TestAppContext) {
        let yours = json!({ "notion": { "url": "https://example.com/mcp",
            "headers": { "Authorization": "Bearer ${secret:token}" } } });
        let settings = json!({ "glint.mcp.servers": yours }).to_string();
        let (workspace, cx, stand) = browse(&settings, cx);
        let item = glint_extensions_ui::mcp_secrets::secret_item("notion", "token");
        stand.keychain.insert(&item, "token", b"mine");
        install(&workspace, "notion", cx);
        uninstall(&workspace, "notion", cx);
        assert_eq!(written(cx), yours);
        assert_eq!(
            secret(&stand.keychain, "notion", "token").as_deref(),
            Some("mine")
        );
    }

    /// Install of a connector with settings opens its form, from its row, its page and the command.
    /// The required ones are filled first. Its secret goes to the keychain, the rest to an entry
    /// with nothing but them.
    #[gpui_kit::test]
    fn mcp_connector_settings(cx: &mut TestAppContext) {
        let (workspace, cx, stand) = browse("{}", cx);
        let from_its_row = ExtensionsOutcome::Store(StoreAction::Install("acme".into()));
        act_on_extension(&workspace, from_its_row, cx);
        let form = dialog(&workspace, cx).expect("the form");
        let missing = cx.update(|_, cx| form.read(cx).missing(cx));
        assert_eq!(missing, ["Acme API key"], "the default fills Region");
        // Not `simulate_keystrokes`, whose Enter types a line break too, and typing clears the
        // message.
        cx.dispatch_action(gpui_kit::base::input::Enter {
            secondary: false,
            shift: false,
        });
        settle(cx);
        let error = cx.update(|_, cx| form.read(cx).error().map(str::to_owned));
        assert_eq!(error.as_deref(), Some("Fill in Acme API key"));
        click("mcp-dialog-cancel", cx);
        assert!(dialog(&workspace, cx).is_none());
        assert!(!installed("acme", cx), "Cancel installs nothing");

        ask(&workspace, "acme", cx);
        let typed = [("api-key", "acme_secret"), ("team", "core")];
        fill(&workspace, &typed, cx);
        until(cx, "it is installed", |cx| installed("acme", cx));
        settle(cx);
        assert_eq!(
            written(cx),
            json!({ "acme": { "enabled": true, "env": { "ACME_REGION": "eu",
                "ACME_KEY": "${secret:api-key}", "ACME_TEAM": "core" } } })
        );
        assert_eq!(
            secret(&stand.keychain, "acme", "api-key").as_deref(),
            Some("acme_secret")
        );
    }

    /// After an install the notification and the page say who signs in and lead to the server in
    /// MCP Servers. A token is offered only where the server takes one, and asked for at once where
    /// it takes nothing else.
    #[gpui_kit::test]
    fn mcp_connector_next_step(cx: &mut TestAppContext) {
        let (workspace, cx, _stand) = browse("{}", cx);
        install(&workspace, "linear", cx);
        install(&workspace, "notion", cx);
        // The notification's words, and its buttons' commands with what they are given.
        let said = |title: &str, cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let notifications = workspace.read(cx).notifications().entries();
                let entry = notifications
                    .iter()
                    .find(|entry| entry.notification.title == title)
                    .unwrap_or_else(|| panic!("nothing said {title}"));
                let said = &entry.notification;
                let buttons: Vec<String> = said
                    .action
                    .iter()
                    .chain(&said.secondary)
                    .map(|button| {
                        let given = button.argument.as_deref().unwrap_or_default();
                        format!("{} {given}", button.command)
                    })
                    .collect();
                (said.message.clone().unwrap_or_default(), buttons)
            })
        };
        let signs_in = "Sign in to Linear once, and every agent uses it: Claude Code, Codex, \
                        Cursor and every profile. A token works too.";
        let (message, buttons) = said("Linear 1.0.0 is installed.", cx);
        assert_eq!(message, signs_in);
        assert_eq!(
            buttons,
            ["glint.mcp.showServers linear", "glint.mcp.useToken linear"]
        );
        let (message, buttons) = said("Notion 1.0.0 is installed.", cx);
        assert_eq!(
            message,
            "Sign in to Notion once, and every agent uses it: Claude Code, Codex, Cursor and \
             every profile."
        );
        assert_eq!(buttons, ["glint.mcp.showServers notion"]);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.run_notification_action("glint.mcp.useToken", Some("linear"), window, cx)
            })
        });
        settle(cx);
        // Use a Token… asks for it.
        fill(&workspace, &[("token", "lin_x")], cx);
        assert_eq!(
            written(cx)["linear"]["headers"],
            json!({ "Authorization": "Bearer ${secret:token}" })
        );

        install(&workspace, "sentry", cx);
        fill(&workspace, &[("token", "sntrys_x")], cx);
        assert_eq!(
            written(cx)["sentry"]["headers"],
            json!({ "Authorization": "Sentry-Bearer ${secret:token}" })
        );

        let selected = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let picker = workspace.read(cx).mcp_servers_picker()?.read(cx);
                Some(picker.delegate.selected_entry()?.server.name.clone())
            })
        };
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.run_notification_action("glint.mcp.showServers", Some("notion"), window, cx)
            })
        });
        settle(cx);
        assert_eq!(selected(cx).as_deref(), Some("notion"));
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert_eq!(selected(cx), None, "closed");

        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_extension_page(ExtensionRef::Glint("linear".into()), false, window, cx)
            })
        });
        settle(cx);
        let page = cx.update(|_, cx| workspace.read(cx).extension_pages(cx).remove(0));
        let lines = cx.update(|_, cx| page.read(cx).content().glint_detail(glint_l10n::Locale::En));
        assert!(
            lines.contains(&"Tools: list_issues, create_issue".to_owned())
                && lines.contains(&format!("Signing in: {signs_in}")),
            "{lines:?}"
        );
        click("extension-page-showinmcpservers", cx);
        assert_eq!(selected(cx).as_deref(), Some("linear"));
    }

    /// Browse Connectors… shows the Extensions view with `@mcp `, which lists connectors alone.
    /// Open Extension Page of a server opens its connector's page.
    #[gpui_kit::test]
    fn connectors_are_listed_and_lead_to_their_page(cx: &mut TestAppContext) {
        let (workspace, cx, _stand) = browse("{}", cx);
        install(&workspace, "notion", cx);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.show_extensions(Some("@installed "), window, cx)
            })
        });
        act(&workspace, McpOutcome::BrowseConnectors, cx);
        let (text, rows) = cx.update(|_, cx| {
            let view = workspace.read(cx).extensions_view(cx).expect("the view");
            let view = view.read(cx);
            (view.text(cx).to_string(), view.content().row_labels())
        });
        assert_eq!(text, "@mcp ");
        assert_eq!(
            rows,
            [
                "# Installed",
                "Notion",
                "# Glint Store",
                "Acme",
                "Linear",
                "Sentry"
            ]
        );
        act(&workspace, McpOutcome::OpenExtension("notion".into()), cx);
        let page = cx.update(|_, cx| workspace.read(cx).extension_pages(cx).remove(0));
        cx.update(|_, cx| assert_eq!(page.read(cx).head().expect("read").name, "Notion"));
    }
}

/// Servers from the MCP Registry, read through a stand-in copy.
mod mcp_027 {
    use super::mcp::*;
    use super::*;
    use std::sync::{Arc, Mutex};

    use glint_agent::mcp::registry::{self, Page};
    use glint_base::github::MemoryKeychain;
    use glint_extensions_ui::extensions_picker::{ExtensionsOutcome, SearchOverride};
    use glint_extensions_ui::mcp_registry::RegistrySearchOverride;
    use glint_tabs::items::extensions::ExtensionsList;
    use serde_json::json;

    /// The stand-in copy's one page: a remote with a secret header and an npm package.
    const PAGE: &str = r#"{
        "servers": [
          { "server": { "name": "dev.acme/weather", "title": "Acme Weather",
              "description": "Forecasts for your agents.", "version": "1.2.0",
              "remotes": [{ "type": "streamable-http", "url": "https://mcp.acme.invalid/mcp",
                "headers": [{ "name": "Authorization", "value": "Bearer {token}", "isRequired": true,
                  "variables": { "token": { "description": "Your API key", "isRequired": true,
                                            "isSecret": true } } }] }] },
            "_meta": { "io.modelcontextprotocol.registry/official": {
              "status": "active", "isLatest": true, "publishedAt": "2026-12-01T10:00:00Z" } } },
          { "server": { "name": "io.github.acme/files", "title": "Acme Files",
              "description": "Files.", "version": "0.3.0",
              "packages": [{ "registryType": "npm", "identifier": "@acme/files-mcp",
                "version": "0.3.0", "transport": { "type": "stdio" } }] },
            "_meta": { "io.modelcontextprotocol.registry/official": {
              "status": "active", "isLatest": true, "publishedAt": "2026-12-02T10:00:00Z" } } }
        ],
        "metadata": { "count": 2 },
        "_meta": { "dev.tryglint/mcp-copy": { "complete": true,
                   "syncedAt": "2026-12-16T10:00:00Z" } }
    }"#;
    /// The registry's group in the Extensions view: its heading, a warning and its servers.
    const GROUP: [&str; 4] = [
        "# MCP Registry",
        "~ From the MCP Registry. Glint does not review these servers. Install only what you trust.",
        "Acme Weather",
        "Acme Files",
    ];

    struct Stand {
        _project: Project,
        keychain: MemoryKeychain,
        /// The words of each question the copy got.
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Stand {
        fn asked(&self) -> Vec<String> {
            self.asked.lock().expect("asked").clone()
        }
    }

    /// A window whose MCP Registry is the page above, and whose Open VSX has nothing.
    fn stand_in(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext, Stand) {
        let project = demo();
        let (workspace, cx, keychain) = open(cx, Some(project.root()), "{}");
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        cx.update(|_, cx| {
            cx.set_global(SearchOverride(Arc::new(|_: &str| Ok(Vec::new()))));
            cx.set_global(RegistrySearchOverride(Arc::new(
                move |_url: &str, words: &str, _cursor: Option<&str>| -> anyhow::Result<Page> {
                    log.lock().expect("asked").push(words.to_owned());
                    Ok(registry::parse_page(PAGE)?)
                },
            )));
        });
        let stand = Stand {
            _project: project,
            keychain,
            asked,
        };
        (workspace, cx, stand)
    }

    fn view(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ExtensionsList> {
        cx.update(|_, cx| workspace.read(cx).extensions_view(cx))
            .expect("the view")
    }

    /// The rows of the Extensions view with `text` in its field, once everybody answered.
    fn listed(
        workspace: &Entity<Workspace>,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> Vec<String> {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.show_extensions(Some(text), window, cx))
        });
        settle(cx);
        settle(cx);
        let view = view(workspace, cx);
        cx.update(|_, cx| view.read(cx).content().row_labels())
    }

    /// Install on a row opens the review and writes nothing. The review's Install waits for the
    /// required secret, keeps it in the keychain and writes the entry. The row then says Installed
    /// and MCP Servers where the server came from.
    #[gpui_kit::test]
    fn mcp_registry_install(cx: &mut TestAppContext) {
        let (workspace, cx, stand) = stand_in(cx);
        let rows = listed(&workspace, "@registry weather", cx);
        let weather = rows
            .iter()
            .position(|row| row == "Acme Weather")
            .expect("its row");
        let install = format!("extensions-row-{weather}-install");
        click(gpui_kit::SharedString::from(install), cx);
        let review = dialog(&workspace, cx).expect("the review");
        click("mcp-dialog-submit", cx);
        assert_eq!(written(cx), json!(null), "without its secret");
        assert!(cx.update(|_, cx| review.read(cx).is_registry_review()));

        fill(&workspace, &[("token", "sk-weather")], cx);
        until(cx, "its entry", |cx| written(cx) != json!(null));
        settle(cx);
        assert_eq!(
            written(cx),
            json!({ "weather": { "type": "http", "url": "https://mcp.acme.invalid/mcp",
                "headers": { "Authorization": "Bearer ${secret:token}" }, "enabled": true,
                "from": "registry:dev.acme/weather@1.2.0" } })
        );
        assert_eq!(
            secret(&stand.keychain, "weather", "token").as_deref(),
            Some("sk-weather")
        );
        let view = view(&workspace, cx);
        let note = cx.update(|_, cx| view.read(cx).content().row_note(weather));
        assert!(note.is_some_and(|note| note.ends_with("Installed")));
        let origin = row(&workspace, "weather", cx).detail();
        assert!(origin.contains("From the MCP Registry"), "{origin}");
    }

    /// "Run it locally instead" says what the package needs and this computer lacks, and installs
    /// the command that starts it.
    #[gpui_kit::test]
    fn mcp_registry_local_needs(cx: &mut TestAppContext) {
        let (workspace, cx, _stand) = stand_in(cx);
        let server = registry::parse_record(&json!({
            "server": { "name": "dev.acme/both", "description": "x", "version": "1.0.0",
                "remotes": [{ "type": "streamable-http", "url": "https://mcp.acme.invalid/mcp" }],
                "packages": [{ "registryType": "npm", "identifier": "@acme/both",
                    "version": "1.0.0", "transport": { "type": "stdio" } }] },
            "_meta": {}
        }))
        .expect("a record");
        cx.update(|_, cx| {
            let mut config = glint_agent_ui::agent::mcp::config(cx);
            config.found = [("npx".to_owned(), None)].into_iter().collect();
            glint_agent_ui::agent::mcp::set_config(config, cx);
        });
        let install = ExtensionsOutcome::InstallFromRegistry(Box::new(server));
        act_on_extension(&workspace, install, cx);
        let needs = |cx: &mut VisualTestContext| cx.debug_bounds("registry-review-needs").is_some();
        assert!(!needs(cx), "the remote needs nothing");
        for local in [true, false, true] {
            click("registry-review-local", cx);
            assert_eq!(needs(cx), local, "run locally: {local}");
        }
        click("mcp-dialog-submit", cx);
        until(cx, "its entry", |cx| written(cx) != json!(null));
        assert_eq!(
            written(cx),
            json!({ "both": { "command": "npx", "args": ["-y", "@acme/both@1.0.0"],
                "enabled": true, "from": "registry:dev.acme/both@1.0.0" } })
        );
    }

    /// Plain words and `@mcp` alone ask the registry nothing. `@registry` lists it alone, and
    /// `@mcp` with words adds it after the others. With `glint.mcp.registry` off it is not asked,
    /// and `@registry` says so.
    #[gpui_kit::test]
    fn the_registry_is_asked_only_by_its_filters_and_when_on(cx: &mut TestAppContext) {
        let (workspace, cx, stand) = stand_in(cx);
        for text in ["acme", "@mcp "] {
            listed(&workspace, text, cx);
        }
        assert!(stand.asked().is_empty(), "{:?}", stand.asked());
        run(&workspace, "glint.mcp.showRegistry", cx);
        let shown = view(&workspace, cx);
        let text = cx.update(|_, cx| shown.read(cx).text(cx).to_string());
        assert_eq!(text, "@registry ");
        assert_eq!(listed(&workspace, "@registry ", cx), GROUP);
        assert_eq!(stand.asked(), [""]);
        let rows = listed(&workspace, "@mcp acme", cx);
        assert!(rows.len() > GROUP.len(), "the others: {rows:?}");
        assert_eq!(rows[rows.len() - GROUP.len()..], GROUP);
        assert_eq!(stand.asked(), ["", "acme"]);

        let off = r#"{"glint.mcp.registry": false}"#;
        cx.update(|_, cx| glint_base::config::set_user_settings_text(off, cx));
        let rows = listed(&workspace, "@registry weather", cx);
        assert_eq!(rows, ["~ The MCP Registry is off (glint.mcp.registry)."]);
        let rows = listed(&workspace, "@mcp weather", cx);
        assert!(!rows.contains(&GROUP[0].to_owned()), "{rows:?}");
        assert_eq!(stand.asked().len(), 2);
    }
}

/// Glint signs in to a remote MCP server once, for every agent and profile.
mod mcp_080 {
    use super::mcp::*;
    use super::*;
    use std::sync::Arc;

    use glint_agent::Agent;
    use glint_agent::mcp::oauth::{self, MemoryStore, Tokens};
    #[cfg(unix)]
    use glint_agent_ui::agent::SignInCard;
    use glint_agent_ui::agent::mcp::{ProjectChoice, SignInStatus};
    use glint_pickers::mcp_picker::{McpOrigin, McpOutcome};
    use glint_tools::agents::Pick;

    const URL: &str = "https://mcp.linear.invalid/mcp";
    const SETTINGS: &str = r#"{"glint.mcp.servers": {
        "linear": {"url": "https://mcp.linear.invalid/mcp", "signIn": "oauth"}
    }}"#;

    /// A window with Glint's sign-ins kept in `store`, and its list of them in `dir`.
    fn window<'a>(
        cx: &'a mut TestAppContext,
        root: Option<&Path>,
        settings: &str,
        store: &Arc<MemoryStore>,
        dir: &Path,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (workspace, cx, _) = open(cx, root, settings);
        let (list, data) = (dir.join("mcp-sign-ins.json"), dir.to_path_buf());
        let glint = Some("/opt/Glint/glint".to_owned());
        cx.update(|_, cx| {
            glint_base::mcp_oauth::install(store.clone(), Some(list), data, glint, false, cx)
        });
        settle(cx);
        (workspace, cx)
    }

    /// What a finished sign-in leaves: the tokens in the store, the app holding them.
    fn signed_in(store: &MemoryStore, cx: &mut VisualTestContext) {
        let tokens = Tokens {
            access_token: "at-secret-1".into(),
            refresh_token: Some("rt-secret-1".into()),
            expires_at: Some(oauth::now() + 3600),
            obtained_at: None,
            scope: "read".into(),
            issuer: "https://auth.linear.invalid".into(),
            client_id: "https://tryglint.dev/mcp/client.json".into(),
            token_endpoint: "https://auth.linear.invalid/token".into(),
            revocation_endpoint: None,
            resource: URL.into(),
        };
        oauth::keep_tokens(store, URL, &tokens).expect("kept");
        cx.update(|_, cx| glint_base::mcp_oauth::held(URL, tokens.header(), tokens.expires_at, cx));
        settle(cx);
    }

    /// One sign-in serves every agent and profile until Sign Out. Claude Code and Codex are given
    /// Glint's helper, an ACP agent the header. No token is in the settings or in Glint's list of
    /// sign-ins.
    #[gpui_kit::test]
    fn one_sign_in_serves_every_agent_until_sign_out(cx: &mut TestAppContext) {
        let dir = glint_platform::temp::run_dir("mcp-080-every-agent");
        let store = Arc::new(MemoryStore::default());
        let (workspace, cx) = window(cx, None, SETTINGS, &store, &dir);
        let work = Pick {
            agent: Agent::Claude,
            profile: Some(glint_agent::Profile {
                id: "work".into(),
                name: "Work".into(),
                agent: Agent::Claude,
                folder: dir.join("work"),
                model: None,
            }),
        };
        let picks = [Pick::agent(Agent::Codex), Pick::agent(Agent::Cursor), work];
        let chats = picks.map(|pick| chat(&workspace, Some(pick), cx));
        // The row's status, and what each chat's agent is given to sign in with.
        let seen = |cx: &mut VisualTestContext| {
            let given = chats.each_ref().map(|chat| {
                let linear = given(chat, cx).remove(0);
                let header = linear.headers.get("Authorization").cloned();
                match linear.headers_helper {
                    Some(helper) if helper.contains("--mcp-header") && helper.contains(URL) => {
                        assert_eq!(header, None, "a helper, not a value");
                        "the helper".to_owned()
                    }
                    Some(helper) => helper,
                    None => header.unwrap_or_default(),
                }
            });
            (row(&workspace, "linear", cx).sign_in, given)
        };
        let nothing = (
            Some(SignInStatus::NeedsSignIn),
            ["", "", ""].map(String::from),
        );
        assert_eq!(seen(cx), nothing);
        let menu = cx.update(|_, cx| chats[1].read(cx).mcp_menu_rows(cx).remove(0));
        assert_eq!(
            (&*menu.name, &*menu.label, menu.sign_in),
            ("linear", "Needs sign-in", Some(SignInStatus::NeedsSignIn)),
            "in Cursor's menu too"
        );

        signed_in(&store, cx);
        let given = ["the helper", "Bearer at-secret-1", "the helper"].map(String::from);
        assert_eq!(seen(cx), (Some(SignInStatus::SignedIn), given));
        let settings = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
        let list = std::fs::read_to_string(dir.join("mcp-sign-ins.json")).expect("the list");
        assert!(list.contains(URL), "{list}");
        for text in [settings.expect("settings"), list] {
            for secret in ["at-secret-1", "rt-secret-1", "Bearer"] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }

        act(&workspace, McpOutcome::SignOut("linear".into()), cx);
        until(cx, "the tokens are gone", |_| store.items().is_empty());
        settle(cx);
        assert_eq!(seen(cx), nothing);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A project's allowed server at the address of one of yours has its sign-in. One the person
    /// has not answered for shows none.
    #[gpui_kit::test]
    fn project_server_shares_sign_in(cx: &mut TestAppContext) {
        glint_base::project::use_agent_trust();
        let dir = glint_platform::temp::run_dir("mcp-080-project");
        let project = demo();
        let servers = serde_json::json!({ "mcpServers": {
            "team-linear": { "type": "http", "url": format!("{URL}/") },
            "other": { "type": "http", "url": "https://mcp.other.invalid/mcp" } } });
        std::fs::write(project.path(".mcp.json"), servers.to_string()).expect(".mcp.json");
        let store = Arc::new(MemoryStore::default());
        let (workspace, cx) = window(cx, Some(project.root()), SETTINGS, &store, &dir);
        let chat = chat(&workspace, None, cx);
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.trust_workspace(cx)));
        settle(cx);
        cx.update(|_, cx| {
            chat.update(cx, |chat, cx| {
                chat.answer_project_server("team-linear", true, cx)
            })
        });
        signed_in(&store, cx);
        run(&workspace, "glint.mcp.showServers", cx);
        let mut seen = |name: &str| {
            let row = row(&workspace, name, cx);
            (row.origin, row.sign_in)
        };
        let project = McpOrigin::Project;
        assert_eq!(
            seen("team-linear"),
            (
                project(ProjectChoice::Allowed),
                Some(SignInStatus::SignedIn)
            )
        );
        assert_eq!(seen("other"), (project(ProjectChoice::Waiting), None));
        let given = given(&chat, cx);
        let team = given.iter().find(|server| server.name == "team-linear");
        assert!(team.is_some_and(|server| server.headers_helper.is_some()));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// As the owner chose (2026-12-16): an ACP chat whose session holds a token Glint has since
    /// refreshed says so once that token runs out, not before. Not Now puts it away. Restart Chat
    /// goes on with the session, with the new header.
    #[cfg(unix)]
    #[gpui_kit::test]
    fn acp_restart_after_expiry(cx: &mut TestAppContext) {
        let dir = glint_platform::temp::run_dir("mcp-080-acp-expiry");
        let bin = dir.join("cursor");
        let initialize = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"mcpCapabilities":{"http":true,"sse":false}},"authMethods":[]}"#;
        let cursor = glint_agent::fake::acp::responder(
            &bin,
            initialize,
            &[
                ("session/new", &[], r#"{"sessionId":"s1"}"#),
                ("session/load", &[], "{}"),
                ("session/prompt", &[], r#"{"stopReason":"end_turn"}"#),
            ],
        )
        .expect("the stand-in");
        let settings = serde_json::json!({
            "glint.agent.cursorPath": cursor.display().to_string(),
            "glint.mcp.servers": { "linear": { "url": URL, "signIn": "oauth" } } });
        let store = Arc::new(MemoryStore::default());
        let (workspace, cx) = window(cx, None, &settings.to_string(), &store, &dir);
        signed_in(&store, cx);
        let chat = chat(&workspace, Some(Pick::agent(Agent::Cursor)), cx);
        cx.update(|_, cx| chat.update(cx, |chat, cx| chat.send("one", cx)));
        until(cx, "the first turn", |cx| {
            settle(cx);
            cx.update(|_, cx| {
                let session = chat.read(cx).session();
                !session.thread().is_running()
                    && session.mcp_header_given("linear") == Some("Bearer at-secret-1")
            })
        });
        let card = |cx: &mut VisualTestContext| {
            settle(cx);
            match cx.update(|_, cx| chat.read(cx).mcp_sign_in_card(cx)) {
                Some(SignInCard::Expired(name)) => format!("{name} expired"),
                other => format!("{other:?}"),
            }
        };
        assert_eq!(card(cx), "None");

        let old = cx.update(|_, cx| glint_agent_ui::agent::mcp::sign_ins(cx).expiries);
        let later = Some(oauth::now() + 7200);
        cx.update(|_, cx| glint_base::mcp_oauth::held(URL, "Bearer at-secret-2".into(), later, cx));
        assert_eq!(card(cx), "None", "the old token still works");
        assert_eq!(old.len(), 1, "the given header's expiry is known");
        cx.update(|_, cx| {
            glint_agent_ui::agent::mcp::update_sign_ins(cx, |sign_ins| {
                let past = oauth::now() - 1;
                sign_ins
                    .expiries
                    .extend(old.into_keys().map(|hash| (hash, past)));
            })
        });
        assert_eq!(card(cx), "linear expired");
        cx.update(|_, cx| chat.update(cx, |chat, cx| chat.not_now_mcp("linear", cx)));
        assert_eq!(card(cx), "None", "Not Now");

        cx.update(|_, cx| {
            chat.update(cx, |chat, cx| {
                chat.restart_for_sign_in(cx);
                chat.send("two", cx)
            })
        });
        until(cx, "the session loaded with the new header", |cx| {
            settle(cx);
            glint_agent::fake::received(&bin).iter().any(|line| {
                line.contains("\"session/load\"") && line.contains("Bearer at-secret-2")
            })
        });
        assert_eq!(card(cx), "None");
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Extensions' code in Glint, with the probe of glint-extension-host's tests as the extension: it
/// does what each command asks of it and logs what came of it.
mod extension_code_022 {
    use super::*;
    use glint_base::{config, extensions};
    use glint_extension_host::{HostOptions, Limits, Origin};
    use glint_lsp::fake::{FakeLauncher, FakeOptions};
    use glint_project_host::extension_host;
    use std::sync::{Arc, Mutex, PoisonError};

    /// What was logged in this process.
    static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Capture;

    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            LOGGED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(record.args().to_string());
        }
        fn flush(&self) {}
    }

    fn logged(line: &str) -> bool {
        LOGGED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|logged| logged == line)
    }

    /// The probe as an extension linked in a folder of extensions, with `contributes` in its
    /// manifest.
    struct Probe {
        folder: PathBuf,
        root: PathBuf,
    }

    impl Probe {
        fn new(name: &str, contributes: &str) -> Self {
            let dir = glint_platform::temp::run_dir(&format!("glint-app-022-{name}"));
            std::fs::remove_dir_all(&dir).ok();
            let folder = dir.join("probe");
            std::fs::create_dir_all(&folder).expect("dir");
            let folder = std::fs::canonicalize(folder).expect("canonical");
            let manifest = format!(
                r#"{{ "id": "probe", "name": "Probe", "version": "0.1.0", "publisher": "me",
                     "description": "Does what the tests ask.", "license": "MIT",
                     "repository": "https://example.com/probe", "glint": ">=0.5.0",
                     "code": {{ "wasm": "extension.wasm", "api": "0.1" }},
                     "permissions": {{ "files": ["project"] }},
                     "contributes": {{ {contributes} }} }}"#
            );
            std::fs::write(folder.join("glint-extension.json"), manifest).expect("manifest");
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../glint-extension-host/tests/fixtures/probe.wasm"),
                folder.join("extension.wasm"),
            )
            .expect("component");
            let root = dir.join("extensions");
            glint_extensions::glint::link_folder(&folder, &root, &extensions::host())
                .expect("linked");
            Self { folder, root }
        }

        /// Glint reads it, as at start.
        fn read(&self, cx: &mut VisualTestContext) {
            let root = self.root.clone();
            cx.update(|_, cx| extensions::set_glint_extensions_dir(root, cx));
            cx.run_until_parked();
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            if let Some(dir) = self.root.parent() {
                std::fs::remove_dir_all(dir).ok();
            }
        }
    }

    const COMMANDS: &str = r#""commands": [
        { "id": "probe.edit", "title": "Shout Selection", "category": "Words",
          "l10n": { "ru": { "title": "Выделенное заглавными", "category": "Слова" } } },
        { "id": "probe.call", "title": "Call" },
        { "id": "probe.print", "title": "Print" },
        { "id": "probe.fail", "title": "Fail" },
        { "id": "probe.loop", "title": "Loop" } ]"#;

    fn untrusted_window<'a>(
        cx: &'a mut TestAppContext,
        project: &Project,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        log::set_logger(&Capture).ok();
        log::set_max_level(log::LevelFilter::Info);
        cx.executor().allow_parking();
        setup(cx, Some(project.root()))
    }

    fn window<'a>(
        cx: &'a mut TestAppContext,
        project: &Project,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let window = untrusted_window(cx, project);
        glint_base::persistence::trust_folder(project.root()).expect("trusted");
        window
    }

    fn run(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.run_command(id, window, cx)));
        cx.run_until_parked();
    }

    /// The notifications, oldest first: title and message.
    fn said(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
        cx.update(|_, cx| {
            let entries = workspace.read(cx).notifications().entries();
            entries
                .iter()
                .rev()
                .map(|entry| {
                    let message = entry.notification.message.as_ref();
                    (
                        entry.notification.title.to_string(),
                        message.map(|m| m.to_string()).unwrap_or_default(),
                    )
                })
                .collect()
        })
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        until(cx, selector, |cx| cx.debug_bounds(selector).is_some());
        // A toast comes from under the title bar: it is pressed where it comes to rest.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, gpui_kit::Modifiers::default());
        cx.run_until_parked();
    }

    fn open(workspace: &Entity<Workspace>, path: &Path, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_path(path, OpenMode::Permanent, None, window, cx);
            })
        });
        until(cx, "the file loads", |cx| {
            cx.update(|_, cx| {
                workspace
                    .read(cx)
                    .active_editor(cx)
                    .is_some_and(|item| !item.read(cx).document(cx).read(cx).is_loading())
            })
        });
    }

    fn text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
        let editor = common::active_text(workspace, cx);
        cx.update(|_, cx| editor.read(cx).document().read(cx).text().to_string())
    }

    /// And the store's promise: its commands are listed, and none of its code is even read before
    /// one is run in a trusted folder with `glint.smartMode` on.
    #[gpui_kit::test]
    fn extension_code_waits_for_trust_and_its_first_call(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx) = untrusted_window(cx, &project);
        let probe = Probe::new("first-call", COMMANDS);
        let cache = probe.folder.with_file_name("compiled");
        let start = |cx: &mut VisualTestContext| {
            let cache = Some(cache.clone());
            let options = HostOptions {
                cache,
                ..HostOptions::default()
            };
            cx.update(|_, cx| extension_host::set_options(options, cx));
        };
        start(cx);
        probe.read(cx);
        open(&workspace, &project.path("src/main.rs"), cx);
        // In ⇧⌘P under its category, else under the extension's name.
        let listed = |cx: &mut VisualTestContext| {
            let labels = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.palette_labels(cx)));
            let own = labels
                .into_iter()
                .filter(|(id, ..)| id.starts_with("probe."));
            let own = own.map(|(_, label, alias)| (label, alias.unwrap_or_default()));
            own.take(2).collect::<Vec<_>>()
        };
        let pair = |label: &str, alias: &str| (label.to_string(), alias.to_string());
        let call = pair("Probe: Call", "");
        assert_eq!(
            listed(cx),
            [pair("Words: Shout Selection", ""), call.clone()]
        );
        cx.update(|_, cx| config::set_user_settings_text(r#"{ "locale": "ru" }"#, cx));
        let shout = pair("Слова: Выделенное заглавными", "Words: Shout Selection");
        assert_eq!(listed(cx), [shout, call]);

        cx.update(|_, cx| config::set_user_settings_text("{}", cx));
        run(&workspace, "probe.print", cx);
        assert_eq!(
            said(&workspace, cx)[0].0,
            "This command waits for Trust Folder"
        );
        click("toast-action", cx);
        cx.update(|_, cx| {
            config::set_user_settings_text(r#"{ "glint.smartMode": false }"#, cx);
        });
        run(&workspace, "probe.print", cx);
        let off = said(&workspace, cx).pop().expect("trusted, but off");
        assert!(off.1.contains("glint.smartMode"), "{off:?}");
        let origin =
            |cx: &mut VisualTestContext| cx.update(|_, cx| extension_host::origin("probe", cx));
        assert_eq!(origin(cx), None);
        assert!(!cache.exists(), "nothing was compiled");

        cx.update(|_, cx| config::set_user_settings_text("{}", cx));
        run(&workspace, "probe.print", cx);
        until(cx, "the command prints", |_| {
            logged("probe: hello from the extension")
        });
        assert_eq!(origin(cx), Some(Origin::Compiled));
        assert!(cache.exists());
        // Another Glint reads it from the cache.
        start(cx);
        run(&workspace, "probe.print", cx);
        until(cx, "it runs from the cache", |cx| {
            origin(cx) == Some(Origin::Cache)
        });

        // Uninstalled, its commands go, and its compiled code with it.
        assert_eq!(listed(cx).len(), 2);
        cx.update(|_, cx| extensions::mark_removing("probe", cx));
        assert_eq!(listed(cx), []);
        std::fs::remove_dir_all(&probe.root).expect("uninstalled");
        cx.update(|_, cx| extensions::reload_glint_extensions(cx));
        let compiled = cache
            .join(glint_extension_host::WASMTIME_VERSION)
            .join("probe");
        until(cx, "its compiled code goes", |_| !compiled.exists());
    }

    /// A command reads and edits the document in one undo step, asks with a notification and with a
    /// pick list, and opens a file.
    #[gpui_kit::test]
    fn extension_commands_edit_and_ask(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx) = window(cx, &project);
        let probe = Probe::new("edit-and-ask", COMMANDS);
        probe.read(cx);

        let file = std::fs::canonicalize(project.path("src/main.rs")).expect("canonical");
        open(&workspace, &file, cx);

        // The document: `main` becomes `MAIN`, and one undo takes it back.
        let before = text(&workspace, cx);
        let editor = common::active_text(&workspace, cx);
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let selected = glint_text::SelectionSet::single(glint_text::Selection::new(7, 3));
                editor.set_selections(selected, cx);
            })
        });
        run(&workspace, "probe.edit", cx);
        until(cx, "it asks", |cx| !said(&workspace, cx).is_empty());
        assert_eq!(text(&workspace, cx), before.replacen("main", "MAIN", 1));
        let words = before.split_whitespace().count();
        assert_eq!(
            said(&workspace, cx),
            [("Probe".to_string(), format!("{words} words in rust"))]
        );
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text(&workspace, cx), before);

        // Its question waits for the button; then the pick list.
        click("toast-action", cx);
        until(cx, "the pick list", |cx| {
            cx.update(|_, cx| workspace.read(cx).extension_pick().is_some())
        });
        let rows = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let picker = workspace.read(cx).extension_pick().expect("open").clone();
                picker.read(cx).delegate.row_labels()
            })
        };
        assert_eq!(rows(cx), ["first", "second"]);
        cx.simulate_input("sec");
        assert_eq!(rows(cx), ["second"]);
        cx.simulate_keystrokes("enter");
        until(cx, "it hears both answers", |_| {
            logged("probe: notify -> Some(0) pick -> Some(1)")
        });
        // It opened the file where the selection began.
        let editor = common::active_text(&workspace, cx);
        cx.update(|_, cx| {
            let caret = editor.read(cx).selections().primary().head;
            assert_eq!(caret, 3);
        });
        // The question stays in the bell's list as what was said, without its button.
        cx.update(|_, cx| {
            let entry = &workspace.read(cx).notifications().entries()[0];
            assert_eq!(entry.notification.action, None);
        });

        // Closed, both answer that nothing was chosen.
        run(&workspace, "probe.edit", cx);
        until(cx, "it asks again", |cx| said(&workspace, cx).len() == 2);
        let question = cx.update(|_, cx| workspace.read(cx).notifications().entries()[0].id);
        let buttons = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let entry = workspace.read(cx).notifications().get(question);
                entry.expect("listed").notification.action.is_some()
            })
        };
        // Other toasts take its place, and the bell is opened and closed: it still waits.
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                for n in 0..3 {
                    let other =
                        glint_base::notifications::Notification::error(format!("Other {n}"))
                            .action("Retry", "none");
                    ws.notify(other, cx);
                }
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let toasts = workspace.read(cx).notifications().toasts();
            assert!(toasts.iter().all(|toast| toast.id != question));
        });
        assert!(buttons(cx), "a question off the screen still waits");
        for _ in 0..2 {
            cx.update(|_, cx| {
                workspace.update(cx, |ws, cx| {
                    ws.toggle_overlay(glint_app::workspace::Overlay::Notifications, cx);
                })
            });
            cx.run_until_parked();
        }
        assert!(buttons(cx), "and after the bell");
        assert!(!logged("probe: notify -> None pick -> None"));
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                ws.notifications_mut().remove(question);
                cx.notify();
            })
        });
        until(cx, "the pick list again", |cx| {
            cx.update(|_, cx| workspace.read(cx).extension_pick().is_some())
        });
        cx.simulate_keystrokes("escape");
        until(cx, "it hears that both were closed", |_| {
            logged("probe: notify -> None pick -> None")
        });

        // The bell's list answers too.
        run(&workspace, "probe.edit", cx);
        until(cx, "it asks once more", |cx| {
            said(&workspace, cx).len() == 5
        });
        common::open_bell(&workspace, cx);
        let asks = common::notification("Probe", &workspace, cx);
        let label = asks.action.expect("a question").label;
        common::click_in_row(&label, "Probe", &workspace, cx);
        until(cx, "its pick list", |cx| {
            cx.update(|_, cx| workspace.read(cx).extension_pick().is_some())
        });
        cx.simulate_keystrokes("enter");
        until(cx, "it hears the answer from the list", |_| {
            logged("probe: notify -> Some(0) pick -> Some(0)")
        });
    }

    /// A file it read itself is edited where it read it, though the editor keeps no byte order mark
    /// and one byte for a line end. Its command runs by a key with `args`.
    #[gpui_kit::test]
    fn extension_commands_edit_a_file_they_read(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx) = window(cx, &project);
        let probe = Probe::new("edit-read", COMMANDS);
        probe.read(cx);
        let root = cx
            .update(|_, cx| workspace.read(cx).root(cx))
            .expect("a project");
        let file = root.join("crlf.txt");
        std::fs::write(&file, "\u{feff}one\r\ntwo\r\nthree\r\n").expect("file");
        open(&workspace, &file, cx);
        let bind = |args: &[&str], cx: &mut VisualTestContext| {
            let args = serde_json::json!(args);
            cx.update(|_, cx| {
                config::set_keymap_text(
                    &format!(
                        r#"[{{ "key": "ctrl+alt+p", "command": "probe.call", "args": {args} }}]"#
                    ),
                    cx,
                )
            });
            cx.simulate_keystrokes("ctrl-alt-p");
        };
        let folder = root.to_str().expect("UTF-8").to_string();
        bind(
            &["read-edit", &folder, "crlf.txt", "two", "three", "one"],
            cx,
        );
        until(cx, "it edits", |_| logged("probe: read-edit -> ok"));
        assert_eq!(text(&workspace, cx), "ONE\nTWO\nTHREE\n");
        assert_eq!(said(&workspace, cx), [], "its command is known");

        // Changed in the editor and not saved, it is not the text that was read.
        bind(&["read-edit", &folder, "crlf.txt", "two"], cx);
        until(cx, "an unsaved change is not overwritten", |_| {
            logged("probe: read-edit -> err: crlf.txt changed since the extension read it")
        });
        assert_eq!(text(&workspace, cx), "ONE\nTWO\nTHREE\n");
    }

    /// While the extensions are being read at start, what none of them brings yet is not
    /// called unknown: only after.
    #[gpui_kit::test]
    fn nothing_is_unknown_while_extensions_are_read(cx: &mut TestAppContext) {
        let probe = Probe::new("pending", COMMANDS);
        let dir = probe.root.parent().expect("dir").join("config");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("settings.json"),
            r#"{ "probe.style": "std", "other.key": 1 }"#,
        )
        .expect("settings");
        let (config, _) =
            config::AppConfig::live(glint_settings::ConfigPaths::new(&dir)).expect("live");
        cx.update(|cx| {
            cx.set_global(config);
            extensions::load_glint_extensions(cx);
            assert!(extensions::glint_extensions_pending(cx));
            // Anything that follows the extensions meanwhile.
            extensions::mark_removing("another", cx);
            let problems = cx.global_mut::<config::AppConfig>().take_problems();
            assert_eq!(problems, [], "still being read");
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!extensions::glint_extensions_pending(cx));
            let problems = cx.global_mut::<config::AppConfig>().take_problems();
            assert_eq!(problems.len(), 2, "{problems:?}");
        });
    }

    /// Its keys are checked in `settings.json`, listed in Settings, and read by it; Glint's own
    /// keys are not.
    #[gpui_kit::test]
    fn extensions_read_their_own_settings(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx) = window(cx, &project);
        let contributes = format!(
            r#"{COMMANDS}, "configuration": {{
                "probe.style": {{ "type": "string", "enum": ["std", "compact"],
                                  "default": "std", "description": "The style." }} }}"#
        );
        let probe = Probe::new("settings", &contributes);
        let problems = |cx: &mut VisualTestContext| -> Vec<String> {
            let said = said(&workspace, cx);
            said.into_iter().map(|(_, message)| message).collect()
        };
        cx.update(|_, cx| {
            config::set_user_settings_text(r#"{ "probe.style": "wide" }"#, cx);
            config::set_keymap_text(
                r#"[{ "key": "ctrl+alt+s", "command": "probe.call",
                      "args": ["setting", "probe.style"] }]"#,
                cx,
            );
        });
        cx.run_until_parked();
        // Without the extension both are unknown.
        let before = problems(cx);
        assert_eq!(before.len(), 2, "{before:?}");

        probe.read(cx);
        let after = problems(cx);
        assert_eq!(after.len(), 3, "only the value is new: {after:?}");
        assert!(after[2].contains("probe.style"), "{after:?}");
        cx.simulate_keystrokes("ctrl-alt-s");
        until(cx, "the default, for a value it does not take", |_| {
            logged(r#"probe: setting -> some: "std""#)
        });

        cx.update(|_, cx| config::set_user_settings_text(r#"{ "probe.style": "compact" }"#, cx));
        cx.simulate_keystrokes("ctrl-alt-s");
        until(cx, "the person's value", |_| {
            logged(r#"probe: setting -> some: "compact""#)
        });
        assert_eq!(problems(cx).len(), 3);

        let sections = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                workspace.update(cx, |ws, cx| {
                    ws.open_settings(window, cx);
                    let item = ws.items_of::<glint_tabs::items::tools::SettingsItem>(cx)[0].clone();
                    let view = item.read(cx).view().clone();
                    view.update(cx, |view, cx| {
                        view.set_search("probe style", window, cx);
                        view.visible_keys()
                            .iter()
                            .map(|key| key.to_string())
                            .collect::<Vec<_>>()
                    })
                })
            })
        };
        assert_eq!(sections(cx), ["probe.style"]);
        // Turned off, its settings leave the page and its commands ⇧⌘P; the keys stay known.
        cx.update(|_, cx| {
            config::set_user_settings_text(
                r#"{ "probe.style": "compact", "glint.extensions.disabled": ["probe"] }"#,
                cx,
            )
        });
        cx.run_until_parked();
        assert_eq!(sections(cx), [] as [&str; 0]);
        let listed = cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.palette_commands(cx)));
        assert!(!listed.iter().any(|id| id.starts_with("probe.")));
        assert_eq!(problems(cx).len(), 3);
    }

    /// Each failure of a command is said once, in the extension's name, and the next call runs; a
    /// hook that fails at every start of its server is said once.
    #[gpui_kit::test]
    fn a_failing_extension_is_said_once(cx: &mut TestAppContext) {
        let project = demo();
        let (workspace, cx) = window(cx, &project);
        let contributes = format!(
            r#"{COMMANDS}, "languageServers": [
                {{ "id": "bad-json", "name": "Bad JSON", "languages": ["markdown"],
                   "programs": [{{ "path": "extension.wasm" }}],
                   "hooks": ["initializationOptions"] }} ]"#
        );
        let probe = Probe::new("failing", &contributes);
        cx.update(|_, cx| {
            extension_host::set_options(
                HostOptions {
                    limits: Limits {
                        command: Duration::from_millis(300),
                        ..Limits::default()
                    },
                    ..HostOptions::default()
                },
                cx,
            )
        });
        probe.read(cx);
        let titles = |cx: &mut VisualTestContext| -> Vec<String> {
            let said = said(&workspace, cx);
            said.into_iter().map(|(title, _)| title).collect()
        };

        run(&workspace, "probe.fail", cx);
        until(cx, "its own error", |cx| !titles(cx).is_empty());
        run(&workspace, "probe.loop", cx);
        until(cx, "its loop is stopped", |cx| titles(cx).len() == 2);
        run(&workspace, "probe.print", cx);
        until(cx, "the next call runs", |_| {
            logged("probe: hello from the extension")
        });
        let commands = [
            "The Probe extension failed: it failed on purpose".to_string(),
            "The Probe extension stopped: it ran past its time.".to_string(),
        ];
        assert_eq!(titles(cx), commands);

        // The hook, at the first start of its server and at the next.
        let launcher = Arc::new(FakeLauncher::new(FakeOptions::default()));
        let given: Arc<dyn glint_lsp::Launcher> = launcher.clone();
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                ws.lsp_unattended(Some(given), cx);
                ws.trust_workspace(cx);
            })
        });
        open(&workspace, &project.path("README.md"), cx);
        until(cx, "the server starts without its options", |_| {
            launcher.started().len() == 1
        });
        until(cx, "the hook's failure", |cx| titles(cx).len() == 3);
        cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.lsp_restart(cx)));
        until(cx, "it starts again", |_| launcher.started().len() == 2);
        cx.run_until_parked();
        assert_eq!(titles(cx).len(), 3, "{:?}", titles(cx));
    }
}
