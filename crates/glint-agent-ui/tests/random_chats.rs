//! Two to four agent chats whose turns start, ask for permission and end in a random order, and are
//! looked at now and then. After every step each chat's activity (what its tab draws), its row in
//! the chats list and the title bar's count of chats that need the person agree with a plain model
//! of the chats, and a chat whose activity changed told its tab (one `Activity`).
//!
//! The agents are stand-in CLIs (`glint_agent::fake`) held at gates, so the steps happen
//! in the order the seed chose, whatever the machine's speed. They are shell scripts:
//! the test runs on Unix only.
//!
//! Replay a failure with the seed it prints:
//! `SEED=<seed> cargo test -p glint-agent-ui random_chat_turns`.
#![cfg(unix)]

use crate::common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_agent::Decision;
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::chats_list::{self, State};
use glint_agent_ui::agent::{Activity, AgentEvent, AgentView};
use glint_platform::seeds::Rng;
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::TempDir;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window,
    WindowOptions, div, px, size,
};

/// A window with no chat in it: in front, it keeps every chat out of sight.
struct Away;

impl Render for Away {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn activate(cx: &mut TestAppContext, window: AnyWindowHandle) {
    if let Err(error) = cx.update_window(window, |_, window, cx| {
        window.activate_window();
        window.render_frame(cx);
    }) {
        panic!("the window: {error:?}");
    }
    cx.run_until_parked();
}

/// One chat: its window, its stand-in's folder, the turns its script holds, and what the
/// model says of it.
struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    dir: TempDir,
    /// For each turn of the script, whether it asks for a permission first.
    turns: Vec<bool>,
    /// The turn running or next.
    turn: usize,
    /// The running turn opened its "ask" gate (and asked).
    asked: bool,
    activity: Activity,
    /// The tab's notices since the last step.
    told: Rc<RefCell<usize>>,
}

/// A stand-in that answers `turns` turns, each held at gates until the test opens them.
fn script(dir: &std::path::Path, session: &str, turns: &[bool]) -> String {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(session),
    ];
    for (k, &asks) in turns.iter().enumerate() {
        steps.push(Step::Read);
        if asks {
            steps.push(Step::Wait(format!("ask-{k}")));
            steps.push(Step::Say(format!(
                r#"{{"type":"assistant","message":{{"id":"m{k}","content":[{{"type":"tool_use","id":"t{k}","name":"Bash","input":{{"command":"ls"}}}}]}}}}"#
            )));
            steps.push(Step::Say(format!(
                r#"{{"type":"control_request","request_id":"p{k}","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"ls"}},"tool_use_id":"t{k}"}}}}"#
            )));
            steps.push(Step::Read);
        }
        steps.push(Step::Wait(format!("end-{k}")));
        steps.push(Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
        ));
    }
    steps.push(Step::Read);
    match fake::write(dir, &steps) {
        Ok(path) => path.display().to_string(),
        Err(error) => panic!("the stand-in: {error}"),
    }
}

fn open_gate(chat: &Chat, gate: String) {
    if let Err(error) = fake::open_gate(chat.dir.path(), &gate) {
        panic!("the gate {gate}: {error}");
    }
}

/// Lets the chats take in their agents' lines until `done` holds of `chat`.
fn until(
    cx: &mut TestAppContext,
    chats: &[Chat],
    chat: usize,
    what: &str,
    done: impl Fn(&AgentView) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.run_until_parked();
        cx.update(|cx| {
            for chat in chats {
                chat.view.update(cx, |view, cx| view.pump(cx));
            }
        });
        for chat in chats {
            if let Err(error) =
                cx.update_window(chat.window, |_, window, cx| window.render_frame(cx))
            {
                panic!("the window: {error:?}");
            }
        }
        if cx.update(|cx| done(chats[chat].view.read(cx))) {
            return;
        }
        assert!(
            started.elapsed() < HANG_GUARD,
            "chat {chat}: {what} never came"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test(iterations = 20)]
fn random_chat_turns_agree_everywhere(cx: &mut TestAppContext) {
    let mut rng = Rng::new(cx.executor().rng().random::<u64>());
    common::setup(cx);
    cx.executor().allow_parking();
    let away = WindowOptions::default();
    let (away, _) = glint_ui::testing::open_window(cx, away, |_, cx| cx.new(|_| Away));
    let mut chats: Vec<Chat> = Vec::new();
    for n in 0..rng.in_range(2..5) {
        let dir = match TempDir::new(&format!("random-chats-{n}")) {
            Ok(dir) => dir,
            Err(error) => panic!("a folder: {error}"),
        };
        let turns: Vec<bool> = (0..rng.in_range(1..4)).map(|_| rng.chance(50)).collect();
        let program = script(dir.path(), &format!("random-{n}"), &turns);
        let (window, view) = common::show_chat(cx, size(px(700.), px(500.)), |window, cx| {
            cx.new(|cx| AgentView::new(None, &program, window, cx))
        });
        let told = Rc::new(RefCell::new(0));
        let sink = told.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &AgentEvent, _| {
                if matches!(event, AgentEvent::TitleChanged) {
                    *sink.borrow_mut() += 1;
                }
            })
            .detach();
        });
        chats.push(Chat {
            window,
            view,
            dir,
            turns,
            turn: 0,
            asked: false,
            activity: Activity::Idle,
            told,
        });
    }
    // Every chat is out of sight until the test looks at one.
    activate(cx, away);

    let mut log: Vec<String> = Vec::new();
    for step in 0..30 {
        let c = rng.below(chats.len());
        let before: Vec<Activity> = chats.iter().map(|chat| chat.activity).collect();
        for chat in &chats {
            *chat.told.borrow_mut() = 0;
        }
        let chat = &chats[c];
        let k = chat.turn;
        match chat.activity {
            Activity::Idle if k < chat.turns.len() => {
                log.push(format!("chat {c} sends turn {k}"));
                let text = format!("turn {k}");
                cx.update(|cx| chat.view.update(cx, |view, cx| view.send(&text, cx)));
                until(cx, &chats, c, "its turn", |view| {
                    view.session().thread().is_running()
                });
                chats[c].activity = Activity::Working;
            }
            Activity::Working if chat.turns[k] && !chat.asked => {
                log.push(format!("chat {c} asks in turn {k}"));
                open_gate(chat, format!("ask-{k}"));
                until(cx, &chats, c, "its question", |view| {
                    !view.session().thread().pending_permissions().is_empty()
                });
                chats[c].asked = true;
                chats[c].activity = Activity::Waiting;
            }
            Activity::Waiting => {
                log.push(format!("chat {c}: the person allows"));
                let request = cx.update(|cx| {
                    chat.view.read(cx).session().thread().pending_permissions()[0].clone()
                });
                cx.update(|cx| {
                    chat.view.update(cx, |view, cx| {
                        view.decide(
                            &request.request_id,
                            Decision::Allow {
                                input: request.request.input.clone(),
                                permissions: Vec::new(),
                            },
                            cx,
                        )
                    })
                });
                until(cx, &chats, c, "the answer", |view| {
                    view.session().thread().pending_permissions().is_empty()
                });
                chats[c].activity = Activity::Working;
            }
            Activity::Working => {
                log.push(format!("chat {c} ends turn {k}"));
                open_gate(chat, format!("end-{k}"));
                until(cx, &chats, c, "its turn's end", |view| {
                    !view.session().thread().is_running()
                });
                let chat = &mut chats[c];
                chat.turn += 1;
                chat.asked = false;
                // It ended out of sight: news until the person looks.
                chat.activity = Activity::Finished;
            }
            _ => {
                log.push(format!("the person looks at chat {c}"));
                activate(cx, chat.window);
                activate(cx, away);
                if chats[c].activity == Activity::Finished {
                    chats[c].activity = Activity::Idle;
                }
            }
        }
        cx.run_until_parked();

        let context = || format!("step {step}; steps {log:#?}");
        let list = cx.update(chats_list::chats);
        let waiting = chats
            .iter()
            .filter(|chat| chat.activity == Activity::Waiting)
            .count();
        assert_eq!(
            cx.update(|cx| list.read(cx).waiting()),
            waiting,
            "the title bar's count; {}",
            context()
        );
        for (n, chat) in chats.iter().enumerate() {
            let (activity, snapshot) = cx.update(|cx| {
                (
                    chat.view.read(cx).activity(),
                    list.read(cx).snapshot(&chat.view).cloned(),
                )
            });
            assert_eq!(activity, chat.activity, "chat {n}'s tab; {}", context());
            // A chat that never changed has told the list nothing yet: it is idle there.
            let listed = snapshot.map_or(Activity::Idle, |snapshot| snapshot.activity);
            assert_eq!(
                State::of(listed),
                State::of(chat.activity),
                "chat {n}'s row; {}",
                context()
            );
            if before[n] != chat.activity {
                assert!(
                    *chat.told.borrow() > 0,
                    "chat {n} went {:?} -> {:?} without telling its tab; {}",
                    before[n],
                    chat.activity,
                    context()
                );
            }
        }
    }
    // The stand-ins end with the test's folders.
    for chat in &chats {
        for k in chat.turn..chat.turns.len() {
            fake::open_gate(chat.dir.path(), &format!("ask-{k}")).ok();
            fake::open_gate(chat.dir.path(), &format!("end-{k}")).ok();
        }
    }
}
