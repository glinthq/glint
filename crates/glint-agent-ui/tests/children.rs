//! Chats an agent starts, in the chat view: what each tool of Glint's server does, and how a chat
//! hears of the chats it started.
//!
//! The tools are called as the server hands them over (`children::called`); the server itself
//! is tested in glint-agent. Every chat's agent is a stand-in CLI held at gates, a shell
//! script: the tests run on Unix only.
#![cfg(unix)]

use crate::common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use common::{frame, open, record, with_window};
use glint_agent::acp::launch::ServerEntry;
use glint_agent::children::access::Step as Access;
use glint_agent::children::letters::{self, Came, Told};
use glint_agent::children::server::{Answer, Request};
use glint_agent::children::tools::{Call, LONGEST_WAIT, Start};
use glint_agent::fake::{self, Step};
use glint_agent::history::SessionSummary;
use glint_agent::mcp::{McpServer, Origin};
use glint_agent::{Agent, Decision, EntryKind, PermissionMode, Profile};
use glint_agent_ui::agent::children::{self, WAITS_AFTER};
use glint_agent_ui::agent::mcp::{self, McpConfig};
use glint_agent_ui::agent::terminal_chat::Offer;
use glint_agent_ui::agent::{AgentEvent, AgentView, Place, WorktreeOptions, chats_list, switch};
use glint_platform::remote::{Carrier, Machine, Shell};
use glint_platform::timing::HANG_GUARD;
use glint_settings::settings::SwitchOnLimit;
use glint_tools::agents::{self, AgentInfo, Agents, Pick};
use glint_tools::test_support::{TempDir, at_row, git, git_options, init_repo, write};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable, IntoElement,
    Modifiers, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext,
    WeakEntity, Window, div,
};

// ----- the stand-ins -----

/// A stand-in Claude Code that starts the session `session`, then does `turns`.
fn claude(session: &str, turns: Vec<Vec<Step>>) -> Vec<Step> {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started(session),
    ];
    // The first message is read before the session starts, as Claude Code does.
    for (n, turn) in turns.into_iter().enumerate() {
        if n > 0 {
            steps.push(Step::Read);
        }
        steps.extend(turn);
    }
    steps
}

fn says(text: &str) -> Step {
    let text = serde_json::Value::String(text.to_owned());
    Step::Say(format!(
        r#"{{"type":"assistant","message":{{"id":"m-{}","content":[{{"type":"text","text":{text}}}]}}}}"#,
        text.as_str().map_or(0, str::len)
    ))
}

fn ends() -> Step {
    Step::Say(r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into())
}

/// A turn that ends with `reply` once the test opens `gate`.
fn turn(gate: &str, reply: &str) -> Vec<Step> {
    vec![Step::Wait(gate.into()), says(reply), ends()]
}

/// A turn that answers at once.
fn quick(reply: &str) -> Vec<Step> {
    vec![says(reply), ends()]
}

/// Asks for a permission once the test opens `gate`, and goes on when it is answered: a message
/// that comes meanwhile is no answer.
fn asks(gate: &str, id: &str) -> Vec<Step> {
    vec![
        Step::Wait(gate.into()),
        Step::Say(format!(
            r#"{{"type":"assistant","message":{{"id":"m-{id}","content":[{{"type":"tool_use","id":"t-{id}","name":"Bash","input":{{"command":"ls"}}}}]}}}}"#
        )),
        Step::Say(format!(
            r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"ls"}},"tool_use_id":"t-{id}"}}}}"#
        )),
        Step::ReadFor(format!(r#""request_id":"{id}""#)),
    ]
}

/// A request to an ACP agent, and its answer to that.
fn asked(method: &str) -> Step {
    Step::ReadFor(format!(r#""method":"{method}""#))
}

fn result(result: &str) -> Step {
    Step::Say(format!(
        r#"{{"jsonrpc":"2.0","id":{{id}},"result":{result}}}"#
    ))
}

/// What an ACP agent says of a session it opened, and of a turn that ended by itself.
const SESSION: &str = r#"{"sessionId":"s-1"}"#;
const END_TURN: &str = r#"{"stopReason":"end_turn"}"#;

/// A stand-in Cursor that opens `session`, then does each of `turns` once it is asked.
fn cursor(session: &str, turns: Vec<Vec<Step>>) -> Vec<Step> {
    let mut steps = vec![
        asked("initialize"),
        result(r#"{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}"#),
        asked("session/new"),
        result(session),
    ];
    for turn in turns {
        steps.push(asked("session/prompt"));
        steps.extend(turn);
    }
    steps
}

// ----- the world -----

/// A chat that may start chats, in a window, and the stand-ins its children run on.
struct World {
    folder: TempDir,
    root: PathBuf,
    window: AnyWindowHandle,
    parent: Entity<AgentView>,
    programs: Programs,
    made: Made,
}

/// What the next started chats run on: the first is the next one's.
type Programs = Rc<RefCell<VecDeque<String>>>;
/// The chats the app opened for the tools. Weak: what keeps a started chat is what is tested.
type Made = Rc<RefCell<Vec<WeakEntity<AgentView>>>>;

/// The parent's folder of stand-in files.
const PARENT: &str = "parent";

fn world(cx: &mut TestAppContext, turns: Vec<Vec<Step>>) -> World {
    let folder = TempDir::new("children").expect("a folder");
    let root = folder.path().join("project");
    std::fs::create_dir_all(&root).expect("the project");
    world_in(cx, folder, root, Place::Local, turns)
}

/// A parent whose first message makes it a worktree: its messages wait for a snapshot of it.
fn worktree_world(cx: &mut TestAppContext, turns: Vec<Vec<Step>>) -> World {
    let folder = TempDir::new("children-tree").expect("a folder");
    let root = repository(&folder);
    let world = world_in(cx, folder, root, Place::Worktree, turns);
    world.until(cx, "the repository read", |cx| {
        world.parent.read(cx).place() == Place::Worktree
    });
    world
}

fn world_in(
    cx: &mut TestAppContext,
    folder: TempDir,
    root: PathBuf,
    place: Place,
    turns: Vec<Vec<Step>>,
) -> World {
    cx.executor().allow_parking();
    let program = fake::write(&folder.path().join(PARENT), &claude("parent-1", turns))
        .expect("the stand-in")
        .display()
        .to_string();
    let (window, parent) = open_chat(cx, &root, &program, place);
    let (programs, made) = (Programs::default(), Made::default());
    // What the app does: a chat in the parent's project and window, in no tab.
    let (its_programs, its_made, its_root) = (programs.clone(), made.clone(), root.clone());
    cx.update(|cx| {
        children::set_child_chats(true, 4, cx);
        children::open_chats_with(
            Rc::new(move |_, cx| {
                let program = its_programs.borrow_mut().pop_front()?;
                let chat = window
                    .update(cx, |_, window, cx| {
                        cx.new(|cx| {
                            let root = Some(its_root.clone());
                            let mut view = AgentView::new(root, &program, window, cx);
                            view.set_codex_program(&program, window, cx);
                            view.set_cursor_program(&program, window, cx);
                            view.set_worktree_options(options(), Place::Local, cx);
                            view
                        })
                    })
                    .ok()?;
                its_made.borrow_mut().push(chat.downgrade());
                Some(chat)
            }),
            cx,
        );
    });
    World {
        folder,
        root,
        window,
        parent,
        programs,
        made,
    }
}

fn open_chat(
    cx: &mut TestAppContext,
    root: &Path,
    program: &str,
    place: Place,
) -> (AnyWindowHandle, Entity<AgentView>) {
    let (root, program) = (root.to_path_buf(), program.to_owned());
    open(cx, move |window, cx| {
        let mut view = AgentView::new(Some(root), &program, window, cx);
        view.set_worktree_options(options(), place, cx);
        view
    })
}

fn options() -> WorktreeOptions {
    WorktreeOptions {
        git: git_options(),
        ..Default::default()
    }
}

/// A repository with one commit on main, in `folder`.
fn repository(folder: &TempDir) -> PathBuf {
    let root = folder.path().join("project");
    std::fs::create_dir_all(&root).expect("the project");
    init_repo(&root).expect("a repository");
    write(&root, "a.txt", "a\n").expect("a file");
    git(&root, &["add", "-A"]).expect("git add");
    git(&root, &["commit", "-q", "-m", "init"]).expect("git commit");
    root
}

impl World {
    /// The next started chat runs on a stand-in that does `turns`, its files in `name`.
    fn next_child(&self, name: &str, turns: Vec<Vec<Step>>) {
        self.next_program(name, claude(&format!("{name}-1"), turns));
    }

    fn next_program(&self, name: &str, steps: Vec<Step>) {
        let path = fake::write(&self.folder.path().join(name), &steps).expect("the stand-in");
        self.programs
            .borrow_mut()
            .push_back(path.display().to_string());
    }

    fn open_gate(&self, name: &str, gate: &str) {
        fake::open_gate(&self.folder.path().join(name), gate).expect("the gate");
    }

    /// The messages the stand-in in `name` was sent, as text.
    fn sent_to(&self, name: &str) -> Vec<String> {
        messages(&fake::received(&self.folder.path().join(name)))
    }

    /// The lines the stand-in in `name` was sent, as they came.
    fn lines_to(&self, name: &str) -> Vec<String> {
        fake::received(&self.folder.path().join(name))
    }

    /// Goes on for a while, for what must not come.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..20 {
            self.go_round(cx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What Glint told the parent, message by message.
    fn told_parent(&self) -> Vec<Vec<Told>> {
        self.sent_to(PARENT)
            .iter()
            .filter_map(|message| letters::read_results(message))
            .collect()
    }

    /// What Glint told the parent of the started chat `chat`, end by end: "finished: Done.".
    fn told_of(&self, chat: &str) -> Vec<String> {
        let told = self.told_parent().into_iter().flatten();
        let of_it = told.filter(|told| told.chat == chat);
        of_it
            .map(|told| format!("{}: {}", told.came.as_str(), told.reply))
            .collect()
    }

    /// The `n`th started chat.
    fn child(&self, n: usize) -> Entity<AgentView> {
        self.made.borrow()[n].upgrade().expect("the chat is open")
    }

    /// Calls a tool as the parent's agent.
    fn call(&self, cx: &mut TestAppContext, call: Call) -> Answer {
        call_as(cx, &self.parent, call)
    }

    /// Calls a tool that answers at once.
    fn ask(&self, cx: &mut TestAppContext, call: Call) -> Result<String, String> {
        let answer = self.call(cx, call);
        let mut now = None;
        self.until(cx, "an answer", |_| {
            now = answer.now();
            now.is_some()
        });
        match now {
            Some((text, false)) => Ok(text),
            Some((text, true)) => Err(text),
            None => unreachable!("until it came"),
        }
    }

    /// Starts a chat with `prompt`, the rest as the parent's.
    fn start(&self, cx: &mut TestAppContext, prompt: &str) -> String {
        self.ask(cx, start(prompt)).expect("it starts")
    }

    /// Lets every chat take in what its agent said until `done`.
    fn until(&self, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&App) -> bool) {
        let started = Instant::now();
        loop {
            self.go_round(cx);
            if cx.update(|cx| done(cx)) {
                return;
            }
            assert!(started.elapsed() < HANG_GUARD, "{what} never came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn go_round(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        let chats: Vec<Entity<AgentView>> = std::iter::once(self.parent.clone())
            .chain(self.made.borrow().iter().filter_map(WeakEntity::upgrade))
            .collect();
        for chat in &chats {
            cx.update(|cx| chat.update(cx, |chat, cx| chat.pump(cx)));
        }
        frame(cx, self.window);
        cx.run_until_parked();
    }

    /// The person writes to the parent, and its turn runs.
    fn write(&self, cx: &mut TestAppContext, text: &str) {
        cx.update(|cx| self.parent.update(cx, |chat, cx| chat.send(text, cx)));
        let sent = self.sent_to(PARENT).len();
        self.until(cx, "the parent's turn", |cx| {
            runs(&self.parent, cx) && self.sent_to(PARENT).len() >= sent
        });
    }

    /// The parent had a turn that ended well: from now on it is told by itself.
    fn write_and_rest(&self, cx: &mut TestAppContext) {
        cx.update(|cx| self.parent.update(cx, |chat, cx| chat.send("Hello", cx)));
        self.until(cx, "the parent's first turn", |cx| {
            ends_of(&self.parent, cx) == 1
        });
    }

    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        rows(cx, &self.parent)
    }

    /// The `n`th started chat has had `turns` turns.
    fn child_ended(&self, cx: &mut TestAppContext, n: usize, turns: usize) {
        let child = self.child(n);
        self.until(cx, "the child's end", |cx| ends_of(&child, cx) == turns);
    }

    /// Starts the chat "Part a" for each of `names`: it says "a is done." once its gate "end"
    /// opens.
    fn parts(&self, cx: &mut TestAppContext, names: &[&str]) {
        for name in names {
            self.next_child(name, vec![turn("end", &format!("{name} is done."))]);
            self.start(cx, &format!("Part {name}"));
        }
    }

    /// The `n`th started chat, `name` of [`World::parts`], ends.
    fn part_ends(&self, cx: &mut TestAppContext, n: usize, name: &str) {
        self.open_gate(name, "end");
        self.child_ended(cx, n, 1);
    }

    /// The person stops the parent, which has had `turns` turns by then.
    fn stop_parent(&self, cx: &mut TestAppContext, turns: usize) {
        cx.update(|cx| self.parent.update(cx, |chat, cx| chat.stop(cx)));
        self.until(cx, "the stop", |cx| ends_of(&self.parent, cx) == turns);
    }

    /// The parent's turn, which runs until the gate "end", ends, and what came of its children
    /// goes to it in its next one: it has had `turns` turns then.
    fn parent_ends(&self, cx: &mut TestAppContext, turns: usize) {
        self.open_gate(PARENT, "end");
        self.until(cx, "the parent told", |cx| {
            ends_of(&self.parent, cx) == turns
        });
    }
}

fn call_as(cx: &mut TestAppContext, chat: &Entity<AgentView>, call: Call) -> Answer {
    let (request, answer) = cx.update(|cx| Request::new(chat.read(cx).chats_token(), call));
    cx.update(|cx| children::called(request, cx));
    answer
}

fn start(prompt: &str) -> Call {
    Call::Start(starting(prompt))
}

fn stop(chat: &str) -> Call {
    Call::Stop { chat: chat.into() }
}

/// A turn that runs until the person stops it.
fn stopped() -> Vec<Step> {
    vec![
        Step::ReadFor(r#""subtype":"interrupt""#.into()),
        Step::Say(
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5}"#
                .into(),
        ),
    ]
}

/// The accounts and added agents of this machine.
fn has_agents(cx: &mut TestAppContext, added: Vec<AgentInfo>, profiles: Vec<Profile>) {
    cx.update(|cx| {
        agents::set_agents(
            Agents {
                added,
                folders: None,
                registry: String::new(),
                profiles,
            },
            cx,
        )
    });
}

fn profile(folder: &TempDir, id: &str, model: Option<&str>) -> Profile {
    let place = folder.path().join(format!("claude-{id}"));
    std::fs::create_dir_all(&place).expect("the profile's folder");
    Profile {
        id: id.into(),
        name: format!("Claude {id}"),
        agent: Agent::Claude,
        folder: place,
        model: model.map(str::to_owned),
    }
}

/// A started chat in a window: the app draws it once the person opens it.
struct Shows(Entity<AgentView>);

impl Render for Shows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

impl Focusable for Shows {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.focus_handle(cx)
    }
}

/// What is in the field of the started chat `chat`, once the person has opened it.
fn draft_of(cx: &mut TestAppContext, chat: &Entity<AgentView>) -> String {
    let shown = chat.clone();
    open(cx, move |_, _| Shows(shown));
    cx.update(|cx| chat.read(cx).draft(cx))
}

fn starting(prompt: &str) -> Start {
    Start {
        prompt: prompt.into(),
        title: None,
        agent: None,
        model: None,
        effort: None,
        access: None,
        worktree: false,
    }
}

/// Starts a chat of Cursor's.
fn start_cursor(prompt: &str) -> Call {
    Call::Start(Start {
        agent: Some("cursor".into()),
        ..starting(prompt)
    })
}

/// Starts a chat in a worktree of its own.
fn start_apart(prompt: &str) -> Call {
    Call::Start(Start {
        worktree: true,
        ..starting(prompt)
    })
}

/// The person allows what `chat` asks for.
fn allow(chat: &Entity<AgentView>, cx: &mut App) {
    let request = chat.read(cx).session().thread().pending_permissions()[0].clone();
    let decision = Decision::Allow {
        input: request.request.input.clone(),
        permissions: Vec::new(),
    };
    chat.update(cx, |chat, cx| {
        chat.decide(&request.request_id, decision, cx)
    });
}

fn waiting(all: bool) -> Call {
    Call::Wait {
        chats: None,
        all,
        timeout: LONGEST_WAIT,
    }
}

fn read(chat: &str) -> Call {
    Call::Read {
        chat: chat.into(),
        from: 0,
    }
}

fn write_to(chat: &str, message: &str) -> Call {
    Call::Send {
        chat: chat.into(),
        message: message.into(),
    }
}

/// The user messages among what a stand-in Claude Code read, in order.
fn messages(received: &[String]) -> Vec<String> {
    received
        .iter()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|line| line["type"] == "user")
        .filter_map(|line| {
            let content = &line["message"]["content"];
            match content.as_str() {
                Some(text) => Some(text.to_owned()),
                None => content[0]["text"].as_str().map(str::to_owned),
            }
        })
        .collect()
}

fn runs(chat: &Entity<AgentView>, cx: &App) -> bool {
    chat.read(cx).session().thread().is_running()
}

fn ends_of(chat: &Entity<AgentView>, cx: &App) -> usize {
    let entries = chat.read(cx).session().thread().entries();
    entries
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
        .count()
}

fn rows(cx: &mut TestAppContext, chat: &Entity<AgentView>) -> Vec<String> {
    cx.update(|cx| {
        chat.read(cx)
            .news_rows(cx)
            .into_iter()
            .map(|row| row.text)
            .collect()
    })
}

fn summary(folder: &Path, id: &str, title: &str) -> SessionSummary {
    let path = folder.join(format!("{id}.jsonl"));
    let lines = format!(
        "{}\n{}\n",
        serde_json::json!({"type": "user", "sessionId": id, "uuid": "u-1",
            "message": {"role": "user", "content": title}}),
        serde_json::json!({"type": "assistant", "sessionId": id, "uuid": "u-2",
            "message": {"id": "m-1", "role": "assistant",
                "content": [{"type": "text", "text": "Said before."}]}}),
    );
    std::fs::write(&path, lines).expect("the transcript");
    SessionSummary {
        id: id.into(),
        title: title.into(),
        modified: SystemTime::now(),
        path,
        agent: Agent::Claude,
        folder: folder.to_path_buf(),
        branch: None,
        profile: None,
        machine: None,
    }
}

/// Glint's own server in `chat`: its name and the token it is given.
fn glints(chat: &Entity<AgentView>, cx: &mut TestAppContext) -> Option<(String, String)> {
    cx.run_until_parked();
    cx.update(|cx| {
        let servers = &chat.read(cx).session().mcp().servers;
        let mut own = servers
            .iter()
            .filter(|server| server.origin == Origin::Glint);
        let first = own.next().map(|server| {
            let token = server.env.get("GLINT_CHATS_TOKEN").cloned();
            (server.name.clone(), token.unwrap_or_default())
        });
        assert!(own.next().is_none(), "given once");
        first
    })
}

fn set_mode(cx: &mut TestAppContext, chat: &Entity<AgentView>, label: &str) {
    cx.update(|cx| {
        chat.update(cx, |chat, cx| {
            let modes = chat.mode_menu().1;
            let at = modes.iter().position(|(name, ..)| name == label);
            chat.pick_mode(at.unwrap_or_else(|| panic!("{label} in {modes:?}")), cx);
        })
    });
}

// ----- the criteria -----

#[gpui_kit::test]
fn who_gets_the_tools(cx: &mut TestAppContext) {
    let world = world(cx, vec![]);
    let (_, other) = open_chat(cx, &world.root, "/nonexistent/claude", Place::Local);
    assert_eq!(glints(&world.parent, cx), None, "no server runs yet");
    cx.update(|cx| children::serve("/Applications/Glint".into(), cx))
        .expect("the server");

    // Every chat, under a token of its own.
    let own = glints(&world.parent, cx).expect("the parent's");
    let others = glints(&other, cx).expect("the other's");
    assert_eq!((own.0.as_str(), others.0.as_str()), ("glint", "glint"));
    assert_ne!(own.1, others.1);
    let token = cx.update(|cx| world.parent.read(cx).chats_token().to_owned());
    assert_eq!(own.1, token);

    // A started chat starts none.
    world.next_child("child", vec![turn("end", "Done.")]);
    world.start(cx, "Look around");
    let child = world.child(0);
    assert_eq!(glints(&child, cx), None);
    let refused = call_as(cx, &child, start("Deeper"))
        .now()
        .expect("an answer");
    assert!(refused.1, "{refused:?}");

    // One with the person's own server of that name: Glint's steps aside.
    let persons = McpServer::local("Glint", "/bin/true", &[]);
    cx.update(|cx| {
        mcp::set_config(
            McpConfig {
                servers: vec![persons],
                found: [("/bin/true".to_owned(), Some("/bin/true".into()))].into(),
                ..McpConfig::default()
            },
            cx,
        )
    });
    assert_eq!(glints(&other, cx).expect("still given").0, "glint-chats");
    cx.update(|cx| mcp::set_config(McpConfig::default(), cx));

    // An agent on another machine cannot reach this one's server.
    let remote = glint_agent::remote::Remote {
        machine: Machine {
            ssh: "/nonexistent/ssh".into(),
            target: "pc".into(),
            platform: glint_platform::Platform::Linux,
            shell: Shell::Posix,
            carrier: Carrier::Ssh,
        },
        id: "pc".into(),
        name: "Home PC".into(),
        cwd: "work".into(),
        folder: "work".into(),
        claude: String::new(),
        codex: String::new(),
        session: None,
        max: 0,
        chat: false,
    };
    let (_, far) = open_chat(cx, &world.root, "/nonexistent/claude", Place::Local);
    assert!(glints(&far, cx).is_some());
    cx.update(|cx| far.update(cx, |chat, cx| chat.set_machine(remote, cx)));
    assert_eq!(glints(&far, cx), None);
    // The menu under its field, which says where a chat works, names that machine.
    let (label, rows) = cx.update(|cx| {
        let far = far.read(cx);
        let rows = far.where_rows().into_iter().map(|row| row.label);
        (far.where_label(), rows.collect::<Vec<_>>())
    });
    assert_eq!((&*label, rows), ("Home PC", vec!["Home PC".to_owned()]));

    // A terminal chat's program is given no servers.
    let (window, terminal) = open_chat(cx, &world.root, "/nonexistent/claude", Place::Local);
    assert!(glints(&terminal, cx).is_some());
    let offer = Offer {
        name: "Cat".into(),
        program: Some("/bin/cat".into()),
        args: Vec::new(),
        agent: None,
    };
    with_window(cx, window, &terminal, |chat, window, cx| {
        chat.start_terminal(&offer, window, cx)
    });
    assert_eq!(glints(&terminal, cx), None);

    // The setting turns it off for the chats that are open too.
    cx.update(|cx| children::set_child_chats(false, 4, cx));
    assert_eq!(glints(&world.parent, cx), None);
    let refused = world.ask(cx, start("Look around")).expect_err("it is off");
    assert!(refused.contains("glint.agent.childChats"), "{refused}");
    cx.update(|cx| children::set_child_chats(true, 4, cx));
    assert!(glints(&world.parent, cx).is_some());
}

#[gpui_kit::test]
fn an_agent_starts_a_chat(cx: &mut TestAppContext) {
    let world = world(cx, vec![]);
    set_mode(cx, &world.parent, "Auto accept edits");
    cx.update(|cx| {
        world.parent.update(cx, |chat, cx| {
            chat.set_model("sonnet", cx);
            chat.set_effort(Some("high"), cx);
        })
    });

    // What is not asked is as the parent has it.
    world.next_child("first", vec![turn("end", "Done.")]);
    let answer = world.start(cx, "Review the diff\n\nAll of it.");
    assert!(answer.contains("chat-1"), "{answer}");
    let child = world.child(0);
    world.until(cx, "the child's turn", |_| {
        world.sent_to("first").len() == 1
    });
    assert_eq!(world.sent_to("first"), ["Review the diff\n\nAll of it."]);
    let args = fake::args(&world.folder.path().join("first"));
    for expected in [
        "--model\nsonnet",
        "--permission-mode\nacceptEdits",
        "--effort\nhigh",
    ] {
        assert!(args.contains(expected), "{expected:?} in {args}");
    }
    cx.update(|cx| {
        let chat = child.read(cx);
        assert_eq!(chat.title().as_deref(), Some("Review the diff"));
        assert_eq!(chat.session().cwd(), world.root);
        assert!(chat.is_child() && !world.parent.read(cx).is_child());
        assert!(chat.parent_is_open(cx));
        // It lives in no tab: the record keeps it, and the list of chats knows it.
        assert!(children::is_held(&child, cx));
        let live = chats_list::chats(cx).read(cx).live();
        assert!(live.contains(&child));
    });

    // What is asked: another agent, its model, a title, fewer rights.
    let mut codex = fake::codex::handshake(true);
    codex.extend(fake::codex::next_turn("t-1"));
    world.next_program("second", codex);
    let answer = world
        .ask(
            cx,
            Call::Start(Start {
                title: Some("Second  opinion".into()),
                agent: Some("codex".into()),
                model: Some("gpt-5".into()),
                access: Some(Access::Read),
                ..starting("What is wrong here?")
            }),
        )
        .expect("it starts");
    assert!(
        answer.contains("chat-2") && answer.contains("only reads"),
        "{answer}"
    );
    let codex = world.child(1);
    world.until(cx, "Codex's turn", |cx| runs(&codex, cx));
    cx.update(|cx| {
        let chat = codex.read(cx);
        assert_eq!(chat.agent(), Agent::Codex);
        assert_eq!(chat.session().model(), "gpt-5");
        assert_eq!(chat.title().as_deref(), Some("Second opinion"));
    });

    // An agent Glint does not have is named, with those it has.
    let refused = world
        .ask(
            cx,
            Call::Start(Start {
                agent: Some("gemini-9".into()),
                ..starting("Hi")
            }),
        )
        .expect_err("no such agent");
    assert!(
        refused.contains("gemini-9") && refused.contains("codex"),
        "{refused}"
    );

    // With no window there is nowhere to start it.
    let refused = world.ask(cx, start("Hi")).expect_err("no window");
    assert!(refused.contains("no window"), "{refused}");

    // An agent that does not start is a chat that failed: its parent hears why.
    let missing = "/nonexistent/claude".to_owned();
    world.programs.borrow_mut().push_back(missing);
    world.start(cx, "Hi");
    world.until(cx, "the failure", |cx| {
        !world.parent.read(cx).news_rows(cx).is_empty()
    });
    assert_eq!(world.rows(cx), ["Hi failed"]);
    let why = world.ask(cx, read("chat-3")).expect("how it stands");
    assert!(why.contains("failed: ") && why.contains("Claude"), "{why}");

    let list = world.ask(cx, Call::List).expect("the list");
    for expected in [
        "chat-1 \"Review the diff\", Claude Code: works; edits files without asking",
        "chat-2 \"Second opinion\", Codex: works; only reads",
        "2 of at most 4 work now",
    ] {
        assert!(list.contains(expected), "{expected:?} in {list}");
    }
}

/// As many chats work at once as the setting says. One that ended makes room until it is written to
/// again, and two calls that come together count each other.
#[gpui_kit::test]
fn no_more_than_the_limit(cx: &mut TestAppContext) {
    let world = world(cx, vec![]);
    for n in 1..=4 {
        let turns = vec![turn("end", "Done."), turn("end-2", "Done.")];
        world.next_child(&format!("c{n}"), turns);
        world.start(cx, &format!("Part {n}"));
    }
    let no_room = |refused: String| {
        assert!(refused.contains("glint.agent.maxChildChats"), "{refused}");
    };
    world.next_child("c5", vec![turn("end", "Done.")]);
    no_room(world.ask(cx, start("Part 5")).expect_err("four work"));
    assert_eq!(world.made.borrow().len(), 4, "nothing was opened");

    // One ended: there is room, until the one that ended is written to again.
    world.part_ends(cx, 0, "c1");
    world.start(cx, "Part 5");
    let go_on = |chat: &str| write_to(chat, "Go on");
    no_room(world.ask(cx, go_on("chat-1")).expect_err("full again"));

    // The setting changes the number at once.
    let at_most = |number: usize, cx: &mut TestAppContext| {
        cx.update(|cx| children::set_child_chats(true, number, cx));
    };
    at_most(5, cx);
    world.ask(cx, go_on("chat-1")).expect("room for one");
    at_most(1, cx);
    world.next_child("c6", vec![turn("end", "Done.")]);
    no_room(world.ask(cx, start("Part 6")).expect_err("five work"));

    // Two that ended are written to together, with room for one.
    world.part_ends(cx, 1, "c2");
    world.part_ends(cx, 2, "c3");
    at_most(4, cx);
    let answers = cx.update(|cx| {
        let token = world.parent.read(cx).chats_token().to_owned();
        ["chat-2", "chat-3"].map(|chat| {
            let (request, answer) = Request::new(&token, go_on(chat));
            children::called(request, cx);
            answer
        })
    });
    let [first, second] = answers.map(|answer| answer.now().expect("an answer"));
    assert!(!first.1, "{first:?}");
    assert!(second.1, "{second:?}");
    no_room(second.0);
}

/// A child that finished wakes its parent, which hears of it once. While the parent's turn runs
/// what came of its children waits, and goes in one message after it.
#[gpui_kit::test]
fn a_child_wakes_its_parent(cx: &mut TestAppContext) {
    let turns = vec![
        quick("Hi."),
        quick("I see."),
        turn("end", "Started both."),
        quick("Both are in."),
    ];
    let world = world(cx, turns);
    world.write_and_rest(cx);
    world.next_child("child", vec![turn("end", "Two bugs: <a> & \"b\".")]);
    world.start(cx, "Look for bugs");
    // The person is writing: what is in the field stays there.
    with_window(cx, world.window, &world.parent, |chat, window, cx| {
        chat.set_draft("And also", window, cx)
    });
    world.open_gate("child", "end");
    world.until(cx, "the parent told", |cx| ends_of(&world.parent, cx) == 2);

    let told = world.told_parent();
    assert_eq!(told.len(), 1, "one message: {told:?}");
    let told = &told[0][0];
    assert_eq!(
        (told.chat.as_str(), told.title.as_str(), told.came),
        ("chat-1", "Look for bugs", Came::Finished)
    );
    assert_eq!(told.reply, "Two bugs: <a> & \"b\".");
    cx.update(|cx| {
        let chat = world.parent.read(cx);
        assert_eq!(chat.draft(cx), "And also");
        assert_eq!(
            chat.title().as_deref(),
            Some("Hello"),
            "its title is the person's words"
        );
    });
    // It is a card, not a bubble of the person's.
    let mut visual = VisualTestContext::from_window(world.window, cx);
    let entries = visual.update(|_, cx| {
        let thread = world.parent.read(cx).session().thread();
        let users = thread.entries().iter();
        users
            .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
    });
    let card: &'static str = format!("agent-results-{}", entries[1].0).leak();
    assert!(visual.debug_bounds(card).is_some(), "{card}");
    world.settle(cx);
    assert_eq!(world.told_parent().len(), 1, "told once");
    assert_eq!(world.rows(cx), Vec::<String>::new());

    world.write(cx, "Split it in two");
    world.parts(cx, &["a", "b"]);
    world.part_ends(cx, 1, "a");
    world.part_ends(cx, 2, "b");
    world.settle(cx);
    assert_eq!(world.told_parent().len(), 1, "its turn runs");
    assert_eq!(
        world.rows(cx),
        Vec::<String>::new(),
        "it will be told by itself"
    );
    world.parent_ends(cx, 4);
    let told = world.told_parent();
    assert_eq!(told.len(), 2, "both in one message");
    let replies: Vec<&str> = told[1].iter().map(|told| told.reply.as_str()).collect();
    assert_eq!(replies, ["a is done.", "b is done."]);
}

/// What came of the children of a parent the person stopped is rows over its field. × lets one go;
/// ↑, and the command that sends the oldest queued message, tell the parent of the first alone.
/// Going back to a message of the parent's does not wake it either.
#[gpui_kit::test]
fn a_stopped_parent_is_not_woken(cx: &mut TestAppContext) {
    let turns = vec![stopped(), stopped(), quick("I see."), stopped()];
    let world = world(cx, turns);
    world.write(cx, "Look for bugs");
    world.parts(cx, &["a", "b", "c", "d"]);
    world.stop_parent(cx, 1);
    for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
        world.part_ends(cx, n, name);
    }
    let finished = ["Part a finished", "Part b finished", "Part c finished"];
    assert_eq!(world.rows(cx), finished);
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new());

    let click = |button: &'static str, cx: &mut TestAppContext| {
        let mut visual = VisualTestContext::from_window(world.window, cx);
        let button = visual.debug_bounds(button).expect(button);
        visual.simulate_click(button.center(), Modifiers::none());
        frame(cx, world.window);
    };
    click("agent-news-remove-0", cx);
    assert_eq!(world.rows(cx), finished[1..]);
    let reply = world.ask(cx, read("chat-1")).expect("it still reads");
    assert!(reply.ends_with("a is done."), "{reply}");
    click("agent-news-now-0", cx);
    world.until(cx, "the parent told", |_| world.told_parent().len() == 1);
    world.stop_parent(cx, 2);
    assert_eq!(world.rows(cx), finished[2..]);
    let first_now = |chat: &mut AgentView, cx: &mut Context<AgentView>| {
        chat.send_first_queued_now(cx);
    };
    cx.update(|cx| world.parent.update(cx, first_now));
    world.until(cx, "the parent told", |cx| ends_of(&world.parent, cx) == 3);
    let told = world.told_parent().into_iter();
    let told: Vec<Vec<String>> = told
        .map(|told| told.into_iter().map(|told| told.reply).collect())
        .collect();
    assert_eq!(told, [["b is done."], ["c is done."]]);
    assert_eq!(world.rows(cx), Vec::<String>::new());

    world.write(cx, "And the rest");
    world.stop_parent(cx, 4);
    world.part_ends(cx, 3, "d");
    cx.update(|cx| {
        world.parent.update(cx, |chat, cx| {
            let first =
                chat.session().thread().entries().iter().find_map(|entry| {
                    matches!(entry.kind, EntryKind::User { .. }).then_some(entry.id)
                });
            chat.rewind_to(first.expect("its message"), cx);
        })
    });
    world.until(cx, "the going back", |cx| {
        let parent = world.parent.read(cx);
        !parent.going_back() && parent.session().thread().entries().is_empty()
    });
    world.settle(cx);
    assert_eq!(world.rows(cx), ["Part d finished"]);
    assert_eq!(world.told_parent().len(), 2);
}

#[gpui_kit::test]
fn a_child_that_needs_the_person(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi."), quick("I see."), quick("Fine.")]);
    world.write_and_rest(cx);
    let mut steps = asks("ask-1", "p1");
    steps.extend(asks("ask-2", "p2"));
    steps.extend([says("Done."), ends()]);
    world.next_child("child", vec![steps]);
    world.start(cx, "List the files");
    let child = world.child(0);
    let pending = |cx: &App| {
        let thread = child.read(cx).session().thread();
        thread
            .pending_permissions()
            .first()
            .map(|p| p.request_id.clone())
    };

    // Answered in time: no news. Its card says at once that it waits, and for what.
    let card = |cx: &mut TestAppContext| {
        cx.update(|cx| world.parent.read(cx).started_chat_says("chat-1", cx))
            .expect("its card")
    };
    assert_eq!(card(cx), ("Working".into(), String::new()));
    world.open_gate("child", "ask-1");
    world.until(cx, "the first question", |cx| pending(cx).is_some());
    let (state, about) = card(cx);
    assert!(state == "Needs you" && about.contains("ls"), "{about}");
    cx.executor()
        .advance_clock(WAITS_AFTER - Duration::from_secs(1));
    cx.update(|cx| allow(&child, cx));
    world.until(cx, "the answer", |cx| pending(cx).is_none());
    assert_eq!(card(cx), ("Working".into(), String::new()));
    cx.executor().advance_clock(WAITS_AFTER * 2);
    world.go_round(cx);
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new());

    // Not answered: the parent hears what it waits for.
    world.open_gate("child", "ask-2");
    world.until(cx, "the second question", |cx| pending(cx).is_some());
    cx.executor()
        .advance_clock(WAITS_AFTER + Duration::from_secs(1));
    world.until(cx, "the parent told", |cx| ends_of(&world.parent, cx) == 2);
    let told = world.told_parent();
    assert_eq!(told[0][0].came, Came::Waits, "{told:?}");
    assert!(told[0][0].about.contains("ls"), "{told:?}");

    // Nothing the parent can call answers it.
    world
        .ask(cx, write_to("chat-1", "Yes, allow it"))
        .expect("it is written to");
    world.until(cx, "the message", |_| {
        let lines = world.lines_to("child");
        lines.iter().any(|line| line.contains("Yes, allow it"))
    });
    world.settle(cx);
    assert!(
        cx.update(|cx| pending(cx)).is_some(),
        "only the person answers it"
    );
    cx.update(|cx| allow(&child, cx));
    world.until(cx, "its end told", |cx| ends_of(&world.parent, cx) == 3);
    let told = world.told_parent();
    assert_eq!((told.len(), told[1][0].came), (2, Came::Finished));
}

#[gpui_kit::test]
fn waiting_for_chats(cx: &mut TestAppContext) {
    let world = world(cx, vec![turn("end", "All three are in.")]);
    world.write(cx, "Split it in three");
    world.parts(cx, &["a", "b", "c"]);

    // The first end answers.
    let first = world.call(cx, waiting(false));
    world.go_round(cx);
    assert_eq!(first.now(), None);
    world.part_ends(cx, 0, "a");
    let (text, error) = first.now().expect("answered");
    assert!(!error && text.contains("a is done."), "{text}");
    assert!(
        text.contains("chat-2") && text.contains("chat-3"),
        "who works: {text}"
    );

    // `all`: the last does.
    let all = world.call(cx, waiting(true));
    world.part_ends(cx, 1, "b");
    assert_eq!(all.now(), None, "c works");
    world.part_ends(cx, 2, "c");
    let (text, _) = all.now().expect("answered");
    assert!(
        text.contains("b is done.") && text.contains("c is done."),
        "{text}"
    );
    assert!(!text.contains("a is done."), "told before: {text}");

    // Nothing works and nothing is new.
    let nothing = world.ask(cx, waiting(false)).expect("an answer");
    assert!(nothing.contains("None"), "{nothing}");
    // One named is answered with how it stands.
    let named = Call::Wait {
        chats: Some(vec!["chat-1".into()]),
        all: false,
        timeout: LONGEST_WAIT,
    };
    let stands = world.ask(cx, named).expect("an answer");
    assert!(stands.contains("a is done."), "{stands}");
    let unknown = Call::Wait {
        chats: Some(vec!["chat-9".into()]),
        all: false,
        timeout: LONGEST_WAIT,
    };
    let refused = world.ask(cx, unknown).expect_err("no such chat");
    assert!(
        refused.contains("chat-9") && refused.contains("chat-1"),
        "{refused}"
    );

    // The time is up.
    world.parts(cx, &["d"]);
    let slow = world.call(cx, waiting(false));
    cx.executor()
        .advance_clock(LONGEST_WAIT - Duration::from_secs(1));
    world.go_round(cx);
    assert_eq!(slow.now(), None);
    cx.executor().advance_clock(Duration::from_secs(1));
    world.go_round(cx);
    let (text, error) = slow.now().expect("answered");
    assert!(!error && text.contains("Not ended yet: chat-4"), "{text}");

    // What was told is not told again; what was not is, once the turn is over.
    world.part_ends(cx, 3, "d");
    let given_up = world.call(cx, waiting(false));
    assert!(given_up.now().is_some(), "d's end was news");
    world.open_gate(PARENT, "end");
    world.until(cx, "the parent's end", |cx| ends_of(&world.parent, cx) == 1);
    for _ in 0..10 {
        world.go_round(cx);
    }
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new());
}

/// A wait whose answer nobody reads takes no result with it: a call the agent gave up, one whose
/// turn the person stopped before a child ended, and one whose time runs out in a later turn.
#[gpui_kit::test]
fn a_wait_nobody_reads_loses_nothing(cx: &mut TestAppContext) {
    let turns = vec![stopped(), stopped(), turn("end", "On it."), quick("I see.")];
    let world = world(cx, turns);
    world.write(cx, "Look for bugs");
    world.parts(cx, &["a", "b", "c"]);
    let given_up = world.call(cx, waiting(false));
    given_up.give_up();
    let left = world.call(cx, waiting(true));
    world.part_ends(cx, 0, "a");
    assert_eq!((given_up.now(), left.now()), (None, None), "two work");
    world.stop_parent(cx, 1);
    assert_eq!(world.rows(cx), ["Part a finished"]);
    world.part_ends(cx, 1, "b");
    assert!(left.now().is_some_and(|(_, error)| error), "it is refused");
    assert_eq!(world.rows(cx), ["Part a finished", "Part b finished"]);

    world.write(cx, "Something else");
    let late = world.call(cx, waiting(true));
    world.stop_parent(cx, 2);
    world.write(cx, "And another thing");
    cx.executor()
        .advance_clock(LONGEST_WAIT + Duration::from_secs(1));
    world.go_round(cx);
    let (text, error) = late.now().expect("it is answered");
    assert!(error && !text.contains("a is done."), "{text}");
    world.parent_ends(cx, 4);
    let told = world.told_parent();
    let replies: Vec<&str> = told[0].iter().map(|told| told.reply.as_str()).collect();
    assert_eq!(replies, ["a is done.", "b is done."]);
}

/// `send_to_chat`. Claude Code takes the message into its turn, and a chat that rests starts one
/// with it. An ACP agent takes none into its turn: the message waits in the chat's queue, drawn as
/// its words with whose they are, and its pencil gives the words alone.
#[gpui_kit::test]
fn writing_to_a_child(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi.")]);
    world.write_and_rest(cx);
    let steered = vec![Step::Read, Step::Wait("end".into()), says("Both."), ends()];
    world.next_child("claude", vec![steered, turn("end-2", "More.")]);
    world.start(cx, "Look for bugs");
    let child = world.child(0);
    world.until(cx, "its turn", |_| world.sent_to("claude").len() == 1);
    let answer = world
        .ask(cx, write_to("chat-1", "Only in <src>"))
        .expect("taken");
    assert!(answer.contains("in the turn that runs"), "{answer}");
    world.until(cx, "the message", |_| world.sent_to("claude").len() == 2);
    let got = &world.sent_to("claude")[1];
    assert_eq!(
        letters::read_from_parent(got),
        Some(("Hello".into(), "Only in <src>".into())),
        "{got}"
    );
    world.part_ends(cx, 0, "claude");
    let answer = world
        .ask(cx, write_to("chat-1", "And in tests"))
        .expect("taken");
    assert!(answer.contains("works on it"), "{answer}");
    world.until(cx, "the next turn", |cx| runs(&child, cx));

    // One the person gave more rights than the parent has is not the parent's to write to.
    set_mode(cx, &child, "Bypass permissions");
    let refused = world
        .ask(cx, write_to("chat-1", "Delete it all"))
        .expect_err("it may do more");
    assert!(refused.contains("may do more"), "{refused}");
    set_mode(cx, &world.parent, "Bypass permissions");
    world
        .ask(cx, write_to("chat-1", "Go on"))
        .expect("the same rights");
    let refused = world
        .ask(cx, write_to("chat-7", "Hi"))
        .expect_err("no such chat");
    assert!(refused.contains("chat-7"), "{refused}");

    let turns = ["end", "end-2"].map(|gate| vec![Step::Wait(gate.into()), result(END_TURN)]);
    world.next_program("cursor", cursor(SESSION, turns.to_vec()));
    world.ask(cx, start_cursor("Look too")).expect("it starts");
    let child = world.child(1);
    world.until(cx, "Cursor's turn", |cx| runs(&child, cx));
    let queue = |words: &str, cx: &mut TestAppContext| {
        let answer = world.ask(cx, write_to("chat-2", words)).expect("taken");
        assert!(answer.contains("when its turn has ended"), "{answer}");
        cx.update(|cx| child.read(cx).queued()[0].id)
    };
    queue("Only in src", cx);
    world.part_ends(cx, 1, "cursor");
    world.until(cx, "the queued turn", |cx| runs(&child, cx));
    let list = world.ask(cx, Call::List).expect("the list");
    assert!(list.contains("chat-2 \"Look too\""), "{list}");
    let id = queue("And the tests", cx);
    let shown = child.clone();
    let (window, _) = open(cx, move |_, _| Shows(shown));
    let mut visual = VisualTestContext::from_window(window, cx);
    let from: &'static str = format!("agent-queued-from-{id}").leak();
    assert!(visual.debug_bounds(from).is_some(), "{from}");
    with_window(cx, window, &child, |chat, window, cx| {
        chat.edit_queued(id, window, cx)
    });
    assert_eq!(cx.update(|cx| child.read(cx).draft(cx)), "And the tests");
}

/// `stop_chat` ends the turn of a chat, and the workflow that outlived its turn. What the parent
/// stops itself is no news for it, and reads as stopped by it.
#[gpui_kit::test]
fn a_parent_stops_its_child(cx: &mut TestAppContext) {
    use glint_agent::fake::workflow;
    let world = world(cx, vec![quick("Hi.")]);
    world.write_and_rest(cx);
    let mut half = vec![says("Half of it.")];
    half.extend(stopped());
    world.next_child("turn", vec![half]);
    world.start(cx, "All of it");
    let mut works = workflow::launched("w1", "greet");
    works.extend(quick("Launched."));
    works.push(Step::ReadFor(r#""subtype":"stop_task""#.into()));
    works.push(workflow::ended("w1", "stopped"));
    world.next_child("workflow", vec![works]);
    world.start(cx, "Greet everyone");
    let [turn, workflow] = [world.child(0), world.child(1)];
    world.until(cx, "its first words", |cx| {
        let entries = turn.read(cx).session().thread().entries();
        entries.iter().any(
            |entry| matches!(&entry.kind, EntryKind::Text { text, .. } if text == "Half of it."),
        )
    });
    world.child_ended(cx, 1, 1);
    assert!(cx.update(|cx| workflow.read(cx).is_working()));

    for chat in ["chat-1", "chat-2"] {
        world.ask(cx, stop(chat)).expect("told to stop");
    }
    world.child_ended(cx, 0, 1);
    world.until(cx, "the workflow's end", |cx| {
        !workflow.read(cx).is_working()
    });
    world.settle(cx);
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new());
    assert_eq!(world.rows(cx), Vec::<String>::new());
    let answer = world.ask(cx, stop("chat-1")).expect("nothing to stop");
    assert!(answer.contains("does nothing now"), "{answer}");
    for (chat, said) in [("chat-1", "Half of it."), ("chat-2", "Launched.")] {
        let reply = world.ask(cx, read(chat)).expect("its words");
        assert!(
            reply.contains("stopped by you") && reply.ends_with(said),
            "{reply}"
        );
    }
}

/// A start that cannot be met starts nothing, and says why: one in a worktree of its own where
/// the project is no repository, and one with a model that the agent does not have. An agent that
/// said nothing of its models yet is asked first, and the parent hears of it. A model is found by
/// its name too.
#[gpui_kit::test]
fn a_start_that_cannot_be_met_starts_nothing(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi."), quick("I see.")]);
    world.write_and_rest(cx);
    let session = r#"{"sessionId":"s-1","configOptions":[{"id":"model","name":"Model","category":"model","type":"select","currentValue":"grok","options":[{"value":"grok","name":"Grok"},{"value":"default[]","name":"Auto"}]}]}"#;
    world.next_program("cursor", cursor(session, Vec::new()));
    let refused = world.ask(cx, start_apart("Try it another way"));
    let refused = refused.expect_err("the project is no repository");
    assert!(refused.contains("No worktree"), "{refused}");
    assert_eq!(world.made.borrow().len(), 0);

    let with = |model: &str| {
        Call::Start(Start {
            agent: Some("cursor".into()),
            model: Some(model.into()),
            ..starting("Look too")
        })
    };
    world.ask(cx, with("gpt-7")).expect("nothing is known yet");
    world.until(cx, "the parent told", |_| !world.told_parent().is_empty());
    let told = &world.told_parent()[0][0];
    assert_eq!(told.came, Came::Failed);
    let has = "Cursor has no model \"gpt-7\". It has: grok, Auto (default[]).";
    assert_eq!(told.about, has);
    let refused = world.ask(cx, with("gpt-7")).expect_err("known by now");
    assert_eq!(refused, format!("{has} Nothing was started."));

    let mut steps = cursor(session, Vec::new());
    steps.extend([
        Step::ReadFor(r#""value":"default[]""#.into()),
        result("{}"),
        asked("session/prompt"),
        Step::Wait("end".into()),
    ]);
    world.next_program("cursor-2", steps);
    world.ask(cx, with("auto")).expect("it has that one");
    let child = world.child(1);
    world.until(cx, "its turn", |_| {
        let mut lines = world.lines_to("cursor-2").into_iter();
        lines.any(|line| line.contains("session/prompt"))
    });
    let model = cx.update(|cx| child.read(cx).session().model().to_owned());
    assert_eq!(model, "default[]");
}

/// The parent is closed and opened again while Glint runs.
#[gpui_kit::test]
fn a_result_outlives_its_parent(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi.")]);
    world.write_and_rest(cx);
    world.next_child(
        "child",
        vec![turn("end", "Found it."), turn("end-2", "Nothing.")],
    );
    world.start(cx, "Look for it");
    let child = world.child(0);
    let World {
        folder,
        root,
        window,
        parent,
        ..
    } = world;
    let gone = parent.downgrade();
    drop(parent);
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("the window closes");
    cx.run_until_parked();
    assert!(gone.upgrade().is_none(), "the parent is closed");
    assert!(!cx.update(|cx| child.read(cx).parent_is_open(cx)));

    // The child goes on by itself.
    fake::open_gate(&folder.path().join("child"), "end").expect("the gate");
    let (elsewhere, other) = open_chat(cx, &root, "/nonexistent/claude", Place::Local);
    let started = Instant::now();
    while cx.update(|cx| ends_of(&child, cx)) == 0 {
        assert!(started.elapsed() < HANG_GUARD, "the child's end never came");
        cx.update(|cx| child.update(cx, |chat, cx| chat.pump(cx)));
        frame(cx, elsewhere);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }

    // Opened again, in another chat's place: the result is a row, and nothing starts.
    let summary = summary(folder.path(), "parent-1", "Hello");
    cx.update(|cx| other.update(cx, |chat, cx| chat.open_session(&summary, cx)));
    frame(cx, elsewhere);
    assert_eq!(rows(cx, &other), ["Look for it finished"]);
    assert!(!cx.update(|cx| runs(&other, cx)));
    assert!(cx.update(|cx| child.read(cx).parent_is_open(cx)));
    let answer = call_as(cx, &other, read("chat-1"))
        .now()
        .expect("an answer");
    assert!(answer.0.ends_with("Found it."), "{answer:?}");
    assert_eq!(rows(cx, &other), Vec::<String>::new(), "it was read");

    // The person closes the child: it ends, and its words stay.
    let events = record::<_, AgentEvent>(cx, &other);
    cx.update(|cx| {
        assert!(children::let_go(&child, cx));
        assert!(!children::is_held(&child, cx));
    });
    let gone = child.downgrade();
    drop(child);
    cx.run_until_parked();
    assert!(gone.upgrade().is_none(), "nothing keeps it");
    let list = call_as(cx, &other, Call::List).now().expect("an answer");
    assert!(list.0.contains("finished; closed"), "{list:?}");
    let refused = call_as(cx, &other, write_to("chat-1", "Go on"))
        .now()
        .expect("an answer");
    assert!(refused.1 && refused.0.contains("closed"), "{refused:?}");
    // Its card opens it from the past chats.
    cx.update(|cx| other.update(cx, |chat, cx| chat.open_child_chat("chat-1", cx)));
    let shown = events.borrow().iter().any(|event| {
        matches!(event, AgentEvent::ShowChat { chat: None, session: Some(session) } if session.id == "child-1")
    });
    assert!(shown, "{:?}", events.borrow());
}

/// Glint is started again.
#[gpui_kit::test]
fn the_family_comes_back(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi."), turn("end", "Go on.")]);
    let file = world.folder.path().join("data").join("child-chats.json");
    cx.update(|cx| children::keep_child_chats_in(Some(file.clone()), cx));
    world.write_and_rest(cx);
    world.write(cx, "Split it");
    world.next_child("a", vec![turn("end", "a is done.")]);
    world.start(cx, "Part a");
    world.next_child("b", vec![turn("end", "b is done.")]);
    world.start(cx, "Part b");
    world.open_gate("a", "end");
    world.child_ended(cx, 0, 1);
    let b = world.child(1);
    world.until(cx, "b's session", |cx| b.read(cx).summary().is_some());
    world.until(cx, "the record", |_| {
        std::fs::read_to_string(&file)
            .is_ok_and(|text| text.contains("a is done.") && text.contains("b-1"))
    });
    let (state, childs) = cx.update(|cx| {
        let (parent, child) = (world.parent.read(cx), b.read(cx));
        (parent.saved_state(), child.saved_state())
    });
    // Glint quits: every chat ends, and what they do as they end is not what is read back.
    let kept = std::fs::read(&file).expect("the record");
    drop(b);
    let World {
        folder,
        root,
        window,
        parent,
        made,
        ..
    } = world;
    let chats: Vec<_> = made
        .borrow()
        .iter()
        .filter_map(WeakEntity::upgrade)
        .collect();
    cx.update(|cx| {
        for chat in &chats {
            children::let_go(chat, cx);
        }
    });
    drop((chats, parent));
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("the window closes");
    cx.run_until_parked();
    std::fs::write(&file, kept).expect("the record as it was");

    // It starts again: the tabs come back.
    cx.update(|cx| children::keep_child_chats_in(Some(file.clone()), cx));
    let (window, parent) = open_chat(cx, &root, "/nonexistent/claude", Place::Local);
    let (_, child) = open_chat(cx, &root, "/nonexistent/claude", Place::Local);
    cx.update(|cx| {
        parent.update(cx, |chat, cx| chat.restore_state(&state, cx));
        child.update(cx, |chat, cx| chat.restore_state(&childs, cx));
    });
    frame(cx, window);
    assert_eq!(
        rows(cx, &parent),
        ["Part a finished", "Part b was cut short"],
        "nothing is lost, nothing starts by itself"
    );
    assert!(!cx.update(|cx| runs(&parent, cx)));
    assert!(cx.update(|cx| child.read(cx).is_child() && child.read(cx).parent_is_open(cx)));
    // A tab the person has is theirs: the record does not keep it alive.
    assert!(!cx.update(|cx| children::is_held(&child, cx)));

    // One opened from the past chats finds its place too.
    let (_, a) = open_chat(cx, &root, "/nonexistent/claude", Place::Local);
    let summary = summary(folder.path(), "a-1", "Part a");
    cx.update(|cx| a.update(cx, |chat, cx| chat.open_session(&summary, cx)));
    assert!(cx.update(|cx| a.read(cx).is_child()));
    let events = record::<_, AgentEvent>(cx, &a);
    assert!(cx.update(|cx| a.update(cx, |chat, cx| chat.open_parent_chat(cx))));
    let id = parent.entity_id();
    assert!(events.borrow().iter().any(
        |event| matches!(event, AgentEvent::ShowChat { chat: Some(chat), .. } if *chat == id)
    ));
}

#[gpui_kit::test]
fn where_a_child_works(cx: &mut TestAppContext) {
    let folder = TempDir::new("children-worktree").expect("a folder");
    let root = repository(&folder);
    let world = world_in(cx, folder, root, Place::Worktree, vec![quick("Hi.")]);
    world.until(cx, "the repository read", |cx| {
        world.parent.read(cx).place() == Place::Worktree
    });
    world.write_and_rest(cx);
    let parents = cx.update(|cx| world.parent.read(cx).chat_worktree().cloned());
    let parents = parents.expect("the parent's worktree");

    // In the parent's worktree, which stays the parent's.
    world.next_child("same", vec![turn("end", "Done.")]);
    let answer = world.start(cx, "Look here");
    assert!(
        answer.contains(&parents.cwd.display().to_string()),
        "{answer}"
    );
    let same = world.child(0);
    cx.update(|cx| {
        assert_eq!(same.read(cx).session().cwd(), parents.cwd);
    });

    // In one of its own.
    std::fs::write(world.root.join("b.txt"), "b\n").expect("a file not committed");
    world.next_child("own", vec![turn("end", "Changed it.")]);
    let answer = world
        .ask(cx, start_apart("Try it another way"))
        .expect("it starts");
    assert!(answer.contains("a git worktree of its own"), "{answer}");
    let own = world.child(1);
    world.until(cx, "its worktree", |cx| {
        own.read(cx).chat_worktree().is_some()
    });
    let worktree = cx
        .update(|cx| own.read(cx).chat_worktree().cloned())
        .expect("a worktree");
    assert_ne!(worktree.cwd, parents.cwd);
    assert_ne!(worktree.branch, parents.branch);
    world.until(cx, "its message", |_| !world.sent_to("own").is_empty());
    // Its parent is told where to find what it did.
    world.open_gate("own", "end");
    world.child_ended(cx, 1, 1);
    let reply = world.ask(cx, read("chat-2")).expect("its reply");
    assert!(reply.contains(&worktree.branch), "{reply}");
}

#[gpui_kit::test]
fn children_follow_a_continued_chat(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi.")]);
    world.write_and_rest(cx);
    world.next_child("child", vec![turn("end", "Found it.")]);
    world.start(cx, "Look for it");
    // Codex is there to go on in.
    let codex = fake::write(
        &world.folder.path().join("codex"),
        &fake::codex::handshake(true),
    )
    .expect("the stand-in")
    .display()
    .to_string();
    with_window(cx, world.window, &world.parent, |chat, window, cx| {
        chat.set_codex_program(&codex, window, cx)
    });
    world.until(cx, "Codex found", |cx| {
        !world.parent.read(cx).is_looking_for_clis()
    });
    let continuation = with_window(cx, world.window, &world.parent, |chat, window, cx| {
        chat.continue_in(Agent::Codex, window, cx);
        chat.take_continuation()
    });
    let continuation = continuation.expect("it goes on");
    let (window, next) = open_chat(cx, &world.root, "/nonexistent/claude", Place::Local);
    with_window(cx, window, &next, |chat, window, cx| {
        chat.adopt_continuation(continuation, window, cx)
    });
    cx.update(|cx| {
        world.parent.update(cx, |chat, cx| {
            chat.continued_as(Agent::Codex, next.entity_id(), cx)
        })
    });

    world.open_gate("child", "end");
    world.child_ended(cx, 0, 1);
    world.go_round(cx);
    assert_eq!(rows(cx, &next), ["Look for it finished"]);
    assert_eq!(world.rows(cx), Vec::<String>::new());
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new());
    let reply = call_as(cx, &next, read("chat-1")).now().expect("an answer");
    assert!(reply.0.ends_with("Found it."), "{reply:?}");
    let old = world.ask(cx, read("chat-1")).expect_err("it has none now");
    assert!(old.contains("started no chats"), "{old}");
}

/// Each of a child's turns is told: one with a message queued behind it too, and one Claude Code
/// had for a message it answered apart from the turn that message was written into. A turn that
/// Send Now cut off is no news, and one whose workflow still runs is told of once, with what Claude
/// Code said after the workflow.
#[gpui_kit::test]
fn every_turn_of_a_child_is_told(cx: &mut TestAppContext) {
    use glint_agent::fake::workflow;
    let world = world(cx, vec![turn("end", "Started."), quick("I see.")]);
    world.write(cx, "Find the causes");
    let turns = vec![
        turn("end", "The cause is X."),
        turn("end-2", "Typo fixed."),
        stopped(),
        turn("end-4", "And that."),
    ];
    world.next_child("queue", turns);
    world.start(cx, "Find the first cause");
    let child = world.child(0);
    world.until(cx, "its turn", |cx| runs(&child, cx));
    let queue = |cx: &mut TestAppContext, text: &str| {
        with_window(cx, world.window, &child, |chat, window, cx| {
            chat.set_draft(text, window, cx);
            chat.submit(window, cx);
        });
        assert_eq!(cx.update(|cx| child.read(cx).queued().len()), 1);
    };
    queue(cx, "Also fix the typo");
    world.part_ends(cx, 0, "queue");
    world.until(cx, "the queued turn", |cx| runs(&child, cx));
    let list = world.ask(cx, Call::List).expect("the list");
    assert!(list.contains("works;"), "it goes on: {list}");
    queue(cx, "And one more thing");
    world.open_gate("queue", "end-2");
    world.child_ended(cx, 0, 2);
    world.until(cx, "the third turn", |cx| runs(&child, cx));
    queue(cx, "No, that");
    let queued = cx.update(|cx| child.read(cx).queued()[0].id);
    cx.update(|cx| child.update(cx, |chat, cx| chat.send_queued_now(queued, cx)));
    world.child_ended(cx, 0, 3);
    world.until(cx, "the fourth turn", |cx| runs(&child, cx));
    world.open_gate("queue", "end-4");
    world.child_ended(cx, 0, 4);

    let lifecycle = |state: &str| {
        Step::Say(format!(
            r#"{{"type":"command_lifecycle","command_uuid":"{{uuid:2}}","state":"{state}"}}"#
        ))
    };
    let mut apart = vec![Step::Read, lifecycle("queued")];
    apart.extend(turn("end", "The cause is Y."));
    apart.push(lifecycle("started"));
    apart.extend(turn("end-2", "Tested."));
    apart.push(lifecycle("completed"));
    world.next_child("apart", vec![apart]);
    world.start(cx, "Find the second cause");
    let child = world.child(1);
    world.until(cx, "its turn", |cx| runs(&child, cx));
    with_window(cx, world.window, &child, |chat, window, cx| {
        chat.set_draft("Test it too", window, cx);
        chat.send_other(window, cx);
    });
    world.part_ends(cx, 1, "apart");
    world.open_gate("apart", "end-2");
    world.child_ended(cx, 1, 2);

    let mut works = workflow::launched("w1", "greet");
    works.extend(quick("Launched."));
    works.push(Step::Wait("end".into()));
    works.push(workflow::ended("w1", "completed"));
    works.extend(workflow::own_turn("workflow-1", "All greeted."));
    works.push(workflow::own_turn_result());
    world.next_child("workflow", vec![works]);
    world.start(cx, "Greet everyone");
    world.child_ended(cx, 2, 1);
    let list = world.ask(cx, Call::List).expect("the list");
    assert!(list.contains("works;"), "it is not done: {list}");
    world.open_gate("workflow", "end");
    world.child_ended(cx, 2, 2);

    world.parent_ends(cx, 2);
    let told = |chat| world.told_of(chat);
    assert_eq!(
        [told("chat-1"), told("chat-2"), told("chat-3")],
        [
            vec![
                "finished: The cause is X.",
                "finished: Typo fixed.",
                "finished: And that."
            ],
            vec![
                "finished: The cause is Y.",
                "finished: The cause is Y.\n\nTested."
            ],
            vec!["finished: Launched.\n\nAll greeted."],
        ]
    );
}

/// An added agent's own mode means only to it what it does without asking: its chat passes on
/// that very mode, to its own agent, or nothing more than reading.
#[gpui_kit::test]
fn modes_of_an_agents_own(cx: &mut TestAppContext) {
    let world = world(cx, vec![]);
    let goose = Agent::added("goose", "Goose");
    let entry = ServerEntry {
        command: Some("/bin/cat".into()),
        ..Default::default()
    };
    let info = AgentInfo::added(goose, None, agents::monogram("Goose"), entry);
    has_agents(cx, vec![info], Vec::new());
    let set = |cx: &mut TestAppContext, own: &str| {
        let state = serde_json::json!({ "agent": "goose", "mode": "default", "agentMode": own });
        cx.update(|cx| {
            world
                .parent
                .update(cx, |chat, cx| chat.restore_state(&state, cx))
        });
    };
    set(cx, "plan");
    let modes = |cx: &mut TestAppContext, n: usize| {
        let child = world.child(n);
        cx.update(|cx| {
            let session = child.read(cx).session();
            (session.agent_mode().map(str::to_owned), session.mode())
        })
    };

    // Its own agent, in the same mode.
    world.programs.borrow_mut().push_back("/bin/cat".into());
    let answer = world.start(cx, "Look");
    assert!(answer.contains("own mode \"plan\""), "{answer}");
    assert_eq!(modes(cx, 0), (Some("plan".into()), PermissionMode::Ask));
    // It is the parent's to write to, until the person picks another mode for one of them.
    let to = |message: &str| write_to("chat-1", message);
    world.ask(cx, to("Go on")).expect("the same mode");
    set(cx, "yolo");
    world.ask(cx, to("Go on")).expect_err("not the same");
    set(cx, "plan");

    // Another agent only reads.
    world.next_child("claude", vec![turn("end", "Done.")]);
    let claude = |access| {
        Call::Start(Start {
            agent: Some("claude".into()),
            access,
            ..starting("Look too")
        })
    };
    let answer = world.ask(cx, claude(None)).expect("it starts");
    assert!(answer.contains("only reads"), "{answer}");
    assert_eq!(modes(cx, 1), (None, PermissionMode::Plan));
    // One that cannot be held to that is not started; why is said.
    let refused = world
        .ask(
            cx,
            Call::Start(Start {
                access: Some(Access::Ask),
                ..starting("Look")
            }),
        )
        .expect_err("Goose has no mode that only reads");
    assert!(
        refused.contains("\"plan\"") && refused.contains("access"),
        "{refused}"
    );

    // In its Default a chat of it starts as before: its agent's Default.
    set_mode(cx, &world.parent, "Default");
    world.programs.borrow_mut().push_back("/bin/cat".into());
    world.start(cx, "Look again");
    assert_eq!(modes(cx, 2), (None, PermissionMode::Ask));
}

/// A parent whose worktree is gone cannot be told, and what came is not lost by trying.
#[gpui_kit::test]
fn news_for_a_chat_without_its_worktree(cx: &mut TestAppContext) {
    let folder = TempDir::new("children-ended").expect("a folder");
    let root = repository(&folder);
    let world = world_in(cx, folder, root, Place::Worktree, vec![quick("Hi.")]);
    world.until(cx, "the repository read", |cx| {
        world.parent.read(cx).place() == Place::Worktree
    });
    world.write_and_rest(cx);
    let own = cx
        .update(|cx| world.parent.read(cx).chat_worktree().cloned())
        .expect("a worktree");
    world.next_child("child", vec![turn("end", "Found it.")]);
    world.start(cx, "Look for it");
    // Its agent starts on a thread of its own, in the folder removed below: only once it runs
    // there may the folder go.
    world.until(cx, "the child's prompt", |_| {
        world.sent_to("child").len() == 1
    });
    // Glint starts again, and its folder is not there any more.
    let state = cx.update(|cx| world.parent.read(cx).saved_state());
    std::fs::remove_dir_all(&own.cwd).expect("removed");
    cx.update(|cx| {
        world
            .parent
            .update(cx, |chat, cx| chat.restore_state(&state, cx))
    });
    world.until(cx, "the worktree missed", |cx| {
        world.parent.read(cx).worktree_ended().is_some()
    });
    world.open_gate("child", "end");
    world.child_ended(cx, 0, 1);
    world.go_round(cx);
    assert_eq!(world.rows(cx), ["Look for it finished"]);
    let mut visual = VisualTestContext::from_window(world.window, cx);
    assert!(visual.debug_bounds("agent-worktree-ended").is_some());
    assert!(visual.debug_bounds("agent-news-now-0").is_none(), "no ↑");
    let send = |chat: &mut AgentView, cx: &mut Context<AgentView>| chat.send_news("chat-1", cx);
    cx.update(|cx| world.parent.update(cx, send));
    world.go_round(cx);
    assert_eq!(world.rows(cx), ["Look for it finished"], "nothing is lost");
}

/// `stop_chat` before the child's agent has anything: its worktree is still being made. The agent
/// never gets the prompt, which is in the child's field. Written to after that the child works
/// again, on the message alone, and the person's stop of it is told.
#[gpui_kit::test]
fn a_child_stopped_before_it_starts(cx: &mut TestAppContext) {
    let folder = TempDir::new("children-stop").expect("a folder");
    let root = repository(&folder);
    let turns = vec![quick("Hi."), quick("I see.")];
    let world = world_in(cx, folder, root, Place::Local, turns);
    world.write_and_rest(cx);
    let start_and_stop = |n: usize, cx: &mut TestAppContext| {
        let answer = world.call(cx, start_apart("Do it all"));
        // One step at a time: git has read where it starts, and has not made it yet.
        let begun = Instant::now();
        while answer.now().is_none() {
            assert!(begun.elapsed() < HANG_GUARD, "it never started");
            cx.executor().tick();
        }
        let child = world.child(n);
        assert!(cx.update(|cx| child.read(cx).messages_wait() && !runs(&child, cx)));
        let chat = format!("chat-{}", n + 1);
        let told = world.call(cx, stop(&chat)).now().expect("an answer");
        assert!(!told.1, "{told:?}");
        child
    };
    world.next_child("never", vec![quick("Did all of it.")]);
    let child = start_and_stop(0, cx);
    world.until(cx, "the worktree", |cx| !child.read(cx).messages_wait());
    world.settle(cx);
    assert_eq!(world.sent_to("never"), Vec::<String>::new());
    let list = world.ask(cx, Call::List).expect("the list");
    assert!(list.contains("stopped"), "{list}");
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new(), "its own stop");
    assert_eq!(draft_of(cx, &child), "Do it all");

    world.next_child("half", vec![stopped()]);
    let child = start_and_stop(1, cx);
    let answer = world.call(cx, write_to("chat-2", "Do half of it"));
    assert!(answer.now().is_some_and(|(_, error)| !error));
    world.until(cx, "its turn", |_| world.sent_to("half").len() == 1);
    let sent = letters::read_from_parent(&world.sent_to("half")[0]);
    assert_eq!(sent, Some(("Hello".into(), "Do half of it".into())));
    cx.update(|cx| child.update(cx, |chat, cx| chat.stop(cx)));
    world.until(cx, "the parent told", |_| !world.told_parent().is_empty());
    assert_eq!(world.told_of("chat-2"), ["stopped by the person: "]);
}

/// A turn that says `said` and then stops at the plan's limit, once the test opens "limit".
fn limited(said: Option<&str>) -> Vec<Step> {
    let resets = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
        + 3600;
    let mut steps: Vec<Step> = said.map(says).into_iter().collect();
    steps.extend([
        Step::Wait("limit".into()),
        Step::Say(format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","resetsAt":{resets},"rateLimitType":"five_hour"}}}}"#
        )),
        Step::Say(format!(
            r#"{{"type":"assistant","error":"rate_limit","message":{{"id":"x","content":[{{"type":"text","text":"Claude AI usage limit reached|{resets}"}}]}}}}"#
        )),
        Step::Say(format!(
            r#"{{"type":"result","subtype":"success","is_error":true,"result":"Claude AI usage limit reached|{resets}"}}"#
        )),
    ]);
    steps
}

/// A child of `world` on the first of `accounts` that reached its limit in `turn` and moves to
/// the second now, where its next process is ready to take `next`.
fn a_moving_child(
    cx: &mut TestAppContext,
    world: &World,
    accounts: [&str; 2],
    turn: Vec<Step>,
    next: Vec<Vec<Step>>,
) -> Entity<AgentView> {
    let profiles = accounts.map(|name| profile(&world.folder, name, None));
    has_agents(cx, Vec::new(), profiles.to_vec());
    cx.update(|cx| switch::set_mode(SwitchOnLimit::On, cx));
    world.write_and_rest(cx);
    world.next_child("child", vec![turn]);
    let start = Start {
        agent: Some(accounts[0].into()),
        ..starting("Do it all")
    };
    world.ask(cx, Call::Start(start)).expect("it starts");
    let child = world.child(0);
    world.until(cx, "its turn", |_| world.sent_to("child").len() == 1);
    // From here on `sent_to` has what goes to the new account.
    let bin = world.folder.path().join("child");
    fake::write(&bin, &claude("child-1", next)).expect("the stand-in");
    world.open_gate("child", "limit");
    let begun = Instant::now();
    while !cx.update(|cx| {
        child.update(cx, |chat, cx| chat.pump(cx));
        child.read(cx).switching()
    }) {
        assert!(begun.elapsed() < HANG_GUARD, "it never moved");
        std::thread::sleep(Duration::from_millis(1));
    }
    child
}

/// `stop_chat` while the child moves to another account: nothing goes to that one. The prompt is
/// back in the field, and Glint's own note to go on is nowhere. What the person writes to the
/// child meanwhile goes there, alone, and is told of.
#[gpui_kit::test]
fn a_child_stopped_while_it_moves(cx: &mut TestAppContext) {
    // Accounts of its own for each: one at its limit takes no other chat.
    for (accounts, said, written, draft) in [
        (["a", "b"], None, None, "Do it all"),
        (["c", "d"], Some("Half of it."), None, ""),
        (["e", "f"], None, Some("Do half of it"), "Do it all"),
    ] {
        let _row = at_row(format!("said {said:?}, written {written:?}"));
        let world = world(cx, vec![quick("Hi."), quick("I see.")]);
        let next = vec![quick("Half is done.")];
        let child = a_moving_child(cx, &world, accounts, limited(said), next);
        let told = world.call(cx, stop("chat-1")).now().expect("an answer");
        assert!(!told.1, "{told:?}");
        if let Some(words) = written {
            cx.update(|cx| child.update(cx, |chat, cx| chat.send(words, cx)));
            world.until(cx, "the parent told", |_| !world.told_parent().is_empty());
            // With what was said before as history, but not as a request.
            let sent = world.sent_to("child");
            assert!(sent.len() == 1 && sent[0].ends_with(words), "{sent:?}");
            assert_eq!(world.told_of("chat-1"), ["finished: Half is done."]);
        } else {
            world.until(cx, "the move", |cx| !child.read(cx).switching());
            world.settle(cx);
            assert!(!cx.update(|cx| runs(&child, cx)));
            assert_eq!(world.sent_to("child"), Vec::<String>::new());
            let list = world.ask(cx, Call::List).expect("the list");
            assert!(list.contains("stopped"), "{list}");
            assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new(), "its own stop");
        }
        assert_eq!(draft_of(cx, &child), draft);
    }
}

/// A message to a child that the person takes back before it went is no end of a turn: what the
/// child came to stays as it was, however it ended, and the parent is told nothing again, not
/// even of a message that waited behind the turn. Of its own message the parent waits for the
/// end, so it hears that nothing came of it, and not the reply it has already.
#[gpui_kit::test]
fn what_a_message_taken_back_leaves(cx: &mut TestAppContext) {
    let turns = std::iter::once(quick("Hi.")).chain((0..5).map(|_| quick("I see.")));
    let world = worktree_world(cx, turns.collect());
    world.write_and_rest(cx);
    let failed =
        r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: Overloaded"}"#;
    // The files are saved before a message goes: until then it can be taken back.
    let take_back = |child: &Entity<AgentView>, cx: &mut TestAppContext| {
        cx.update(|cx| {
            child.update(cx, |chat, cx| {
                assert!(chat.messages_wait());
                chat.stop(cx);
            })
        });
    };
    for (n, (name, came, turn, told)) in [
        (
            "done",
            Came::Finished,
            quick("A is done."),
            &["finished: A is done."][..],
        ),
        (
            "failed",
            Came::Failed,
            vec![Step::Say(failed.into())],
            &["failed: "],
        ),
        (
            "stopped",
            Came::Stopped,
            quick("Never."),
            &["stopped by the person: "],
        ),
        ("by-parent", Came::StoppedByParent, stopped(), &[]),
    ]
    .into_iter()
    .enumerate()
    {
        let _row = at_row(name);
        world.next_child(name, vec![turn, quick("Never.")]);
        let answer = world.call(cx, start("Do A"));
        assert!(answer.now().is_some_and(|(_, error)| !error));
        let (child, chat) = (world.child(n), format!("chat-{}", n + 1));
        match came {
            Came::Stopped => take_back(&child, cx),
            Came::StoppedByParent => {
                world.until(cx, "its turn", |_| world.sent_to(name).len() == 1);
                world.ask(cx, stop(&chat)).expect("told to stop");
            }
            _ => {}
        }
        if came != Came::StoppedByParent {
            world.until(cx, "the parent told", |cx| {
                ends_of(&world.parent, cx) == n + 2
            });
        }
        world.settle(cx);
        let before = world.ask(cx, Call::List).expect("the list");
        let line = before.lines().find(|line| line.contains(&chat));
        assert!(
            line.is_some_and(|line| line.contains(came.as_str())),
            "{before}"
        );
        cx.update(|cx| child.update(cx, |chat, cx| chat.send("Mine", cx)));
        take_back(&child, cx);
        world.settle(cx);
        assert_eq!(world.ask(cx, Call::List).expect("the list"), before);
        assert_eq!(world.told_of(&chat), told, "{name}");
    }

    // One behind the turn.
    world.next_child("queue", vec![turn("end", "B is done."), quick("Never.")]);
    world.start(cx, "Do B");
    let child = world.child(4);
    world.until(cx, "its turn", |_| world.sent_to("queue").len() == 1);
    with_window(cx, world.window, &child, |chat, window, cx| {
        chat.set_draft("Do C", window, cx);
        chat.submit(window, cx);
    });
    assert_eq!(cx.update(|cx| child.read(cx).queued().len()), 1);
    world.open_gate("queue", "end");
    let begun = Instant::now();
    while !cx.update(|cx| {
        child.update(cx, |chat, cx| chat.pump(cx));
        child.read(cx).messages_wait()
    }) {
        assert!(begun.elapsed() < HANG_GUARD, "it never waited");
        std::thread::sleep(Duration::from_millis(1));
    }
    take_back(&child, cx);
    world.until(cx, "the parent told", |cx| ends_of(&world.parent, cx) == 5);
    world.settle(cx);
    assert_eq!(world.sent_to("queue").len(), 1, "it never went");
    assert_eq!(world.told_of("chat-5"), ["finished: B is done."]);

    // The parent's own.
    let answer = world.call(cx, write_to("chat-1", "Do C"));
    assert!(answer.now().is_some_and(|(_, error)| !error));
    take_back(&world.child(0), cx);
    world.until(cx, "the parent told", |cx| ends_of(&world.parent, cx) == 6);
    let told = ["finished: A is done.", "stopped by the person: "];
    assert_eq!(world.told_of("chat-1"), told);
    let read = world.ask(cx, read("chat-1")).expect("its words");
    assert!(read.contains("A is done."), "{read}");
}

/// What comes after `stop_chat` while the turn still ends. The messages of `send_to_chat` go once
/// it has, one after the other, also to an agent that takes none in mid-turn. A second stop holds
/// them: the parent's puts them into the field, the person's leaves them queued, which is news.
#[gpui_kit::test]
fn written_to_right_after_a_stop(cx: &mut TestAppContext) {
    let turns = (0..4).map(|_| quick("I see."));
    let world = world(cx, turns.collect());
    world.write_and_rest(cx);
    let cancelled = vec![
        asked("session/cancel"),
        Step::Wait("ended".into()),
        result(r#"{"stopReason":"cancelled"}"#),
    ];
    let turns = vec![cancelled, vec![result(END_TURN)], vec![result(END_TURN)]];
    world.next_program("cursor", cursor(SESSION, turns));
    world.ask(cx, start_cursor("Look too")).expect("it starts");
    let prompts = || {
        let lines = world.lines_to("cursor").into_iter();
        let prompts = lines.filter(|line| line.contains("session/prompt"));
        prompts.collect::<Vec<String>>()
    };
    world.until(cx, "its turn", |_| prompts().len() == 1);
    world.ask(cx, stop("chat-1")).expect("told to stop");
    for words in ["Only in src", "And the tests"] {
        let answer = world.ask(cx, write_to("chat-1", words)).expect("taken");
        assert!(answer.contains("when its turn has ended"), "{answer}");
    }
    world.open_gate("cursor", "ended");
    world.child_ended(cx, 0, 3);
    world.until(cx, "both ends told", |_| {
        world.told_of("chat-1") == ["finished: ", "finished: "]
    });
    let child = world.child(0);
    assert_eq!(cx.update(|cx| child.read(cx).queued().len()), 0);
    let prompts = prompts();
    assert!(
        prompts.len() == 3 && prompts[1].contains("Only in src") && prompts[2].contains("And the"),
        "{prompts:?}"
    );

    for (n, name, by_the_person) in [(1, "parents", false), (2, "persons", true)] {
        let mut slow = stopped();
        slow.insert(1, Step::Wait("ended".into()));
        world.next_child(name, vec![slow]);
        world.start(cx, "Do it all");
        let (child, chat) = (world.child(n), format!("chat-{}", n + 1));
        world.until(cx, "its turn", |_| world.sent_to(name).len() == 1);
        world.ask(cx, stop(&chat)).expect("told to stop");
        world.ask(cx, write_to(&chat, "Do X")).expect("taken");
        let queued = |cx: &mut TestAppContext| cx.update(|cx| child.read(cx).queued().len());
        assert_eq!(queued(cx), 1, "a row says that it waits");
        if by_the_person {
            cx.update(|cx| child.update(cx, |chat, cx| chat.stop(cx)));
        } else {
            world.ask(cx, stop(&chat)).expect("told to stop");
        }
        world.open_gate(name, "ended");
        world.child_ended(cx, n, 1);
        world.settle(cx);
        assert_eq!(world.sent_to(name).len(), 1, "X never went");
        let (told, waits, draft) = if by_the_person {
            (&["stopped by the person: "][..], 1, "")
        } else {
            (&[][..], 0, "Do X")
        };
        assert_eq!(world.told_of(&chat), told);
        assert_eq!((queued(cx), &*draft_of(cx, &child)), (waits, draft));
    }
}

/// The new account's agent does not find the session of a child that was stopped while it moved:
/// the next message goes on with the conversation carried over, as after any move.
#[gpui_kit::test]
fn a_session_lost_in_a_stopped_move(cx: &mut TestAppContext) {
    let world = world(cx, vec![quick("Hi."), quick("I see.")]);
    let personal = profile(&world.folder, "personal", None);
    let transcript =
        glint_agent::switch::claude_transcript(Some(&personal), &world.root, "child-1")
            .expect("the transcript's place");
    std::fs::create_dir_all(transcript.parent().expect("its folder")).expect("its folder");
    std::fs::write(&transcript, "{\"type\":\"user\"}\n").expect("the transcript");
    let accounts = ["personal", "work"];
    let child = a_moving_child(cx, &world, accounts, limited(None), Vec::new());
    world.ask(cx, stop("chat-1")).expect("told to stop");
    world.until(cx, "the move", |cx| !child.read(cx).switching());
    // The process that resumes puts the one after it in its place, then exits.
    let place = world.folder.path().join("child");
    let after = fake::write(&place.join("after"), &claude("fresh", vec![quick("Done.")]))
        .expect("the stand-in");
    let own = place.join(after.file_name().expect("its name"));
    let swap = format!(
        "cp '{after}' '{own}.new' && mv '{own}.new' '{own}'; kill $$",
        after = after.display(),
        own = own.display()
    );
    fake::write(&place, &[Step::Read, Step::Shell(swap)]).expect("the stand-in");
    world
        .ask(cx, write_to("chat-1", "Do half of it"))
        .expect("it goes");
    world.until(cx, "the parent told", |_| !world.told_parent().is_empty());
    let told = &world.told_parent()[0][0];
    assert_eq!((told.came, told.reply.as_str()), (Came::Finished, "Done."));
}

/// ↑ on a row of news, and Stop before it went, while the parent's files are saved: it is a row
/// again, nothing of Glint's words lands in the field, and the parent is not woken for it.
/// "Needs you" is no row again when the person answered meanwhile.
#[gpui_kit::test]
fn news_stopped_before_it_went(cx: &mut TestAppContext) {
    let world = worktree_world(cx, vec![quick("Hi."), stopped(), quick("Never.")]);
    world.write_and_rest(cx);
    world.write(cx, "Look for it");
    let mut steps = asks("ask", "r-1");
    steps.extend(turn("end", "Found it."));
    world.next_child("child", vec![steps]);
    world.start(cx, "Look for it");
    let child = world.child(0);
    world.stop_parent(cx, 2);
    with_window(cx, world.window, &world.parent, |chat, window, cx| {
        chat.set_draft("And also", window, cx)
    });
    let send_and_stop = |meanwhile: &dyn Fn(&mut App), cx: &mut TestAppContext| {
        cx.update(|cx| {
            world.parent.update(cx, |chat, cx| {
                chat.send_news("chat-1", cx);
                assert!(chat.messages_wait(), "for the snapshot of its files");
                assert_eq!(chat.news_rows(cx), []);
            });
            meanwhile(cx);
            world.parent.update(cx, |chat, cx| chat.stop(cx));
        });
        world.settle(cx);
    };

    world.open_gate("child", "ask");
    world.until(cx, "the question", |cx| {
        let thread = child.read(cx).session().thread();
        !thread.pending_permissions().is_empty()
    });
    cx.executor()
        .advance_clock(WAITS_AFTER + Duration::from_secs(1));
    world.go_round(cx);
    assert_eq!(world.rows(cx), ["Look for it needs you"]);
    send_and_stop(&|cx| allow(&child, cx), cx);
    assert_eq!(world.rows(cx), Vec::<String>::new(), "it works");

    world.part_ends(cx, 0, "child");
    assert_eq!(world.rows(cx), ["Look for it finished"]);
    send_and_stop(&|_| {}, cx);
    assert_eq!(world.rows(cx), ["Look for it finished"]);
    assert_eq!(world.told_parent(), Vec::<Vec<Told>>::new());
    let draft = cx.update(|cx| world.parent.read(cx).draft(cx));
    assert_eq!(draft, "And also");
}

/// The model the person picked in the parent is the child's, though the parent's profile names
/// another; a profile the call names brings its own.
#[gpui_kit::test]
fn a_child_of_a_chat_with_a_profile(cx: &mut TestAppContext) {
    let world = world(cx, vec![]);
    let work = profile(&world.folder, "work", Some("opus"));
    has_agents(cx, Vec::new(), vec![work.clone()]);
    cx.update(|cx| {
        world.parent.update(cx, |chat, cx| {
            let pick = Pick {
                agent: Agent::Claude,
                profile: Some(work),
            };
            chat.set_default_pick(pick, cx);
            chat.set_model("haiku", cx);
            chat.set_effort(Some("high"), cx);
        })
    });
    let has = |cx: &mut TestAppContext, chat: &Entity<AgentView>| {
        cx.update(|cx| {
            let session = chat.read(cx).session();
            (
                session.profile().map(|profile| profile.id.clone()),
                session.model().to_owned(),
                session.effort().map(str::to_owned),
            )
        })
    };
    world.next_child("same", vec![turn("end", "Done.")]);
    world.start(cx, "Review");
    let same = has(cx, &world.child(0));
    assert_eq!(same, has(cx, &world.parent));
    assert_eq!(same.1, "haiku");
    world.next_child("named", vec![turn("end", "Done.")]);
    let named = Start {
        agent: Some("work".into()),
        ..starting("Review")
    };
    world.ask(cx, Call::Start(named)).expect("it starts");
    assert_eq!(has(cx, &world.child(1)).1, "opus");
}
