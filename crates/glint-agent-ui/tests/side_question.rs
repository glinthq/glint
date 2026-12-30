//! A question asked beside the chat: the panel over the field, its keys, and what the chat never
//! notices.
//!
//! The agents are stand-ins of `glint_agent::fake` (shell scripts, so these tests run on macOS
//! and Linux).

#![cfg(unix)]

use crate::common;

use common::{frame, open, press, record, setup, type_text, with_window};
use glint_agent::fake::{self, Step, codex as server};
use glint_agent::{Agent, EntryKind, SideState};
use glint_agent_ui::agent::queue::Hint;
use glint_agent_ui::agent::{Activity, AgentEvent, AgentView, SidePanelText};
use glint_tools::test_support::TempDir;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};

const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
const FAINT: &str = "Not added to the chat. Uses your plan's limits.";

struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    dir: TempDir,
}

fn says(id: &str, text: &str) -> Step {
    Step::Say(format!(
        r#"{{"type":"assistant","message":{{"id":"{id}","content":[{{"type":"text","text":"{text}"}}],"usage":{{"input_tokens":1200}}}}}}"#
    ))
}

/// Claude Code's turn, held at the gate `turn`; `meanwhile` comes before it.
fn claude_turn(meanwhile: Vec<Step>) -> Vec<Step> {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("s-1"),
        says("m1", "I start."),
    ];
    steps.extend(meanwhile);
    steps.extend([
        Step::Wait("turn".into()),
        says("m2", "Done."),
        Step::Say(RESULT.into()),
    ]);
    steps
}

/// Codex's turn, which goes on.
fn codex_begins() -> Vec<Step> {
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    steps.extend(server::turn_in("th-1", "turn-1"));
    steps.extend(server::says_in("th-1", "m1", "I start."));
    steps
}

fn answered(answer: &str) -> [Step; 2] {
    [fake::asked_beside(), fake::answers_beside(answer, false)]
}

fn chat(cx: &mut TestAppContext, name: &str, agent: Agent, mut steps: Vec<Step>) -> Chat {
    setup(cx);
    cx.executor().allow_parking();
    let dir = TempDir::new(&format!("side-question-{name}")).expect("a folder");
    steps.push(Step::Read);
    let program = fake::write(&dir.path().join("bin"), &steps).expect("the stand-in");
    let program = program.display().to_string();
    let root = dir.path().to_path_buf();
    let (window, view) = open(cx, move |window, cx| {
        let claude = if agent == Agent::Claude {
            program.as_str()
        } else {
            "/nonexistent/claude"
        };
        let mut view = AgentView::new(Some(root), claude, window, cx);
        if agent == Agent::Codex {
            view.set_codex_program(&program, window, cx);
        }
        view.set_agent(agent, window, cx);
        view
    });
    let chat = Chat { window, view, dir };
    with_window(cx, window, &chat.view, |view, window, cx| {
        view.focus_prompt(window, cx)
    });
    frame(cx, window);
    chat
}

/// A chat whose first turn runs.
fn working(cx: &mut TestAppContext, name: &str, agent: Agent, steps: Vec<Step>) -> Chat {
    let chat = chat(cx, name, agent, steps);
    type_text(cx, chat.window, "Fix it");
    press(cx, chat.window, "enter");
    chat.until(cx, "the turn's beginning", |view| {
        shown(view).iter().any(|line| line == "agent: I start.")
    });
    chat
}

impl Chat {
    fn until(&self, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&AgentView) -> bool) {
        common::until(cx, self.window, &self.view, what, |view, _| done(view));
    }

    fn answers(&self, cx: &mut TestAppContext, count: usize) {
        self.until(cx, "the answer", |view| {
            let side = view.session().side();
            side.waiting().is_none() && side.items().len() == count
        });
    }

    fn panel(&self, cx: &mut TestAppContext) -> Option<SidePanelText> {
        with_window(cx, self.window, &self.view, |view, window, cx| {
            view.side_panel(window, cx)
        })
    }

    fn items(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
        self.panel(cx).expect("the panel is open").items
    }

    fn draft(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| self.view.read(cx).draft(cx))
    }

    fn bounds(&self, cx: &mut TestAppContext, name: &'static str) -> Option<Bounds<Pixels>> {
        frame(cx, self.window);
        VisualTestContext::from_window(self.window, cx).debug_bounds(name)
    }

    fn click(&self, cx: &mut TestAppContext, name: &'static str) {
        let bounds = self.bounds(cx, name).expect(name);
        VisualTestContext::from_window(self.window, cx)
            .simulate_click(bounds.center(), Modifiers::none());
        frame(cx, self.window);
    }

    fn enter(&self, cx: &mut TestAppContext, text: &str) {
        type_text(cx, self.window, text);
        press(cx, self.window, "enter");
        frame(cx, self.window);
    }

    fn command(&self, cx: &mut TestAppContext) {
        press(cx, self.window, "cmd-;");
        frame(cx, self.window);
    }

    /// The lines the agent was sent that have `part` in them.
    fn sent(&self, part: &str) -> usize {
        let lines = fake::received(&self.dir.path().join("bin"));
        lines.iter().filter(|line| line.contains(part)).count()
    }

    fn open_gate(&self, gate: &str) {
        fake::open_gate(&self.dir.path().join("bin"), gate).expect("the gate");
    }
}

/// The conversation, a line for each entry.
fn shown(view: &AgentView) -> Vec<String> {
    let entries = view.session().thread().entries().iter();
    entries
        .map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => format!("person: {text}"),
            EntryKind::Text { text, .. } => format!("agent: {text}"),
            EntryKind::TurnEnd(_) => "end".to_owned(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn pair(question: &str, answer: &str) -> (String, String) {
    (question.to_owned(), answer.to_owned())
}

/// Either name asks, in either agent, while the turn runs; the command and the bare name open the
/// panel with the keyboard in its field; the chat's draft is kept.
#[gpui_kit::test]
fn asking(cx: &mut TestAppContext) {
    let mut steps = Vec::new();
    for answer in ["One.", "Two.", "Three."] {
        steps.extend(answered(answer));
    }
    steps.insert(1, Step::Wait("one".into()));
    let chat = working(cx, "asking", Agent::Claude, claude_turn(steps));
    type_text(cx, chat.window, "/btw First?");
    cx.update(|cx| assert_eq!(chat.view.read(cx).hint(cx), Some(Hint::Beside)));
    press(cx, chat.window, "enter");
    frame(cx, chat.window);
    assert_eq!(chat.items(cx), [pair("First?", "Answering…")]);
    assert_eq!(chat.draft(cx), "");

    // One at a time: the next one waits in the panel's field, which says so.
    chat.enter(cx, "/side Second?");
    let panel = chat.panel(cx).expect("the panel");
    assert_eq!(panel.items.len(), 1);
    assert_eq!(panel.field.as_deref(), Some("Second?"));
    let waits = "Enter to ask once this answer is here";
    assert_eq!(panel.under.as_deref(), Some(waits));
    press(cx, chat.window, "enter");
    assert_eq!(chat.items(cx).len(), 1, "Enter waits");
    chat.open_gate("one");
    chat.answers(cx, 1);
    press(cx, chat.window, "enter");
    chat.answers(cx, 2);
    let panel = chat.panel(cx).expect("the panel");
    let two = [pair("First?", "One."), pair("Second?", "Two.")];
    assert_eq!(panel.items, two);
    assert_eq!(panel.field.as_deref(), Some(""));
    assert_eq!(panel.under.as_deref(), Some(FAINT));

    // The command keeps what is typed in the chat's field.
    press(cx, chat.window, "escape");
    type_text(cx, chat.window, "And then");
    chat.command(cx);
    chat.enter(cx, "Third?");
    chat.answers(cx, 3);
    assert_eq!(chat.items(cx)[2], pair("Third?", "Three."));
    assert_eq!(chat.draft(cx), "And then");

    // The bare name, from the field and from the list "/" opens.
    for name in ["/btw", "/side"] {
        press(cx, chat.window, "escape");
        with_window(cx, chat.window, &chat.view, |view, window, cx| {
            view.set_draft(name, window, cx)
        });
        frame(cx, chat.window);
        press(cx, chat.window, "enter");
        frame(cx, chat.window);
        type_text(cx, chat.window, "x");
        let panel = chat.panel(cx).expect("the panel");
        assert_eq!(panel.field.as_deref(), Some("x"), "{name}");
        assert_eq!(chat.draft(cx), "", "{name}");
        press(cx, chat.window, "backspace");
    }
    assert_eq!(chat.sent("side_question"), 3);
    cx.update(|cx| {
        let view = chat.view.read(cx);
        assert_eq!(shown(view), ["person: Fix it", "agent: I start."]);
        assert!(view.queued().is_empty());
    });
}

/// In Codex; and in a chat that has said nothing yet.
#[gpui_kit::test]
fn asking_codex(cx: &mut TestAppContext) {
    let mut steps = codex_begins();
    steps.extend(server::forks("side-1"));
    steps.extend(server::turn_in("side-1", "s-turn"));
    let mut words = server::says_in("side-1", "s-m", "To fix it.");
    steps.push(words.remove(0));
    steps.push(Step::Wait("rest".into()));
    steps.extend(words);
    steps.extend(server::turn_ended_in("side-1", "s-turn"));
    let chat = chat(cx, "codex", Agent::Codex, steps);

    chat.enter(cx, "/btw Why?");
    let panel = chat.panel(cx).expect("the panel");
    let nothing = "There is nothing to ask about yet.";
    assert_eq!(panel.note.as_deref(), Some(nothing));
    assert_eq!(panel.field.as_deref(), Some("Why?"), "kept to be asked");
    press(cx, chat.window, "escape");

    chat.enter(cx, "Fix it");
    chat.until(cx, "the turn's beginning", |view| {
        shown(view).iter().any(|line| line == "agent: I start.")
    });
    chat.command(cx);
    press(cx, chat.window, "enter");
    chat.until(cx, "the first words", |view| {
        let items = view.session().side().items();
        items.first().is_some_and(|item| !item.answer.is_empty())
    });
    assert_eq!(chat.items(cx), [pair("Why?", "To fi")], "as it is written");
    assert!(chat.panel(cx).expect("the panel").note.is_none());
    chat.open_gate("rest");
    chat.answers(cx, 1);
    assert_eq!(chat.items(cx), [pair("Why?", "To fix it.")]);
}

/// Esc closes the panel, not the turn, and gives the keyboard back; the question goes on; opened
/// again the panel has it all; Clear empties it. Cancel gives the words back.
#[gpui_kit::test]
fn closing_and_coming_back(cx: &mut TestAppContext) {
    let mut steps = vec![fake::asked_beside(), Step::Wait("answer".into())];
    steps.push(fake::answers_beside("To fix it.", false));
    steps.push(fake::asked_beside());
    steps.push(Step::ReadFor("control_cancel_request".into()));
    let chat = working(cx, "closing", Agent::Claude, claude_turn(steps));
    chat.command(cx);
    chat.enter(cx, "Why?");
    press(cx, chat.window, "escape");
    frame(cx, chat.window);
    assert_eq!(chat.panel(cx), None);
    assert!(chat.bounds(cx, "agent-side").is_none());
    type_text(cx, chat.window, "typed");
    assert_eq!(chat.draft(cx), "typed", "the chat's field has the keyboard");
    chat.open_gate("answer");
    chat.answers(cx, 1);
    assert_eq!(chat.panel(cx), None, "an answer opens nothing");

    chat.command(cx);
    assert_eq!(chat.items(cx), [pair("Why?", "To fix it.")]);
    assert!(chat.bounds(cx, "agent-side-answer-1").is_some());
    // With the keyboard in the chat's own field too, and by the button.
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.focus_prompt(window, cx)
    });
    press(cx, chat.window, "escape");
    assert_eq!(chat.panel(cx), None);
    chat.command(cx);
    chat.click(cx, "agent-side-close");
    assert_eq!(chat.panel(cx), None);

    chat.command(cx);
    chat.enter(cx, "How?");
    // The next one is begun: the words taken back come before it.
    type_text(cx, chat.window, "And?");
    chat.click(cx, "agent-side-cancel-2");
    let panel = chat.panel(cx).expect("the panel");
    assert_eq!(panel.items, [pair("Why?", "To fix it.")]);
    assert_eq!(panel.field.as_deref(), Some("How?\nAnd?"));
    // The agent has read every line up to this one by then.
    chat.until(cx, "the question is withdrawn", |_| {
        chat.sent("control_cancel_request") == 1
    });
    assert_eq!(chat.sent("interrupt"), 0, "no Esc stopped the turn");
    chat.click(cx, "agent-side-clear");
    let panel = chat.panel(cx).expect("the panel stays");
    assert!(panel.items.is_empty());
    assert!(chat.bounds(cx, "agent-side-clear").is_none());

    // Closed, the next Esc is the turn's.
    press(cx, chat.window, "escape");
    press(cx, chat.window, "escape");
    chat.open_gate("turn");
    chat.until(cx, "the turn is stopped", |_| chat.sent("interrupt") == 1);
}

/// Add to Chat puts the question and the answer into the field as a quote, after what is there, and
/// sends nothing. Copy copies the answer.
#[gpui_kit::test]
fn an_answer_goes_to_the_field(cx: &mut TestAppContext) {
    let steps = answered("To **fix** it.\\n\\nAnd more.").to_vec();
    let chat = working(cx, "add", Agent::Claude, claude_turn(steps));
    chat.enter(cx, "/btw Why?");
    chat.answers(cx, 1);
    let answer = chat.items(cx)[0].1.clone();
    type_text(cx, chat.window, "Then do this:");
    chat.click(cx, "agent-side-add-1");
    let quote = answer
        .lines()
        .map(|line| format!("> {line}").trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n");
    let expected = format!("Then do this:\n\n> Why?\n>\n{quote}\n\n");
    assert_eq!(chat.draft(cx), expected);
    type_text(cx, chat.window, "now");
    assert_eq!(chat.draft(cx), format!("{expected}now"));
    chat.click(cx, "agent-side-copy-1");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(answer));
    cx.run_until_parked();
    cx.update(|cx| {
        let view = chat.view.read(cx);
        assert!(view.queued().is_empty());
        assert_eq!(shown(view), ["person: Fix it", "agent: I start."]);
    });
}

/// A permission request that comes while the panel is open, in a low window with a long answer, is
/// whole in sight under it; its button works, and Enter in the chat's field still answers it, while
/// Enter in the panel's field asks.
#[gpui_kit::test]
fn a_permission_request_stays_in_sight(cx: &mut TestAppContext) {
    let long = vec!["A line of the answer."; 60].join("\n\n");
    let asks = |id: &str| {
        Step::Say(format!(
            r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"ls"}},"tool_use_id":"t-{id}"}}}}"#
        ))
    };
    let mut steps = answered(&long).to_vec();
    steps.extend([
        Step::Wait("ask".into()),
        asks("p1"),
        fake::asked_beside(),
        fake::answers_beside("Yes.", false),
        Step::ReadFor(r#""behavior":"allow""#.into()),
        asks("p2"),
    ]);
    let chat = working(cx, "permission", Agent::Claude, claude_turn(steps));
    VisualTestContext::from_window(chat.window, cx).simulate_resize(size(px(320.), px(440.)));
    chat.enter(cx, "/btw Why?");
    chat.answers(cx, 1);
    chat.command(cx);
    let panel = chat.bounds(cx, "agent-side").expect("the panel");
    assert!(panel.size.height <= px(440. * 0.4) + px(1.), "{panel:?}");
    let box_of = chat
        .bounds(cx, "agent-side-questions")
        .expect("the answers");
    let answer = chat.bounds(cx, "agent-side-answer-1").expect("the answer");
    assert!(answer.size.height > box_of.size.height, "it scrolls");
    assert!(
        (answer.top() - box_of.top()).abs() < px(60.),
        "it is read from its start: {answer:?} in {box_of:?}"
    );

    chat.open_gate("ask");
    let pending = |view: &AgentView| view.session().thread().pending_permissions().len();
    chat.until(cx, "the request", |view| pending(view) == 1);
    let panel = chat.bounds(cx, "agent-side").expect("the panel");
    let detail = chat.bounds(cx, "agent-asked-detail").expect("the request");
    let buttons = chat
        .bounds(cx, "agent-permission-buttons")
        .expect("its buttons");
    let field = chat.bounds(cx, "agent-composer-row").expect("the field");
    assert!(panel.bottom() <= detail.top(), "over the card");
    assert!(detail.bottom() <= buttons.top());
    assert!(buttons.bottom() <= field.top() && field.bottom() <= px(440.));

    // Enter in the panel's field asks, and answers no request.
    chat.enter(cx, "Sure?");
    chat.answers(cx, 2);
    cx.update(|cx| assert_eq!(pending(chat.view.read(cx)), 1));
    // Allow is the first of the buttons.
    let allow = buttons.origin + point(px(16.), px(12.));
    VisualTestContext::from_window(chat.window, cx).simulate_click(allow, Modifiers::none());
    chat.until(cx, "the second request", |view| {
        chat.sent(r#""behavior":"allow""#) == 1 && pending(view) == 1
    });
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.focus_prompt(window, cx)
    });
    chat.enter(cx, "Not that one");
    chat.until(cx, "the denial", |view| pending(view) == 0);
    chat.open_gate("turn");
    chat.until(cx, "the agent hears it", |_| {
        chat.sent(r#""behavior":"deny""#) == 1
    });
    assert_eq!(chat.items(cx).len(), 2);
}

/// The end of a side question says nothing to the window, marks nothing unread and leaves the
/// context ring as it was, whether a turn runs or not.
#[gpui_kit::test]
fn it_is_quiet(cx: &mut TestAppContext) {
    let mut steps = claude_turn(answered("One.").to_vec());
    steps.extend(answered("Two."));
    let chat = working(cx, "quiet", Agent::Claude, steps);
    let state = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let view = chat.view.read(cx);
            let title = view.title();
            (
                view.activity(),
                view.context_ring(cx).is_some(),
                title,
                shown(view),
            )
        })
    };
    let context = |cx: &mut TestAppContext| {
        cx.update(|cx| format!("{:?}", chat.view.read(cx).session().thread().context()))
    };
    let before = (state(cx), context(cx));
    assert_eq!(before.0.0, Activity::Working);
    let events = record::<AgentView, AgentEvent>(cx, &chat.view);
    chat.enter(cx, "/btw Why?");
    chat.answers(cx, 1);
    assert_eq!((state(cx), context(cx)), before);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    chat.open_gate("turn");
    chat.until(cx, "the turn's end", |view| {
        !view.session().thread().is_running()
    });
    cx.run_until_parked();
    // Out of sight, where an ended turn is news.
    let (away, _) = open(cx, |_, cx| Away(cx.focus_handle()));
    cx.update_window(away, |_, window, _| window.activate_window())
        .expect("the other window");
    cx.run_until_parked();
    let before = (state(cx), context(cx));
    events.borrow_mut().clear();
    chat.enter(cx, "/btw And now?");
    chat.answers(cx, 2);
    assert_eq!((state(cx), context(cx)), before);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    let last = cx.update(|cx| chat.view.read(cx).session().side().items()[1].state.clone());
    assert_eq!(last, SideState::Answered);
}

/// A window with no chat in it.
struct Away(gpui_kit::FocusHandle);

impl gpui_kit::Focusable for Away {
    fn focus_handle(&self, _: &gpui_kit::App) -> gpui_kit::FocusHandle {
        self.0.clone()
    }
}

impl gpui_kit::Render for Away {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        gpui_kit::div()
    }
}

/// A Cursor chat's list has no `/btw`, and the command says why.
#[gpui_kit::test]
fn acp_has_none(cx: &mut TestAppContext) {
    let chat = chat(cx, "acp", Agent::Cursor, Vec::new());
    let listed = |cx: &mut TestAppContext| {
        with_window(cx, chat.window, &chat.view, |view, window, cx| {
            view.set_draft("/", window, cx);
            let sections = view.slash_sections(cx);
            let rows = glint_agent_ui::agent::slash::rows(&sections);
            rows.iter().any(|row| row.title == "/btw")
        })
    };
    assert!(!listed(cx));
    let none = SidePanelText {
        items: Vec::new(),
        note: Some("Cursor has no side questions".into()),
        field: None,
        under: None,
    };
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.set_draft("Hello", window, cx)
    });
    chat.command(cx);
    assert_eq!(chat.panel(cx).as_ref(), Some(&none));
    press(cx, chat.window, "escape");
    assert_eq!(chat.panel(cx), None);
    // Typed, it is no message for the agent, and the words stay.
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.set_draft("/btw Why?", window, cx);
        view.submit(window, cx);
    });
    assert_eq!(chat.panel(cx), Some(none));
    assert_eq!(chat.draft(cx), "/btw Why?");
    cx.update(|cx| assert!(shown(chat.view.read(cx)).is_empty()));

    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.set_agent(Agent::Codex, window, cx)
    });
    assert!(listed(cx), "a Codex chat has it");
}

/// What has no answer says why, with the way out: an old Claude Code is updated, a question
/// asked again goes again, and an agent that is not signed in has its ways to sign in. Codex's
/// has the key too: its card asks for it, and goes away.
#[gpui_kit::test]
fn a_question_without_an_answer(cx: &mut TestAppContext) {
    let refused = r#"{"type":"control_response","response":{"subtype":"error","request_id":"{request_id}","error":"Unsupported control request subtype: side_question","error_code":"unsupported_request"}}"#;
    let mut steps = vec![fake::asked_beside(), Step::Say(refused.into())];
    steps.extend([
        fake::asked_beside(),
        fake::answers_beside("(API error: Not logged in · Please run /login)", true),
    ]);
    steps.extend(answered("Here."));
    let chat = working(cx, "error", Agent::Claude, claude_turn(steps));
    chat.enter(cx, "/btw Why?");
    chat.answers(cx, 1);
    let old = "This Claude Code has no side questions. Update it.";
    assert_eq!(chat.items(cx), [pair("Why?", old)]);
    let events = record::<AgentView, AgentEvent>(cx, &chat.view);
    chat.click(cx, "agent-side-update-1");
    assert!(
        matches!(&events.borrow()[..], [AgentEvent::RunInTerminal { command }] if command.contains("claude")),
        "{:?}",
        events.borrow()
    );
    chat.click(cx, "agent-side-again-1");
    chat.until(cx, "the second answer", |view| {
        view.session().side().waiting().is_none()
    });
    assert_eq!(
        chat.items(cx),
        [pair("Why?", "Claude Code is not signed in")]
    );
    assert!(chat.bounds(cx, "agent-side-sign-in-1").is_some());
    assert!(chat.bounds(cx, "agent-side-sign-in-console-1").is_some());
    assert!(chat.bounds(cx, "agent-side-update-1").is_none());
    chat.click(cx, "agent-side-again-1");
    chat.answers(cx, 1);
    assert_eq!(chat.items(cx), [pair("Why?", "Here.")]);

    let mut steps = codex_begins();
    steps.extend(server::forks("side-1"));
    steps.extend(server::turn_in("side-1", "st-1"));
    steps.push(server::notify(
        "error",
        r#"{"threadId":"side-1","turnId":"st-1","willRetry":false,"error":{"message":"No.","codexErrorInfo":"unauthorized"}}"#,
    ));
    let chat = working(cx, "key", Agent::Codex, steps);
    chat.enter(cx, "/btw Why?");
    chat.answers(cx, 1);
    let card = "agent-claude-sign-in";
    assert!(chat.bounds(cx, card).is_none(), "the chat works");
    chat.click(cx, "agent-side-sign-in-key-1");
    assert!(chat.bounds(cx, card).is_some());
    chat.click(cx, "agent-sign-in-key-cancel");
    assert!(chat.bounds(cx, card).is_none());
}
