//! The cards a chat asks with: a sign-in and an update that a refused message waits for, a long
//! command that needs a yes, and the Claude app's next step.
//!
//! The agents are stand-in CLIs (shell scripts, so these tests run on macOS and Linux).

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::time::SystemTime;

use glint_agent::fake::{self, Step};
use glint_agent::history::SessionSummary;
use glint_agent::{Agent, EntryKind};
use glint_agent_ui::agent::{AgentEvent, AgentView};
use glint_tools::test_support::TempDir;
use gpui_kit::base::TextSelection;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, ScrollDelta,
    ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
};
use serde_json::{Value, json};

use crate::common::{press, record, settle, show_chat, until};

/// A chat with the stand-in CLI `program`, in a window of its own.
fn chat(
    cx: &mut TestAppContext,
    dir: &TempDir,
    program: &str,
) -> (AnyWindowHandle, Entity<AgentView>) {
    // The CLI talks from its own threads.
    cx.executor().allow_parking();
    let (root, program) = (dir.path().to_path_buf(), program.to_owned());
    show_chat(cx, size(px(900.), px(700.)), |window, cx| {
        cx.new(|cx| AgentView::new(Some(root), &program, window, cx))
    })
}

fn send(cx: &mut TestAppContext, view: &Entity<AgentView>, text: &str) {
    cx.update(|cx| view.update(cx, |view, cx| view.send(text, cx)));
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| window.click(id, cx))
        .expect("the window");
    settle(cx, window);
}

/// Where the button `id` is drawn.
fn button(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> Bounds<Pixels> {
    cx.update_window(window, |_, window, _| window.find(id).bounds())
        .expect("the window")
}

/// Where what is drawn as `selector` is, when it is drawn.
fn drawn(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(window, cx).debug_bounds(selector)
}

/// What the person wrote, the agent said and how each turn ended, in order.
fn said(cx: &mut TestAppContext, view: &Entity<AgentView>) -> Vec<String> {
    cx.read(|cx| {
        let entries = view.read(cx).session().thread().entries().iter();
        let words = entries.filter_map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => Some(format!("> {text}")),
            EntryKind::Text { text, .. } => Some(text.clone()),
            EntryKind::Notice { text, .. } => Some(format!("! {text}")),
            EntryKind::TurnEnd(_) => Some("end".to_owned()),
            _ => None,
        });
        words.collect()
    })
}

/// A message that Claude Code refuses waits under the card for what it needs, and goes again: by
/// itself after the sign-in, whose page may show a code to paste, and at Try Again after the
/// update, which the terminal runs. Nothing of the refusals stays in the chat.
#[gpui_kit::test]
fn a_refused_message_goes_again_after_a_sign_in_or_an_update(cx: &mut TestAppContext) {
    let dir = TempDir::new("cards-refused").expect("a folder");
    let says = |line: Value| format!("  echo '{line}'\n");
    let refuses = |status: u32, error: &str, text: &str| {
        let content = json!([{"type": "text", "text": text}]);
        says(json!({"type": "assistant", "error": error,
            "message": {"id": "x", "model": "<synthetic>", "content": content}}))
            + &says(
                json!({"type": "result", "subtype": "success", "is_error": true,
                "api_error_status": status, "result": text}),
            )
    };
    let script = [
        "#!/bin/sh\n",
        &format!("cd '{}'\n", dir.path().display()),
        r##"case "$1 $2" in
'auth status') echo '{"loggedIn": true, "authMethod": "claude.ai"}'; exit 0 ;;
'auth login')
  echo "If the browser didn't open, visit: https://example.com/oauth?state=1"
  printf 'Paste code here if prompted > '
  read code
  [ "$code" = 'abc#xyz' ] || { echo 'Login failed: bad code' >&2; exit 1; }
  touch signed-in
  echo 'Login successful.'
  exit 0 ;;
esac
read init
"##,
        &says(
            json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "m",
            "permissionMode": "default"}),
        ),
        "read user\nif [ ! -f signed-in ]; then\n",
        &refuses(
            401,
            "authentication_failed",
            "Failed to authenticate. API Error: 401",
        ),
        "elif [ ! -f updated ]; then\n",
        &refuses(
            400,
            "invalid_request",
            "API Error: 400 Claude Code 2.1.183 does not support this model; version 2.1.280 or \
             newer is required. Run claude update, then try again.",
        ),
        "else\n",
        &says(json!({"type": "assistant",
            "message": {"id": "m1", "content": [{"type": "text", "text": "Hello!"}]}})),
        &says(
            json!({"type": "result", "subtype": "success", "is_error": false,
            "duration_ms": 5}),
        ),
        "fi\nwhile read line; do :; done\n",
    ]
    .concat();
    let program = dir.path().join("claude");
    std::fs::write(&program, script).expect("the stand-in");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&program, runs).expect("a program");
    let (window, view) = chat(cx, &dir, &program.display().to_string());
    let events = record::<_, AgentEvent>(cx, &view);

    send(cx, &view, "hi");
    until(cx, window, &view, "the refusal", |view, _| {
        view.offers_sign_in()
    });
    click(cx, window, "agent-sign-in");
    until(cx, window, &view, "the sign-in page", |view, _| {
        view.sign_in_url().is_some()
    });
    click(cx, window, "agent-sign-in-open");
    let page = "https://example.com/oauth?state=1";
    assert_eq!(cx.opened_url().as_deref(), Some(page));
    // The field for the code is left of its button.
    let submit = button(cx, window, "agent-sign-in-code");
    let field = point(submit.left() - px(40.), submit.center().y);
    let mut keys = VisualTestContext::from_window(window, cx);
    keys.simulate_click(field, Modifiers::none());
    keys.simulate_input("abc#xyz");
    click(cx, window, "agent-sign-in-code");

    until(cx, window, &view, "the second refusal", |view, _| {
        view.offers_update()
    });
    cx.read(|cx| {
        let view = view.read(cx);
        assert!(!view.offers_sign_in() && !view.is_signing_in());
        let outdated = view.session().thread().needs_update();
        let versions = outdated.map(|it| (it.have.as_str(), it.need.as_str()));
        assert_eq!(versions, Some(("2.1.183", "2.1.280")));
    });
    assert_eq!(drawn(cx, window, "agent-claude-sign-in"), None);
    click(cx, window, "agent-update-run");
    let command = "claude update".to_owned();
    let run = AgentEvent::RunInTerminal { command };
    assert!(events.borrow().contains(&run), "{:?}", events.borrow());

    std::fs::write(dir.path().join("updated"), "").expect("the update");
    click(cx, window, "agent-update-retry");
    until(cx, window, &view, "the answer", |view, _| {
        !view.session().thread().is_running() && !view.offers_update()
    });
    assert_eq!(said(cx, &view), ["> hi", "Hello!", "end"]);
    assert_eq!(drawn(cx, window, "agent-update"), None);
}

/// A permission request for a very long command (a script in a here-document) stays in the
/// window: the command scrolls in a box of its own, with Allow and Deny in sight below it, its
/// lines can be selected and copied while the keyboard is in the message field, and the chevron
/// folds it away.
#[gpui_kit::test]
fn a_long_command_asks_in_a_box_that_scrolls(cx: &mut TestAppContext) {
    let dir = TempDir::new("cards-long").expect("a folder");
    // 150 lines: several windows tall if they were all laid out.
    let mut lines = vec!["python3 - <<'EOF'".to_owned()];
    lines.extend((1..149).map(|n| format!("print('line {n}')")));
    lines.push("EOF".to_owned());
    let input = json!({"command": lines.join("\n")});
    let call = json!({"type": "assistant", "message": {"id": "m1", "content": [
        {"type": "tool_use", "id": "t1", "name": "Bash", "input": input}]}});
    let asks = json!({"type": "control_request", "request_id": "p1", "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "input": input, "tool_use_id": "t1"}});
    let program = fake::write(
        &dir.path().join("agent"),
        &[
            Step::Read,
            fake::initialized(),
            fake::session_started("long-1"),
            Step::Read,
            Step::Say(call.to_string()),
            Step::Say(asks.to_string()),
            Step::Read,
        ],
    )
    .expect("the stand-in");
    let (window, view) = chat(cx, &dir, &program.display().to_string());
    send(cx, &view, "Rewrite the comments");
    until(cx, window, &view, "the question", |view, _| {
        !view.session().thread().pending_permissions().is_empty()
    });
    settle(cx, window);

    let detail = drawn(cx, window, "agent-asked-detail").expect("the command's box");
    // At most 40% of the window's 700 px, and far more than a line of it.
    assert!(detail.size.height <= px(281.) && detail.size.height >= px(120.));
    for answer in ["agent-allow", "agent-deny"] {
        let bounds = button(cx, window, answer);
        let below = bounds.top() >= detail.bottom() && bounds.bottom() <= px(700.);
        assert!(below, "{answer} at {bounds:?}, the box at {detail:?}");
    }

    let first_line = |cx: &mut TestAppContext| {
        drawn(cx, window, "agent-asked-first-line").expect("the first line")
    };
    let wheel = |cx: &mut TestAppContext, y: f32| {
        VisualTestContext::from_window(window, cx).simulate_event(ScrollEvent {
            position: detail.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            ..Default::default()
        });
        settle(cx, window);
    };
    let top = first_line(cx).top();
    wheel(cx, -200.);
    assert_eq!(first_line(cx).top(), top - px(200.));
    assert_eq!(drawn(cx, window, "agent-asked-detail"), Some(detail));
    wheel(cx, 2000.);
    assert_eq!(first_line(cx).top(), top);

    // From the first line's start into the third.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.focus_prompt(window, cx))
    })
    .expect("the window");
    let line = first_line(cx);
    let from = line.origin + point(px(18.), line.size.height / 2.);
    let to = line.origin + point(px(80.), line.size.height * 2.5);
    let mut mouse = VisualTestContext::from_window(window, cx);
    mouse.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for part in [0.5, 1.] {
        let at = from + point((to.x - from.x) * part, (to.y - from.y) * part);
        mouse.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        mouse.update(|window, _| window.refresh());
        mouse.run_until_parked();
    }
    mouse.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    let selected = mouse.update(TextSelection::selected_text);
    let starts = "python3 - <<'EOF'\nprint('line 1')\nprint(";
    assert!(selected.starts_with(starts), "{selected:?}");
    let copy = glint_platform::Platform::native().pick3("cmd-c", "ctrl-c", "ctrl-c");
    press(cx, window, copy);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(selected.trim()));

    for shown in [false, true] {
        click(cx, window, "agent-asked-fold");
        let detail = drawn(cx, window, "agent-asked-detail");
        assert_eq!(detail.is_some(), shown);
        // The answer stays.
        button(cx, window, "agent-allow");
    }
}

/// A chat recorded in the Claude app ends its turns with the app's next step: Glint draws it as a
/// card after the reply, and a click on one of its answers sends it.
#[gpui_kit::test]
fn the_claude_apps_next_step_box_shows_and_answers(cx: &mut TestAppContext) {
    let dir = TempDir::new("cards-next-step").expect("a folder");
    let path = dir.path().join("app-1.jsonl");
    let line = |role: &str, content: Value| {
        json!({"type": role, "sessionId": "app-1",
            "message": {"id": "m1", "role": role, "content": content}})
        .to_string()
    };
    let next = json!({"recap": "Fixed the crash at launch.", "ask": "Run Glint again?",
        "actions": [{"label": "I will"}, {"label": "Later"}]});
    let lines = [
        line("user", json!("It crashes")),
        line(
            "assistant",
            json!([{"type": "tool_use", "id": "w1", "name": "mcp__ccd_turn__wrap_up",
                "input": next}]),
        ),
        line(
            "assistant",
            json!([{"type": "text", "text": "Fixed: no bundle identifier."}]),
        ),
    ];
    std::fs::write(&path, lines.join("\n")).expect("the transcript");
    let program = fake::write(
        &dir.path().join("agent"),
        &[Step::Read, fake::initialized(), Step::ReadAll],
    )
    .expect("the stand-in");
    let (window, view) = chat(cx, &dir, &program.display().to_string());
    let past = SessionSummary {
        id: "app-1".into(),
        title: "It crashes".into(),
        modified: SystemTime::now(),
        path,
        agent: Agent::Claude,
        folder: dir.path().to_path_buf(),
        branch: None,
        profile: None,
        machine: None,
    };
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&past, cx)));
    settle(cx, window);
    let id = cx.read(|cx| {
        let entries = view.read(cx).session().thread().entries().iter();
        let mut calls = entries.filter(|entry| matches!(entry.kind, EntryKind::Tool(_)));
        calls.next().expect("the box").id.0
    });
    let card: &'static str = format!("agent-next-step-{id}").leak();
    let asked = drawn(cx, window, card).expect("the card");
    let answers = ["agent-next-step-reply-0", "agent-next-step-reply-1"];
    let [first, _] = answers.map(|it| drawn(cx, window, it).expect("an answer"));
    VisualTestContext::from_window(window, cx).simulate_click(first.center(), Modifiers::none());
    settle(cx, window);
    let wrote = said(cx, &view).into_iter().filter(|it| it.starts_with('>'));
    assert_eq!(wrote.collect::<Vec<_>>(), ["> It crashes", "> I will"]);
    let answered = drawn(cx, window, card).expect("the card stays");
    assert!(answered.size.height < asked.size.height);
    assert_eq!(answers.map(|it| drawn(cx, window, it)), [None, None]);
}
