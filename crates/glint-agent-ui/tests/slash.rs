//! The list a "/" in the chat's field opens: Claude Code's commands and the chat's own. What it
//! lists and in which order is tested beside the code (`src/agent/slash.rs`).

#![cfg(unix)]

use glint_agent::fake::{self, Step};
use glint_agent::{PermissionMode, current_models};
use glint_agent_ui::agent::{AgentView, slash};
use glint_tools::test_support::TempDir;
use gpui_kit::base::input::SelectAll;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, px,
    size,
};

use crate::common::{press, settle, show_chat, type_text, until, with_window};

struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
}

impl Chat {
    /// The rows of the list, from its top; none while it is closed.
    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        settle(cx, self.window);
        let rows: Vec<String> = cx.read(|cx| {
            let sections = self.view.read(cx).slash_sections(cx);
            let rows = slash::rows(&sections);
            rows.iter().map(|row| row.title.clone()).collect()
        });
        let drawn = self.visual(cx).debug_bounds("agent-slash").is_some();
        assert_eq!(drawn, !rows.is_empty(), "{rows:?}");
        rows
    }

    fn draft(&self, cx: &mut TestAppContext) -> String {
        cx.read(|cx| self.view.read(cx).draft(cx))
    }

    fn visual(&self, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.window, cx)
    }
}

/// A "/" lists Claude Code's commands and the chat's, also when it was typed before the search
/// that finds Claude Code had answered. Tab completes the command, Enter picks it (one with a
/// choice lists what to choose from), ↑ and ↓ go round, a click picks as Enter does, and Esc
/// closes the list and leaves the text and the agent's turn.
#[gpui_kit::test]
fn a_slash_lists_commands_and_keys_or_a_click_pick_one(cx: &mut TestAppContext) {
    // Looking for a CLI and the stand-in work on their own threads.
    cx.executor().allow_parking();
    let dir = TempDir::new("slash").expect("a folder");
    let root = dir.path().to_path_buf();
    let (window, view) = show_chat(cx, size(px(900.), px(700.)), |window, cx| {
        cx.new(|cx| AgentView::new(Some(root), "/nonexistent/claude", window, cx))
    });
    let chat = Chat { window, view };
    until(cx, window, &chat.view, "nothing found", |view, _| {
        view.offers_install()
    });

    let steps = [Step::Read, fake::initialized(), Step::ReadAll];
    let program = fake::write(&dir.path().join("agent"), &steps).expect("the stand-in");
    with_window(cx, window, &chat.view, move |view, window, cx| {
        view.set_program(&program.display().to_string(), window, cx);
        assert!(view.offers_install(), "the search has answered");
        view.append_to_prompt("/", window, cx);
        view.focus_prompt(window, cx);
    });
    until(cx, window, &chat.view, "the commands", |view, _| {
        !view.session().commands().is_empty()
    });
    assert!(!cx.read(|cx| chat.view.read(cx).offers_install()));
    let all = chat.rows(cx);
    assert_eq!(all.first().map(String::as_str), Some("/compact"));
    assert!(all.iter().any(|row| row == "/model"), "{all:?}");

    type_text(cx, window, "com");
    assert_eq!(chat.rows(cx), ["/compact"]);
    press(cx, window, "tab");
    assert_eq!(chat.draft(cx), "/compact ");
    assert!(chat.rows(cx).is_empty(), "past the command's name");

    // The models, of which ↓ Enter picks the first after Default.
    chat.visual(cx).dispatch_action(SelectAll);
    type_text(cx, window, "/mo");
    assert_eq!(chat.rows(cx), ["/model"]);
    press(cx, window, "enter");
    assert_eq!(chat.draft(cx), "/model ");
    let model = current_models()[0].clone();
    let models = chat.rows(cx);
    assert_eq!(models[..2], ["Default".to_owned(), model.title()]);
    press(cx, window, "down");
    press(cx, window, "enter");
    assert_eq!(chat.draft(cx), "");
    let picked = cx.read(|cx| chat.view.read(cx).session().model().to_owned());
    assert_eq!(picked, model.value);

    // ↑ goes round to the last row, and Enter there turns plan mode on.
    type_text(cx, window, "/p");
    assert_eq!(chat.rows(cx), ["/permissions", "/plan", "/compact"]);
    for key in ["up", "up", "enter"] {
        press(cx, window, key);
    }
    let mode = cx.read(|cx| chat.view.read(cx).session().mode());
    assert_eq!(mode, PermissionMode::Plan);

    type_text(cx, window, "/");
    press(cx, window, "escape");
    assert!(chat.rows(cx).is_empty(), "Esc closed it");
    assert_eq!(chat.draft(cx), "/");
    type_text(cx, window, "fa");
    assert_eq!(chat.rows(cx), ["/fast"]);
    let row = chat.visual(cx).debug_bounds("agent-slash-row-0");
    let row = row.expect("the row of /fast").center();
    chat.visual(cx).simulate_click(row, Modifiers::none());
    assert!(cx.read(|cx| chat.view.read(cx).session().fast()));
    assert_eq!(chat.draft(cx), "");

    // While the agent works Esc closes the list alone, and the next one stops the turn. What is
    // changed between the two reaches the agent before the stop.
    with_window(cx, window, &chat.view, |view, _, cx| view.send("Go on", cx));
    type_text(cx, window, "/");
    press(cx, window, "escape");
    assert!(chat.rows(cx).is_empty());
    with_window(cx, window, &chat.view, |view, _, cx| {
        view.set_model("haiku", cx);
    });
    press(cx, window, "escape");
    let heard = |word: &str| {
        let lines = fake::received(&dir.path().join("agent"));
        lines.iter().position(|line| line.contains(word))
    };
    until(cx, window, &chat.view, "the stop", |_, _| {
        heard("interrupt").is_some()
    });
    assert!(heard("haiku").expect("the model") < heard("interrupt").expect("the stop"));
}
