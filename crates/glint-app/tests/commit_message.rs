//! The agent writes the commit message, in the workspace: the Git tool's sparkle, whom it offers
//! and why not, Undo, Stop, a failure's toast, Cursor or a command of the person's own writing it,
//! and the same sparkle in a worktree chat's Merge and Pull Request cards.
//!
//! The agents are the stand-in programs of `glint_agent::fake` (shell scripts), so these tests
//! run on macOS and Linux.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::path::PathBuf;
use std::time::Duration;

use glint_agent::Agent;
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{AgentView, Place};
use glint_app::workspace::Workspace;
use glint_base::tools::ToolId;
use glint_git_ui::git::GitTool;
use glint_git_ui::git::write_message::{Author, Offer, SIGN_IN_COMMAND};
use glint_tabs::items::tools::{AgentItem, GitItem};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::common::{self, Project, keys, notification, run, typed, until};

const PARSER: &str = "src/parser.rs";
/// What the tests change it to, and how a diff shows that.
const TABS: &str = "pub fn parse() { tabs() }\n";
const TABS_ADDED: &str = "+pub fn parse() { tabs() }";

/// A repository with one commit, "Parser: first version".
fn repository() -> Project {
    let project = Project::new(&[(PARSER, "pub fn parse() {}\n")]);
    project.git(&["init", "-q", "-b", "main"]);
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "Parser: first version"]);
    project
}

/// The Git tool in front of a window on `project`, a folder the person trusts.
fn git_tool<'a>(
    project: &Project,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workspace>,
    Entity<GitTool>,
    &'a mut VisualTestContext,
) {
    cx.executor().allow_parking();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    common::trust(&workspace, cx);
    let tool = show_git(&workspace, cx);
    (workspace, tool, cx)
}

fn show_git(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<GitTool> {
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_tool(ToolId::Git, window, cx)));
    let tool = cx.update(|_, cx| {
        let tabs = workspace.read(cx).items_of::<GitItem>(cx);
        tabs[0].read(cx).tool().clone()
    });
    until(cx, "the status", |cx| {
        cx.update(|_, cx| tool.read(cx).snapshot().is_some() && !tool.read(cx).is_busy())
    });
    tool
}

/// The folder of the stand-in program `name`.
fn home(name: &str) -> PathBuf {
    common::isolate().join(name)
}

/// What Claude Code prints, asked for one answer.
fn result(text: &str, is_error: bool) -> Step {
    let line = json!({
        "type": "result", "subtype": "success", "is_error": is_error, "result": text
    });
    Step::Say(line.to_string())
}

/// A stand-in Claude Code (or Codex, where it is only looked for) that answers `reply`.
fn answers(name: &str, reply: &str) -> PathBuf {
    fake::write(&home(name), &[Step::ReadAll, result(reply, false)]).expect("the stand-in")
}

/// The settings with these keys. An agent they name no program for is not installed, whatever
/// this machine has.
fn settings(keys: Value, cx: &mut VisualTestContext) {
    let missing = home("none").join("agent");
    let mut all = json!({
        "glint.agent.claudePath": missing,
        "glint.agent.codexPath": missing,
        "glint.agent.cursorPath": missing,
    });
    let given = keys.as_object().expect("an object").clone();
    all.as_object_mut().expect("an object").extend(given);
    common::settings(&all.to_string(), cx);
}

/// What the sparkle says: who writes, or why nobody does.
fn offer(tool: &Entity<GitTool>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| match tool.read(cx).message_offer(cx) {
        Offer::Hidden => "no sparkle".into(),
        Offer::Dimmed(why) => why.text(cx).to_string(),
        Offer::Ready(author) => format!("{} writes", author.name()),
    })
}

fn until_offered(what: &str, tool: &Entity<GitTool>, cx: &mut VisualTestContext) {
    until(cx, what, |cx| offer(tool, cx) == what);
}

fn message(tool: &Entity<GitTool>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| tool.read(cx).message(cx))
}

fn is_writing(tool: &Entity<GitTool>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| tool.read(cx).is_writing_message())
}

/// Puts `text` and the keyboard into the message field.
fn draft(text: &str, tool: &Entity<GitTool>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        tool.update(cx, |tool, cx| {
            tool.set_message(text, window, cx);
            tool.focus_message(window, cx);
        })
    });
    cx.run_until_parked();
}

/// Clicks the sparkle, or the Stop that stands in its place while a message is written.
fn sparkle(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.click("git-write-message", cx));
    cx.run_until_parked();
}

/// Clicks the sparkle and waits until the message is written, or is not.
fn write(tool: &Entity<GitTool>, cx: &mut VisualTestContext) {
    sparkle(cx);
    until(cx, "an answer", |cx| !is_writing(tool, cx));
}

/// The agent of the chat used last writes, else the first one installed, unless a setting names
/// another. With nobody to write, or nothing to write about, the sparkle says why.
#[gpui_kit::test]
fn the_sparkle_says_who_writes_or_why_it_cannot(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = repository();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let tool = show_git(&workspace, cx);
    let (claude, codex) = (answers("claude", "x"), answers("codex", "x"));
    let both = |agent: &str| {
        json!({
            "glint.agent.claudePath": claude,
            "glint.agent.codexPath": codex,
            "glint.git.messageAgent": agent,
        })
    };
    settings(both("auto"), cx);
    assert_eq!(offer(&tool, cx), "No changes to describe");

    // No program runs in a folder the person has not trusted.
    project.write(PARSER, TABS);
    cx.update(|_, cx| tool.update(cx, |tool, cx| tool.refresh(cx)));
    until_offered("Trust this folder first", &tool, cx);
    sparkle(cx);
    assert!(!is_writing(&tool, cx));
    common::trust(&workspace, cx);
    until_offered("Claude Code writes", &tool, cx);

    run("workbench.action.chat.open", &workspace, cx);
    let chat = chat(&workspace, cx);
    cx.update(|window, cx| {
        chat.update(cx, |chat, cx| {
            chat.set_agent(Agent::Codex, window, cx);
            chat.send("hello", cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(offer(&tool, cx), "Codex writes");
    settings(both("claude"), cx);
    assert_eq!(offer(&tool, cx), "Claude Code writes");

    for (agent, why) in [
        (
            "auto",
            "Install Claude Code, Codex or Cursor to write messages",
        ),
        ("codex", "Install Codex to write messages"),
        ("command", "Set glint.git.messageCommand first"),
        ("acme", "Add acme to your agents first"),
        ("off", "no sparkle"),
    ] {
        settings(json!({ "glint.git.messageAgent": agent }), cx);
        until_offered(why, &tool, cx);
    }
    common::frame(cx);
    let drawn = cx.update(|window, _| window.try_find("git-write-message").is_some());
    assert!(!drawn);
    run("glint.git.generateCommitMessage", &workspace, cx);
    assert!(!is_writing(&tool, cx));
}

/// With nothing staged every change is described, new files too; with something staged that alone,
/// in the project's own style. The message takes the draft's place, with the caret at its end, and
/// Undo brings the draft back.
#[gpui_kit::test]
fn the_message_fills_the_field_and_undo_brings_the_old_one_back(cx: &mut TestAppContext) {
    let project = repository();
    project.write(PARSER, TABS);
    project.write("src/lexer.rs", "pub fn lex() {}\n");
    let (_, tool, cx) = git_tool(&project, cx);
    let claude = answers("claude", "Parser and lexer");
    settings(json!({ "glint.agent.claudePath": claude }), cx);
    until_offered("Claude Code writes", &tool, cx);
    write(&tool, cx);
    assert_eq!(message(&tool, cx), "Parser and lexer");
    let asked = fake::received(&home("claude")).join("\n");
    assert!(asked.contains(TABS_ADDED), "{asked}");
    assert!(asked.contains("+pub fn lex() {}"), "{asked}");

    project.git(&["add", PARSER]);
    let said = "Parser: read tabs\n\nTabs were read as spaces.";
    let claude = answers("claude", &format!("```\n{said}\n```"));
    let style = "Subjects are `Area: what changed`";
    settings(
        json!({ "glint.agent.claudePath": claude, "glint.git.messageInstructions": style }),
        cx,
    );
    draft("my draft", &tool, cx);
    keys("alt-cmd-g", cx);
    until(cx, "an answer", |cx| !is_writing(&tool, cx));
    assert_eq!(message(&tool, cx), said);
    let caret = cx.update(|_, cx| tool.read(cx).message_field().read(cx).cursor());
    assert_eq!(caret, said.len());
    // Asked the way Claude Code takes one question, with the style, the last subjects and
    // what is staged.
    let args = fake::args(&home("claude"));
    assert!(
        args.starts_with("-p\n--output-format\njson\n--model\nhaiku\n"),
        "{args}"
    );
    let asked = fake::received(&home("claude")).join("\n");
    for part in [style, "- Parser: first version", TABS_ADDED] {
        assert!(asked.contains(part), "{part} is not in {asked}");
    }
    assert!(!asked.contains("pub fn lex()"), "{asked}");

    let macos = cfg!(target_os = "macos");
    keys(if macos { "cmd-z" } else { "ctrl-z" }, cx);
    assert_eq!(message(&tool, cx), "my draft");
}

/// Typing, Esc or a click on Stop ends the writing. The person's text stays, and what the program
/// says later is not heard.
#[gpui_kit::test]
fn typing_stops_it(cx: &mut TestAppContext) {
    let project = repository();
    project.write(PARSER, TABS);
    let (_, tool, cx) = git_tool(&project, cx);
    let slow = [
        Step::ReadAll,
        Step::Wait("answer".into()),
        result("too late", false),
    ];
    let claude = fake::write(&home("claude"), &slow).expect("the stand-in");
    settings(json!({ "glint.agent.claudePath": claude }), cx);
    until_offered("Claude Code writes", &tool, cx);
    draft("draft", &tool, cx);

    sparkle(cx);
    until(cx, "the question is read", |_| {
        !fake::received(&home("claude")).is_empty()
    });
    assert!(is_writing(&tool, cx));
    cx.update(|window, cx| tool.update(cx, |tool, cx| tool.focus_message(window, cx)));
    typed("x", cx);
    assert!(!is_writing(&tool, cx));

    sparkle(cx);
    assert!(is_writing(&tool, cx));
    cx.update(|window, cx| tool.update(cx, |tool, cx| tool.focus_message(window, cx)));
    keys("escape", cx);
    assert!(!is_writing(&tool, cx));

    sparkle(cx);
    assert!(is_writing(&tool, cx));
    sparkle(cx);
    assert!(!is_writing(&tool, cx));

    fake::open_gate(&home("claude"), "answer").expect("the gate");
    common::settle(cx);
    assert_eq!(message(&tool, cx), "xdraft");
}

/// A stand-in Cursor that answers a throwaway chat with `reply`: the host's requests are
/// `initialize` (1), `session/new` (2) and `session/prompt` (3).
fn cursor(reply: &str) -> PathBuf {
    let answer = |id: u32, result: Value| {
        Step::Say(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
    };
    let asks = |method: &str| Step::ReadFor(format!("\"method\":\"{method}\""));
    let started = serde_json::from_str(fake::acp::INITIALIZED).expect("JSON");
    let chunk = json!({
        "jsonrpc": "2.0", "method": "session/update",
        "params": { "sessionId": "s1", "update": {
            "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": reply }
        }}
    });
    let steps = [
        asks("initialize"),
        answer(1, started),
        asks("session/new"),
        answer(2, json!({ "sessionId": "s1" })),
        asks("session/prompt"),
        Step::Say(chunk.to_string()),
        answer(3, json!({ "stopReason": "end_turn" })),
        Step::Wait("never".into()),
    ];
    fake::write(&home("cursor"), &steps).expect("the stand-in")
}

/// Cursor and a command of the person's own are asked their own ways. A failure leaves the field
/// alone and says why, with Sign In when that is what is missing.
#[gpui_kit::test]
fn each_author_writes_and_a_failure_keeps_the_field(cx: &mut TestAppContext) {
    let project = repository();
    project.write(PARSER, TABS);
    let (workspace, tool, cx) = git_tool(&project, cx);

    // The only agent here is Cursor.
    let program = cursor("by Cursor");
    settings(json!({ "glint.agent.cursorPath": program }), cx);
    until_offered("Cursor writes", &tool, cx);
    write(&tool, cx);
    assert_eq!(message(&tool, cx), "by Cursor");
    assert_eq!(fake::args(&home("cursor")), "acp\n");
    let asked = fake::received(&home("cursor")).join("\n");
    assert!(asked.contains("pub fn parse() { tabs() }"), "{asked}");

    // A command comes before the agents, Claude Code here.
    let failed = result("Invalid API key · Please run /login", true);
    let claude = fake::write(&home("claude"), &[Step::ReadAll, failed]).expect("the stand-in");
    let prompt = home("prompt.txt");
    let line = format!("cat > '{}'; printf 'by a command\\n'", prompt.display());
    let command =
        |line: &str| json!({ "glint.agent.claudePath": claude, "glint.git.messageCommand": line });
    settings(command(&line), cx);
    until_offered("`cat` writes", &tool, cx);
    write(&tool, cx);
    assert_eq!(message(&tool, cx), "by a command");
    let asked = std::fs::read_to_string(&prompt).expect("the prompt on stdin");
    assert!(asked.contains(TABS_ADDED), "{asked}");

    settings(
        command("cat >/dev/null; echo 'model not found' >&2; exit 2"),
        cx,
    );
    write(&tool, cx);
    let toast = "`cat` could not write the message: model not found";
    let toast = notification(toast, &workspace, cx);
    assert!(toast.action.is_none() && toast.secondary.is_none());

    settings(json!({ "glint.agent.claudePath": claude }), cx);
    until_offered("Claude Code writes", &tool, cx);
    write(&tool, cx);
    let toast = "Claude Code could not write the message: not signed in";
    let button = notification(toast, &workspace, cx)
        .action
        .expect("a button");
    assert_eq!(button.label, "Sign In");
    assert_eq!(
        (button.command.as_ref(), button.argument.as_deref()),
        (SIGN_IN_COMMAND, Some("claude"))
    );
    assert_eq!(message(&tool, cx), "by a command");
}

/// The first chat.
fn chat(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<AgentView> {
    cx.update(|_, cx| {
        let tabs = workspace.read(cx).items_of::<AgentItem>(cx);
        tabs[0].read(cx).tool().clone()
    })
}

/// Waits until `done`, and lets the test's clock go on meanwhile: a chat shows what its agent
/// says a frame later.
fn until_chat(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    until(cx, what, |cx| {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        done(cx)
    });
}

/// The commit message of the Merge card and of the Pull Request card has the sparkle too, for what
/// the chat changed in its worktree.
#[gpui_kit::test]
fn the_worktree_cards_have_it(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = repository();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    common::trust(&workspace, cx);
    let claude = answers("claude", "Parser: read tabs\n\nTabs were spaces.");
    settings(json!({ "glint.agent.claudePath": claude }), cx);
    run("workbench.action.chat.open", &workspace, cx);
    let chat = chat(&workspace, cx);
    let steps = [
        Step::Read,
        fake::initialized(),
        fake::session_started("s1"),
        Step::Read,
        Step::Write {
            path: PARSER.into(),
            text: TABS.trim_end().into(),
        },
        result("", false),
        // The Pull Request card asks the chat for a title and a description.
        Step::Read,
        result("", false),
    ];
    let agent = fake::write(&home("chat"), &steps).expect("the stand-in");
    cx.update(|window, cx| {
        chat.update(cx, |chat, cx| {
            chat.start_in(Place::Worktree, cx);
            chat.set_program(&agent.display().to_string(), window, cx);
            chat.send("Read tabs", cx);
        })
    });
    until_chat(cx, "a change in the worktree", |cx| {
        cx.update(|_, cx| {
            let chat = chat.read(cx);
            !chat.session().thread().is_running() && chat.changes_bar().is_some()
        })
    });
    assert_eq!(project.read(PARSER), "pub fn parse() {}\n");

    let write_message = |cx: &mut VisualTestContext| {
        let sparkle = "agent-worktree-write-message";
        until_chat(cx, "the card's sparkle", |cx| {
            let drawn = cx.update(|window, _| window.try_find(sparkle).is_some());
            let offer = cx.update(|_, cx| chat.read(cx).card_message_offer(cx));
            drawn && offer == Offer::Ready(Author::Agent(Agent::Claude))
        });
        cx.update(|window, cx| window.click(sparkle, cx));
        until_chat(cx, "an answer", |cx| {
            cx.update(|_, cx| !chat.read(cx).is_writing_card_message())
        });
    };
    common::frame(cx);
    cx.update(|window, cx| window.click("agent-worktree-merge", cx));
    write_message(cx);
    let card = cx.update(|_, cx| chat.read(cx).worktree_card(cx).expect("the card"));
    let message = "Commit message: Parser: read tabs".to_owned();
    assert!(card.lines.contains(&message), "{:?}", card.lines);
    let asked = fake::received(&home("claude")).join("\n");
    assert!(asked.contains(TABS_ADDED), "{asked}");

    answers("claude", "Parser: tabs in the card");
    cx.update(|window, cx| chat.update(cx, |chat, cx| chat.open_pull_request(window, cx)));
    write_message(cx);
    let fields = cx.update(|_, cx| chat.read(cx).pull_request_fields(cx).expect("the card"));
    assert_eq!(fields.message.as_deref(), Some("Parser: tabs in the card"));
}
