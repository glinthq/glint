//! Writing while the agent works: what is sent then waits over the field or joins the running turn.
//! The agents are stand-in CLIs (`glint_agent::fake`), whose turns are held open at a gate.
#![cfg(unix)]

use glint_agent::fake::{self, Step};
use glint_agent::{Agent, EntryKind};
use gpui_kit::{Pixels, TestAppContext};
use serde_json::{Value, json};

use crate::app::{App, Chat, agent, asks, replies, told};
use crate::common::{self, Project};

/// How Claude Code ends a turn that was stopped.
const STOPPED: &str =
    r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5}"#;

/// A turn that ends once the test lets it.
fn held() -> Vec<Step> {
    vec![Step::Wait("end".into())]
}

fn let_end(name: &str, project: &Project) {
    fake::open_gate(&agent(project, name), "end").expect("the gate");
}

impl App<'_> {
    /// Types `text` into the field of `chat`, and presses `key`.
    pub fn enters(&mut self, text: &str, key: &str, chat: &Chat) {
        self.with(chat, |chat, window, cx| chat.focus_prompt(window, cx));
        common::typed(text, self.cx);
        common::keys(key, self.cx);
        common::frame(self.cx);
    }

    /// What the field of `chat` holds.
    fn written(&mut self, chat: &Chat) -> String {
        chat.read_with(self.cx, |chat, cx| chat.draft(cx))
    }

    /// The messages that wait for the end of the turn.
    fn queued(&mut self, chat: &Chat) -> Vec<String> {
        chat.read_with(self.cx, |chat, _| {
            let queued = chat.queued().iter();
            queued.map(|message| message.text.clone()).collect()
        })
    }

    /// The numbers of the messages drawn over the field, from top to bottom.
    fn queued_rows(&mut self) -> Vec<u32> {
        common::frame(self.cx);
        let field = self.cx.debug_bounds("agent-composer-row");
        let field = field.expect("the field").top();
        let mut rows: Vec<(Pixels, u32)> = Vec::new();
        for id in 1..=9 {
            if let Some(row) = self.cx.debug_bounds(format!("agent-queued-{id}").leak()) {
                assert!(row.bottom() <= field, "over the field");
                rows.push((row.top(), id));
            }
        }
        rows.sort();
        rows.into_iter().map(|(_, id)| id).collect()
    }

    /// The person's messages in `chat` that are drawn as steered into a running turn.
    fn steered(&mut self, chat: &Chat) -> Vec<String> {
        let mut said = chat.read_with(self.cx, |chat, _| {
            let entries = chat.session().thread().entries().iter();
            let said = entries.filter_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } => Some((entry.id, text.clone())),
                _ => None,
            });
            said.collect::<Vec<_>>()
        });
        said.retain(|(id, _)| {
            let mark = format!("agent-steered-{}", id.0).leak();
            self.cx.debug_bounds(mark).is_some()
        });
        said.into_iter().map(|(_, text)| text).collect()
    }

    /// What the line under the field of `chat` says of the keys.
    fn hint(&mut self, chat: &Chat) -> Option<String> {
        common::frame(self.cx);
        let hint = chat.read_with(self.cx, |chat, cx| chat.hint_text(cx));
        let drawn = self.cx.debug_bounds("agent-queue-hint").is_some();
        assert_eq!(drawn, hint.is_some(), "{hint:?}");
        hint
    }
}

/// While a turn runs Enter queues and ⌘Enter steers, and with `glint.agent.followUp` `steer` the
/// other way round. A steered message joins the turn: it stands in the chat at once, with its mark.
/// A queued one starts the next turn. With no turn running ⌘Enter sends, as Enter does.
#[gpui_kit::test]
fn enter_and_cmd_enter(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    for (follow_up, queues, steers) in [
        ("queue", "enter", "cmd-enter"),
        ("steer", "cmd-enter", "enter"),
    ] {
        let settings = json!({"glint.agent.followUp": follow_up});
        common::settings(&settings.to_string(), app.cx);
        let mut turn = held();
        turn.push(Step::ReadFor("Faster.".into()));
        let chat = app.new_chat(follow_up, &[turn, replies("Done.")]);
        app.enters("Go.", "cmd-enter", &chat);
        app.enters("Then test it.", queues, &chat);
        app.enters("Faster.", steers, &chat);
        assert_eq!(app.queued(&chat), ["Then test it."], "{follow_up}");
        assert_eq!(app.said(&chat), ["Go.", "Faster."], "{follow_up}");
        assert_eq!(app.steered(&chat), ["Faster."], "{follow_up}");
        let_end(follow_up, &project);
        app.until("the queue", |app| app.turns(&chat) == 2 && !app.runs(&chat));
        let said = ["Go.", "Faster.", "Then test it."];
        assert_eq!(app.said(&chat), said, "{follow_up}");
        assert_eq!(told(&project, follow_up), said, "{follow_up}");
        common::frame(app.cx);
        assert_eq!(app.steered(&chat), ["Faster."], "{follow_up}");
    }
}

/// The line under the field says what the keys do with what it holds, only while a turn runs. An
/// agent that takes no message in the middle of a turn has it say so.
#[gpui_kit::test]
fn the_hint_says_which(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("hint", &[held()]);
    common::typed("Go.", app.cx);
    assert_eq!(app.hint(&chat), None, "no turn runs");
    common::keys("enter", app.cx);
    assert!(app.runs(&chat));
    assert_eq!(app.hint(&chat), None, "the field is empty");
    common::typed("Then test it.", app.cx);
    for (follow_up, hint) in [
        ("steer", "Enter to steer · ⌘↵ to queue"),
        ("queue", "Enter to queue · ⌘↵ to steer"),
    ] {
        let settings = json!({"glint.agent.followUp": follow_up});
        common::settings(&settings.to_string(), app.cx);
        assert_eq!(app.hint(&chat).as_deref(), Some(hint));
    }
    let_end("hint", &project);
    app.until("the turn's end", |app| !app.runs(&chat));
    assert_eq!(app.hint(&chat), None, "the turn has ended");

    let cursor = app.blank_chat();
    let program = fake::write(&agent(&project, "cursor"), &[]).expect("the stand-in");
    app.with(&cursor, |chat, window, cx| {
        chat.set_cursor_program(&program.display().to_string(), window, cx);
        let mut preferences = chat.preferences();
        preferences.agent = Agent::Cursor;
        chat.set_preferences(&preferences, cx);
    });
    app.enters("Go.", "enter", &cursor);
    common::typed("Then test it.", app.cx);
    let hint = "Enter to queue · Cursor cannot take a message mid-turn";
    assert_eq!(app.hint(&cursor).as_deref(), Some(hint));
}

/// The messages that wait stand over the field, the oldest on top and three at most, with how many
/// more there are. × drops one. ✎ takes one back into the field, and so does ⌥↑ with the last;
/// Enter queues it again, at the end. After the turn they go in order, each in a turn of its own.
#[gpui_kit::test]
fn queued_rows(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let mut turns = vec![held()];
    turns.resize(5, replies("Done."));
    let chat = app.new_chat("rows", &turns);
    app.enters("Go.", "enter", &chat);
    for text in ["1", "2", "3", "4", "5"] {
        app.enters(text, "enter", &chat);
    }
    assert_eq!(app.queued(&chat), ["1", "2", "3", "4", "5"]);
    let more = |app: &mut App| app.cx.debug_bounds("agent-queue-more").is_some();
    assert_eq!((app.queued_rows(), more(&mut app)), (vec![1, 2, 3], true));

    common::click(("agent-queued-remove", 2_usize), app.cx);
    assert_eq!(app.queued(&chat), ["1", "3", "4", "5"]);
    assert_eq!((app.queued_rows(), more(&mut app)), (vec![1, 3, 4], true));
    common::click(("agent-queued-edit", 1_usize), app.cx);
    assert_eq!(app.written(&chat), "1");
    assert_eq!(app.queued(&chat), ["3", "4", "5"]);
    assert_eq!((app.queued_rows(), more(&mut app)), (vec![3, 4, 5], false));
    common::typed("b", app.cx);
    common::keys("enter", app.cx);
    assert_eq!(app.queued(&chat), ["3", "4", "5", "1b"]);
    common::keys("alt-up", app.cx);
    assert_eq!(app.written(&chat), "1b");
    assert_eq!(app.queued(&chat), ["3", "4", "5"]);
    common::typed("c", app.cx);
    common::keys("enter", app.cx);

    let_end("rows", &project);
    app.until("the queue", |app| app.turns(&chat) == 5 && !app.runs(&chat));
    assert_eq!(app.said(&chat), ["Go.", "3", "4", "5", "1bc"]);
    assert_eq!(app.queued_rows(), Vec::<u32>::new());
}

/// ↑ on a row stops the turn and sends that message, and the others wait on. ⌃Enter does the same
/// with the oldest.
#[gpui_kit::test]
fn send_now_stops_and_sends(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let stopped = vec![
        Step::ReadFor(r#""subtype":"interrupt""#.into()),
        Step::Say(STOPPED.into()),
    ];
    let done = replies("Done.");
    let turns = [stopped.clone(), stopped, done.clone(), done];
    let chat = app.new_chat("now", &turns);
    app.enters("Go.", "enter", &chat);
    for text in ["1", "2", "3"] {
        app.enters(text, "enter", &chat);
    }
    common::click(("agent-queued-now", 2_usize), app.cx);
    app.until("the second message", |app| app.said(&chat).len() == 2);
    assert_eq!(app.said(&chat), ["Go.", "2"]);
    assert_eq!((app.turns(&chat), app.runs(&chat)), (1, true));
    assert_eq!(app.queued(&chat), ["1", "3"]);

    common::keys("ctrl-enter", app.cx);
    app.until("the queue", |app| app.turns(&chat) == 4 && !app.runs(&chat));
    assert_eq!(app.said(&chat), ["Go.", "2", "1", "3"]);
}

/// While the agent asks for a permission, Enter denies it with what the field holds as the reason,
/// and the line under the field says so first.
#[gpui_kit::test]
fn a_reply_denies_the_card(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("deny", &[asks()]);
    app.enters("Go.", "enter", &chat);
    app.until("the question", |app| app.waits(&chat));
    common::typed("Without the slow ones.", app.cx);
    let hint = "Enter to deny and send this to Claude Code";
    assert_eq!(app.hint(&chat).as_deref(), Some(hint));
    common::keys("enter", app.cx);
    app.until("the turn's end", |app| !app.runs(&chat));
    let received = fake::received(&agent(&project, "deny"));
    let mut answers = received
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["type"] == "control_response");
    let answer = answers.next().expect("the answer")["response"]["response"].clone();
    assert_eq!(answer["behavior"], "deny");
    assert_eq!(answer["message"], "Without the slow ones.");
    assert_eq!(app.queued(&chat), Vec::<String>::new());
    assert_eq!(app.written(&chat), "");
}

/// A closed chat drops its queue. What the window keeps of the chat for the next start has none of
/// it, and neither has the chat that ⇧⌘T brings back.
#[gpui_kit::test]
fn closing_drops_the_queue(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("closed", &[held()]);
    app.enters("Go.", "enter", &chat);
    app.until("the turn", |app| !told(app.project, "closed").is_empty());
    app.enters("Never sent.", "enter", &chat);
    assert_eq!(app.queued(&chat), ["Never sent."]);
    let layout = app
        .workspace
        .read_with(app.cx, |ws, cx| {
            serde_json::to_string(&ws.serialize_layout(cx))
        })
        .expect("the layout");
    assert!(layout.contains("closed"), "the chat's session: {layout}");
    assert!(!layout.contains("Never sent."), "{layout}");
    let chat = app.reopen(chat);
    assert_eq!(app.queued(&chat), Vec::<String>::new());
    assert_eq!(told(&project, "closed"), ["Go."]);
}
