//! Esc closes what lies over the editor, wherever the keyboard is (docs/DESIGN.md, "Esc closes every
//! layer"), and the editor has the keyboard again.

use std::sync::Arc;

use glint_agent::mcp::oauth::MemoryStore;
use glint_app::workspace::work_asks::*;
use glint_app::workspace::{Overlay, Workspace};
use glint_base::askpass::{Kind, Request};
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use gpui_kit::{
    App, Context, Entity, Focusable as _, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext,
    Window, point, px,
};

use crate::common::{self, Project, keys};

/// A window with a file open and the keyboard in its text.
fn setup<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let file = project.path("src/main.rs");
    common::open(&file, OpenMode::Permanent, &workspace, cx);
    (workspace, cx)
}

/// The keyboard is in the text of the editor in front.
fn typing(ws: &Workspace, window: &Window, cx: &App) -> bool {
    let editor = ws.active_editor(cx).expect("an editor").read(cx);
    editor.focus_handle(cx).contains_focused(window, cx)
}

/// Moves the keyboard into the text, as a click there does.
fn click_the_text(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let editor = ws.active_editor(cx).expect("an editor").read(cx);
    window.focus(&editor.focus_handle(cx), cx);
}

type Acts<'a> = &'a dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
type Asks<'a> = &'a dyn Fn(&Workspace, &Window, &App) -> bool;

#[gpui_kit::test]
fn esc_closes_every_layer_over_the_editor(cx: &mut TestAppContext) {
    // YouTrack's token is read on a thread of its own.
    cx.executor().allow_parking();
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    let youtrack = r#"{ "glint.youtrack.url": "http://127.0.0.1:9" }"#;
    common::settings(youtrack, cx);
    cx.update(|_, cx| glint_app::youtrack::use_store(Arc::new(MemoryStore::default()), cx));
    let file = common::active_editor(&workspace, cx).entity_id();
    let corner = point(px(20.), px(20.));

    // `then` is where the keyboard goes once the layer is open.
    let mut closes = |what: &str, open: Acts, then: Acts, is_open: Asks| {
        for act in [open, then] {
            cx.update(|window, cx| workspace.update(cx, |ws, cx| act(ws, window, cx)));
            cx.run_until_parked();
        }
        common::frame(cx);
        let state = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let ws = workspace.read(cx);
                (is_open(ws, window, cx), typing(ws, window, cx))
            })
        };
        assert!(state(cx).0, "{what} opens");
        keys("escape", cx);
        common::frame(cx);
        assert_eq!(state(cx), (false, true), "{what}, after Esc");
    };
    let stays: Acts = &|_, _, _| {};

    for overlay in [
        Overlay::Notifications,
        Overlay::SettingsMenu,
        Overlay::WorkspaceMenu,
        Overlay::AppMenu,
    ] {
        closes(
            &format!("{overlay:?}"),
            &|ws, _, cx| ws.toggle_overlay(overlay, cx),
            stays,
            &|ws, _, _| ws.overlay() == Some(overlay),
        );
    }
    closes(
        "a tab's menu",
        &|ws, _, cx| {
            let pane = ws.active_pane().clone();
            pane.update(cx, |pane, cx| pane.open_context_menu(file, corner, cx));
        },
        stays,
        &|ws, _, cx| ws.active_pane().read(cx).context_menu_open(),
    );
    closes(
        "the editor's menu under a toast",
        &|ws, window, cx| {
            ws.open_editor_menu(file, corner, window, cx);
            ws.notify(Notification::info("a toast"), cx);
        },
        stays,
        &|ws, _, _| ws.editor_menu_rows().is_some(),
    );
    for command in [
        "workbench.action.quickOpen",
        "workbench.action.showCommands",
        "workbench.action.selectTheme",
        "workbench.action.editor.changeLanguageMode",
        "changeEditorIndentation",
        "workbench.action.editor.changeEOL",
        "editor.action.insertSnippet",
        "glint.mcp.addServer",
        "glint.work.newTask",
        "glint.work.connectYouTrack",
        "glint.work.takeFromYouTrack",
    ] {
        closes(
            command,
            &|ws, window, cx| ws.run_command(command, window, cx),
            stays,
            &|ws, window, cx| !typing(ws, window, cx),
        );
    }
    let token: Acts = &|ws, window, cx| {
        let form = ws.youtrack_form().expect("the form").clone();
        form.update(cx, |form, cx| form.focus_token(window, cx));
    };
    let mcp: Asks = &|ws, _, _| ws.mcp_dialog().is_some();
    let youtrack: Asks = &|ws, _, _| ws.youtrack_form().is_some();
    for (what, command, then, is_open) in [
        (
            "MCP, a click",
            "glint.mcp.addServer",
            &click_the_text as Acts,
            mcp,
        ),
        (
            "YouTrack, a click",
            "glint.work.connectYouTrack",
            &click_the_text,
            youtrack,
        ),
        (
            "YouTrack's token",
            "glint.work.connectYouTrack",
            token,
            youtrack,
        ),
    ] {
        closes(
            what,
            &|ws, window, cx| ws.run_command(command, window, cx),
            then,
            is_open,
        );
    }
}

/// Git's yes-or-no question has the keyboard on its card: Enter says Yes, on the No button and with
/// Esc it is a No, and there is no ×, which would be neither. A question with a field has one, and
/// Esc cancels it also after a click into the editor.
#[gpui_kit::test]
fn a_question_of_git_is_answered_by_keys(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = setup(&project, cx);
    for (kind, clicked, pressed, answer) in [
        (Kind::Confirm, false, "enter", Some("yes")),
        (Kind::Confirm, false, "tab enter", Some("no")),
        (Kind::Confirm, false, "escape", Some("no")),
        (Kind::Secret, false, "escape", None),
        (Kind::Secret, true, "escape", None),
    ] {
        let row = format!("{kind:?}, {pressed}, clicked: {clicked}");
        let cross = kind != Kind::Confirm;
        let (question, answered) = Request::new("Continue connecting?", kind);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.ask_git(question, window, cx));
        });
        cx.run_until_parked();
        common::frame(cx);
        assert!(cx.debug_bounds("git-prompt").is_some(), "{row}");
        assert_eq!(cx.debug_bounds("dialog-close").is_some(), cross, "{row}");
        if clicked {
            cx.update(|window, cx| workspace.update(cx, |ws, cx| click_the_text(ws, window, cx)));
        }
        keys(pressed, cx);
        // A button is pressed when the key comes up.
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").expect("a key"),
        });
        cx.run_until_parked();
        assert_eq!(answered.try_recv(), Ok(answer.map(Into::into)), "{row}");
        let typing = cx.update(|window, cx| typing(workspace.read(cx), window, cx));
        assert!(typing, "{row}");
    }
}
