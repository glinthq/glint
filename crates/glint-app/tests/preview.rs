//! A chat's dev servers in a project's window: the program of a configuration in
//! `.claude/launch.json` runs in a terminal tab of its own, in the chat's folder and on its port,
//! until the person stops it. The servers are a stand-in script that notes how it started; a test
//! answers on a server's port itself when it wants it ready.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::fake::{self, Step};
use glint_agent::thread::EntryKind;
use glint_agent_ui::agent::preview::{
    ChipTone, DevServer, PreviewRequest, PreviewRow, SILENT_AFTER, ServerState, setup_message,
};
use glint_agent_ui::agent::{AgentView, Place};
use glint_app::workspace::Workspace;
use glint_base::item::TabItem as _;
use glint_l10n::Locale;
use glint_platform::process::Spawn as _;
use glint_platform::timing::HANG_GUARD;
use glint_tabs::items::terminal::TerminalTool;
use glint_tabs::items::tools::AgentItem;
use glint_tabs::preview::STOP_GRACE;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Focusable, TestAppContext, VisualTestContext};

use crate::common::{
    Project, click_in_row, frame, keys, notification, open_bell, options, press, row_buttons, run,
    said, settings, settle, window,
};

/// Notes a line for each start: its process, its child's, whether the child of its last run still
/// runs, its folder, and its port, greeting and arguments. Then it waits, or ends (`fail`). A
/// `deaf` child hears no SIGTERM.
const SERVER: &str = r#"#!/bin/sh
beside=no
if [ -s "$OUT.child" ]; then
  # What ended and was not waited for yet (Z) holds nothing.
  case "$(ps -o stat= -p "$(cat "$OUT.child")" 2>/dev/null)" in ""|Z*) ;; *) beside=yes ;; esac
fi
child=none
case "$MODE" in
  tree) sleep 600 & child=$! ;;
  # Deaf before it is there: no signal can come too early.
  deaf) trap "" TERM HUP INT; sleep 600 & child=$!; trap - TERM HUP INT ;;
esac
echo "$child" > "$OUT.child"
echo "$$|$child|$beside|$(pwd -P)|$PORT $GREETING $*" >> "$OUT.starts"
case "$MODE" in
  fail) exit 1 ;;
  tree|deaf) wait ;;
  *) exec sleep 600 ;;
esac
"#;

/// What a stand-in server noted as it started.
#[derive(Clone, Debug)]
struct Start {
    process: String,
    child: String,
    beside_its_last_run: bool,
    folder: PathBuf,
    given: String,
}

/// A committed project with the stand-in server, which the person trusts or not.
fn project(trusted: bool) -> Project {
    let project = Project::new(&[("src/lib.rs", "pub fn a() {}\n"), ("web/page.html", "")]);
    project.program("bin/server", SERVER);
    project.commit();
    std::fs::create_dir(project.path("notes")).expect("a folder");
    glint_base::project::use_agent_trust();
    if trusted {
        glint_base::persistence::trust_folder(project.root()).expect("trusted");
    }
    project
}

/// Writes `.claude/launch.json` with stand-in servers: a name, a port, a mode, and more members,
/// each with its comma before it.
fn launch_json(servers: &[(&str, u16, &str, &str)], project: &Project) {
    let configurations = servers.iter().map(|(name, port, mode, more)| {
        let (program, out) = (project.path("bin/server"), project.path("notes").join(name));
        format!(
            r#"{{ "name": "{name}", "runtimeExecutable": "{}", "port": {port},
                 "env": {{ "OUT": "{}", "MODE": "{mode}", "GREETING": "hello" }}{more} }}"#,
            program.display(),
            out.display(),
        )
    });
    let configurations = configurations.collect::<Vec<_>>().join(", ");
    project.write(
        ".claude/launch.json",
        format!(r#"{{ "version": "0.0.1", "configurations": [{configurations}] }}"#),
    );
}

/// Every start of a server so far.
fn starts(name: &str, project: &Project) -> Vec<Start> {
    let notes = project.path("notes").join(format!("{name}.starts"));
    let notes = std::fs::read_to_string(notes).unwrap_or_default();
    let starts = notes.lines().map(|line| {
        let parts: Vec<&str> = line.splitn(5, '|').collect();
        Start {
            process: parts[0].to_owned(),
            child: parts[1].to_owned(),
            beside_its_last_run: parts[2] == "yes",
            folder: PathBuf::from(parts[3]),
            given: parts[4].trim_end().to_owned(),
        }
    });
    starts.collect()
}

/// Ports that nothing listens on now.
fn free_ports<const N: usize>() -> [u16; N] {
    let held = [(); N].map(|()| TcpListener::bind(("127.0.0.1", 0)).expect("a port"));
    held.map(|listener| listener.local_addr().expect("its address").port())
}

/// Whether a process is there (one that was not waited for yet counts).
fn alive(process: &str) -> bool {
    let kill = glint_platform::command("kill")
        .args(["-0", process])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status_alone();
    kill.is_ok_and(|status| status.success())
}

fn open_window<'a>(
    root: Option<&Path>,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    window(root, options(), cx)
}

/// Waits until `done` holds, while the chats take in their agents. The test's clock moves with
/// each look, for a port that is asked every 250 ms and for the time a stop gives.
fn wait(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&mut VisualTestContext) -> bool,
) {
    // A step of the test's clock, not a hang guard.
    wait_ticking(workspace, cx, what, Duration::from_millis(50), done);
}

fn wait_ticking(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    what: &str,
    tick: Duration,
    done: impl Fn(&mut VisualTestContext) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(tick);
        cx.run_until_parked();
        for chat in chats(workspace, cx) {
            chat.update(cx, |chat, cx| chat.pump(cx));
        }
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(started.elapsed() < HANG_GUARD, "{what} did not come");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn chats(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Entity<AgentView>> {
    cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<AgentItem>(cx);
        let chats = items.iter().map(|item| item.read(cx).tool().clone());
        chats.collect()
    })
}

/// The project's chat, with the keyboard in it.
fn open_chat(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<AgentView> {
    run("workbench.action.chat.open", workspace, cx);
    let chat = chats(workspace, cx).remove(0);
    cx.update(|window, cx| chat.update(cx, |chat, cx| chat.focus_prompt(window, cx)));
    frame(cx);
    chat
}

/// A stand-in agent that answers one message.
fn agent(project: &Project) -> String {
    let answer = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
    let steps = [
        Step::Read,
        fake::initialized(),
        fake::session_started("preview"),
        Step::Read,
        Step::Say(answer.into()),
        Step::Read,
    ];
    let program = fake::write(&project.path("notes/agent"), &steps);
    program.expect("a script").display().to_string()
}

/// A chat whose first message made its worktree, with the keyboard in it.
fn worktree_chat(
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<AgentView> {
    run("glint.agent.newWorktreeChat", workspace, cx);
    let chat = chats(workspace, cx).pop().expect("a chat");
    let program = agent(project);
    cx.update(|window, cx| {
        chat.update(cx, |chat, cx| {
            chat.start_in(Place::Worktree, cx);
            chat.set_program(&program, window, cx);
            chat.send("Make a page", cx);
            chat.focus_prompt(window, cx);
        })
    });
    wait(workspace, cx, "the worktree", |cx| {
        chat.read_with(cx, |chat, _| {
            chat.chat_worktree().is_some() && !chat.session().thread().is_running()
        })
    });
    chat
}

fn folder(chat: &Entity<AgentView>, cx: &mut VisualTestContext) -> PathBuf {
    chat.read_with(cx, |chat, _| chat.preview_folder().to_path_buf())
}

/// Starts a server from the chat's Preview menu, and waits until its program noted it.
fn start(
    name: &str,
    chat: &Entity<AgentView>,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> DevServer {
    let before = starts(name, project).len();
    chat.update(cx, |chat, cx| chat.start_dev_server(name, cx));
    let folder = folder(chat, cx);
    wait(workspace, cx, "the server's start", |cx| {
        starts(name, project).len() > before && server(name, &folder, cx).is_some()
    });
    server(name, &folder, cx).expect("the server")
}

fn servers(cx: &mut VisualTestContext) -> Vec<DevServer> {
    cx.update(|_, cx| {
        let servers = glint_agent_ui::agent::preview::dev_servers(cx);
        servers.read(cx).servers().to_vec()
    })
}

fn server(name: &str, folder: &Path, cx: &mut VisualTestContext) -> Option<DevServer> {
    let mut servers = servers(cx).into_iter();
    servers.find(|server| server.folder == folder && server.name == name)
}

/// The server as it is now.
fn now(server: &DevServer, cx: &mut VisualTestContext) -> DevServer {
    let found = servers(cx).into_iter().find(|now| now.id == server.id);
    found.expect("a server that is listed")
}

fn ask(request: PreviewRequest, chat: &Entity<AgentView>, cx: &mut VisualTestContext) {
    chat.update(cx, |chat, cx| chat.preview_request(request, cx));
}

/// The chat's chips: their words and their look.
fn chips(chat: &Entity<AgentView>, cx: &mut VisualTestContext) -> Vec<(String, ChipTone)> {
    chat.read_with(cx, |chat, cx| {
        let chips = chat.dev_server_chips(cx).into_iter();
        chips.map(|chip| (chip.label, chip.tone)).collect()
    })
}

/// The terminal tabs with a server's log.
fn logs(
    name: &str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<TerminalTool>> {
    cx.update(|_, cx| {
        let terminals = workspace.read(cx).items_of::<TerminalTool>(cx);
        let logs = terminals.into_iter();
        logs.filter(|tab| tab.read(cx).tab_title(cx) == name)
            .collect()
    })
}

/// Gives a tab the keyboard.
fn focus<T: Focusable>(view: &Entity<T>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let handle = view.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    frame(cx);
}

fn has_keyboard<T: Focusable>(view: &Entity<T>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        let handle = view.read(cx).focus_handle(cx);
        handle.contains_focused(window, cx)
    })
}

/// Another program holds the port that the file names.
#[gpui_kit::test]
fn a_server_runs_in_its_chats_folder_on_its_own_port(cx: &mut TestAppContext) {
    let project = project(true);
    // Asked for by number: one that the system gives may have no room above it for the servers'.
    let hold = |port: u16| Some((TcpListener::bind(("127.0.0.1", port)).ok()?, port));
    let mut ports = (20_000..60_000).step_by(997);
    let (_held, port) = ports.find_map(hold).expect("a port to hold");
    let args = format!(r#", "runtimeArgs": ["--port", "{port}"]"#);
    launch_json(&[("my-app", port, "wait", &args)], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let in_project = open_chat(&workspace, cx);
    let in_worktree = worktree_chat(&project, &workspace, cx);
    let worktree = folder(&in_worktree, cx);
    let mut last = port;
    for (chat, folder) in [
        (in_project, project.root()),
        (in_worktree, worktree.as_path()),
    ] {
        let server = start("my-app", &chat, &project, &workspace, cx);
        assert!(last < server.port && server.port <= port + 100);
        last = server.port;
        assert_eq!(server.url, format!("http://localhost:{last}"));
        let noted = starts("my-app", &project).pop().expect("a start");
        assert_eq!(
            noted.folder,
            std::fs::canonicalize(folder).expect("a folder")
        );
        assert_eq!(noted.given, format!("{last} hello --port {last}"));
    }
    assert_eq!(logs("my-app", &workspace, cx).len(), 2);
}

#[gpui_kit::test]
fn the_chip_and_the_browser_follow_the_port(cx: &mut TestAppContext) {
    let project = project(true);
    let [web, api, slow] = free_ports();
    launch_json(
        &[
            ("web", web, "wait", ""),
            ("api", api, "wait", ""),
            ("slow", slow, "wait", ""),
        ],
        &project,
    );
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let answer = |port: u16| TcpListener::bind(("127.0.0.1", port)).expect("its port");
    let turns = |server: &DevServer, state: ServerState, cx: &mut VisualTestContext| {
        wait(&workspace, cx, "its state", |cx| {
            now(server, cx).state == state
        });
    };

    let server = start("web", &chat, &project, &workspace, cx);
    let web = format!("web :{web}");
    assert_eq!(chips(&chat, cx), [(web.clone(), ChipTone::Starting)]);
    assert_eq!(cx.opened_url(), None);
    let _web = answer(server.port);
    turns(&server, ServerState::Ready, cx);
    assert_eq!(chips(&chat, cx), [(web.clone(), ChipTone::Ready)]);
    assert_eq!(cx.opened_url(), Some(server.url));

    // Its page opens once, and none with the setting.
    let other = "https://tryglint.dev";
    cx.update(|_, cx| cx.open_url(other));
    settings(r#"{"glint.preview.openBrowser": "never"}"#, cx);
    let server = start("api", &chat, &project, &workspace, cx);
    let _api = answer(server.port);
    turns(&server, ServerState::Ready, cx);

    // One that does not answer for two minutes runs on.
    let server = start("slow", &chat, &project, &workspace, cx);
    cx.executor().advance_clock(SILENT_AFTER);
    turns(&server, ServerState::Silent, cx);
    assert_eq!(
        now(&server, cx).problem(Locale::En),
        Some(format!(
            "slow has not answered on port {slow}. Set \"port\" in .claude/launch.json if it \
             serves another one."
        ))
    );
    assert!(alive(&starts("slow", &project)[0].process));
    assert_eq!(
        chips(&chat, cx),
        [
            (web, ChipTone::Ready),
            (format!("api :{api}"), ChipTone::Ready),
            (format!("slow :{slow}"), ChipTone::Silent),
        ]
    );
    assert_eq!(cx.opened_url().as_deref(), Some(other));
}

/// The new run is in another window: a chat's folder shows in both.
#[gpui_kit::test]
fn an_exit_is_red_until_a_new_run(cx: &mut TestAppContext) {
    let project = project(true);
    let [port] = free_ports();
    launch_json(&[("my-app", port, "fail", "")], &project);
    let mut app = cx.clone();
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let server = start("my-app", &chat, &project, &workspace, cx);
    wait(&workspace, cx, "its end", |cx| {
        now(&server, cx).state == ServerState::Exited(Some(1))
    });
    let red = ("my-app exited with code 1".to_owned(), ChipTone::Failed);
    assert_eq!(chips(&chat, cx), [red]);
    assert_eq!(logs("my-app", &workspace, cx).len(), 1, "its log stays");

    launch_json(&[("my-app", port, "wait", "")], &project);
    let (other, other_cx) = open_window(Some(project.root()), &mut app);
    let other_chat = open_chat(&other, other_cx);
    other_chat.update(other_cx, |chat, cx| chat.start_dev_server("my-app", cx));
    wait(&other, other_cx, "its new run", |cx| {
        starts("my-app", &project).len() == 2 && servers(cx).len() == 2
    });
    let starting = [(format!("my-app :{port}"), ChipTone::Starting)];
    assert_eq!(chips(&other_chat, other_cx), starting);
    assert_eq!(chips(&chat, cx), starting);
}

/// Each server is ended in its own way.
#[gpui_kit::test]
fn stop_ctrl_c_and_a_closed_tab_end_it_and_what_it_started(cx: &mut TestAppContext) {
    let project = project(true);
    let [stopped, closed, keyed, deaf] = free_ports();
    launch_json(
        &[
            ("stopped", stopped, "tree", ""),
            ("closed", closed, "tree", ""),
            ("keyed", keyed, "wait", ""),
            ("deaf", deaf, "deaf", ""),
        ],
        &project,
    );
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let gone = |name: &str, cx: &mut VisualTestContext| {
        let run = starts(name, &project).pop().expect("a start");
        wait(&workspace, cx, "the end of all it started", |_| {
            !alive(&run.process) && !alive(&run.child)
        });
    };
    let running = start("stopped", &chat, &project, &workspace, cx);
    ask(PreviewRequest::Stop(running.id), &chat, cx);
    gone("stopped", cx);

    start("closed", &chat, &project, &workspace, cx);
    let tab = logs("closed", &workspace, cx).remove(0).entity_id();
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.close_item(tab, window, cx)));
    cx.run_until_parked();
    let listed = server("closed", project.root(), cx);
    assert!(listed.is_none(), "it goes with its tab");
    gone("closed", cx);

    // The owner, 2026-12-12: this is a stop, not a failure.
    start("keyed", &chat, &project, &workspace, cx);
    let tab = logs("keyed", &workspace, cx).remove(0);
    focus(&tab, cx);
    keys("ctrl-c", cx);
    gone("keyed", cx);

    // A child that hears no SIGTERM outlives the server, and is killed when its time is over.
    let server = start("deaf", &chat, &project, &workspace, cx);
    let child = starts("deaf", &project).remove(0).child;
    ask(PreviewRequest::Stop(server.id), &chat, cx);
    wait_ticking(&workspace, cx, "its end", Duration::ZERO, |cx| {
        !now(&server, cx).is_running()
    });
    assert!(alive(&child));
    cx.executor().advance_clock(STOP_GRACE);
    gone("deaf", cx);

    wait(&workspace, cx, "every end is heard", |cx| {
        servers(cx).iter().all(|server| !server.is_running())
    });
    let left = servers(cx).into_iter();
    let left: Vec<_> = left.map(|server| (server.name, server.state)).collect();
    let expected = ["stopped", "keyed", "deaf"];
    assert_eq!(
        left,
        expected.map(|name| (name.to_owned(), ServerState::Stopped))
    );
    assert_eq!(chips(&chat, cx), []);
    for name in expected {
        assert_eq!(
            logs(name, &workspace, cx).len(),
            1,
            "the log of {name} stays"
        );
    }
}

#[gpui_kit::test]
fn a_restart_keeps_its_tab_and_the_keyboard_and_reads_the_file_again(cx: &mut TestAppContext) {
    let project = project(true);
    let [port] = free_ports();
    launch_json(&[("my-app", port, "wait", "")], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let server = start("my-app", &chat, &project, &workspace, cx);
    let tab = logs("my-app", &workspace, cx).remove(0);
    let runs_again = |runs: usize, cx: &mut VisualTestContext| {
        wait(&workspace, cx, "its new run", |cx| {
            starts("my-app", &project).len() == runs
                && now(&server, cx).state == ServerState::Starting
        });
        let last = starts("my-app", &project).swap_remove(runs - 2);
        assert!(!alive(&last.process));
    };
    // The person writes in the chat, then in the server's own tab.
    assert!(has_keyboard(&chat, cx));
    ask(PreviewRequest::Restart(server.id), &chat, cx);
    runs_again(2, cx);
    assert!(has_keyboard(&chat, cx));
    focus(&tab, cx);
    ask(PreviewRequest::Restart(server.id), &chat, cx);
    runs_again(3, cx);
    assert!(has_keyboard(&tab, cx));

    launch_json(&[("my-app", port, "wait", r#", "cwd": "web""#)], &project);
    ask(PreviewRequest::Stop(server.id), &chat, cx);
    wait(&workspace, cx, "its end", |cx| {
        !now(&server, cx).is_running()
    });
    let again = start("my-app", &chat, &project, &workspace, cx);
    assert_eq!(again.id, server.id);
    let folders = starts("my-app", &project).into_iter().map(|run| run.folder);
    let root = std::fs::canonicalize(project.root()).expect("a folder");
    let expected = [root.clone(), root.clone(), root.clone(), root.join("web")];
    assert_eq!(folders.collect::<Vec<_>>(), expected);
    assert_eq!(logs("my-app", &workspace, cx), [tab]);

    // One that was restarted and then ends by itself does not start again.
    launch_json(&[("my-app", port, "fail", "")], &project);
    ask(PreviewRequest::Restart(server.id), &chat, cx);
    let so_far = |cx: &mut VisualTestContext| {
        let state = now(&server, cx).state;
        (starts("my-app", &project).len(), state)
    };
    let failed = (5, ServerState::Exited(Some(1)));
    wait(&workspace, cx, "its end", |cx| {
        let so_far = so_far(cx);
        so_far == failed || so_far.0 > 5
    });
    settle(cx);
    assert_eq!(so_far(cx), failed);
}

#[gpui_kit::test]
fn remove_worktree_stops_its_servers_and_a_closed_chat_does_not(cx: &mut TestAppContext) {
    let project = project(true);
    let [port] = free_ports();
    launch_json(&[("my-app", port, "wait", "")], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let in_project = start("my-app", &chat, &project, &workspace, cx);
    let other = worktree_chat(&project, &workspace, cx);
    let in_worktree = start("my-app", &other, &project, &workspace, cx);
    let runs = starts("my-app", &project);

    let item = cx.update(|_, cx| workspace.read(cx).items_of::<AgentItem>(cx).remove(0));
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.close_item(item.entity_id(), window, cx));
    });
    drop((chat, item));
    settle(cx);
    assert_eq!(chats(&workspace, cx), std::slice::from_ref(&other));
    let worktree = folder(&other, cx);
    other.update(cx, |chat, cx| chat.ask_remove_worktree(cx));
    wait(&workspace, cx, "the worktree's end", |_| !worktree.exists());
    assert!(!alive(&runs[1].process), "it ended before its folder went");
    assert_eq!(now(&in_worktree, cx).state, ServerState::Stopped);
    assert!(alive(&runs[0].process));
    assert_eq!(now(&in_project, cx).state, ServerState::Starting);
}

#[gpui_kit::test]
fn untrusted_starts_nothing(cx: &mut TestAppContext) {
    let project = project(false);
    let [port] = free_ports();
    launch_json(&[("my-app", port, "wait", "")], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    chat.update(cx, |chat, cx| chat.read_launch_json(cx));
    wait(&workspace, cx, "the file", |cx| {
        chat.read_with(cx, |chat, _| chat.launch_json_read())
    });
    let why = "Runs only in a trusted folder.";
    let menu = chat.read_with(cx, |chat, cx| chat.preview_menu(cx));
    let row = &menu.entries[0];
    assert_eq!(row.row.label, "my-app");
    assert_eq!(row.row.dimmed.as_deref(), Some(why));
    assert_eq!(row.click, None);
    let mut end = menu.end.iter();
    let trust = end.find(|(_, action)| *action == PreviewRow::TrustFolder);
    assert!(trust.is_some_and(|(row, _)| row.label == "Trust Folder"));

    // Asked anyway, by a command or by a row that was read before, the window refuses.
    chat.update(cx, |chat, cx| chat.start_dev_server("my-app", cx));
    let refused = "Cannot start my-app";
    wait(&workspace, cx, "the refusal", |cx| {
        said(&workspace, cx).iter().any(|title| title == refused)
    });
    let note = notification(refused, &workspace, cx);
    assert_eq!(note.message.as_deref(), Some(why));
    let button = note.action.expect("a button");
    assert_eq!(button.label, "Trust Folder");
    assert_eq!(button.command, "glint.trustWorkspace");
    assert!(logs("my-app", &workspace, cx).is_empty());
    assert!(starts("my-app", &project).is_empty());
}

/// The chat in front may work in another folder than the window's: Trust Folder of a start it was
/// refused trusts that one.
#[gpui_kit::test]
fn trust_folder_of_a_refused_start_is_about_the_chats_folder(cx: &mut TestAppContext) {
    let [own, other] = [project(false), project(false)];
    let [port] = free_ports();
    launch_json(&[("my-app", port, "wait", "")], &other);
    let (workspace, cx) = open_window(Some(own.root()), cx);
    let folder = other.root().to_path_buf();
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.new_chat_in(Some(folder), window, cx);
        })
    });
    settle(cx);
    run("glint.preview.start", &workspace, cx);
    let refused = "Cannot start my-app";
    wait(&workspace, cx, "the refusal", |cx| {
        said(&workspace, cx).iter().any(|title| title == refused)
    });
    open_bell(&workspace, cx);
    assert_eq!(row_buttons(refused, &workspace, cx), ["Trust Folder"]);
    click_in_row("Trust Folder", refused, &workspace, cx);
    let trusted = |project: &Project| glint_base::persistence::is_trusted(project.root());
    assert!(trusted(&other));
    assert!(!trusted(&own), "nobody asked about it");
}

#[gpui_kit::test]
fn commands_act_on_the_chat_in_front_and_pick_among_several(cx: &mut TestAppContext) {
    let project = project(true);
    let [web, api] = free_ports();
    launch_json(
        &[("web", web, "wait", ""), ("api", api, "wait", "")],
        &project,
    );
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let picker = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let picker = workspace.read(cx).preview_picker()?;
            Some(picker.read(cx).delegate.row_labels())
        })
    };
    let pick = |command: &str, answer: &str, cx: &mut VisualTestContext| {
        run(command, &workspace, cx);
        wait(&workspace, cx, "a question", |cx| picker(cx).is_some());
        assert_eq!(picker(cx).expect("rows"), ["web", "api"], "{command}");
        keys(answer, cx);
    };
    let runs = |name: &str, folder: &Path, cx: &mut VisualTestContext| {
        server(name, folder, cx).is_some_and(|server| server.is_running())
    };

    // Without a chat, the project's.
    let root = project.root();
    pick("glint.preview.start", "down enter", cx);
    wait(&workspace, cx, "api", |cx| {
        runs("api", root, cx) && starts("api", &project).len() == 1
    });
    // One runs, so there is nothing to ask.
    run("glint.preview.openInBrowser", &workspace, cx);
    assert_eq!(cx.opened_url(), Some(format!("http://localhost:{api}")));
    run("glint.preview.restart", &workspace, cx);
    wait(&workspace, cx, "api again", |cx| {
        runs("api", root, cx) && starts("api", &project).len() == 2
    });
    run("glint.preview.stop", &workspace, cx);
    wait(&workspace, cx, "its end", |cx| !runs("api", root, cx));
    assert_eq!(picker(cx), None);
    assert!(starts("web", &project).is_empty());

    // With a chat in front, its worktree's.
    let chat = worktree_chat(&project, &workspace, cx);
    let worktree = folder(&chat, cx);
    pick("glint.preview.start", "enter", cx);
    wait(&workspace, cx, "web", |cx| runs("web", &worktree, cx));
    pick("glint.preview.start", "down enter", cx);
    wait(&workspace, cx, "api there", |cx| runs("api", &worktree, cx));
    pick("glint.preview.stop", "down enter", cx);
    wait(&workspace, cx, "its end", |cx| !runs("api", &worktree, cx));
    assert!(runs("web", &worktree, cx));
}

/// The file lists nothing, and the chat is out of sight.
#[gpui_kit::test]
fn with_no_servers_set_up_asks_the_chat(cx: &mut TestAppContext) {
    let project = project(true);
    launch_json(&[], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let program = agent(&project);
    cx.update(|window, cx| chat.update(cx, |chat, cx| chat.set_program(&program, window, cx)));
    let in_sight = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let ws = workspace.read(cx);
            let item = ws.items_of::<AgentItem>(cx).remove(0);
            ws.is_in_sight(item.entity_id(), cx)
        })
    };
    run("workbench.action.toggleAuxiliaryBar", &workspace, cx);
    assert!(!in_sight(cx));
    run("glint.preview.start", &workspace, cx);
    let none = "No dev servers for this project yet";
    wait(&workspace, cx, "the answer", |cx| {
        said(&workspace, cx).iter().any(|title| title == none)
    });
    press(none, &workspace, cx);
    let sent = |cx: &mut VisualTestContext| {
        chat.read_with(cx, |chat, _| {
            let entries = chat.session().thread().entries().iter();
            let sent = entries.filter_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } => Some(text.clone()),
                _ => None,
            });
            sent.collect::<Vec<_>>()
        })
    };
    wait(&workspace, cx, "the message", |cx| !sent(cx).is_empty());
    assert_eq!(sent(cx), [setup_message(Locale::En)]);
    assert!(in_sight(cx));

    // A chat covered by a maximized island comes in sight as well.
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_editor(window, cx)));
    run("glint.maximizeIsland", &workspace, cx);
    assert!(!in_sight(cx));
    run("glint.preview.setUp", &workspace, cx);
    assert!(in_sight(cx));
    assert_eq!(chats(&workspace, cx).len(), 1);
}

/// A chat without a folder works in the home folder, which is no project's.
#[gpui_kit::test]
fn commands_need_a_folder(cx: &mut TestAppContext) {
    let (workspace, cx) = open_window(None, cx);
    let first = "Open a folder first";
    run("glint.preview.setUp", &workspace, cx);
    assert_eq!(said(&workspace, cx), [first]);
    assert!(chats(&workspace, cx).is_empty());
    let chat = open_chat(&workspace, cx);
    run("glint.preview.stop", &workspace, cx);
    run("glint.preview.setUp", &workspace, cx);
    assert_eq!(said(&workspace, cx), [first; 3]);
    let blank = chat.read_with(cx, |chat, _| chat.session().thread().entries().is_empty());
    assert!(blank, "nothing was sent");
}

/// A folder goes with Remove Worktree.
#[gpui_kit::test]
fn a_stop_or_a_folder_that_goes_wins_over_a_start_on_its_way(cx: &mut TestAppContext) {
    let project = project(true);
    let [port] = free_ports();
    launch_json(&[("my-app", port, "wait", "")], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let folder_goes = |cx: &mut VisualTestContext| {
        let stopped = cx.update(|_, cx| glint_tabs::preview::stop_in(project.root(), cx));
        stopped.detach();
    };
    chat.update(cx, |chat, cx| chat.start_dev_server("my-app", cx));
    folder_goes(cx);
    settle(cx);
    assert!(servers(cx).is_empty());
    assert!(logs("my-app", &workspace, cx).is_empty());

    for round in 1..=2 {
        let server = start("my-app", &chat, &project, &workspace, cx);
        ask(PreviewRequest::Restart(server.id), &chat, cx);
        if round == 1 {
            folder_goes(cx);
        } else {
            ask(PreviewRequest::Stop(server.id), &chat, cx);
        }
        wait(&workspace, cx, "its end", |cx| {
            !now(&server, cx).is_running()
        });
        // A restart waits for no more than twice the time a stop gives.
        cx.executor().advance_clock(STOP_GRACE * 3);
        cx.run_until_parked();
        assert_eq!(now(&server, cx).state, ServerState::Stopped);
        assert_eq!(starts("my-app", &project).len(), round);
    }
}

/// The child of the last run could still hold the port.
#[gpui_kit::test]
fn a_restart_waits_for_the_last_run_and_starts_it_once(cx: &mut TestAppContext) {
    let project = project(true);
    let [port] = free_ports();
    launch_json(&[("my-app", port, "deaf", "")], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    let chat = open_chat(&workspace, cx);
    let server = start("my-app", &chat, &project, &workspace, cx);
    let one_more = |runs: usize, cx: &mut VisualTestContext| {
        wait(&workspace, cx, "a new run", |_| {
            starts("my-app", &project).len() >= runs
        });
        let server = now(&server, cx);
        assert_eq!((server.state, server.port), (ServerState::Starting, port));
        let runs_so_far = starts("my-app", &project);
        assert_eq!(runs_so_far.len(), runs);
        assert!(!runs_so_far[runs - 1].beside_its_last_run);
    };
    // Asked while it runs. With the clock still, its child outlives it.
    ask(PreviewRequest::Restart(server.id), &chat, cx);
    wait_ticking(&workspace, cx, "its end", Duration::ZERO, |cx| {
        !now(&server, cx).is_running()
    });
    ask(PreviewRequest::Restart(server.id), &chat, cx);
    chat.update(cx, |chat, cx| chat.start_dev_server("my-app", cx));
    cx.run_until_parked();
    assert_eq!(starts("my-app", &project).len(), 1);
    one_more(2, cx);

    // Asked after a stop.
    let child = starts("my-app", &project)[1].child.clone();
    ask(PreviewRequest::Stop(server.id), &chat, cx);
    wait(&workspace, cx, "the end of both", |cx| {
        !alive(&child) && !now(&server, cx).is_running()
    });
    for _ in 0..2 {
        ask(PreviewRequest::Restart(server.id), &chat, cx);
    }
    one_more(3, cx);
}

/// A scene of glint-shot clicks the globe inside a step, with the workspace in hand. It found no
/// plain icon button by its id, and the scene had no menu.
#[gpui_kit::test]
fn a_scene_finds_the_globe_by_its_id(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
    let project = project(true);
    launch_json(&[("my-app", 3000, "wait", "")], &project);
    let (workspace, cx) = open_window(Some(project.root()), cx);
    open_chat(&workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |_, cx| {
            let position = window.find("agent-preview-button").bounds().center();
            let (button, modifiers) = (MouseButton::Left, Modifiers::none());
            let press = MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            };
            let release = MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 1,
            };
            window.dispatch_event(PlatformInput::MouseDown(press), cx);
            window.dispatch_event(PlatformInput::MouseUp(release), cx);
        })
    });
    settle(cx);
    frame(cx);
    let open = cx.update(|window, _| window.try_find("popup-menu").is_some());
    assert!(open, "the Preview menu");
}
