//! Chats an agent starts, in the app: an agent's call through the program Glint gives it
//! (`chats_helper.rs`), a started chat in no tab, and what of it notifies. The tools themselves are
//! tested in glint-tools and the server in glint-agent.
#![cfg(unix)]

use glint_agent::children::tools::{self, Call};
use glint_agent::fake::{self, Step};
use glint_agent::mcp::Origin;
use glint_agent_ui::agent::children;
use glint_tabs::chats::RowActionKind;
use gpui_kit::TestAppContext;
use serde_json::{Value, json};

use crate::app::{App, agent, asks, replies, told};
use crate::chats_helper::Helper;
use crate::common::Project;

/// A turn that says `text` once the test opens the gate `ends`.
fn held(text: &str) -> Vec<Step> {
    let mut turn = vec![Step::Wait("ends".into())];
    turn.extend(replies(text));
    turn
}

/// A turn that ends when the person stops it.
fn stopped() -> Vec<Step> {
    let result = json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
    vec![
        Step::ReadFor(r#""subtype":"interrupt""#.into()),
        Step::Say(result.to_string()),
    ]
}

fn text(answer: &Value) -> &str {
    let text = answer["result"]["content"][0]["text"].as_str();
    text.unwrap_or_else(|| panic!("{answer}"))
}

/// An agent's call through the real helper starts a chat with no tab, which its row opens. The end
/// of its turn answers the call that waits for it.
#[gpui_kit::test]
fn an_agent_starts_a_chat_in_a_window(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    app.cx
        .update(|_, cx| children::serve(env!("CARGO_BIN_EXE_Glint").into(), cx))
        .expect("the server");
    app.new_chats_talk_to("child", &[held("Two bugs.")]);
    let parent = app.new_chat("parent", &[held("Two bugs were found.")]);
    app.with(&parent, |chat, _, cx| chat.send("Find the bugs", cx));
    let mut given = None;
    app.until("Glint's own server", |app| {
        given = parent.read_with(app.cx, |chat, _| {
            let servers = &chat.session().mcp().servers;
            servers
                .iter()
                .find(|it| it.origin == Origin::Glint)
                .cloned()
        });
        given.is_some()
    });
    let mut helper = Helper::of(&given.expect("Glint's own server"));
    helper.say(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let list = helper.hear();
    let tools = list["result"]["tools"].as_array().expect("the tools");
    let has = |name: &str| tools.iter().any(|tool| tool["name"] == name);
    assert!(has("start_chat") && has("wait_for_chats"), "{list}");

    helper.call(2, "start_chat", json!({"prompt": "Look for bugs"}));
    app.until("the started chat", |app| app.live().len() == 2);
    let answer = helper.hear();
    assert_eq!(tools::started_in(text(&answer)), Some("chat-1"), "{answer}");
    let mut live = app.live().into_iter();
    let child = live.find(|chat| *chat != parent).expect("the child");
    app.until("its turn", |app| app.runs(&child));
    let root = child.read_with(app.cx, |chat, _| chat.root().map(|root| root.to_owned()));
    assert_eq!(root.as_deref(), Some(project.root()));
    assert_eq!(app.only_chat(), parent);

    let list = app.chats_list();
    let rows = list.update(app.cx, |list, cx| list.rows(cx));
    let under = rows.iter().map(|row| (row.title.as_str(), row.under_first));
    let last: Vec<_> = under.rev().take(2).collect();
    assert_eq!(last, [("Look for bugs", true), ("Find the bugs", false)]);
    app.choose_chat("Look for bugs");
    // Among the editor's tabs. ⌘L put its parent into the right panel.
    assert_eq!(app.chats(), [child.clone(), parent.clone()]);

    helper.call(3, "wait_for_chats", json!({}));
    fake::open_gate(&agent(&project, "child"), "ends").expect("the gate");
    let mut answer = None;
    app.until("the answer", |_| {
        answer = helper.answers.try_recv().ok();
        answer.is_some()
    });
    let answer = answer.expect("the answer");
    assert!(text(&answer).contains("Two bugs."), "{answer}");
    assert!(!app.runs(&child));
    fake::open_gate(&agent(&project, "parent"), "ends").expect("the gate");
    app.until("the parent's end", |app| !app.runs(&parent));
    assert!(helper.end().success());
}

/// A started chat works on when its tab closes, and ⇧⌘T brings back the same chat. Close Chat on
/// its row ends it, which its parent learns.
#[gpui_kit::test]
fn a_child_without_a_tab(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    let parent = app.blank_chat();
    let child = app.starts_chat("Look for bugs", &[held("Done.")], &parent);
    app.choose_chat("Look for bugs");
    for _ in 0..2 {
        assert!(app.in_sight(&child));
        let tab = app.tab(&child);
        app.act(|ws, window, cx| ws.close_item(tab, window, cx));
        assert_eq!(app.only_chat(), parent);
        assert!(app.runs(&child) && app.live().contains(&child));
        app.act(|ws, window, cx| ws.reopen_closed_item(window, cx));
    }
    let tab = app.tab(&child);
    app.act(|ws, window, cx| ws.close_item(tab, window, cx));

    let ended = child.downgrade();
    drop(child);
    app.choose_in_row_menu(RowActionKind::Close, "Look for bugs");
    assert!(ended.upgrade().is_none(), "the closed chat lives on");
    let listed = app.calls(Call::List, &parent).expect("the list");
    assert!(listed.contains("stopped by the person; closed"), "{listed}");
}

/// A started chat that needs the person is news. Its end is none while its parent goes on from it,
/// at rest after a turn that ended well or at work. It is once the parent was stopped or is closed.
#[gpui_kit::test]
fn what_notifies(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    let parents = [
        replies("Hi."),
        stopped(),
        replies("Fine."),
        replies("I see."),
    ];
    let parent = app.new_chat("parent", &parents);
    app.say("Hello", &parent);
    let mut turns = vec![replies("Done."); 4];
    turns.insert(1, asks());
    let child = app.starts_chat("Look for bugs", &turns, &parent);
    // The parent's own ends are news too.
    let news = |app: &mut App| -> Vec<String> {
        let posted = app.posted().into_iter();
        let of_child = posted.filter(|(_, chat)| chat == "Look for bugs");
        of_child.map(|(title, _)| title).collect()
    };
    app.until("the parent, woken", |app| {
        app.runs(&parent) && told(app.project, "parent").len() == 2
    });
    assert_eq!(app.turns(&child), 1);
    assert_eq!(news(&mut app), Vec::<String>::new());

    app.with(&child, |chat, _, cx| chat.send("Run the tests", cx));
    app.until("the question", |app| app.waits(&child));
    let mut told_of = vec!["Claude Code needs you"];
    assert_eq!(news(&mut app), told_of);
    app.allow(&child);
    app.until("the end", |app| app.turns(&child) == 2);
    assert_eq!(news(&mut app), told_of);

    app.with(&parent, |chat, _, cx| chat.stop(cx));
    app.until("the parent's stop", |app| !app.runs(&parent));
    app.say("Go on", &child);
    told_of.push("Claude Code finished");
    assert_eq!(news(&mut app), told_of);

    // It goes on, so the child's end is no news again, until it is closed.
    app.say("Go on too", &parent);
    app.until("the parent, told of the ends", |app| {
        told(app.project, "parent").len() == parents.len() && !app.runs(&parent)
    });
    app.close(parent);
    app.say("Once more", &child);
    told_of.push("Claude Code finished");
    assert_eq!(news(&mut app), told_of);
}
