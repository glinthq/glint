//! A chat in a folder that the person has not trusted runs none of the folder's own code. Claude
//! Code is told to load only the person's own settings there: not the folder's hooks, `env`,
//! `apiKeyHelper` or MCP servers. An ACP agent has no such switch, so it does not start.
//!
//! Each test takes the app's own rule of trust, which holds for the whole of its process.

#![cfg(unix)]

use glint_agent::fake::{self, acp};
use glint_base::persistence::is_trusted;
use glint_base::project::use_agent_trust;
use gpui_kit::TestAppContext;
use serde_json::{Value, json};

use crate::app::{App, agent, replies};
use crate::common::Project;

/// Settings with which a new chat is Cursor's: a stand-in that says "Hello." to each message.
fn cursor(project: &Project) -> Value {
    let hello =
        r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello."}}"#;
    let program = acp::responder(
        &agent(project, "cursor"),
        r#"{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}"#,
        &[
            ("session/new", &[], r#"{"sessionId":"s"}"#),
            ("session/prompt", &[hello], r#"{"stopReason":"end_turn"}"#),
        ],
    );
    let program = program.expect("the stand-in");
    json!({ "glint.agent.cursorPath": program, "glint.agent.defaultAgent": "cursor" })
}

/// Once the folder is trusted, the chat's next message starts a new Claude Code, which loads the
/// folder's own settings.
#[gpui_kit::test]
fn trusting_the_folder_gives_the_chat_the_folders_own_settings(cx: &mut TestAppContext) {
    use_agent_trust();
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("claude", &[replies("Done.")]);
    // Whose settings the program was told to load when it was started last. Without a word it loads
    // the folder's too.
    let sources = || {
        let args = fake::args(&agent(&project, "claude"));
        assert!(!args.is_empty());
        let mut args = args.lines().skip_while(|arg| *arg != "--setting-sources");
        args.nth(1).map(str::to_owned)
    };
    app.say("First", &chat);
    assert_eq!(sources().as_deref(), Some("user"));
    app.act(|ws, _, cx| ws.trust_workspace(cx));
    app.say("Second", &chat);
    assert_eq!(sources(), None);
}

/// The card of a new chat with Cursor says why nothing starts, and a message waits. The card's Trust
/// Folder trusts the folder as the notice of a restricted window does, and the message goes at once.
#[gpui_kit::test]
fn an_acp_agent_starts_once_the_cards_trust_folder_is_clicked(cx: &mut TestAppContext) {
    use_agent_trust();
    let project = Project::new(&[]);
    let settings = cursor(&project);
    let mut app = App::open(&project, settings, cx);
    let chat = app.blank_chat();
    let asks = |app: &mut App| app.with(&chat, |chat, _, _| chat.trust_card().is_some());
    app.until("the card", asks);
    app.with(&chat, |chat, _, cx| chat.send("Fix the parser", cx));
    app.shows(Some("Fix the parser".to_owned()), |app| {
        app.with(&chat, |chat, _, _| {
            chat.waiting_message().map(str::to_owned)
        })
    });
    assert_eq!(fake::received(&agent(&project, "cursor")), [""; 0]);
    assert!(!is_trusted(project.root()));

    app.click_drawn("agent-ready-button-Trust Folder");
    app.shows(vec!["Hello.".to_owned()], |app| app.answers(&chat));
    assert!(is_trusted(project.root()));
    assert!(!asks(&mut app));
}

/// A window with no folder runs its chats in the home folder, which is the person's own: an ACP
/// agent starts there.
#[gpui_kit::test]
fn an_acp_agent_starts_in_a_window_with_no_folder(cx: &mut TestAppContext) {
    use_agent_trust();
    let project = Project::new(&[]);
    let settings = cursor(&project);
    let mut app = App::open(&project, settings, cx).window(None);
    let chat = app.blank_chat();
    app.with(&chat, |chat, _, cx| chat.send("Hi", cx));
    app.shows(vec!["Hello.".to_owned()], |app| app.answers(&chat));
    assert!(app.with(&chat, |chat, _, _| chat.trust_card().is_none()));
}
