//! The toasts are the kit's. They stay as long as they should, never more than three, their buttons
//! run and close them, a clone's progress changes its words where it stands, and the screen always
//! shows what the record behind the bell says. The bell's list has the buttons that still have
//! something to do.

use std::time::Duration;

use glint_app::workspace::store_commands::INSTALL_COMMAND;
use glint_app::workspace::{Overlay, Workspace};
use glint_base::item::OpenMode;
use glint_base::notifications::{DISMISS_COMMAND, Notification};
use glint_base::tools::Dock;
use glint_base::updater::{NOTES_COMMAND, RESTART_COMMAND};
use gpui_kit::base::test_support::ElementSnapshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Context, Entity, Focusable as _, Modifiers, Pixels, Point, TestAppContext,
    VisualTestContext, point, px, size,
};

use crate::common::{self, Project, click_in_row, open_bell, row_buttons};

/// A command whose work can be seen: the left panel opens or closes.
const TOGGLE: &str = "workbench.action.toggleSidebarVisibility";

/// Trust Folder.
const TRUST: &str = "glint.trustWorkspace";

/// Away from the toasts' corner.
const AWAY: Point<Pixels> = Point {
    x: px(300.),
    y: px(400.),
};

/// A window with one file open, the keyboard in its editor and the pointer over it.
fn setup<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    cx.simulate_resize(size(px(1280.), px(800.)));
    let file = project.path("src/main.rs");
    common::open(&file, OpenMode::Permanent, &workspace, cx);
    point_at(cx, AWAY);
    assert!(editor_has_keyboard(&workspace, cx));
    (workspace, cx)
}

fn editor_has_keyboard(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    let text = common::active_text(workspace, cx);
    cx.update(|window, cx| text.read(cx).focus_handle(cx).is_focused(window))
}

/// Lets `time` pass in the steps of the kit's clock, with a frame after each.
fn pass(cx: &mut VisualTestContext, time: Duration) {
    let step = Duration::from_millis(50);
    for _ in 0..time.as_millis() / step.as_millis() {
        cx.executor().advance_clock(step);
        cx.run_until_parked();
    }
    draw(cx);
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.render_frame(cx);
    });
    cx.run_until_parked();
}

/// Long enough for a toast to slide in, or out, and the stack to come to rest.
fn settle(cx: &mut VisualTestContext) {
    pass(cx, Duration::from_millis(1500));
}

fn point_at(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_move(position, None, Modifiers::default());
    draw(cx);
}

/// Changes the window and draws it.
fn act<R>(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    act: impl FnOnce(&mut Workspace, &mut Context<Workspace>) -> R,
) -> R {
    let done = workspace.update(cx, |ws, cx| {
        cx.notify();
        act(ws, cx)
    });
    cx.run_until_parked();
    draw(cx);
    done
}

/// Says `notification` and returns its id.
fn say(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    notification: Notification,
) -> u64 {
    act(workspace, cx, |ws, cx| {
        ws.notify(notification, cx);
        ws.notifications().entries()[0].id
    })
}

/// An error that stays until it is answered.
fn sticky(title: &str) -> Notification {
    Notification::error(title.to_string()).action("Ok", "glint.none")
}

/// The toast of notification `id` on screen.
fn toast(cx: &mut VisualTestContext, id: u64) -> Option<ElementSnapshot> {
    cx.update(|window, _| window.try_find(("toast", id)))
}

/// The notifications that have a toast on screen, which are those the record says are shown.
#[track_caller]
fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<u64> {
    let (entries, toasts): (Vec<u64>, Vec<u64>) = workspace.read_with(cx, |ws, _| {
        let said = ws.notifications();
        let entries = said.entries().iter().map(|entry| entry.id).collect();
        (
            entries,
            said.toasts().iter().map(|toast| toast.id).collect(),
        )
    });
    let drawn = entries.into_iter().filter(|id| toast(cx, *id).is_some());
    let drawn: Vec<u64> = drawn.collect();
    assert_eq!(drawn, toasts, "the screen and the record");
    drawn
}

/// How many notifications the bell keeps.
fn entries(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    workspace.read_with(cx, |ws, _| ws.notifications().entries().len())
}

fn overlay(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Overlay> {
    workspace.read_with(cx, |ws, _| ws.overlay())
}

fn files_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |ws, _| ws.dock(Dock::Left).open)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// What a card on screen covers: the kit names each by its notification.
fn card(cx: &mut VisualTestContext, id: u64) -> Bounds<Pixels> {
    bounds(cx, format!("toast-card {id}").leak())
}

/// Moves the keyboard to the first button of toast `id`, as Tab does. Tab itself types in the
/// editor, so the window moves the focus here.
fn tab_to_button(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, id: u64) {
    for _ in 0..200 {
        cx.update(|window, cx| window.focus_next(cx));
        draw(cx);
        if cx.update(|window, _| window.find(("toast-action", id)).focused()) == Some(true) {
            assert!(!editor_has_keyboard(workspace, cx));
            return;
        }
    }
    panic!("Tab reaches the toast's button");
}

/// Five seconds, but not under the pointer and not with a button.
#[gpui_kit::test]
fn how_long_a_toast_stays(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let plain = say(&workspace, cx, Notification::info("Switched to main"));
    pass(cx, Duration::from_millis(4500));
    let card = toast(cx, plain).expect("there after 4.5 s").bounds();
    // Where it stands: at the right, under the title bar.
    assert!(card.right() < px(1280. - 16.) && card.left() > px(1280. - 16. - 360.));
    assert!(card.top() > px(38. + 8.) && card.top() < px(38. + 8. + 40.));
    pass(cx, Duration::from_millis(2000));
    assert!(toast(cx, plain).is_none(), "gone after five seconds");
    assert!(shown(&workspace, cx).is_empty());
    assert_eq!(entries(&workspace, cx), 1, "the bell keeps it");

    let hovered = say(&workspace, cx, Notification::info("Under the pointer"));
    settle(cx);
    let card = toast(cx, hovered).expect("shown").bounds();
    point_at(cx, card.center());
    pass(cx, Duration::from_secs(20));
    assert!(toast(cx, hovered).is_some(), "stays under the pointer");
    point_at(cx, AWAY);
    pass(cx, Duration::from_millis(6500));
    assert!(toast(cx, hovered).is_none(), "goes after the pointer left");

    let asks = say(
        &workspace,
        cx,
        Notification::error("Cannot save").action("Retry", "glint.none"),
    );
    pass(cx, Duration::from_secs(30));
    assert!(toast(cx, asks).is_some(), "a toast with a button waits");
}

/// Never more than three toasts, the important ones first. New words come where a toast stands,
/// without a second entrance. ×, which is in sight without the pointer, the bell and an answer
/// close a toast in both places.
#[gpui_kit::test]
fn the_screen_follows_the_record(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let clone = |done: &str| sticky("Cloning glint…").message(format!("Receiving objects: {done}"));
    let progress = say(&workspace, cx, clone("1%"));
    for notice in 0..5 {
        say(&workspace, cx, Notification::info(format!("Info {notice}")));
    }
    settle(cx);
    let three = shown(&workspace, cx);
    assert_eq!(three.len(), 3);
    assert!(three.contains(&progress));

    let before = toast(cx, progress).expect("the clone").bounds();
    for done in ["20%", "60%"] {
        act(&workspace, cx, |ws, _| {
            ws.notifications_mut().replace(progress, clone(done))
        });
        let now = toast(cx, progress).expect("the clone");
        assert_eq!(now.bounds(), before, "neither moved nor slid in");
        let words = now.label().expect("a label");
        assert!(words.ends_with(done), "{words}");
    }
    act(&workspace, cx, |ws, _| {
        ws.notifications_mut().remove(progress)
    });
    pass(cx, Duration::from_secs(12));
    assert!(shown(&workspace, cx).is_empty());
    assert_eq!(entries(&workspace, cx), 5);

    let crossed = say(&workspace, cx, sticky("Cannot save"));
    settle(cx);
    let cross = cx.update(|window, _| window.find("close"));
    assert_eq!(cross.label(), Some("Close Toast"));
    let cross = cross.bounds().center();
    assert!(card(cx, crossed).contains(&cross));
    cx.simulate_click(cross, Modifiers::default());
    settle(cx);
    assert!(shown(&workspace, cx).is_empty());
    assert!(editor_has_keyboard(&workspace, cx));
    point_at(cx, AWAY);

    let one = say(&workspace, cx, sticky("One"));
    let two = say(&workspace, cx, sticky("Two"));
    settle(cx);
    act(&workspace, cx, |ws, _| ws.notifications_mut().remove(one));
    settle(cx);
    assert_eq!(shown(&workspace, cx), [two]);
    act(&workspace, cx, |ws, cx| {
        ws.toggle_overlay(Overlay::Notifications, cx)
    });
    settle(cx);
    assert!(shown(&workspace, cx).is_empty());
    assert_eq!(entries(&workspace, cx), 7, "the bell keeps what × closed");
}

/// Each of three buttons runs its command and closes the toast; Dismiss takes the notification out
/// of the bell too. A press on the words leaves the keyboard alone.
#[gpui_kit::test]
fn a_toasts_buttons(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let question = || {
        Notification::warning("Glint closed unexpectedly")
            .message("A report about it is on this computer.")
            .action("Files", TOGGLE)
            .secondary("Files Again", TOGGLE)
            .tertiary("Dismiss", DISMISS_COMMAND)
    };

    let first = say(&workspace, cx, question());
    settle(cx);
    let words = toast(cx, first).expect("shown");
    let label = words.label().map(str::to_string);
    assert_eq!(
        label.as_deref(),
        Some("Glint closed unexpectedly\nA report about it is on this computer.")
    );
    cx.simulate_click(
        words.bounds().origin + point(px(4.), px(4.)),
        Modifiers::default(),
    );
    settle(cx);
    assert!(editor_has_keyboard(&workspace, cx), "the words take none");
    let padding = words.bounds().origin - point(px(8.), px(8.));
    cx.simulate_click(padding, Modifiers::default());
    settle(cx);
    assert!(editor_has_keyboard(&workspace, cx), "nor does the padding");

    let before = files_open(&workspace, cx);
    let at = bounds(cx, "toast-action").center();
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
    let after = files_open(&workspace, cx);
    assert_ne!(before, after, "the first button ran");
    assert!(shown(&workspace, cx).is_empty());
    assert_eq!(entries(&workspace, cx), 1, "the bell keeps it");

    let second = say(&workspace, cx, question());
    settle(cx);
    let at = bounds(cx, "toast-secondary").center();
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
    assert_ne!(after, files_open(&workspace, cx), "the second button ran");
    assert!(toast(cx, second).is_none());
    assert_eq!(entries(&workspace, cx), 2);

    let third = say(&workspace, cx, question());
    settle(cx);
    let at = bounds(cx, "toast-tertiary").center();
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
    assert!(toast(cx, third).is_none());
    assert_eq!(
        entries(&workspace, cx),
        2,
        "Dismiss takes it out of the bell"
    );
}

/// The bell takes the toasts away, and its list has their buttons. One pressed there does what it
/// does in the toast, over a list that is closed by then, and the keyboard stays in the editor,
/// or comes back to it from the list.
#[gpui_kit::test]
fn the_bells_list_keeps_the_buttons(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let offer = Notification::info("Offer")
        .action_with("Install", INSTALL_COMMAND, "typescript")
        .secondary("Files", TOGGLE);
    say(&workspace, cx, offer);
    let plain = say(&workspace, cx, Notification::info("Plain"));
    settle(cx);
    let bell = bounds(cx, "title-bell").center();
    cx.simulate_click(bell, Modifiers::default());
    settle(cx);
    assert_eq!(overlay(&workspace, cx), Some(Overlay::Notifications));
    assert!(shown(&workspace, cx).is_empty());
    assert_eq!(row_buttons("Offer", &workspace, cx), ["Install", "Files"]);
    assert!(row_buttons("Plain", &workspace, cx).is_empty());

    let words = common::row(plain, cx).center();
    cx.simulate_click(words, Modifiers::default());
    settle(cx);
    assert!(editor_has_keyboard(&workspace, cx), "the words take none");
    assert_eq!(overlay(&workspace, cx), Some(Overlay::Notifications));

    let before = files_open(&workspace, cx);
    click_in_row("Files", "Offer", &workspace, cx);
    assert_ne!(files_open(&workspace, cx), before, "the button ran");
    assert_eq!(overlay(&workspace, cx), None, "the list closed");
    assert!(editor_has_keyboard(&workspace, cx));

    for leaves in ["enter", "escape"] {
        let id = say(&workspace, cx, sticky("Cannot save"));
        open_bell(&workspace, cx);
        let reached = (0..200).any(|_| {
            cx.update(|window, cx| window.focus_next(cx));
            draw(cx);
            cx.update(|window, _| window.find(("notification-action", id)).focused()) == Some(true)
        });
        assert!(reached && !editor_has_keyboard(&workspace, cx));
        cx.update(|window, cx| window.press(leaves, cx));
        settle(cx);
        assert_eq!(overlay(&workspace, cx), None, "{leaves}");
        assert!(editor_has_keyboard(&workspace, cx), "{leaves}");
    }
}

/// Dismiss pressed with the keyboard takes its row, and the list is still open: the next key is
/// not typed into the file behind it. The editor has the keyboard once the list is closed.
#[gpui_kit::test]
fn dismiss_by_keyboard_leaves_the_keyboard_in_the_list(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let note = Notification::info("Note").action("Dismiss", DISMISS_COMMAND);
    let id = say(&workspace, cx, note);
    open_bell(&workspace, cx);
    let reached = (0..200).any(|_| {
        cx.update(|window, cx| window.focus_next(cx));
        draw(cx);
        cx.update(|window, _| window.find(("notification-action", id)).focused()) == Some(true)
    });
    assert!(reached);
    cx.update(|window, cx| window.press("enter", cx));
    settle(cx);
    assert!(common::said(&workspace, cx).is_empty());
    assert_eq!(overlay(&workspace, cx), Some(Overlay::Notifications));
    assert!(!editor_has_keyboard(&workspace, cx));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(overlay(&workspace, cx), None);
    assert!(editor_has_keyboard(&workspace, cx));
}

/// A button that does its work once is gone from the list when it was pressed, in the toast or
/// there, and from every notification that has it. One that opens something stays. Two that do
/// the same are one, at the newest. Dismiss takes its row away and leaves the list open.
#[gpui_kit::test]
fn a_pressed_button_leaves_the_list(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let failed = |title: &str, about: &str| {
        Notification::error(title.to_string()).action_with("Files", TOGGLE, about.to_string())
    };
    say(&workspace, cx, failed("Other", "another"));
    say(&workspace, cx, failed("Old", "this"));
    say(&workspace, cx, failed("New", "this"));
    open_bell(&workspace, cx);
    assert_eq!(row_buttons("New", &workspace, cx), ["Files"]);
    let old = row_buttons("Old", &workspace, cx);
    assert!(old.is_empty(), "the newer one has it");
    let other = row_buttons("Other", &workspace, cx);
    assert_eq!(other, ["Files"], "it is about something else");

    let before = files_open(&workspace, cx);
    click_in_row("Files", "New", &workspace, cx);
    assert_ne!(files_open(&workspace, cx), before);
    open_bell(&workspace, cx);
    for answered in ["New", "Old"] {
        assert!(row_buttons(answered, &workspace, cx).is_empty());
    }
    assert_eq!(row_buttons("Other", &workspace, cx), ["Files"]);
    act(&workspace, cx, |ws, cx| {
        ws.toggle_overlay(Overlay::Notifications, cx)
    });

    say(&workspace, cx, failed("In a toast", "this"));
    settle(cx);
    let at = bounds(cx, "toast-action").center();
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
    for title in ["First", "Second"] {
        let opens = Notification::info(title)
            .action(format!("Notes of {title}"), NOTES_COMMAND)
            .secondary("Dismiss", DISMISS_COMMAND);
        say(&workspace, cx, opens);
    }
    open_bell(&workspace, cx);
    assert!(row_buttons("In a toast", &workspace, cx).is_empty());
    click_in_row("Notes of Second", "Second", &workspace, cx);
    open_bell(&workspace, cx);
    let second = row_buttons("Second", &workspace, cx);
    assert_eq!(second, ["Notes of Second", "Dismiss"], "it opens something");
    assert_eq!(row_buttons("First", &workspace, cx), ["Dismiss"]);
    click_in_row("Dismiss", "Second", &workspace, cx);
    assert_eq!(overlay(&workspace, cx), Some(Overlay::Notifications));
    assert!(!common::said(&workspace, cx).contains(&"Second".to_string()));
    let first = row_buttons("First", &workspace, cx);
    assert_eq!(first, ["Notes of First", "Dismiss"]);
}

/// A button whose work is done some other way, or can no longer be done, is not in the list: a
/// press would do nothing, or harm. Reload of a conflict that is over would discard what was typed
/// since.
#[gpui_kit::test]
fn a_button_with_nothing_to_do_leaves_the_list(cx: &mut TestAppContext) {
    const CONFLICT: &str = "main.rs changed on disk";
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let item = common::active_editor(&workspace, cx);
    let document = common::document(&item, cx);

    common::typed("mine ", cx);
    project.write("src/main.rs", "fn main() { /* changed on the disk */ }\n");
    document.update(cx, |document, cx| document.check_disk(cx));
    common::settle(cx);
    open_bell(&workspace, cx);
    let buttons = row_buttons(CONFLICT, &workspace, cx);
    assert_eq!(buttons, ["Reload", "Keep Mine"]);
    // Keep Mine of the bar over the text.
    document.update(cx, |document, cx| document.keep_local(cx));
    open_bell(&workspace, cx);
    let buttons = row_buttons(CONFLICT, &workspace, cx);
    assert!(buttons.is_empty(), "the conflict is over");

    let ready = Notification::success("Ready").action("Restart", RESTART_COMMAND);
    say(&workspace, cx, ready);
    let ready = row_buttons("Ready", &workspace, cx);
    assert!(ready.is_empty(), "no update waits");

    let trust = Notification::info("Trust?").action("Trust Folder", TRUST);
    say(&workspace, cx, trust);
    assert_eq!(row_buttons("Trust?", &workspace, cx), ["Trust Folder"]);
    act(&workspace, cx, |ws, cx| ws.trust_workspace(cx));
    let trust = row_buttons("Trust?", &workspace, cx);
    assert!(trust.is_empty(), "the folder is trusted");
}

/// Trust Folder trusts the folder its notification was about, also when no tab of that folder is
/// left in the window, and not the window's own in its place.
#[gpui_kit::test]
fn trust_folder_is_about_the_folder_it_named(cx: &mut TestAppContext) {
    let project = Project::rust();
    let elsewhere = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let folder = elsewhere.root().to_string_lossy().into_owned();
    let asks = Notification::info("Trust?").action_with("Trust Folder", TRUST, folder);
    say(&workspace, cx, asks);
    settle(cx);
    let at = bounds(cx, "toast-action").center();
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
    let trusted = |project: &Project| glint_base::persistence::is_trusted(project.root());
    assert!(trusted(&elsewhere));
    assert!(!trusted(&project), "nobody asked about it");
    open_bell(&workspace, cx);
    let buttons = row_buttons("Trust?", &workspace, cx);
    assert!(buttons.is_empty(), "no window shows that folder");
}

/// What a window asks as it opens a folder nobody trusted, and what a formatter says later there,
/// are about one folder: only the newer has Trust Folder.
#[gpui_kit::test]
fn trust_folder_of_one_folder_is_one_button(cx: &mut TestAppContext) {
    let project = Project::rust();
    let kept = glint_app::workspace::WorkspaceOptions {
        persist: true,
        ..common::options()
    };
    let (workspace, cx) = common::window(Some(project.root()), kept, cx);
    settle(cx);
    let asked = common::said(&workspace, cx).pop().expect("the question");
    open_bell(&workspace, cx);
    assert_eq!(row_buttons(&asked, &workspace, cx), ["Trust Folder"]);
    let root = act(&workspace, cx, |ws, cx| ws.root(cx)).expect("a folder");
    let root = root.to_string_lossy().into_owned();
    let later = Notification::info("Later").action_with("Trust Folder", TRUST, root);
    say(&workspace, cx, later);
    assert_eq!(row_buttons("Later", &workspace, cx), ["Trust Folder"]);
    assert!(row_buttons(&asked, &workspace, cx).is_empty());
}

/// With the keyboard in a toast the window's keys work: a command runs, Esc hides the toasts, the
/// bell opens its list, and ↵ presses the button. Then the editor has the keyboard again.
#[gpui_kit::test]
fn the_keyboard_in_a_toast_works_and_comes_back(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    for leaves in ["Esc", "the bell", "↵"] {
        let error = Notification::error("Cannot save").action("Files", TOGGLE);
        let id = say(&workspace, cx, error);
        settle(cx);
        tab_to_button(&workspace, cx, id);
        let before = files_open(&workspace, cx);
        cx.simulate_keystrokes("cmd-b");
        draw(cx);
        assert_ne!(files_open(&workspace, cx), before, "a shortcut runs");
        tab_to_button(&workspace, cx, id);
        match leaves {
            "Esc" => cx.simulate_keystrokes("escape"),
            "the bell" => {
                let bell = bounds(cx, "title-bell").center();
                cx.simulate_click(bell, Modifiers::default());
                assert_eq!(overlay(&workspace, cx), Some(Overlay::Notifications));
            }
            _ => cx.update(|window, cx| window.press("enter", cx)),
        }
        settle(cx);
        let pressed = files_open(&workspace, cx) == before;
        assert_eq!(pressed, leaves == "↵", "the button takes back the shortcut");
        assert!(shown(&workspace, cx).is_empty(), "{leaves}");
        assert!(editor_has_keyboard(&workspace, cx), "{leaves}");
        act(&workspace, cx, |ws, cx| {
            if ws.overlay().is_some() {
                ws.toggle_overlay(Overlay::Notifications, cx);
            }
        });
    }
}

/// A menu opens above the toasts: its rows answer the pointer where the two overlap.
#[gpui_kit::test]
fn a_menu_opens_above_the_toasts(cx: &mut TestAppContext) {
    // The rows pressed here do their work: one starts a chat, which asks a real thread
    // whether its agent is signed in.
    cx.executor().allow_parking();
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let id = say(
        &workspace,
        cx,
        Notification::error("Cannot save")
            // Short: the button stands beside it, where the gear's menu comes too.
            .message("The disk is full.")
            .action("Ok", "glint.none"),
    );
    settle(cx);
    let card = toast(cx, id).expect("shown").bounds();
    let at = point(card.left() - px(80.), card.top());
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            let item = ws.active_editor(cx).expect("an editor").entity_id();
            ws.open_editor_menu(item, at, window, cx);
        })
    });
    settle(cx);
    let menu = cx
        .update(|window, _| window.try_find("popup-menu"))
        .expect("the menu")
        .bounds();
    let both = menu.intersect(&card);
    assert!(both.size.width > px(20.) && both.size.height > px(20.));
    // A press on the overlap is the menu's: it chooses a row and closes, or rests on a
    // separator, and the toast's words never get it.
    cx.simulate_click(both.center(), Modifiers::default());
    settle(cx);
    let menu = cx.update(|window, _| window.try_find("popup-menu"));
    assert!(menu.is_none(), "the row under the press was chosen");
    assert!(toast(cx, id).is_some());

    // The gear's menu, at the title bar's end, covers the toast too.
    let ok = bounds(cx, "toast-action").center();
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.toggle_title_menu(Overlay::SettingsMenu, window, cx)
        })
    });
    settle(cx);
    let menu = cx
        .update(|window, _| window.try_find("popup-menu"))
        .expect("the gear's menu")
        .bounds();
    assert!(menu.contains(&ok), "{menu:?} is over the button at {ok:?}");
    cx.simulate_click(ok, Modifiers::default());
    settle(cx);
    assert!(toast(cx, id).is_some(), "the press was the menu's");
}

/// The words of a clone change several times a second: Cancel stays under the pointer.
#[gpui_kit::test]
fn the_button_of_changing_words_keeps_its_place(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let clone = |step: &str| sticky("Cloning glint…").message(step.to_owned()).changing();
    // First where it goes, which may be long, then what git says.
    let folder = "~/Projects/in/a/folder/that/lies/deep/in/another/glint";
    let id = say(&workspace, cx, clone(folder));
    settle(cx);
    let button = bounds(cx, "toast-action");
    for step in ["Counting objects 5%", "Compressing objects: 100% (9/9)"] {
        act(&workspace, cx, |ws, _| {
            ws.notifications_mut().replace(id, clone(step))
        });
        settle(cx);
        assert_eq!(bounds(cx, "toast-action"), button, "{step}");
    }
}

/// `workbench.reduceMotion` holds for the kit's motion: a toast is at its place at once.
#[gpui_kit::test]
fn reduced_motion_is_kept(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let first = say(&workspace, cx, Notification::info("One"));
    let sliding = toast(cx, first).expect("shown").bounds();
    settle(cx);
    let rest = toast(cx, first).expect("shown").bounds();
    // The end of the slide may fall between two pixels.
    let near = |a: Bounds<Pixels>, b: Bounds<Pixels>| {
        a.size == b.size && (a.origin - b.origin).magnitude() < 1.
    };
    assert!(!near(sliding, rest), "it slides in from {sliding:?}");
    pass(cx, Duration::from_secs(6));
    assert!(toast(cx, first).is_none());

    cx.update(|_, cx| {
        glint_base::config::set_user_settings_text(r#"{ "workbench.reduceMotion": "on" }"#, cx)
    });
    cx.run_until_parked();
    let second = say(&workspace, cx, Notification::info("One"));
    let at_once = toast(cx, second).expect("shown").bounds();
    assert!(near(at_once, rest), "{at_once:?} is not {rest:?}");

    cx.update(|_, cx| {
        glint_base::config::set_user_settings_text(r#"{ "workbench.reduceMotion": "off" }"#, cx)
    });
    assert!(!cx.update(|_, cx| cx.reduce_motion()));
}

/// Shadcn's stack at the top right, whatever the height of each toast. Those behind the front one
/// are as tall as it is and show 10.5 px, each a tenth narrower, and under the pointer each has its
/// own height, with 10.5 px between two. (A tall error hung out from under a short toast, and a
/// short toast was lost behind a tall one.)
#[gpui_kit::test]
fn the_stack_is_shadcns(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    // A side may fall between two pixels.
    let near = |a: Pixels, b: Pixels| assert!((a - b).abs() <= px(1.), "{a:?} is not {b:?}");
    let (width, step) = (px(336.), px(10.5));
    let long = "The remote has work that this branch does not. ".repeat(4);
    for messages in [[Some(&long), None, None], [None, None, Some(&long)]] {
        let mut ids = Vec::new();
        let mut own = Vec::new();
        for message in messages {
            let mut said = Notification::error("Cannot push to origin").action("Ok", "glint.none");
            said.message = message.cloned().map(Into::into);
            let id = say(&workspace, cx, said);
            settle(cx);
            own.push(card(cx, id).size.height);
            ids.push(id);
        }
        let front = card(cx, ids[2]);
        near(front.right(), px(1280. - 16.));
        near(front.top(), px(38. + 8.));
        near(front.size.width, width);
        for (behind, id) in [(1., ids[1]), (2., ids[0])] {
            let card = card(cx, id);
            near(card.bottom(), front.bottom() + step * behind);
            near(card.size.width, width * (1. - 0.1 * behind));
            near(card.center().x, front.center().x);
        }

        point_at(cx, front.center());
        settle(cx);
        let mut top = front.top();
        for ix in [2, 1, 0] {
            let card = card(cx, ids[ix]);
            near(card.top(), top);
            near(card.size.height, own[ix]);
            near(card.size.width, width);
            top = card.bottom() + step;
        }

        point_at(cx, AWAY);
        settle(cx);
        near(card(cx, ids[0]).bottom(), front.bottom() + step * 2.);
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                for id in ids {
                    ws.notifications_mut().dismiss_toast(id);
                }
                cx.notify();
            })
        });
        settle(cx);
        assert!(shown(&workspace, cx).is_empty());
    }
}
