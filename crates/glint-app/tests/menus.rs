//! The tab's menu, the editor's menu, ☰, the gear's menu and the project's are the kit's menus, and
//! so is a chat's row's (stage 5). Each answers the arrows, ↵ and Esc, gives the keyboard back
//! before its command runs, passes over a dimmed row and stays inside the window.

extern crate gpui_kit as gpui;

use glint_app::workspace::{Overlay, Workspace};
use glint_base::item::OpenMode;
use glint_ui::Platform;
use gpui_kit::base::test_support::ElementSnapshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Entity, EntityId, Focusable as _, MenuItem, Pixels, Point, SharedString,
    TestAppContext, VisualTestContext, Window, point, px, size,
};

use crate::common::{Project, isolate, open as open_file, options, tabs, window};

const FILES: [&str; 3] = ["one.txt", "two.txt", "three.txt"];

/// A folder outside git with three files.
fn three_files() -> Project {
    Project::new(&FILES.map(|file| (file, "first line\nsecond line\n")))
}

/// A Linux window (☰ is in its title bar) with the three files open and the keyboard in the
/// last one's editor.
fn setup<'a>(
    cx: &'a mut TestAppContext,
    project: &Project,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    // A new chat asks its agent on a thread of its own.
    cx.executor().allow_parking();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    cx.update(|_, cx| glint_ui::set_platform(Platform::Linux, cx));
    cx.simulate_resize(size(px(1280.), px(800.)));
    for file in FILES {
        open_file(&project.path(file), OpenMode::Permanent, &workspace, cx);
    }
    cx.update(|window, cx| window.render_frame(cx));
    assert!(editor_has_keyboard(&workspace, cx));
    (workspace, cx)
}

fn editor_has_keyboard(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        workspace.read(cx).active_editor(cx).is_some_and(|editor| {
            editor
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        })
    })
}

fn active_text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        let editor = workspace.read(cx).active_editor(cx).expect("an editor");
        editor.read(cx).document(cx).read(cx).text().to_string()
    })
}

fn tab(workspace: &Entity<Workspace>, ix: usize, cx: &mut VisualTestContext) -> EntityId {
    cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().read(cx);
        pane.tabs()[ix].item.item_id()
    })
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
}

fn click(cx: &mut VisualTestContext, id: impl Into<gpui::ElementId>) {
    cx.update(|window, cx| window.click(id, cx));
    cx.run_until_parked();
}

/// Clicks an icon button of the title bar, by the name of its icon.
fn click_icon(cx: &mut VisualTestContext, name: &'static str) {
    let icon = cx.debug_bounds(name).expect(name);
    cx.simulate_click(icon.center(), Default::default());
    cx.run_until_parked();
}

/// How many identified elements a row is below its menu: the list of rows, its
/// component, and itself.
const ROW_DEPTH: usize = 3;

/// The open menu, not its submenu.
fn root(window: &Window) -> Option<ElementSnapshot> {
    window
        .find_all("popup-menu")
        .into_iter()
        .min_by_key(|menu| menu.path().len())
}

/// Where the open menu is.
fn menu(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.update(|window, cx| {
        window.render_frame(cx);
        root(window).map(|menu| menu.bounds())
    })
}

/// The row of the open menu that the arrows are on.
fn chosen(cx: &mut VisualTestContext) -> Option<usize> {
    cx.update(|window, _| {
        let menu = root(window)?;
        (0..60usize).find(|ix| {
            window.find_all(*ix).iter().any(|row| {
                row.path().starts_with(menu.path())
                    && row.path().len() == menu.path().len() + ROW_DEPTH
                    && row.selected() == Some(true)
            })
        })
    })
}

#[derive(Clone, Copy, Debug)]
enum Which {
    Tab,
    Editor,
    App,
    Settings,
    Project,
}

const EVERY: [Which; 5] = [
    Which::Tab,
    Which::Editor,
    Which::App,
    Which::Settings,
    Which::Project,
];

/// Opens a menu as a person does: a right click on the second tab or in the text, or a click
/// on the title bar's button.
fn open(which: Which, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    match which {
        Which::Tab => {
            let item = tab(workspace, 1, cx);
            cx.update(|window, cx| window.right_click(("tab-slot", item.as_u64()), cx));
        }
        Which::Editor => open_editor_menu(workspace, point(px(500.), px(300.)), cx),
        Which::App => click_icon(cx, "title-menu"),
        Which::Settings => click_icon(cx, "title-settings"),
        Which::Project => click(cx, "workspace-name"),
    }
    cx.run_until_parked();
    assert!(menu(cx).is_some(), "{which:?} is open");
    assert!(
        !editor_has_keyboard(workspace, cx),
        "{which:?} has the keyboard"
    );
}

fn open_editor_menu(workspace: &Entity<Workspace>, at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            let item = ws.active_editor(cx).expect("an editor").entity_id();
            ws.open_editor_menu(item, at, window, cx);
        })
    });
}

/// ↓ ↓ ↵ runs the second row that can be chosen, Esc closes the menu.
#[gpui_kit::test]
fn every_menu_answers_the_arrows(cx: &mut TestAppContext) {
    let project = three_files();
    let (workspace, cx) = setup(cx, &project);
    for which in EVERY {
        open(which, &workspace, cx);
        press(cx, "escape");
        assert!(menu(cx).is_none(), "{which:?} closes on Esc");
        assert!(editor_has_keyboard(&workspace, cx), "after {which:?}");
    }

    // ☰: the second menu is Edit. ↵ opens it on its first row, Undo.
    press(cx, "x");
    assert!(active_text(&workspace, cx).contains('x'));
    open(Which::App, &workspace, cx);
    press(cx, "down down enter");
    assert!(menu(cx).is_some(), "Edit is open");
    press(cx, "enter");
    assert!(menu(cx).is_none());
    assert!(!active_text(&workspace, cx).contains('x'), "undone");

    // The gear: Project Settings.
    open(Which::Settings, &workspace, cx);
    press(cx, "down down enter");
    assert!(menu(cx).is_none());
    let titles = tabs(&workspace, cx);
    assert!(titles.iter().any(|t| t == "settings.json"), "{titles:?}");

    // A tab: Close Others.
    let kept = tabs(&workspace, cx)[1].clone();
    let item = tab(&workspace, 1, cx);
    cx.update(|window, cx| window.right_click(("tab-slot", item.as_u64()), cx));
    press(cx, "down down enter");
    assert!(menu(cx).is_none());
    assert_eq!(tabs(&workspace, cx), [kept]);

    // The editor: Add Line to New Chat, which leaves the editor for the chat.
    open_editor_menu(&workspace, point(px(500.), px(300.)), cx);
    let rows = cx.update(|_, cx| workspace.read(cx).editor_menu_rows().expect("rows"));
    assert_eq!(rows[1], Some("Add Line to New Chat"));
    press(cx, "down down enter");
    assert!(menu(cx).is_none());
    assert!(!editor_has_keyboard(&workspace, cx), "the chat has it");

    // The project: New Window.
    let windows = cx.windows().len();
    click(cx, "workspace-name");
    press(cx, "down down enter");
    assert!(menu(cx).is_none());
    assert_eq!(cx.windows().len(), windows + 1, "a new window");
}

/// The command of a chosen row acts where the keyboard was, and the keyboard is there after it,
/// also when a key opened a picker or another menu over the first.
#[gpui_kit::test]
fn the_keyboard_goes_back(cx: &mut TestAppContext) {
    let project = three_files();
    let (workspace, cx) = setup(cx, &project);
    // The editor's Copy, by the arrows: up past Command Palette… and Paste.
    press(cx, "shift-end");
    open(Which::Editor, &workspace, cx);
    press(cx, "up up up enter");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("first line"));
    assert!(menu(cx).is_none());
    assert!(editor_has_keyboard(&workspace, cx));

    // ☰ ▸ Edit ▸ Select All, by the pointer.
    open(Which::App, &workspace, cx);
    let edit = 1;
    let select_all = cx.update(|_, cx| {
        glint_app::menus::menus(Platform::Linux, glint_ui::locale(cx))[edit]
            .items
            .iter()
            .position(|item| matches!(item, MenuItem::Action { name, .. } if name == "Select All"))
            .expect("Select All")
    });
    cx.update(|window, cx| {
        window.within("popup-menu").hover(edit, cx);
        window.render_frame(cx);
        window.click(
            SharedString::from(format!("app-menu-{edit}-{select_all}")),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(menu(cx).is_none(), "a choice in a submenu closes both");
    assert!(editor_has_keyboard(&workspace, cx));
    press(cx, "z");
    assert_eq!(active_text(&workspace, cx), "z", "all of it was selected");

    // A click outside closes a title-bar menu.
    open(Which::Settings, &workspace, cx);
    cx.simulate_click(point(px(300.), px(500.)), Default::default());
    cx.run_until_parked();
    assert!(menu(cx).is_none());
    assert!(editor_has_keyboard(&workspace, cx));
    assert_eq!(cx.update(|_, cx| workspace.read(cx).overlay()), None);

    // The tab goes while its menu is open: the keyboard is not lost with the menu.
    open(Which::Tab, &workspace, cx);
    let item = tab(&workspace, 1, cx);
    cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().clone();
        pane.update(cx, |pane, cx| {
            pane.close_item(item, cx);
        })
    });
    cx.run_until_parked();
    assert!(menu(cx).is_none());
    assert!(editor_has_keyboard(&workspace, cx));

    // A picker or another menu that a key opens over a menu takes its place.
    for which in [Which::App, Which::Settings, Which::Project] {
        open(which, &workspace, cx);
        press(cx, "cmd-p");
        assert!(cx.update(|_, cx| workspace.read(cx).popup().is_some()));
        assert!(menu(cx).is_none(), "{which:?} gives way");
        press(cx, "escape");
        assert!(cx.update(|_, cx| workspace.read(cx).popup().is_none()));
        assert!(editor_has_keyboard(&workspace, cx), "after {which:?}");
    }
    for which in [Which::Tab, Which::Editor] {
        open(which, &workspace, cx);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(glint_base::actions::OpenRecent), cx)
        });
        cx.run_until_parked();
        let open = cx.update(|window, cx| {
            window.render_frame(cx);
            window.find_all("popup-menu").len()
        });
        assert_eq!(open, 1, "the project menu in place of {which:?}");
        press(cx, "escape");
        assert!(menu(cx).is_none());
        assert!(editor_has_keyboard(&workspace, cx), "after {which:?}");
    }
}

/// Outside git, Open File History is dimmed: ↑ and ↓ pass it, a click does nothing and leaves the
/// menu open, the pointer on it shows why.
#[gpui_kit::test]
fn a_dimmed_row_is_not_chosen(cx: &mut TestAppContext) {
    let project = three_files();
    let (workspace, cx) = setup(cx, &project);
    open(Which::Tab, &workspace, cx);
    let item = tab(&workspace, 1, cx);
    let labels = cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().read(cx);
        pane.tab_menu_labels(item, cx)
    });
    assert_eq!(labels.last(), Some(&"Open File History"));
    // Its index among the menu's children, the separators included.
    let last = cx.update(|window, _| {
        (0..40usize)
            .rev()
            .find(|ix| window.try_find(("tab-menu", *ix)).is_some())
            .expect("the last row")
    });
    press(cx, "up");
    assert_eq!(chosen(cx), Some(last - 1), "Reveal in Files, above it");
    press(cx, "down");
    assert_eq!(chosen(cx), Some(0), "around to the first");

    click(cx, ("tab-menu", last));
    assert!(menu(cx).is_some(), "still open");
    assert_eq!(tabs(&workspace, cx), FILES);

    cx.update(|window, cx| {
        window.hover(("tab-menu", 0usize), cx);
        window.hover(("tab-menu", last), cx);
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
    let reason = cx.debug_bounds("reason: Not in git");
    assert!(reason.is_some(), "the reason is its tooltip");
}

/// 10 px from the right and bottom edges, and in a low window, where the rows scroll. A long path
/// is cut at the menu's edge.
#[gpui_kit::test]
fn a_menu_stays_in_the_window(cx: &mut TestAppContext) {
    let project = three_files();
    let (workspace, cx) = setup(cx, &project);
    let inside = |window: gpui::Size<Pixels>, which: &str, cx: &mut VisualTestContext| {
        let at = menu(cx).unwrap_or_else(|| panic!("{which} is open"));
        assert!(
            at.left() >= px(0.)
                && at.top() >= px(0.)
                && at.right() <= window.width
                && at.bottom() <= window.height,
            "{which}: {at:?} in {window:?}"
        );
    };
    for window in [size(px(1280.), px(800.)), size(px(960.), px(260.))] {
        cx.simulate_resize(window);
        cx.run_until_parked();
        let corner = point(window.width - px(10.), window.height - px(10.));

        open_editor_menu(&workspace, corner, cx);
        inside(window, "the editor's", cx);
        press(cx, "escape");

        let item = tab(&workspace, 1, cx);
        cx.update(|_, cx| {
            let pane = workspace.read(cx).active_pane().clone();
            pane.update(cx, |pane, cx| pane.open_context_menu(item, corner, cx))
        });
        inside(window, "the tab's", cx);
        press(cx, "escape");

        for overlay in [
            Overlay::AppMenu,
            Overlay::SettingsMenu,
            Overlay::WorkspaceMenu,
        ] {
            cx.update(|_, cx| workspace.update(cx, |ws, cx| ws.toggle_overlay(overlay, cx)));
            inside(window, &format!("{overlay:?}"), cx);
            press(cx, "escape");
        }
        assert!(menu(cx).is_none());
    }

    let long = project.root().join("a-long-folder-name/".repeat(8));
    glint_base::persistence::touch_recent(&long, None).expect("the recent list");
    open(Which::Project, &workspace, cx);
    let menu = menu(cx).expect("the menu");
    let row = cx.update(|window, _| window.find(("recent-workspace", 0usize)).bounds());
    assert!(row.size.width > px(200.), "{row:?}");
    assert!(row.right() < menu.right(), "{row:?} in {menu:?}");
}

/// ☰ has every entry of `menus.rs`, each with its key; → opens a menu, ← goes back to the names.
#[gpui_kit::test]
fn the_app_menu_has_every_entry(cx: &mut TestAppContext) {
    let project = three_files();
    let (workspace, cx) = setup(cx, &project);
    for platform in [Platform::Windows, Platform::Linux] {
        cx.update(|_, cx| glint_ui::set_platform(platform, cx));
        cx.run_until_parked();
        let menus = cx.update(|_, cx| glint_app::menus::menus(platform, glint_ui::locale(cx)));
        assert!(menus.len() > 5);
        open(Which::App, &workspace, cx);
        let mut keys = 0;
        for (menu_ix, entries) in menus.iter().enumerate() {
            press(cx, "down");
            assert_eq!(chosen(cx), Some(menu_ix), "{}", entries.name);
            press(cx, "right");
            for (ix, entry) in entries.items.iter().enumerate() {
                let MenuItem::Action { name, action, .. } = entry else {
                    continue;
                };
                let id = SharedString::from(format!("app-menu-{menu_ix}-{ix}"));
                assert!(
                    cx.update(|window, _| window.try_find(id).is_some()),
                    "{platform:?}: {} ▸ {name}",
                    entries.name
                );
                let key = cx.update(|_, cx| {
                    let hub = cx.global::<glint_base::command_hub::CommandHub>();
                    let command = hub.command_for_action(action.as_ref())?.to_string();
                    glint_base::config::key_text_for_command(&command, cx)
                });
                if let Some(key) = key {
                    keys += 1;
                    let drawn: &'static str = format!("{name} {key}").leak();
                    assert!(cx.debug_bounds(drawn).is_some(), "{platform:?}: {drawn}");
                }
            }
            press(cx, "left");
            assert_eq!(
                cx.update(|window, _| root(window).and_then(|menu| menu.focused())),
                Some(true),
                "← goes back to the names"
            );
        }
        assert!(keys > 20, "{keys} keys");
        press(cx, "escape");
        assert!(menu(cx).is_none());
    }
}

/// The rows of the Chats list, once `title` is among them.
fn chat_rows(
    list: &Entity<glint_tabs::chats::ChatsList>,
    title: &str,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let started = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        let rows: Vec<String> = cx.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.rows(cx).into_iter().map(|row| row.title).collect()
            })
        });
        if rows.iter().any(|row| row == title) {
            return rows;
        }
        assert!(
            started.elapsed() < glint_platform::timing::HANG_GUARD,
            "no {title} in {rows:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A right click on a row of the Chats list.
fn open_row_menu(index: usize, cx: &mut VisualTestContext) {
    let row: &'static str = Box::leak(format!("agents-row-{index}").into_boxed_str());
    cx.update(|window, cx| window.render_frame(cx));
    let at = cx.debug_bounds(row).expect("the row").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
    cx.run_until_parked();
    assert!(menu(cx).is_some(), "the menu is open");
}

/// A chat's row's menu, by a right click: the arrows and ↵ run its commands, Esc closes it, and the
/// main chat's own commands are there.
#[gpui_kit::test]
fn the_chat_rows_menu_answers_the_arrows(cx: &mut TestAppContext) {
    use glint_tabs::chats::RowActionKind as Do;
    let project = three_files();
    isolate();
    let dir = glint_agent::history::project_dir(project.root()).expect("Claude Code's folder");
    std::fs::create_dir_all(&dir).expect("the transcripts' folder");
    let line = serde_json::json!({"type": "user", "sessionId": "menus-past",
        "message": {"role": "user", "content": "Old words"}});
    std::fs::write(dir.join("menus-past.jsonl"), format!("{line}\n")).expect("a transcript");
    project.write(".glint/memory.md", "Uses tabs.\n");
    let (workspace, cx) = setup(cx, &project);
    let list = cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.show_chats(window, cx);
            ws.chats_lists(cx).first().cloned().expect("Chats")
        })
    });
    let trashed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    cx.update(|_, cx| {
        let trashed = trashed.clone();
        list.update(cx, |list, cx| {
            list.show_projects(vec![project.root().to_path_buf()], cx);
            list.set_remover(std::sync::Arc::new(move |_: &std::path::Path| {
                trashed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }))
        })
    });
    let rows = chat_rows(&list, "Old words", cx);
    let past = rows
        .iter()
        .position(|row| row == "Old words")
        .expect("the past chat");
    let kinds = |index: usize, cx: &mut VisualTestContext| -> Vec<Do> {
        cx.update(|_, cx| list.update(cx, |list, cx| list.row_actions(index, cx)))
            .into_iter()
            .map(|action| action.kind)
            .collect()
    };
    assert_eq!(kinds(past, cx), [Do::Pin, Do::Rename, Do::Trash]);

    open_row_menu(past, cx);
    press(cx, "escape");
    assert!(menu(cx).is_none(), "Esc closes it");
    let open = cx.update(|_, cx| list.read(cx).row_menu_open());
    assert!(!open, "the list knows");

    open_row_menu(past, cx);
    press(cx, "down down enter");
    assert!(menu(cx).is_none());
    let field = cx
        .update(|_, cx| list.read(cx).renaming_field())
        .expect("Rename… opens the field");
    let typing = cx.update(|window, cx| {
        gpui_kit::Focusable::focus_handle(field.read(cx), cx).is_focused(window)
    });
    assert!(typing, "with the keyboard in it");
    press(cx, "escape");

    // The main chat's row is first: its memory opens in the editor.
    assert_eq!(kinds(0, cx), [Do::OpenMemory]);
    open_row_menu(0, cx);
    press(cx, "down enter");
    assert!(menu(cx).is_none());
    let titles = tabs(&workspace, cx);
    assert!(titles.iter().any(|t| t == "memory.md"), "{titles:?}");

    let past = chat_rows(&list, "Old words", cx)
        .iter()
        .position(|row| row == "Old words")
        .expect("the past chat");
    open_row_menu(past, cx);
    press(cx, "down down down enter");
    assert!(menu(cx).is_none());
    let started = std::time::Instant::now();
    while trashed.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        assert!(
            started.elapsed() < glint_platform::timing::HANG_GUARD,
            "Move to Trash"
        );
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The rows of the open menu, not of a submenu: every element whose id is a row's number.
fn rows_of(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    cx.update(|window, cx| {
        window.render_frame(cx);
        let menu = root(window).expect("an open menu");
        (0..60usize)
            .flat_map(|ix| window.find_all(ix))
            .filter(|row| {
                row.path().starts_with(menu.path())
                    && row.path().len() == menu.path().len() + ROW_DEPTH
            })
            .map(|row| row.bounds())
            .collect()
    })
}

/// Close enough: half a pixel.
fn is_near(length: Pixels, expected: f32) -> bool {
    (length - px(expected)).abs() <= px(0.5)
}

/// Where `icon` is drawn in the text's color.
fn icon_in_text_color(
    icon: gpui_kit::assets::IconName,
    cx: &mut VisualTestContext,
) -> Option<Bounds<Pixels>> {
    let color = cx.update(|_, cx| glint_theme::theme(cx).shadcn.popover_foreground);
    let color = u32::from(gpui_kit::Rgba::from(color));
    let selector = format!("icon {} #{color:08x}", icon.path());
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
}

/// In every menu of Glint a row is 24.5 px high, its icon 14 px in the text's color, and its tick
/// at the right. (That no menu is drawn by another component is `glint-kit`'s `old_kit.rs`.)
#[gpui_kit::test]
fn every_menu_has_shadcns_rows(cx: &mut TestAppContext) {
    let project = three_files();
    let (workspace, cx) = setup(cx, &project);
    for which in EVERY {
        open(which, &workspace, cx);
        let rows = rows_of(cx);
        assert!(rows.len() > 1, "{which:?} has rows");
        for (ix, row) in rows.iter().enumerate() {
            assert!(
                is_near(row.size.height, 24.5),
                "row {ix} of {which:?} is {:?} high",
                row.size.height
            );
        }
        let icon = match which {
            Which::Settings => Some(gpui_kit::assets::IconName::Keyboard),
            Which::Project => Some(gpui_kit::assets::IconName::FolderOpen),
            Which::Tab | Which::Editor | Which::App => None,
        };
        if let Some(icon) = icon {
            let bounds = icon_in_text_color(icon, cx).expect("an icon in the text's color");
            assert_eq!(bounds.size, size(px(14.), px(14.)), "{which:?}");
            // `px-1.5` from the row's edge.
            assert!(is_near(bounds.left() - rows[0].left(), 5.25), "{which:?}");
        }
        press(cx, "escape");
    }

    // The list of all tabs, in a window too narrow for them, ticks the one in front.
    cx.simulate_resize(size(px(400.), px(800.)));
    // What does not fit is known once a frame is laid out; the next one has the button.
    cx.update(|window, cx| window.render_frame(cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
    let button = cx
        .debug_bounds("pane-hidden-tabs")
        .expect("the button of a strip that overflows")
        .center();
    cx.simulate_click(button, Default::default());
    cx.run_until_parked();
    let rows = rows_of(cx);
    assert_eq!(rows.len(), FILES.len());
    let tick = cx.debug_bounds("menu-tick").expect("a tick");
    let row = rows
        .iter()
        .find(|row| row.contains(&tick.center()))
        .expect("the tick is in a row");
    assert!(is_near(row.size.height, 24.5));
    assert!(is_near(row.right() - tick.right(), 7.), "{row:?} {tick:?}");
    assert!(is_near(tick.size.width, 14.), "{tick:?}");
}
