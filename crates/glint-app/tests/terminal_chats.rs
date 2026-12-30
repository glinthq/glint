//! Terminal chats: any agent's own CLI, or a shell, as a chat in the list. The terminals are
//! stand-ins that run nothing: each notes what it was to run, and a test prints into it and says
//! how its program ended.
#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_agent::Agent;
use glint_agent_ui::agent::chats_list;
use glint_agent_ui::agent::terminal_chat::{self, BELL_SETTLES_IN, Launch, PRINTING_FOR, Run};
use glint_agent_ui::agent::{Activity, Place};
use glint_tabs::chats::RowActionKind;
use glint_tabs::items::tools::AgentItem;
use glint_terminal::{GridSize, Terminal, TerminalViewEvent};
use glint_ui::Tone;
use gpui_kit::TestAppContext;
use gpui_kit::base::input::SelectAll;
use serde_json::{Value, json};

use crate::app::{App, Chat, repository};
use crate::common::{self, Project};

type Launches = Arc<Mutex<Vec<Launch>>>;

/// The stand-in terminals: what they are to run comes here, in order.
fn terminals() -> Launches {
    let launches = Launches::default();
    let noted = launches.clone();
    terminal_chat::stand_in_terminals(Some(Arc::new(move |launch: &Launch| {
        noted.lock().expect("the launches").push(launch.clone());
        Ok(Terminal::display_only(GridSize::new(80, 24), 1000))
    })));
    launches
}

/// Settings with three commands to offer: `tool` and Claude Code, which are there, and `missing`.
fn commands(project: &Project) -> Value {
    let command = |name: &str| {
        let program = format!(".git/bin/{name}");
        if name != "missing" {
            project.program(&program, "#!/bin/sh\n");
        }
        project.path(&program)
    };
    json!({"glint.agent.terminalCommands": [
        { "name": "tool", "command": command("tool"), "args": ["--fast"] },
        { "name": "missing", "command": command("missing") },
        { "name": "claude", "command": command("claude") },
    ]})
}

fn offer(name: &str) -> &'static str {
    format!("agent-terminal-offer-{name}").leak()
}

impl App<'_> {
    /// A new terminal chat, which shows the commands it can run.
    #[track_caller]
    fn terminal_list(&mut self) -> Chat {
        let chat = self.new_by(|app| app.run("glint.agent.newTerminalChat"));
        self.until("the commands", |app| app.draws(offer("Shell")));
        chat
    }

    /// A chat in which the command `name` of that list runs.
    #[track_caller]
    fn terminal_chat(&mut self, name: &str) -> Chat {
        let chat = self.terminal_list();
        self.click_drawn(offer(name));
        self.program_is(Run::Running, &chat);
        chat
    }

    /// Waits until the program of `chat` is at `run`.
    #[track_caller]
    fn program_is(&mut self, run: Run, chat: &Chat) {
        self.shows(Some(run), |app| {
            chat.read_with(app.cx, |chat, _| chat.terminal_run().cloned())
        });
    }

    /// The program of `chat` prints `text`.
    fn prints(&mut self, text: &str, chat: &Chat) {
        let terminal = chat.read_with(self.cx, |chat, _| chat.terminal_view());
        let terminal = terminal.expect("a terminal");
        terminal.update(self.cx, |it, cx| it.feed(text.as_bytes(), cx));
        self.cx.run_until_parked();
        common::frame(self.cx);
    }

    /// The program of `chat` ends with `code`.
    fn exits(&mut self, code: i32, chat: &Chat) {
        let terminal = chat.read_with(self.cx, |chat, _| chat.terminal_view());
        let terminal = terminal.expect("a terminal");
        let ended = TerminalViewEvent::Exited(Some(code));
        terminal.update(self.cx, |_, cx| cx.emit(ended));
        self.cx.run_until_parked();
    }

    fn passes(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
        common::frame(self.cx);
    }

    fn activity(&mut self, chat: &Chat) -> Activity {
        chat.read_with(self.cx, |chat, _| chat.activity())
    }

    /// Brings this window to the front.
    fn in_front(&mut self) {
        self.act(|_, window, _| window.activate_window());
        common::frame(self.cx);
    }
}

/// How many chats need the person, as the title bar counts them.
fn waiting(app: &mut App) -> usize {
    let chats = |cx: &mut gpui_kit::App| chats_list::chats(cx).read(cx).waiting();
    app.cx.update(|_, cx| chats(cx))
}

/// The list has the commands that are there, and Shell. The one picked runs in the project's
/// folder, in the chat. What a chat does itself is its program's then: ⇧⌘P has New Chat, and no
/// Stop.
#[gpui_kit::test]
fn new_terminal_chat(cx: &mut TestAppContext) {
    let project = Project::rust();
    let launches = terminals();
    let mut app = App::open(&project, commands(&project), cx);
    let chat = app.terminal_list();
    assert!(app.draws("agent-terminal-list"));
    let offers = chat.update(app.cx, |chat, cx| chat.terminal_offers(cx));
    let offers = offers.expect("the commands").into_iter();
    let offers: Vec<_> = offers.map(|offer| (offer.name, offer.agent)).collect();
    let listed = [
        ("tool", None),
        ("claude", Some(Agent::Claude)),
        ("Shell", None),
    ];
    assert_eq!(offers, listed.map(|(name, agent)| (name.to_owned(), agent)));
    assert!(!app.draws(offer("missing")));

    app.click_drawn(offer("tool"));
    app.program_is(Run::Running, &chat);
    assert!(app.draws("agent-terminal-chat"));
    let commands = app.act(|ws, _, cx| ws.palette_commands(cx));
    let offered = ["newChat", "stop"].map(|id| commands.contains(&format!("glint.agent.{id}")));
    assert_eq!(offered, [true, false]);

    app.terminal_chat("Shell");
    let launched = launches.lock().expect("the launches");
    let [tool, shell] = &launched[..] else {
        panic!("{launched:?}");
    };
    assert_eq!(tool.program, Some(project.path(".git/bin/tool")));
    assert_eq!(tool.args, ["--fast"]);
    assert_eq!(shell.program, None);
    assert_eq!([&tool.cwd, &shell.cwd], [project.root(); 2]);
}

/// With Worktree picked the program runs in a new worktree, as other chats' agents do. Where none
/// can be made it waits for Run Again, and does not run in the project's folder.
#[gpui_kit::test]
fn in_a_new_worktree(cx: &mut TestAppContext) {
    let project = repository(&[("README.md", "hello\n")]);
    let launches = terminals();
    let mut settings = commands(&project);
    let folder = "glint.agent.worktreeFolder";
    settings[folder] = json!(project.path("README.md"));
    let mut app = App::open(&project, settings.clone(), cx);
    let chat = app.terminal_list();
    app.with(&chat, |chat, _, cx| chat.start_in(Place::Worktree, cx));
    app.click_drawn(offer("tool"));
    app.until("the failure", |app| {
        chat.read_with(app.cx, |chat, _| {
            matches!(chat.terminal_run(), Some(Run::Failed(_)))
        })
    });
    assert!(launches.lock().expect("the launches").is_empty());

    settings[folder] = json!(project.path(".git/made-here"));
    common::settings(&settings.to_string(), app.cx);
    app.click_drawn("agent-terminal-run-again");
    app.program_is(Run::Running, &chat);
    let worktree = app.worktree(&chat);
    assert!(worktree.starts_with(project.path(".git/made-here")));
    assert!(worktree.join("README.md").is_file());
    let launched = launches.lock().expect("the launches");
    let launched: Vec<_> = launched.iter().map(|launch| &launch.cwd).collect();
    assert_eq!(launched, [&worktree]);
    let (branch, listed) = app.cx.update(|_, cx| {
        let branch = chat.read(cx).chat_worktree().map(|it| it.branch.clone());
        let listed = chats_list::chats(cx).read(cx).snapshot(&chat);
        (branch, listed.and_then(|listed| listed.branch.clone()))
    });
    assert_eq!(listed, branch);
}

/// The title that the program gives its terminal is the chat's, until the person names the chat.
#[gpui_kit::test]
fn title_from_the_terminal(cx: &mut TestAppContext) {
    let project = Project::rust();
    terminals();
    let mut app = App::open(&project, commands(&project), cx);
    let chat = app.terminal_chat("tool");
    let title = |app: &mut App| {
        let title = chat.read_with(app.cx, |chat, _| chat.title());
        title.expect("a title")
    };
    assert_eq!(title(&mut app), "tool");
    app.prints("\x1b]0;Fixing the login form\x07", &chat);
    assert_eq!(title(&mut app), "Fixing the login form");
    app.choose_in_row_menu(RowActionKind::Rename, "Fixing the login form");
    app.cx.dispatch_action(SelectAll);
    common::typed("Login", app.cx);
    common::keys("enter", app.cx);
    assert_eq!(title(&mut app), "Login");
    app.prints("\x1b]2;Something else\x07", &chat);
    assert_eq!(title(&mut app), "Login");
}

/// A chat whose program prints is at work. A bell out of sight means that it needs the person,
/// which its tab, the title bar's count and a notification say until it is seen. Quitting asks
/// about one that prints, also after a bell that nobody saw.
#[gpui_kit::test]
fn bell_means_needs_you(cx: &mut TestAppContext) {
    let projects = [Project::rust(), Project::rust()];
    terminals();
    let mut elsewhere = cx.clone();
    let settings = commands(&projects[0]);
    let mut app = App::open(&projects[0], settings.clone(), cx);
    app.in_front();
    let chat = app.terminal_chat("tool");
    app.prints("thinking…", &chat);
    assert_eq!(app.activity(&chat), Activity::Working);
    app.passes(PRINTING_FOR);
    assert_eq!(app.activity(&chat), Activity::Idle);

    let mut other = App::open(&projects[1], settings, &mut elsewhere);
    other.in_front();
    app.prints("\x07", &chat);
    app.passes(BELL_SETTLES_IN);
    assert_eq!(app.activity(&chat), Activity::Waiting);
    assert_eq!(waiting(&mut app), 1);
    assert_eq!(app.mark(&chat), Some(("!".to_owned(), Tone::Warning)));
    let notified = |app: &App| -> Vec<String> {
        let posted = app.posted().into_iter();
        posted.map(|(title, _)| title).collect()
    };
    assert_eq!(notified(&app), ["tool needs you"]);

    let quitting_asks = |app: &mut App| {
        app.cx
            .update(|_, cx| glint_app::app::ask_before_quit(cx))
            .detach();
        app.cx.run_until_parked();
        let asks = app.cx.has_pending_prompt();
        if asks {
            app.cx.simulate_prompt_answer("Cancel");
            app.cx.run_until_parked();
        }
        asks
    };
    app.prints("building…", &chat);
    assert_eq!(app.activity(&chat), Activity::Waiting);
    assert!(quitting_asks(&mut app));
    app.passes(PRINTING_FOR);
    assert!(!quitting_asks(&mut app));

    app.in_front();
    assert_eq!(app.activity(&chat), Activity::Idle);
    assert_eq!(waiting(&mut app), 0);
    // A bell in sight is seen as it rings.
    app.prints("\x07", &chat);
    app.passes(BELL_SETTLES_IN);
    assert_eq!(waiting(&mut app), 0);
    assert_eq!(notified(&app), ["tool needs you"]);
}

/// A program that ends well finishes its chat; one that ends with an error has failed, in Chats and
/// on its tab. Under the terminal is how it ended, and Run Again.
#[gpui_kit::test]
fn exit_finishes_it(cx: &mut TestAppContext) {
    let projects = [Project::rust(), Project::rust()];
    terminals();
    let mut elsewhere = cx.clone();
    let settings = commands(&projects[0]);
    let mut app = App::open(&projects[0], settings.clone(), cx);
    let chats = ["tool", "Shell"].map(|command| app.terminal_chat(command));
    let mut other = App::open(&projects[1], settings, &mut elsewhere);
    other.in_front();
    for (code, chat, tone) in [(0, &chats[0], Tone::Accent), (2, &chats[1], Tone::Error)] {
        app.exits(code, chat);
        assert_eq!(app.activity(chat), Activity::Finished, "{code}");
        assert_eq!(app.mark(chat), Some(("●".to_owned(), tone)), "{code}");
        let failed = app.cx.update(|_, cx| {
            let listed = chats_list::chats(cx).read(cx).snapshot(chat);
            let program = listed.and_then(|listed| listed.terminal);
            program.expect("a terminal chat").failed
        });
        assert_eq!(failed, code != 0);
    }
    assert!(app.draws("agent-terminal-ended"));
    assert!(app.draws("agent-terminal-run-again"));
}

/// Closing a chat whose program runs asks first, and ends the program. After a restart the chat is
/// there with the last screen of its program, which Run Again starts anew.
#[gpui_kit::test]
fn close_and_restart(cx: &mut TestAppContext) {
    let project = Project::rust();
    let launches = terminals();
    let mut app = App::open(&project, commands(&project), cx);
    let chat = app.terminal_chat("tool");
    app.prints("\x1b]0;Working on it\x07line one\r\nline two", &chat);
    let layout = app.act(|ws, _, cx| ws.serialize_layout(cx));

    let program = chat.read_with(app.cx, |chat, _| chat.terminal_view());
    let program = program.expect("a terminal").downgrade();
    drop(chat);
    let close = |app: &mut App, answer: &str| {
        app.run("workbench.action.closeActiveEditor");
        let asked = app.cx.pending_prompt().map(|(question, _)| question);
        assert_eq!(asked.as_deref(), Some("End tool?"));
        app.cx.simulate_prompt_answer(answer);
        app.cx.run_until_parked();
        common::frame(app.cx);
        app.chats().len()
    };
    assert_eq!(close(&mut app, "Cancel"), 1);
    assert_eq!(close(&mut app, "End"), 0);
    app.until("the end of the program", |_| program.upgrade().is_none());

    let root = project.root();
    let (activity, again) = app.act(|ws, window, cx| {
        ws.apply_layout(&layout, root, window, cx);
        let chat = ws.items_of::<AgentItem>(cx)[0].read(cx).tool().clone();
        (chat.read(cx).activity(), ws.serialize_layout(cx))
    });
    // Before it is drawn it needs nobody, and the next restart would have it too.
    assert_eq!(activity, Activity::Idle);
    assert_eq!(again.center, layout.center);
    let chat = app.only_chat();
    app.program_is(Run::Restored, &chat);
    let (screen, title) = chat.read_with(app.cx, |chat, cx| {
        let terminal = chat.terminal_view().expect("its last screen");
        (terminal.read(cx).terminal().snapshot().text(), chat.title())
    });
    assert!(screen.contains("line one\nline two"), "{screen}");
    assert_eq!(title.as_deref(), Some("Working on it"));
    app.click_drawn("agent-terminal-run-again");
    app.program_is(Run::Running, &chat);
    let launched = launches.lock().expect("the launches");
    assert_eq!(launched.len(), 2);
    assert_eq!(launched[0], launched[1]);
}

/// The help about Claude Code's bell is over Claude Code alone, until Don't Show Again.
#[gpui_kit::test]
fn claude_bell_help_once(cx: &mut TestAppContext) {
    let project = Project::rust();
    terminals();
    let mut app = App::open(&project, commands(&project), cx);
    app.terminal_chat("tool");
    assert!(!app.draws("agent-terminal-hint"));
    app.terminal_chat("claude");
    assert!(app.draws("agent-terminal-hint"));
    app.click_drawn("agent-terminal-hint-dismiss");
    assert!(!app.draws("agent-terminal-hint"));
    assert_eq!(app.settings()["glint.agent.terminalBellHint"], false);
    app.terminal_chat("claude");
    assert!(!app.draws("agent-terminal-hint"));
}
