//! What an agent at work holds back: the computer's idle sleep and quitting Glint. A recording
//! stands in for the system's holder, and the test's clock is the one the release waits on. The
//! agents are stand-in CLIs (`glint_agent::fake`) that end their turns when a test says.
#![cfg(unix)]

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use glint_agent::Decision;
use glint_agent::fake::{self, Step};
use glint_agent::remote::Remote;
use glint_agent::thread::{EntryKind, Level};
use glint_agent_ui::agent::{Activity, AgentView};
use glint_app::app::{ask_before_quit, ask_before_restart};
use glint_app::awake::{self, LINGER, Recording};
use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_platform::remote::{Carrier, Machine, Shell};
use gpui_kit::{App, Entity, Task, TestAppContext, VisualTestContext};

use crate::common::{self, Project, frame, keys, options, settings, typed, until};

/// A window on the project.
fn window(project: &Project, cx: &mut TestAppContext) -> (Entity<Workspace>, VisualTestContext) {
    cx.executor().allow_parking();
    let (workspace, cx) = common::window(Some(project.root()), options(), cx);
    (workspace, cx.clone())
}

/// A chat, and the folder of the stand-in it talks to.
struct Chat {
    view: Entity<AgentView>,
    agent: PathBuf,
}

const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"total_cost_usd":0.01}"#;

/// A turn that ends once the test opens the gate `end`.
fn held(end: &str) -> Vec<Step> {
    vec![Step::Wait(end.into()), Step::Say(RESULT.into())]
}

/// A turn that asks for a permission at the gate `ask`. Answered, it runs the tool, as Claude Code
/// does at once, and ends at the gate `end`.
fn asks_then_holds(ask: &str, end: &str) -> Vec<Step> {
    vec![
        Step::Wait(ask.into()),
        Step::Say(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]}}"#.into()),
        Step::Say(r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test"},"tool_use_id":"t1"}}"#.into()),
        Step::Read,
        Step::Say(r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#.into()),
        Step::Wait(end.into()),
        Step::Say(RESULT.into()),
    ]
}

/// A new chat of the window, in front. Its agent plays `turns`, one for each message.
fn new_chat(
    name: &str,
    turns: &[Vec<Step>],
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Chat {
    let agent = project.path(name);
    let start = [
        Step::Read,
        fake::initialized(),
        fake::session_started(name),
        Step::Read,
    ];
    let mut steps = start.to_vec();
    for turn in turns {
        steps.extend(turn.iter().cloned());
        steps.push(Step::Read);
    }
    let program = fake::write(&agent, &steps).expect("the stand-in");
    let view = cx.update(|window, cx| {
        let chat = workspace.update(cx, |ws, cx| ws.new_chat_in_front(window, cx));
        chat.update(cx, |chat, cx| {
            chat.set_program(&program.display().to_string(), window, cx)
        });
        chat
    });
    frame(cx);
    Chat { view, agent }
}

impl Chat {
    fn activity(&self, cx: &mut VisualTestContext) -> Activity {
        cx.update(|_, cx| self.view.read(cx).activity())
    }

    /// Waits until the chat does one of these, and takes in what its agent says meanwhile.
    fn until(&self, activities: &[Activity], cx: &mut VisualTestContext) {
        until(cx, &format!("{activities:?}"), |cx| {
            cx.update(|_, cx| self.view.update(cx, |chat, cx| chat.pump(cx)));
            cx.run_until_parked();
            activities.contains(&self.activity(cx))
        });
    }

    /// Sends a message from the chat's field; the agent begins its turn.
    fn begin(&self, message: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            self.view
                .update(cx, |chat, cx| chat.focus_prompt(window, cx))
        });
        frame(cx);
        typed(message, cx);
        keys("enter", cx);
        self.until(&[Activity::Working], cx);
    }

    /// The agent goes on past the gate.
    fn open(&self, gate: &str) {
        fake::open_gate(&self.agent, gate).expect("the gate");
    }

    /// The agent ends its turn, which waits at the gate.
    fn finish(&self, gate: &str, cx: &mut VisualTestContext) {
        self.open(gate);
        // `Finished` where another tab hides the chat.
        self.until(&[Activity::Idle, Activity::Finished], cx);
    }
}

/// Lets `time` pass on the clock that the release waits on.
fn pass(time: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

/// Whether the computer is held awake, how many times Glint has asked for that, and how many
/// times it has let go.
fn state(hold: &Recording) -> (bool, usize, usize) {
    (hold.held(), hold.holds(), hold.releases())
}

/// A turn holds, and lets go [`LINGER`] after its end. One that begins meanwhile keeps the one
/// hold. `glint.agent.preventSleep` off lets go at once.
#[gpui_kit::test]
fn holds_while_a_turn_runs(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, mut cx) = window(&project, cx);
    let cx = &mut cx;
    let hold = cx.update(|_, cx| awake::record(cx));
    let turns = ["one", "two", "three"].map(held);
    let chat = new_chat("agent", &turns, &project, &workspace, cx);
    assert_eq!(state(&hold), (false, 0, 0), "nothing runs yet");

    chat.begin("First", cx);
    assert_eq!(state(&hold), (true, 1, 0));
    chat.finish("one", cx);
    pass(LINGER - Duration::from_secs(1), cx);
    chat.begin("Second", cx);
    pass(LINGER, cx);
    assert_eq!(state(&hold), (true, 1, 0), "one hold for both turns");
    settings(r#"{ "glint.agent.preventSleep": false }"#, cx);
    assert_eq!(state(&hold), (false, 1, 1), "off lets go at once");
    chat.finish("two", cx);
    chat.begin("Third", cx);
    assert_eq!(state(&hold), (false, 1, 1), "off holds nothing");
    settings(r#"{ "glint.agent.preventSleep": true }"#, cx);
    assert_eq!(state(&hold), (true, 2, 1), "on again while a turn runs");
    chat.finish("three", cx);
    pass(LINGER - Duration::from_millis(1), cx);
    assert_eq!(state(&hold), (true, 2, 1), "not before {LINGER:?}");
    pass(Duration::from_millis(1), cx);
    assert_eq!(state(&hold), (false, 2, 2));
}

/// Two chats at work make one hold, which goes after both have ended.
#[gpui_kit::test]
fn one_hold_for_many_chats(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, mut cx) = window(&project, cx);
    let cx = &mut cx;
    let hold = cx.update(|_, cx| awake::record(cx));
    let [first, second] = ["first", "second"].map(|name| {
        let chat = new_chat(name, &[held("end")], &project, &workspace, cx);
        chat.begin(name, cx);
        chat
    });
    first.finish("end", cx);
    pass(LINGER * 2, cx);
    assert_eq!(state(&hold), (true, 1, 0), "the second still works");
    second.finish("end", cx);
    pass(LINGER, cx);
    assert_eq!(state(&hold), (false, 1, 1));
}

/// A chat that waits for the person's answer holds nothing. Answered, it holds again.
#[gpui_kit::test]
fn waiting_on_the_person_does_not_hold(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, mut cx) = window(&project, cx);
    let cx = &mut cx;
    let hold = cx.update(|_, cx| awake::record(cx));
    let turn = asks_then_holds("ask", "end");
    let chat = new_chat("agent", &[turn], &project, &workspace, cx);
    chat.begin("Run the tests", cx);
    assert_eq!(state(&hold), (true, 1, 0));
    chat.open("ask");
    chat.until(&[Activity::Waiting], cx);
    pass(LINGER, cx);
    assert_eq!(state(&hold), (false, 1, 1), "it waits for the person");
    cx.update(|_, cx| {
        chat.view.update(cx, |chat, cx| {
            let request = chat.session().thread().pending_permissions()[0].clone();
            let input = request.request.input.clone();
            let permissions = Vec::new();
            let allow = Decision::Allow { input, permissions };
            chat.decide(&request.request_id, allow, cx);
        })
    });
    chat.until(&[Activity::Working], cx);
    assert_eq!(state(&hold), (true, 2, 1), "answered, it works again");
}

/// A holder that cannot start, and one that ends by itself (a `systemd-inhibit` that logind
/// refuses), are said once in the log. The turns go on, and the next one asks for a hold again.
#[gpui_kit::test]
fn a_holder_that_fails_is_not_an_error(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, mut cx) = window(&project, cx);
    let cx = &mut cx;
    let turns = ["one", "two", "three", "four"].map(held);
    let chat = new_chat("agent", &turns, &project, &workspace, cx);

    let missing = "`caffeinate` is not on PATH";
    let hold = cx.update(|_, cx| awake::record(cx));
    hold.refuse(missing);
    for gate in ["one", "two"] {
        chat.begin(gate, cx);
        chat.finish(gate, cx);
    }
    assert_eq!(state(&hold), (false, 2, 0));
    assert_eq!(hold.logged(), [missing]);

    let ended = "the holding program ended (exit status: 1)";
    let hold = cx.update(|_, cx| awake::record(cx));
    for gate in ["three", "four"] {
        chat.begin(gate, cx);
        assert!(hold.held(), "{gate}");
        hold.lose(ended);
        chat.finish(gate, cx);
        pass(LINGER, cx);
    }
    assert_eq!(state(&hold), (false, 2, 0), "nothing is left to let go");
    assert_eq!(hold.logged(), [ended]);

    let error = |kind: &EntryKind| {
        let level = Level::Error;
        matches!(kind, EntryKind::Notice { level: said, .. } if *said == level)
    };
    cx.update(|_, cx| {
        let entries = chat.view.read(cx).session().thread().entries();
        assert!(!entries.iter().any(|entry| error(&entry.kind)));
    });
}

/// Asks as Glint does before it goes, and presses `button` if there is a question: its words, and
/// whether Glint goes.
fn leave(
    ask: fn(&mut App) -> Task<bool>,
    button: &str,
    cx: &mut VisualTestContext,
) -> (Option<(String, String)>, Option<bool>) {
    let goes = Rc::new(Cell::new(None));
    let heard = goes.clone();
    // Asked from outside a window's update, as the app does.
    let asked = TestAppContext::update(cx, ask);
    cx.spawn(async move |_| heard.set(Some(asked.await)))
        .detach();
    cx.run_until_parked();
    let question = cx.pending_prompt();
    if question.is_some() {
        assert_eq!(goes.get(), None, "it waits for the answer");
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    }
    (question, goes.get())
}

/// Quitting, and a restart to update, ask while an agent works and name its chat: Cancel keeps
/// Glint and the agent. A chat that waits for the person is cut short as well. One in a session on
/// a paired computer goes on without Glint, so nothing is asked about it.
#[gpui_kit::test]
fn quitting_asks_about_working_agents(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, mut cx) = window(&project, cx);
    let cx = &mut cx;
    let turn = asks_then_holds("ask", "end");
    let chat = new_chat("agent", &[turn], &project, &workspace, cx);
    let goes = (None, Some(true));
    let asks = |line: &str, leaving: &str, goes: bool| {
        let detail = format!("{line}\n\n{leaving} Glint cuts this work short.");
        let question = ("1 agent is still working".to_owned(), detail);
        (Some(question), Some(goes))
    };
    assert_eq!(leave(ask_before_quit, "", cx), goes, "nothing runs");

    chat.begin("Port the parser", cx);
    for (ask, button, want) in [
        (
            ask_before_quit as fn(&mut App) -> Task<bool>,
            "Cancel",
            asks("Port the parser", "Quitting", false),
        ),
        (
            ask_before_quit,
            "Quit Anyway",
            asks("Port the parser", "Quitting", true),
        ),
        (
            ask_before_restart,
            "Restart Anyway",
            asks("Port the parser", "Restarting", true),
        ),
    ] {
        assert_eq!(leave(ask, button, cx), want);
        assert_eq!(chat.activity(cx), Activity::Working, "{button}");
    }
    settings(r#"{ "glint.agent.confirmQuit": false }"#, cx);
    assert_eq!(leave(ask_before_quit, "", cx), goes, "turned off");
    settings("{}", cx);

    chat.open("ask");
    chat.until(&[Activity::Waiting], cx);
    let waits = asks("Port the parser — Needs you", "Quitting", false);
    assert_eq!(leave(ask_before_quit, "Cancel", cx), waits);
    // Over plain SSH an agent ends with the connection.
    for (session, want) in [(Some("s1"), goes), (None, waits)] {
        let there = Remote {
            machine: Machine {
                ssh: "ssh".into(),
                target: "pc".into(),
                platform: glint_platform::Platform::Linux,
                shell: Shell::Posix,
                carrier: Carrier::Ssh,
            },
            id: "pc".into(),
            name: "Home PC".into(),
            cwd: String::new(),
            folder: String::new(),
            claude: String::new(),
            codex: String::new(),
            session: session.map(str::to_owned),
            max: 1,
            chat: false,
        };
        cx.update(|_, cx| chat.view.update(cx, |chat, cx| chat.set_machine(there, cx)));
        assert_eq!(leave(ask_before_quit, "Cancel", cx), want, "{session:?}");
    }
}

/// Opens the project's README.md and types into it.
fn edit_readme(project: &Project, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let readme = project.path("README.md");
    common::open(&readme, OpenMode::Permanent, workspace, cx);
    typed("edited ", cx);
}

/// Glint quits with its last window, so closing that one asks as quitting does; closing one of two
/// asks nothing about agents (the owner, 2026-12-01). The other window may go while this one asks
/// about a file: then this one is the last.
#[gpui_kit::test]
fn closing_the_last_window_asks_too(cx: &mut TestAppContext) {
    let (project, another) = (Project::rust(), Project::rust());
    let (workspace, mut here) = window(&project, cx);
    let (other, mut there) = window(&another, cx);
    let cx = &mut here;
    let chat = new_chat("agent", &[held("end")], &project, &workspace, cx);
    chat.begin("Keep going", cx);
    edit_readme(&project, &workspace, cx);
    let may_close = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let closes =
            cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.should_close(window, cx)));
        cx.run_until_parked();
        closes
    };
    let answer = |question: &str, button: &str, cx: &mut VisualTestContext| {
        let (asked, _) = cx.pending_prompt().expect(question);
        assert_eq!(asked, question);
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
    };
    let file = "Do you want to save the changes you made to README.md?";
    let agent = "1 agent is still working";

    assert!(!may_close(&workspace, cx));
    assert!(may_close(&other, &mut there), "one of two");
    there.update(|window, _| window.remove_window());
    answer(file, "Don't Save", cx);
    answer(agent, "Cancel", cx);
    assert_eq!(chat.activity(cx), Activity::Working, "Cancel keeps it");

    assert!(!may_close(&workspace, cx));
    answer(agent, "Quit Anyway", cx);
    assert_eq!(cx.windows().len(), 0, "closed");
}

/// Two agents and an unsaved file: the agents first, counted and named (a long title is cut), then
/// the file.
#[gpui_kit::test]
fn agents_come_before_unsaved_files(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, mut cx) = window(&project, cx);
    let cx = &mut cx;
    let long = "Rename the settings ".repeat(20);
    for (name, message) in [("first", "Port the parser"), ("second", long.trim())] {
        let chat = new_chat(name, &[held("end")], &project, &workspace, cx);
        chat.begin(message, cx);
    }
    edit_readme(&project, &workspace, cx);

    let asked = TestAppContext::update(cx, ask_before_quit);
    cx.run_until_parked();
    let (agents, names) = cx.pending_prompt().expect("the agents");
    assert_eq!(agents, "2 agents are still working");
    let names: Vec<&str> = names.lines().take(2).collect();
    let cut = "Rename the settings Rename the settings Rename the…";
    assert_eq!(names, ["Port the parser", cut]);
    cx.simulate_prompt_answer("Quit Anyway");
    cx.run_until_parked();
    let (file, _) = cx.pending_prompt().expect("the file");
    assert!(file.contains("README.md"), "{file}");
    drop(asked);
}
