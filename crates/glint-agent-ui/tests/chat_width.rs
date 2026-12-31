//! The most a chat takes of a wide panel (`glint.agent.maxWidth`): what is said and the message
//! field stand in one column in the middle of it, as in the Claude app. A panel that is no wider
//! than the column looks as it does with no limit.

use crate::common;

use common::frame;
use glint_agent::history::SessionSummary;
use glint_agent::thread::EntryKind;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::width::set_max_width;
use glint_tools::test_support::TempDir;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, point, px, size,
};
use serde_json::json;

/// From a side of the panel, or of the column with its insets, to what is said.
const INSET: f32 = 14.;

/// How much further out than what is said the message field and the cards over it stand, at each
/// side.
const FIELD_BEYOND: f32 = 4.;

/// A chat whose agent is not there: it shows the card that offers to install it, over the field.
const NO_AGENT: &str = "/nonexistent/claude";

/// What the agent of a chat answers where the answer is not looked at.
const REPLY: &str = "It passes.";

/// A past chat with the person's `message` and a reply to it, in a window of its own.
struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    _dir: TempDir,
}

impl Chat {
    fn of(cx: &mut TestAppContext, message: &str, reply: &str) -> Self {
        let dir = TempDir::new("chat-width").expect("a folder");
        let path = dir.path().join("wide.jsonl");
        let line = |role: &str, id: &str, text: &str| {
            json!({
                "type": role,
                "message": {"id": id, "role": role, "content": [{"type": "text", "text": text}]},
                "uuid": id,
                "sessionId": "wide",
            })
        };
        let said = [line("user", "u1", message), line("assistant", "a1", reply)];
        std::fs::write(&path, said.map(|line| format!("{line}\n")).concat()).expect("transcript");
        let summary = SessionSummary {
            id: "wide".into(),
            title: String::new(),
            modified: std::time::SystemTime::now(),
            path,
            agent: glint_agent::Agent::Claude,
            folder: dir.path().to_path_buf(),
            branch: None,
            profile: None,
            machine: None,
        };
        common::setup(cx);
        cx.executor().allow_parking();
        let (window, view) = common::show_chat(cx, size(px(900.), px(700.)), |window, cx| {
            cx.new(|cx| AgentView::new(None, NO_AGENT, window, cx))
        });
        cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
        // The agent is looked for on a thread of its own. The card takes from the conversation's
        // height, so one that comes later moves what a test has measured.
        common::until(cx, window, &view, "the card over the field", |view, _| {
            view.offers_install()
        });
        let chat = Self {
            window,
            view,
            _dir: dir,
        };
        chat.settle(cx);
        chat
    }

    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            frame(cx, self.window);
        }
    }

    /// Makes the panel `panel` wide, with the setting at `most`.
    fn at(&self, cx: &mut TestAppContext, panel: f32, most: f32) {
        VisualTestContext::from_window(self.window, cx).simulate_resize(size(px(panel), px(700.)));
        cx.update(|cx| set_max_width(most, cx));
        self.settle(cx);
    }

    /// The id of the chat's entry of `kind`.
    fn entry(&self, cx: &mut TestAppContext, kind: fn(&EntryKind) -> bool) -> u64 {
        cx.read(|cx| {
            let entries = self.view.read(cx).session().thread().entries();
            let entry = entries.iter().find(|entry| kind(&entry.kind));
            entry.expect("the entry is in the thread").id.0
        })
    }

    fn bounds(&self, cx: &mut TestAppContext, selector: String) -> Bounds<Pixels> {
        let drawn =
            VisualTestContext::from_window(self.window, cx).debug_bounds(selector.clone().leak());
        drawn.unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    /// The left and the right edge of what `selector` names.
    fn edges(&self, cx: &mut TestAppContext, selector: String) -> (f32, f32) {
        let bounds = self.bounds(cx, selector);
        (bounds.left().into(), bounds.right().into())
    }
}

/// What is said, the field and the card over it stand in the middle of a panel wider than the
/// setting, the field's distance to the column that of a narrow panel. In a panel with no room to
/// spare, and with no limit, they go from side to side. The setting reaches the open chat.
#[gpui_kit::test]
fn a_wide_panel_leaves_the_rest_empty(cx: &mut TestAppContext) {
    let chat = Chat::of(cx, "Does it pass?", REPLY);
    let message = chat.entry(cx, |kind| matches!(kind, EntryKind::User { .. }));
    let reply = chat.entry(cx, |kind| matches!(kind, EntryKind::Text { .. }));
    // What the field's row has inside the field, at each side: the same at every width.
    chat.at(cx, 600., 0.);
    let (row, _) = chat.edges(cx, "agent-composer-row".into());
    let row_inset = row - (INSET - FIELD_BEYOND);
    let bubble_inset = {
        let (_, text) = chat.edges(cx, format!("agent-message-text-{message}"));
        600. - INSET - text
    };

    for (panel, most, said) in [
        (1600., 720., 720.),
        (1600., 500., 500.),
        // As wide as the panel: it was so before there was a limit.
        (1600., 0., 1600. - 2. * INSET),
        // Another limit in a chat that nothing but the setting draws again.
        (1600., 720., 720.),
        // Too narrow to read in: the least there is.
        (1600., 10., 320.),
        // The column and its insets fit exactly, and do not.
        (748., 720., 720.),
        (747., 720., 719.),
        (460., 720., 460. - 2. * INSET),
    ] {
        chat.at(cx, panel, most);
        let case = format!("{most} px at most in a {panel} px panel");
        let (left, right) = ((panel - said) / 2., (panel + said) / 2.);
        let reply = chat.edges(cx, format!("agent-reply-{reply}"));
        assert_eq!(reply, (left, right), "the reply, {case}");
        let (_, text) = chat.edges(cx, format!("agent-message-text-{message}"));
        assert_eq!(text, right - bubble_inset, "the bubble, {case}");
        let out = (left - FIELD_BEYOND, right + FIELD_BEYOND);
        let card = chat.edges(cx, "agent-install".into());
        assert_eq!(card, out, "the card over the field, {case}");
        let row = chat.edges(cx, "agent-composer-row".into());
        let inside = (out.0 + row_inset, out.1 - row_inset);
        assert_eq!(row, inside, "the field's row, {case}");
    }
}

/// A message is long by the lines it has in the column: the panel around it changes nothing, and
/// another setting folds it anew.
#[gpui_kit::test]
fn a_message_folds_as_the_column_wraps_it(cx: &mut TestAppContext) {
    let paragraph = "the runner failed to fetch the cache and retried ".repeat(6);
    let chat = Chat::of(cx, &[paragraph.trim_end(); 8].join("\n"), REPLY);
    let message = chat.entry(cx, |kind| matches!(kind, EntryKind::User { .. }));
    let more = format!("agent-message-more-{message}").leak();
    let drawn = |cx: &mut TestAppContext, panel: f32, most: f32| {
        chat.at(cx, panel, most);
        let folds = VisualTestContext::from_window(chat.window, cx).debug_bounds(more);
        let text = chat.bounds(cx, format!("agent-message-text-{message}"));
        (folds.is_some(), text.size)
    };
    let narrow = drawn(cx, 748., 720.);
    assert!(narrow.0, "four lines or more a paragraph");
    assert_eq!(drawn(cx, 2800., 720.), narrow, "a wide panel around it");
    let (folds, whole) = drawn(cx, 2800., 0.);
    assert!(!folds, "one line a paragraph");
    assert!(whole.width > narrow.1.width);
    assert_eq!(drawn(cx, 2800., 720.), narrow, "and back");
}

/// The wheel scrolls the conversation over all of a wide panel: over the column, over the empty
/// ground beside it, and over that beside the message field, which looks the same. Over the field
/// it does not, as in a narrow panel.
#[gpui_kit::test]
fn the_wheel_scrolls_over_the_empty_ground_too(cx: &mut TestAppContext) {
    let chat = Chat::of(cx, "Does it pass?", &["It passes."; 80].join("\n\n"));
    let reply = chat.entry(cx, |kind| matches!(kind, EntryKind::Text { .. }));
    let panel = 1600.;
    chat.at(cx, panel, 720.);
    let conversation = chat.bounds(cx, "agent-conversation".into());
    let field = chat.bounds(cx, "agent-composer-row".into());
    let top =
        |cx: &mut TestAppContext| f32::from(chat.bounds(cx, format!("agent-reply-{reply}")).top());
    // How far a wheel at `at` that turns by `by` moves what is said.
    let wheel = |cx: &mut TestAppContext, at, by: f32| {
        let before = top(cx);
        VisualTestContext::from_window(chat.window, cx).simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        });
        chat.settle(cx);
        top(cx) - before
    };
    let (beside, over) = (conversation.center().y, field.center().y);
    let edge = (panel - 720.) / 2. - FIELD_BEYOND;
    for (at, scrolls, place) in [
        (conversation.center(), true, "the column"),
        (point(px(60.), beside), true, "left of the column"),
        (point(px(panel - 60.), beside), true, "right of the column"),
        (point(px(60.), over), true, "left of the field"),
        (point(px(panel - 60.), over), true, "right of the field"),
        (point(px(edge - 1.), over), true, "right before the field"),
        (point(px(edge + 1.), over), false, "the field's edge"),
        (field.center(), false, "the field"),
    ] {
        let by = if scrolls { 40. } else { 0. };
        assert_eq!(wheel(cx, at, 40.), by, "up over {place}");
        assert_eq!(wheel(cx, at, -40.), -by, "down over {place}");
    }
    // No further than the end, where the chat follows what comes again.
    let left_of_the_field = point(px(60.), over);
    wheel(cx, left_of_the_field, 40.);
    let end = top(cx) - 40.;
    wheel(cx, left_of_the_field, -4000.);
    assert_eq!(top(cx), end);
    assert!(!cx.read(|cx| chat.view.read(cx).is_scrolled_up(chat.window, cx)));
    // With no limit the field is as wide as the panel.
    chat.at(cx, panel, 0.);
    assert_eq!(
        wheel(cx, left_of_the_field, 40.),
        0.,
        "over the field with no limit"
    );
}
