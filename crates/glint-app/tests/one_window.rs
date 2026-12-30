//! Chats in Glint's windows: the list, which has the chats of every folder, a chat of another
//! folder in a window, and a window with no folder at all.

#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_agent::fake;
use glint_agent_ui::agent::chats_list::Item;
use glint_app::app::{migrate_agents_window, restore_no_folder_window};
use glint_app::workspace::WorkspaceOptions;
use glint_base::persistence::{SerializedMember, save_layout};
use glint_base::tools::{Dock, ToolId};
use glint_tabs::chats::RowActionKind;
use glint_tabs::items::tools::{ChangesItem, FilesItem, GitItem};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Focusable as _, SystemNotificationResponse, TestAppContext, VisualTestContext,
    px,
};
use serde_json::json;

use crate::app::{App, Chat, agent, claude, git, past_chat, replies, repository, told};
use crate::common::{self, Project, isolate, keys, typed};

/// What Glint keeps for its next start is kept.
fn kept() -> WorkspaceOptions {
    WorkspaceOptions {
        persist: true,
        ..common::options()
    }
}

impl App<'_> {
    /// The tools of the left panel, and the one in front while the panel is open.
    fn left(&mut self) -> (Vec<ToolId>, Option<ToolId>) {
        self.workspace.read_with(self.cx, |ws, cx| {
            let dock = ws.dock(Dock::Left);
            let pane = dock.pane.read(cx);
            let tools = pane.tabs().iter().filter_map(|tab| tab.item.tool_id(cx));
            let tools: Vec<_> = tools.collect();
            let front = tools.get(pane.active_index()).copied();
            (tools, front.filter(|_| dock.open))
        })
    }

    /// The folder `chat` works in.
    fn root_of(&mut self, chat: &Chat) -> Option<std::path::PathBuf> {
        chat.read_with(self.cx, |chat, _| chat.root().map(Into::into))
    }

    /// The rows of the popup in front, once one of them has `row` in it.
    #[track_caller]
    fn popup_with(&mut self, row: &str) -> Vec<String> {
        let rows = |app: &mut Self| {
            app.workspace.read_with(app.cx, |ws, cx| {
                let popup = ws.popup().map(|popup| popup.read(cx).delegate.row_labels());
                popup.unwrap_or_default()
            })
        };
        self.until(row, |app| rows(app).iter().any(|label| label.contains(row)));
        rows(self)
    }
}

/// ⇧⌘A shows Chats with the keyboard in its list; from there it gives the keyboard back to the
/// editor. So does a key bound to the command of the window that Chats replaced. `/history` in a
/// chat shows it with the keyboard in its search.
#[gpui_kit::test]
fn chats_open_by_key_and_from_a_chat(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    let keymap = json!([{ "key": "ctrl+alt+q", "command": "glint.agents.openWindow" }]).to_string();
    app.cx
        .update(|_, cx| glint_base::config::set_keymap_text(&keymap, cx));
    app.open_file(&project.path("src/main.rs"));
    let list = app.chats_list();
    let keyboard = |app: &mut App| {
        let editor = common::active_editor(&app.workspace, app.cx);
        app.cx.update(|window, cx| {
            let (list, editor) = (list.read(cx), editor.read(cx).focus_handle(cx));
            let places = [
                ("the list", list.is_list_focused(window)),
                ("its search", list.is_search_focused(window, cx)),
                ("the editor", editor.contains_focused(window, cx)),
            ];
            places.into_iter().find(|(_, here)| *here).map(|(at, _)| at)
        })
    };
    for key in ["shift-cmd-a", "ctrl-alt-q"] {
        app.act(|ws, window, cx| {
            ws.toggle_dock(Dock::Left, window, cx);
            ws.focus_editor(window, cx);
        });
        assert_eq!(app.left().1, None, "the panel is closed");
        keys(key, app.cx);
        assert_eq!(app.left().1, Some(ToolId::Chats), "{key}");
        assert_eq!(keyboard(&mut app), Some("the list"), "{key}");
        keys(key, app.cx);
        assert_eq!(keyboard(&mut app), Some("the editor"), "{key} again");
    }
    assert_eq!(app.cx.windows().len(), 1);

    let chat = app.new_chat("history", &[]);
    app.with(&chat, |chat, window, cx| chat.focus_prompt(window, cx));
    typed("/history", app.cx);
    keys("enter", app.cx);
    assert_eq!(keyboard(&mut app), Some("its search"));
}

/// The chats of every folder with the folder's name, the open ones of every window and the past
/// ones in one list.
#[gpui_kit::test]
fn chats_lists_every_project(cx: &mut TestAppContext) {
    let (one, two) = (Project::rust(), Project::rust());
    past_chat("one-past", "Explain the parser", one.root());
    past_chat("two-past", "Rename the config loader", two.root());
    let settings = json!({ "glint.agents.mainChat": false });
    let mut elsewhere = cx.clone();
    let mut there = App::open(&two, settings.clone(), &mut elsewhere);
    let chat = there.new_chat("two-open", &[replies("Done.")]);
    there.say("Add tests", &chat);
    let mut here = App::open(&one, settings, cx);
    let chat = here.new_chat("one-open", &[replies("Done.")]);
    here.say("Fix the login form", &chat);

    here.chats_row("Explain the parser");
    here.chats_row("Rename the config loader");
    let list = here.chats_list();
    let sections = list.update(here.cx, |list, cx| list.sections(cx));
    let headings: Vec<_> = sections.iter().map(|section| section.heading).collect();
    assert_eq!(headings, [None]);
    let rows = sections[0].rows.iter().map(|row| {
        let open = matches!(row.item, Item::Live(_));
        (open, row.title.clone(), row.project_name())
    });
    let mut rows: Vec<_> = rows.collect();
    rows.sort();
    let name = |project: &Project| {
        let name = project.root().file_name().expect("a name");
        name.to_string_lossy().into_owned()
    };
    let expected = [
        (false, "Explain the parser", name(&one)),
        (false, "Rename the config loader", name(&two)),
        (true, "Add tests", name(&two)),
        (true, "Fix the login form", name(&one)),
    ];
    let expected = expected.map(|(open, title, folder)| (open, title.into(), folder));
    assert_eq!(rows, expected);
}

/// With a chat of another folder in front the tools, the title, its branch, ⌘P, ⇧⌘F and New Chat
/// stay on the window's own folder.
#[gpui_kit::test]
fn another_folders_chat_leaves_the_window_on_its_own_folder(cx: &mut TestAppContext) {
    let own = repository(&[("own_only.rs", "// needle_own\n")]);
    let guest = repository(&[("guest_only.rs", "// needle_guest\n")]);
    own.git(&["branch", "feature"]);
    guest.git(&["branch", "feature"]);
    let mut app = App::open(&own, json!({}), cx);
    app.act(|ws, window, cx| ws.focus_tool(ToolId::Git, window, cx));
    let folder = guest.root().to_path_buf();
    let chat = app.new_by(|app| {
        app.act(|ws, window, cx| ws.new_chat_in(Some(folder), window, cx));
    });
    assert_eq!(app.root_of(&chat).as_deref(), Some(guest.root()));
    app.act(|ws, window, cx| ws.focus_tool(ToolId::Changes, window, cx));

    let folders = |app: &mut App| {
        app.workspace.read_with(app.cx, |ws, cx| {
            let files = ws.items_of::<FilesItem>(cx)[0].read(cx).tool().read(cx);
            let git = ws.items_of::<GitItem>(cx)[0].read(cx).tool().read(cx);
            let changes = ws.items_of::<ChangesItem>(cx)[0].read(cx).tool().read(cx);
            let folders = [
                files.project().map(|project| project.root()),
                git.repository().map(|repository| repository.work_dir()),
                changes.repository().map(|repository| repository.work_dir()),
            ];
            folders.map(|folder| folder.map(|folder| folder.canonicalize().expect("a folder")))
        })
    };
    let here = own.root().canonicalize().expect("the folder");
    app.shows([(); 3].map(|()| Some(here.clone())), folders);
    let title = app
        .workspace
        .read_with(app.cx, |ws, cx| ws.title_name(cx))
        .expect("the title");
    assert_eq!(Some(title.as_ref()), own.root().file_name());
    assert!(app.cx.debug_bounds("title-code-intel").is_some());

    for (key, text, row) in [
        ("cmd-p", "_only", "own_only.rs"),
        ("shift-cmd-f", "needle_", "needle_own"),
    ] {
        assert!(app.in_sight(&chat));
        keys(key, app.cx);
        typed(text, app.cx);
        let rows = app.popup_with(row);
        assert!(!rows.iter().any(|row| row.contains("guest")), "{rows:?}");
        keys("escape", app.cx);
    }

    let new = app.new_by(|app| {
        app.act(|ws, window, cx| ws.new_chat_in_front(window, cx));
    });
    assert_eq!(app.root_of(&new).as_deref(), Some(own.root()));

    app.bring_to_front(&chat);
    app.act(|ws, window, cx| ws.checkout("feature".into(), window, cx));
    let branch = |project: &Project| git(project.root(), &["rev-parse", "--abbrev-ref", "HEAD"]);
    app.shows("feature".to_owned(), |_| branch(&own));
    assert_eq!(branch(&guest), "main");
}

/// A chat that another window shows, chosen in Chats, is that chat here too, with the one agent.
/// Its row's menu says why it cannot go to the trash. Closed here, it goes on there.
#[gpui_kit::test]
fn one_chat_in_two_windows_is_one_session(cx: &mut TestAppContext) {
    let (one, two) = (Project::rust(), Project::rust());
    let mut elsewhere = cx.clone();
    let mut there = App::open(&two, json!({}), &mut elsewhere);
    let turns = ["First.", "Second.", "Third."].map(replies);
    let chat = there.new_chat("shared", &turns);
    there.say("Start here", &chat);

    let mut here = App::open(&one, json!({}), cx);
    here.choose_chat("Start here");
    assert_eq!(here.chats(), std::slice::from_ref(&chat));
    here.say("Then this", &chat);
    assert_eq!(told(&two, "shared"), ["Start here", "Then this"]);
    let received = fake::received(&agent(&two, "shared"));
    let started = received
        .iter()
        .filter(|line| line.contains("\"initialize\""));
    assert_eq!(started.count(), 1);

    let list = here.chats_list();
    let menu = here.row_menu("Start here");
    let trash = menu.iter().position(|kind| *kind == RowActionKind::Trash);
    let trash = ("agents-row-menu-item", trash.expect("Move to Trash"));
    common::click(trash, here.cx);
    assert!(list.read_with(here.cx, |list, _| list.row_menu_open()));
    here.cx.update(|window, cx| {
        window.hover(("agents-row-menu-item", 0_usize), cx);
        window.hover(trash, cx);
    });
    here.cx.executor().advance_clock(Duration::from_secs(2));
    common::frame(here.cx);
    let reason = "reason: Another window shows this chat. Close it there first.";
    assert!(here.cx.debug_bounds(reason).is_some());
    keys("escape", here.cx);

    here.choose_in_row_menu(RowActionKind::Close, "Start here");
    assert!(here.chats().is_empty());
    there.say("And this", &chat);
    assert_eq!(there.answers(&chat), ["First.", "Second.", "Third."]);
}

/// The menu of a chat's row closes an open one, and moves a past one to the trash.
#[gpui_kit::test]
fn a_row_closes_a_chat_and_trashes_a_past_one(cx: &mut TestAppContext) {
    use RowActionKind::{Close, Pin, Rename, Trash};
    let project = Project::rust();
    let conversation = past_chat("past", "An old question", project.root());
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("open", &[replies("Done.")]);
    app.say("Fix the build", &chat);
    let list = app.chats_list();
    let trashed = Arc::new(Mutex::new(Vec::new()));
    let trash = trashed.clone();
    list.update(app.cx, |list, _| {
        list.set_remover(Arc::new(move |path| {
            trash.lock().expect("the trash").push(path.to_path_buf());
            Ok(std::fs::remove_file(path)?)
        }));
    });
    let listed = |app: &mut App, title: &str| {
        let rows = list.update(app.cx, |list, cx| list.rows(cx));
        rows.iter().any(|row| row.title == title)
    };

    assert_eq!(app.row_menu("An old question"), [Pin, Rename, Trash]);
    app.choose_in_row_menu(Trash, "An old question");
    app.until("the row goes", |app| !listed(app, "An old question"));
    assert_eq!(*trashed.lock().expect("the trash"), [conversation]);

    assert_eq!(app.row_menu("Fix the build"), [Close, Pin, Rename, Trash]);
    app.choose_in_row_menu(Close, "Fix the build");
    assert!(app.chats().is_empty());
}

/// A click on a chat's notification brings it to the front in the window that shows it; a chat that
/// no window shows opens in the window used last.
#[gpui_kit::test]
fn a_notification_brings_the_chat_to_the_front(cx: &mut TestAppContext) {
    let (one, two) = (Project::rust(), Project::rust());
    let mut elsewhere = cx.clone();
    let mut there = App::open(&two, json!({}), &mut elsewhere);
    // This handle keeps the chat when its tab closes.
    let chat = there.new_chat("notifies", &[replies("Done.")]);
    there.say("Run the tests", &chat);
    there.blank_chat();
    assert!(!there.in_sight(&chat));
    let mut here = App::open(&one, json!({}), cx);
    let click = |app: &mut App| {
        let tag = format!("glint-chat-{}", chat.entity_id().as_u64()).into();
        let click = SystemNotificationResponse {
            tag,
            action_id: None,
        };
        app.cx.simulate_system_notification_response(click);
        app.cx.run_until_parked();
        app.cx.update(|_, cx| cx.active_window())
    };
    let window = |app: &mut App| app.cx.update(|window, _| Some(window.window_handle()));

    assert_eq!(click(&mut here), window(&mut there));
    assert!(there.in_sight(&chat));

    there.act(|ws, window, cx| ws.close_chat_here(&chat, true, window, cx));
    assert!(!there.chats().contains(&chat));
    here.act(|_, window, _| window.activate_window());
    assert_eq!(click(&mut here), window(&mut here));
    assert!(here.in_sight(&chat));
}

/// A chat of another folder that a window kept comes back as the chat another window shows now, or
/// else as one of its own folder.
#[gpui_kit::test]
fn a_guest_chat_comes_back_in_its_folder(cx: &mut TestAppContext) {
    let (own, guest) = (Project::rust(), Project::rust());
    let mut elsewhere = cx.clone();
    let mut there = App::open(&guest, json!({}), &mut elsewhere);
    let shown = there.new_chat("shown-there", &[replies("Done.")]);
    there.say("Tidy the docs", &shown);
    let mut first = cx.clone();
    let mut here = App::open(&own, json!({}), &mut first);
    here.choose_chat("Tidy the docs");
    let layout = here
        .workspace
        .read_with(here.cx, |ws, cx| ws.serialize_layout(cx));
    let layout = serde_json::to_string(&layout).expect("the layout");

    for (session, same) in [("shown-there", true), ("shown-nowhere", false)] {
        let layout = layout.replace("shown-there", session);
        let layout = serde_json::from_str(&layout).expect("the layout");
        save_layout(own.root(), &layout).expect("the layout is saved");
        let mut again = cx.clone();
        let mut again = App::open_with(kept(), &own, json!({}), &mut again);
        let back = again.only_chat();
        assert_eq!(back == shown, same, "{session}");
        let folder = again.root_of(&back);
        assert_eq!(folder.as_deref(), Some(guest.root()), "{session}");
    }
}

/// A panel's tab says its name until its menu makes it an icon, which settings.json keeps for the
/// tool. With icons alone every tab of the left panel is in sight beside Chats in front.
#[gpui_kit::test]
fn a_panel_tab_is_a_name_or_an_icon(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    app.act(|ws, window, cx| {
        ws.set_dock_size(Dock::Left, 500., cx);
        ws.show_chats(window, cx);
    });
    let pane = app
        .workspace
        .read_with(app.cx, |ws, _| ws.dock(Dock::Left).pane.clone());
    let files = pane.read_with(app.cx, |pane, cx| {
        let mut tabs = pane.tabs().iter();
        let files = tabs.find(|tab| tab.item.tool_id(cx) == Some(ToolId::Files));
        ("tab-slot", files.expect("Files").item.item_id().as_u64())
    });
    let shown = |app: &mut App| {
        common::frame(app.cx);
        app.cx.update(|window, cx| {
            let settings = glint_base::config::settings(cx);
            let icons = settings.workbench.panel_tabs_icon_only.clone();
            (window.find(files).bounds().size.width, icons)
        })
    };
    let (name, _) = shown(&mut app);
    for (choice, icons) in [("Show Icon Only", &["files"][..]), ("Show Name", &[])] {
        common::right_click(files, app.cx);
        common::choose(choice, app.cx);
        let (width, kept) = shown(&mut app);
        assert_eq!(width < name, !icons.is_empty(), "{choice}");
        assert_eq!(kept, icons, "{choice}");
    }

    let icons = json!({ "glint.panelTabs.iconOnly": ["*"] });
    common::settings(&icons.to_string(), app.cx);
    app.act(|ws, window, cx| {
        ws.set_dock_size(Dock::Left, 300., cx);
        ws.new_chat_in_front(window, cx);
        ws.show_chats(window, cx);
    });
    common::frame(app.cx);
    let hidden = pane.read_with(app.cx, |pane, _| pane.tab_overflow());
    assert_eq!(hidden, px(0.));
}

/// A window with no folder has Chats alone on the left, a new chat there asks for a project, and the
/// title has no ⚡, whatever chat is in front. The window comes back at the next start with its
/// tabs, until the person closes it.
#[gpui_kit::test]
fn a_window_with_no_folder_has_chats_and_comes_back(cx: &mut TestAppContext) {
    let project = Project::rust();
    cx.executor().allow_parking();
    let mut first = cx.clone();
    let (workspace, first) = common::window(None, kept(), &mut first);
    let mut app = App {
        project: &project,
        workspace,
        cx: first,
    };
    let intel = |app: &mut App| app.cx.debug_bounds("title-code-intel").is_some();
    assert_eq!(app.left(), (vec![ToolId::Chats], Some(ToolId::Chats)));
    let blank = app.new_by(|app| {
        app.act(|ws, window, cx| ws.new_chat_in_front(window, cx));
    });
    assert_eq!(app.root_of(&blank), None);
    assert!(app.cx.debug_bounds("new-chat-project-picker").is_some());
    assert!(!intel(&mut app));
    let folder = project.root().to_path_buf();
    app.act(|ws, window, cx| ws.pick_new_chat_project(&blank, Some(folder), window, cx));
    let chat = app.only_chat();
    assert_eq!(app.root_of(&chat).as_deref(), Some(project.root()));
    assert!(!intel(&mut app));
    // Left, bottom, right.
    let panels = |app: &mut App| app.act(|ws, _, _| Dock::ALL.map(|dock| ws.dock(dock).open));
    let open = panels(&mut app);
    assert!(open.contains(&true) && app.in_sight(&chat));

    app.act(|ws, _, cx| ws.save_now(cx));
    let restart = || {
        let opening = cx.update(|cx| restore_no_folder_window(common::options(), cx));
        glint_ui::testing::finish(cx, opening)
    };
    let (window, workspace) = restart().expect("the window comes back");
    let mut back = App {
        project: &project,
        workspace,
        cx: &mut VisualTestContext::from_window(window, cx),
    };
    let folder = back.workspace.read_with(back.cx, |ws, cx| ws.root(cx));
    assert_eq!(folder, None);
    let chat = back.only_chat();
    assert_eq!(back.root_of(&chat).as_deref(), Some(project.root()));
    assert_eq!(panels(&mut back), open);
    assert!(back.in_sight(&chat));

    app.act(|ws, _, cx| ws.on_close(cx));
    assert!(restart().is_none());
}

/// The Agents window of an earlier Glint comes back once, as a window with no folder: its chats in
/// their folders, its files and its islands.
#[gpui_kit::test]
fn a_saved_agents_window_comes_back_once(cx: &mut TestAppContext) {
    let (one, two) = (Project::rust(), Project::rust());
    let conversation = past_chat("s-kept", "Keep this one", one.root());
    let state = json!({ "agent": "claude", "session": "s-kept", "transcript": conversation });
    let chat = json!({ "project": one.root(), "state": state });
    let file = json!({ "file": two.path("README.md"), "project": two.root() });
    let islands = [chat, file].map(|tab| json!({ "kind": "island", "tabs": [tab], "active": 0 }));
    let kept = json!({
        "open": true,
        "left": { "open": true, "tabs": [{ "tool": "chats" }], "active": 0 },
        "middle": { "kind": "split", "axis": "horizontal", "flexes": [1., 1.], "members": islands },
    });
    let path = isolate().join("data/agents-window.json");
    std::fs::write(&path, kept.to_string()).expect("the kept window");
    // The app is set up by its first window.
    let mut first = cx.clone();
    App::open(&two, json!({}), &mut first);

    let opening = cx.update(|cx| migrate_agents_window(common::options(), cx));
    let (window, workspace) = glint_ui::testing::finish(cx, opening).expect("the window");
    let mut back = App {
        project: &one,
        workspace,
        cx: &mut VisualTestContext::from_window(window, cx),
    };
    assert_eq!(back.left(), (vec![ToolId::Chats], Some(ToolId::Chats)));
    let chat = back.only_chat();
    assert_eq!(back.root_of(&chat).as_deref(), Some(one.root()));
    let (root, center) = back.workspace.read_with(back.cx, |ws, cx| {
        (ws.root(cx), ws.serialize_layout(cx).center)
    });
    assert_eq!(root, None);
    assert!(matches!(center, SerializedMember::Split { .. }));
    let center = serde_json::to_string(&center).expect("the islands");
    assert!(center.contains("README.md"), "{center}");

    assert!(!path.exists());
    let opening = cx.update(|cx| migrate_agents_window(common::options(), cx));
    assert!(glint_ui::testing::finish(cx, opening).is_none());
}

/// With a chat of another folder in front no command opens a window, but the one that is for it.
#[gpui_kit::test]
fn no_command_opens_another_window(cx: &mut TestAppContext) {
    /// These close the window or the app, or start a program of the system. The test's windows
    /// cannot be minimized or made as large as the screen.
    const NOT_RUN: [&str; 6] = [
        "workbench.action.closeWindow",
        "workbench.action.quit",
        "update.restartToUpdate",
        "workbench.action.minimizeWindow",
        "workbench.action.toggleFullScreen",
        "revealFileInOS",
    ];
    let (own, guest) = (Project::rust(), Project::rust());
    // Some commands start an agent: no program of the computer the test runs on.
    let agents = json!({
        "glint.agent.claudePath": claude(&own, "any", &[]),
        "glint.agent.codexPath": "/not/there/codex",
        "glint.agent.cursorPath": "/not/there/cursor-agent",
    });
    let mut app = App::open(&own, agents, cx);
    let folder = guest.root().to_path_buf();
    app.act(|ws, window, cx| ws.new_chat_in(Some(folder), window, cx));
    let mut commands = app
        .workspace
        .update(app.cx, |ws, cx| ws.palette_commands(cx));
    commands.retain(|id| !NOT_RUN.contains(&id.as_str()));
    assert!(commands.len() > 100, "{commands:?}");
    let mut opened = Vec::new();
    for command in commands {
        app.cx.update(|window, _| window.activate_window());
        app.act(|ws, window, cx| ws.run_command(&command, window, cx));
        let own = app.cx.update(|window, _| window.window_handle());
        for window in app.cx.windows() {
            if window != own {
                opened.push(command.clone());
                let closed = app
                    .cx
                    .update_window(window, |_, window, _| window.remove_window());
                closed.expect("the other window");
            }
        }
        app.cx.run_until_parked();
    }
    assert_eq!(opened, ["workbench.action.newWindow"]);
}
