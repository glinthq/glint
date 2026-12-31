//! Sending a task to another machine in a project window: where its Where sends it, Auto passing a
//! busy machine by, moving a task between turns, and the counts per machine.
//!
//! The other machine, the agents and `origin` are those of `machines.rs`. How busy a machine is,
//! which only a machine paired by code reports, is set as its host would report it
//! ([`Workspace::set_machine_load`]).
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use glint_agent_ui::agent::chats_list;
use glint_app::workspace::Workspace;
use glint_platform::timing::HANG_GUARD;
use glint_work::host::work_asks::*;
use glint_work_ui::{RunNote, WorkEvent};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::machines::{
    Pc, bare, chat_machine, on_machine, project, settings, stage_to, worktree_in,
};
use super::work_runner::{
    ANSWER, Fakes, RESULT, emit, field, forget_window, git, note, setup, task, until, window,
    worktree as local_worktree, world,
};

/// The name of this machine as Where shows it.
fn this_machine() -> &'static str {
    match glint_platform::Platform::native() {
        glint_platform::Platform::Mac => "This Mac",
        glint_platform::Platform::Windows => "This PC",
        glint_platform::Platform::Linux => "This computer",
    }
}

/// Waits until the task's runner chat, in worktree `name`, finished its first turn.
fn turn_ended(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    fakes: &Fakes,
    number: u32,
    name: &str,
) {
    until(cx, "the turn's end", |cx| {
        !fakes.received(name, 1).is_empty()
            && cx.update(|cx| {
                ws.read(cx).runner_chats(number).is_some_and(|(view, _)| {
                    matches!(
                        chats_list::State::of(view.read(cx).activity()),
                        chats_list::State::Idle | chats_list::State::Unseen
                    )
                })
            })
    });
}

/// `machine: local` stays here although `runOn` names only the PC; Where writes `machine:`, and the
/// task goes to that machine however busy it is. Auto passes by a machine whose CPU or memory is at
/// `busyAt` or above, or that someone uses, and says so; once the machine has room, Auto takes it.
/// The status bar counts the agents of each machine.
#[gpui_kit::test]
fn a_task_goes_where_it_says_and_auto_passes_a_busy_pc(cx: &mut TestAppContext) {
    let root = project("where");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    let by_hand = "stage: in-progress\nautostart: false";
    task(
        &root,
        "001-here",
        "stage: in-progress\nmachine: local",
        "Here",
    );
    let there = task(&root, "002-there", by_hand, "There").join("task.md");
    task(&root, "003-auto", by_hand, "Auto");
    for name in ["001-here", "002-there", "003-auto"] {
        fakes.chat(name, 1, true, None);
    }
    let machines = [pc.entry("pc", "Home PC", 3, &fakes.program())];
    let more = r#", "glint.work.maxAgents": 2, "glint.work.busyAt": 85"#;
    setup(cx, &settings(&fakes, &pc.ssh, &machines, r#"["pc"]"#, more));
    let (_window, ws) = window(cx, &root);
    until(cx, "001 here", |cx| {
        cx.update(|cx| ws.read(cx).runner_chats(1).is_some())
    });
    assert_eq!(chat_machine(cx, &ws, 1), None);
    assert!(local_worktree(&root, "001-here").is_dir());
    assert!(!pc.worktree(&root, "001-here").exists());

    let load = |cx: &mut TestAppContext, cpu, memory, in_use| {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.set_machine_load("pc", cpu, memory, in_use, cx)
            })
        });
        settle(cx);
    };
    load(cx, 85, 20, false);
    emit(cx, &ws, WorkEvent::SetMachine(2, "pc".into()));
    until(cx, "machine: pc", |_| {
        field(&there, "machine").as_deref() == Some("pc")
    });
    emit(cx, &ws, WorkEvent::StartTask(3));
    let busy = Some(RunNote::Busy("Home PC".into()));
    until(cx, "Auto waiting", |cx| note(cx, &ws, 3) == busy);
    emit(cx, &ws, WorkEvent::StartTask(2));
    until(cx, "002 there", |cx| {
        on_machine(cx, &ws, 2).as_deref() == Some("pc")
    });
    assert!(pc.worktree(&root, "002-there").is_dir());
    for (why, cpu, memory, in_use) in [
        ("its CPU", 85, 20, false),
        ("its memory", 10, 85, false),
        ("someone uses it", 10, 20, true),
    ] {
        load(cx, cpu, memory, in_use);
        assert_eq!(note(cx, &ws, 3), busy, "{why}");
    }
    let counts = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).machines_status(cx));
    let here = this_machine();
    until(cx, "in use, and one agent on each", |cx| {
        counts(cx) == Some(format!("{here} 1/2 · Home PC 1/3 · in use"))
    });

    load(cx, 84, 84, false);
    until(cx, "Auto there", |cx| {
        on_machine(cx, &ws, 3).as_deref() == Some("pc")
    });
    assert!(pc.worktree(&root, "003-auto").is_dir());
    until(cx, "two agents there", |cx| {
        counts(cx) == Some(format!("{here} 1/2 · Home PC 2/3"))
    });
    for name in ["001-here", "002-there", "003-auto"] {
        fakes.go(name, 1);
    }
}

/// Lets the runner pass over its tasks.
fn settle(cx: &mut TestAppContext) {
    for _ in 0..5 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(50));
    }
}

/// Move to… between turns commits and pushes what the worktree has, makes the worktree on the new
/// machine on that branch, carries the chat's history to the next chat there, removes the old
/// worktree and writes `machine`; and back again.
#[gpui_kit::test]
fn move_a_task(cx: &mut TestAppContext) {
    let root = project("move");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(
        &root,
        "001-move",
        "stage: in-progress\nmachine: local",
        "Move me",
    );
    fakes.chat(
        "001-move",
        1,
        false,
        Some("echo half done > work.txt".into()),
    );
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    setup(
        cx,
        &settings(&fakes, &pc.ssh, &machines, r#"["local"]"#, ""),
    );
    let (_window, ws) = window(cx, &root);
    turn_ended(cx, &ws, &fakes, 1, "001-move");
    let here = local_worktree(&root, "001-move");
    assert!(here.join("work.txt").is_file());

    // The chat that goes on there, and the one back here after.
    fakes.chat("001-move", 2, false, None);
    fakes.chat("001-move", 3, false, None);
    emit(cx, &ws, WorkEvent::MoveTask(1, "pc".into()));
    until(cx, "the task on the PC", |cx| {
        on_machine(cx, &ws, 1).as_deref() == Some("pc")
            && !cx.update(|cx| ws.read(cx).task_moving(1))
    });
    let there = pc.worktree(&root, "001-move");
    // (1) committed and pushed from here.
    let pushed = git(
        &bare(&root),
        &["log", "--format=%s", "-1", "glint/001-move"],
    );
    assert_eq!(pushed.trim(), "WIP: 001 moved to Home PC");
    // (2) the worktree there, on the branch, with what the worktree here had.
    assert_eq!(
        git(&there, &["branch", "--show-current"]).trim(),
        "glint/001-move"
    );
    assert_eq!(
        std::fs::read_to_string(there.join("work.txt"))
            .expect("moved")
            .trim(),
        "half done"
    );
    // (3) the chat goes on there: the runner's next chat there gets its history first.
    until(cx, "the chat there with the history", |_| {
        fakes.received("001-move", 2).contains("Done.")
    });
    assert_eq!(chat_machine(cx, &ws, 1).as_deref(), Some("Home PC"));
    assert_eq!(
        cx.update(|cx| ws.read(cx).carried_history(1).map(str::to_owned)),
        None
    );
    // (4) the worktree here went, and `machine` says where it is.
    assert!(!here.exists(), "the old worktree is removed");
    until(cx, "machine: pc there", |_| {
        field(&there.join("tasks/001-move/task.md"), "machine").as_deref() == Some("pc")
    });

    // And back to this machine, once that chat's turn ended.
    until(cx, "the turn there ended", |cx| {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.move_refused(1, cx)))
            .is_none()
    });
    emit(cx, &ws, WorkEvent::MoveTask(1, "local".into()));
    until(cx, "the task here again", |cx| {
        on_machine(cx, &ws, 1).is_none() && !cx.update(|cx| ws.read(cx).task_moving(1))
    });
    assert_eq!(
        std::fs::read_to_string(here.join("work.txt"))
            .expect("back")
            .trim(),
        "half done"
    );
    assert!(!there.exists(), "the worktree there is removed");
    until(cx, "machine: local here", |_| {
        field(&here.join("tasks/001-move/task.md"), "machine").as_deref() == Some("local")
    });
}

/// A task whose agent is in a turn does not move, and says why. A step that fails stops the move:
/// the task stays where it was, its branch pushed, and the Next step card names the step and why;
/// Keep Here clears it.
#[gpui_kit::test]
fn a_move_that_cannot_be_made_leaves_the_task_here(cx: &mut TestAppContext) {
    let root = project("stay");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    let front = "stage: in-progress\nmachine: local";
    task(&root, "001-stay", front, "Stay");
    fakes.chat("001-stay", 1, true, Some("echo mine > work.txt".into()));
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    setup(
        cx,
        &settings(&fakes, &pc.ssh, &machines, r#"["local"]"#, ""),
    );
    let (_window, ws) = window(cx, &root);
    // Why Move to… is disabled, as the panel shows it.
    let stays =
        |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).work_snapshot().stay.get(&1).cloned());
    until(cx, "Move to… disabled", |cx| {
        stays(cx).as_deref() == Some("Its agent is in a turn. Move it once the turn ends.")
    });
    emit(cx, &ws, WorkEvent::MoveTask(1, "pc".into()));
    settle(cx);
    assert!(!cx.update(|cx| ws.read(cx).task_moving(1)));
    assert!(!pc.worktree(&root, "001-stay").exists());

    fakes.go("001-stay", 1);
    turn_ended(cx, &ws, &fakes, 1, "001-stay");
    until(cx, "Move to… enabled", |cx| stays(cx).is_none());
    pc.away(true);
    emit(cx, &ws, WorkEvent::MoveTask(1, "pc".into()));
    let failed = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).work_snapshot().moves.get(&1).cloned())
    };
    until(cx, "the failed move", |cx| failed(cx).is_some());
    let why = failed(cx).expect("failed");
    assert_eq!(why.to, "Home PC");
    assert_eq!(why.step, "Make the worktree on Home PC");
    assert!(!why.why.is_empty());
    let here = local_worktree(&root, "001-stay");
    assert!(here.join("work.txt").is_file(), "the task stays here");
    assert_eq!(on_machine(cx, &ws, 1), None);
    let last = ["log", "--format=%s", "-1", "glint/001-stay"];
    assert_eq!(
        git(&bare(&root), &last).trim(),
        "WIP: 001 moved to Home PC",
        "its branch was pushed"
    );
    emit(cx, &ws, WorkEvent::KeepHere(1));
    until(cx, "the card gone", |cx| failed(cx).is_none());
}

// ----- a machine paired by code: sessions that go on without this machine -----

/// The helper every machine paired by code of these tests runs: this crate's Glint.
fn link_helper() {
    static SET: OnceLock<()> = OnceLock::new();
    SET.get_or_init(|| {
        // SAFETY: set once, before any test reads it.
        unsafe { std::env::set_var("GLINT_LINK_HELPER", env!("CARGO_BIN_EXE_Glint")) };
    });
}

/// Where the paired PC keeps its projects.
fn pc_folder(root: &Path) -> PathBuf {
    root.with_extension("pc-work")
}

/// A host on loopback, its projects in [`pc_folder`], paired with this Glint (whose data folder
/// is the world's); returns the host and its `glint.machines` entry with Claude Code's
/// program `claude`.
fn paired_host(root: &Path, claude: &str, max: u32) -> (glint_link::Host, String) {
    let config = host_config(&root.with_extension("host"), &pc_folder(root));
    let host = glint_link::Host::start(config).expect("the host starts");
    let address = (Ipv4Addr::LOCALHOST, host.port()).into();
    let entry = pair(&world().join("data"), &host, address, claude, max);
    (host, entry.to_string())
}

/// A host "Home PC" on loopback, which keeps its own files in `dir` and the projects in `folder`.
pub(super) fn host_config(dir: &Path, folder: &Path) -> glint_link::HostConfig {
    std::fs::create_dir_all(folder).expect("the host's folder");
    let mut config =
        glint_link::HostConfig::new(dir.join("state"), "Home PC", folder.display().to_string());
    config.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    config.port = 0;
    config.announce = false;
    config.session_log = dir.join("sessions");
    config.glint = env!("CARGO_BIN_EXE_Glint").into();
    // How busy the machine that runs the tests is must not decide where a task goes.
    config.sensor = std::sync::Arc::new(|| (glint_platform::load::Load::default(), None));
    config
}

/// Pairs this Glint, whose data folder is `data`, with `host`, which it reaches at `address`.
/// Returns the machine's entry in `glint.machines`, with Claude Code's program `claude`.
pub(super) fn pair(
    data: &Path,
    host: &glint_link::Host,
    address: SocketAddr,
    claude: &str,
    max: u32,
) -> serde_json::Value {
    link_helper();
    let (code, _) = host.new_code().expect("a code");
    let found = glint_link::find::Found {
        name: "Home PC".into(),
        addresses: vec![address],
        key: Some(host.key()),
        via: glint_link::find::Via::Local,
    };
    let connected = glint_base::link::connect_by_code(data, &code, &[found], &[]).expect("pairs");
    let mut entry = glint_base::link::entry(&connected.settings);
    entry["id"] = "pc".into();
    entry["maxAgents"] = max.into();
    entry["claudePath"] = claude.into();
    entry
}

/// Closes the project's window and opens it again, as Glint started anew.
fn reopen(
    cx: &mut TestAppContext,
    old: AnyWindowHandle,
    ws: Entity<Workspace>,
    root: &Path,
) -> Entity<Workspace> {
    forget_window(&ws);
    drop(ws);
    cx.update_window(old, |_, window, _| window.remove_window())
        .expect("the window closes");
    cx.run_until_parked();
    window(cx, root).1
}

/// Chats and tasks share the places of a machine (`maxAgents`). Auto passes over a PC that a chat
/// has filled, and takes it once the chat is closed; then the menu of a new chat says it is full.
#[gpui_kit::test]
fn chats_there_take_places(cx: &mut TestAppContext) {
    let root = project("places");
    let fakes = Fakes::new(&root);
    let (host, entry) = paired_host(&root, &fakes.program(), 1);
    let by_hand = "stage: in-progress\nautostart: false";
    task(&root, "001-auto", by_hand, "Auto");
    fakes.chat("001-auto", 1, true, None);
    fakes.chat("ask-there", 1, false, None);
    setup(
        cx,
        &settings(&fakes, Path::new(""), &[entry], r#"["pc"]"#, ""),
    );
    let (handle, ws) = window(cx, &root);
    let blank = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.new_chat_in_front(window, cx))
        })
        .expect("the window")
    };
    let chat = blank(cx);
    chat.update(cx, |chat, cx| {
        chat.pick_machine("pc", cx);
        chat.send("Ask there", cx);
    });
    until(cx, "the chat's turn", |cx| {
        host.running().len() == 1 && !cx.update(|cx| chat.read(cx).is_working())
    });

    emit(cx, &ws, WorkEvent::StartTask(1));
    let counts = |cx: &mut TestAppContext| cx.update(|cx| ws.read(cx).machines_status(cx));
    until(cx, "its place counted", |cx| {
        counts(cx).is_some_and(|counts| counts.ends_with("Home PC 1/1"))
    });
    settle(cx);
    let waits = note(cx, &ws, 1);
    assert!(matches!(waits, Some(RunNote::Queued(_))), "{waits:?}");
    assert_eq!(on_machine(cx, &ws, 1), None);
    assert_eq!(host.running().len(), 1);

    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.close_chat_here(&chat, true, window, cx))
    })
    .expect("the window");
    drop(chat);
    until(cx, "the task there", |cx| {
        on_machine(cx, &ws, 1).as_deref() == Some("pc")
    });
    let next = blank(cx);
    until(cx, "a full PC in the menu", |cx| {
        let rows = cx.update(|cx| next.read(cx).machine_rows(cx));
        rows[0].dimmed.as_deref() == Some("Runs 1 of 1 agent")
    });
    fakes.go("001-auto", 1);
    host.stop();
}

/// The texts the agent wrote in the task's runner chat.
fn said(cx: &mut TestAppContext, ws: &Entity<Workspace>, number: u32) -> Vec<String> {
    cx.update(|cx| {
        let Some((view, _)) = ws.read(cx).runner_chats(number) else {
            return Vec::new();
        };
        view.read(cx)
            .session()
            .thread()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                glint_agent::EntryKind::Text { text, .. } => Some(text.clone()),
                glint_agent::EntryKind::Notice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    })
}

/// Starts task `001-away` on the paired PC and waits until its agent holds at its gate;
/// returns the host, the window and its workspace.
fn started_on_the_pc(
    cx: &mut TestAppContext,
    root: &Path,
    fakes: &Fakes,
) -> (glint_link::Host, AnyWindowHandle, Entity<Workspace>) {
    let (host, entry) = paired_host(root, &fakes.program(), 2);
    task(root, "001-away", "stage: in-progress\nmachine: pc", "Away");
    fakes.chat("001-away", 1, true, None);
    setup(
        cx,
        &settings(fakes, Path::new(""), &[entry], r#"["pc"]"#, ""),
    );
    let (window, ws) = window(cx, root);
    until(cx, "the agent on the PC", |cx| {
        chat_machine(cx, &ws, 1).as_deref() == Some("Home PC")
            && !fakes.received("001-away", 1).is_empty()
    });
    // It runs in a session there.
    assert_eq!(host.running().len(), 1);
    (host, window, ws)
}

/// Glint closed and started again takes up the session still running on the paired machine: the
/// agent is not started again, and the rest of its turn comes in live.
#[gpui_kit::test]
fn reattach_after_restart(cx: &mut TestAppContext) {
    let root = project("reattach");
    let fakes = Fakes::new(&root);
    let (host, first, ws) = started_on_the_pc(cx, &root, &fakes);

    let ws = reopen(cx, first, ws, &root);
    until(cx, "taken up", |cx| {
        said(cx, &ws, 1)
            .iter()
            .any(|text| text.starts_with("Taken up on Home PC"))
    });
    fakes.go("001-away", 1);
    until(cx, "the rest of the turn, live", |cx| {
        said(cx, &ws, 1).iter().any(|text| text == "Done.")
    });
    assert_eq!(
        std::fs::read_to_string(fakes.dir.join("001-away/count"))
            .expect("the count")
            .trim(),
        "1",
        "the agent was started once"
    );
    host.stop();
}

/// A turn that ended while this machine was away (here: Glint closed) reaches the chat when it
/// comes back, and the task says "went on while you were away" until its chat is opened. The window
/// closes at the worst moment: its helper has written the whole reply into the pipe, and nothing in
/// the window has read it.
#[gpui_kit::test]
fn went_on_while_away(cx: &mut TestAppContext) {
    let root = project("away");
    let fakes = Fakes::new(&root);
    let (host, first, ws) = started_on_the_pc(cx, &root, &fakes);
    let id = host.sessions(host.running()[0].0)[0].id.clone();
    let state = glint_base::link::state_dir(&world().join("data"));
    until(cx, "the prompt there", |_| {
        fakes.received("001-away", 1).contains("user")
    });
    let written = || glint_link::cli::read_session(&state, &id).map_or(0, |session| session.from);
    let reply = written() + (ANSWER.len() + RESULT.len() + 2) as u64;
    fakes.go("001-away", 1);
    let deadline = Instant::now() + HANG_GUARD;
    while written() < reply {
        assert!(Instant::now() < deadline, "the reply in the pipe");
        std::thread::sleep(Duration::from_millis(10));
    }

    let ws = reopen(cx, first, ws, &root);
    until(cx, "the turn that ended away", |cx| {
        said(cx, &ws, 1).iter().any(|text| text == "Done.")
            && cx.update(|cx| ws.read(cx).work_snapshot().away.contains_key(&1))
    });
    let meta = cx.update(|cx| {
        let snapshot = ws.read(cx).work_snapshot();
        let entry = snapshot.task(1).expect("the task");
        glint_work_ui::turn::meta(entry, &[], snapshot, glint_l10n::Locale::En)
    });
    assert_eq!(
        meta.first().map(String::as_str),
        Some("went on while you were away")
    );
    // Opening its chat clears it.
    let row = cx.update(|cx| {
        let (view, _) = ws.read(cx).runner_chats(1).expect("the chat");
        chats_list::Row::live(&view, &chats_list::Snapshot::of(view.read(cx), cx))
    });
    emit(cx, &ws, WorkEvent::OpenChat(row));
    until(cx, "seen", |cx| {
        !cx.update(|cx| ws.read(cx).work_snapshot().away.contains_key(&1))
    });
    host.stop();
}

/// A reviewer's next round on the paired PC is a chat of its own: it gets its own session
/// there and its prompt (it is not "taken up" from the first round's), and with
/// `maxAgents: 1` it still starts, though the first round's agent and the builder's wait
/// there for their next turn.
#[gpui_kit::test]
fn each_round_has_its_own_session(cx: &mut TestAppContext) {
    let root = project("rounds");
    let fakes = Fakes::new(&root);
    let (host, entry) = paired_host(&root, &fakes.program(), 1);
    task(&root, "001-rev", "stage: in-progress\nmachine: pc", "Rev");
    fakes.chat("001-rev", 1, false, Some(stage_to("001-rev", "review")));
    fakes.chat(
        "001-rev",
        2,
        false,
        Some(format!(
            "printf '\\n## Review\\n\\n- open: no test\\n' >> tasks/001-rev/task.md && {}",
            stage_to("001-rev", "in-progress")
        )),
    );
    fakes.chat("001-rev", 3, true, None);
    let reviewer = r#", "glint.work.reviewer": true"#;
    setup(
        cx,
        &settings(&fakes, Path::new(""), &[entry], r#"["pc"]"#, reviewer),
    );
    let (_window, ws) = window(cx, &root);
    // Glint looks at the files there every 30 s, which in the steps of `until` alone takes
    // about a minute.
    until(cx, "sent back", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update(|cx| ws.read(cx).rounds_sent_back(1)) == 1
    });
    // The builder fixes it and sets review again.
    let copy = worktree_in(&pc_folder(&root), &root, "001-rev").join("tasks/001-rev/task.md");
    let deadline = Instant::now() + HANG_GUARD;
    loop {
        let text = std::fs::read_to_string(&copy).expect("task.md");
        if text.contains("stage: in-progress") {
            std::fs::write(
                &copy,
                text.replace("stage: in-progress", "stage: review")
                    .replace("- open: no test", "- fixed: no test"),
            )
            .expect("review");
            break;
        }
        assert!(Instant::now() < deadline, "sent back there");
        std::thread::sleep(Duration::from_millis(20));
    }
    until(cx, "the second reviewer was asked", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        fakes.received("001-rev", 3).contains("Review task 001")
    });
    let reviewer = cx
        .update(|cx| ws.read(cx).reviewer_chat(1))
        .expect("reviewer");
    let said: Vec<String> = cx.update(|cx| {
        reviewer
            .read(cx)
            .session()
            .thread()
            .entries()
            .iter()
            .filter_map(|e| match &e.kind {
                glint_agent::EntryKind::Notice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    });
    assert!(
        !said.iter().any(|t| t.starts_with("Taken up on")),
        "a new round is not taken up: {said:?}"
    );
    fakes.go("001-rev", 3);
    host.stop();
}

// ----- a `task.json` task: its folder stays here, the agent there works with a copy -----

/// A project whose `task.json` task `001-new` goes to the paired PC.
struct Sent {
    root: PathBuf,
    fakes: Fakes,
    host: glint_link::Host,
    /// The PC's entry of `glint.machines`.
    entry: String,
    /// The task's folder here.
    task: PathBuf,
}

const NEW: &str = "001-new";

impl Sent {
    fn new(name: &str, front: &str) -> Sent {
        let root = project(name);
        let fakes = Fakes::new(&root);
        let (host, entry) = paired_host(&root, &fakes.program(), 2);
        let task = super::work_runner::json_task(&root, NEW, 1, front);
        Sent {
            root,
            fakes,
            host,
            entry,
            task,
        }
    }

    /// The project's window, with `runOn` and `more` in the settings.
    fn open(
        &self,
        cx: &mut TestAppContext,
        run_on: &str,
        more: &str,
    ) -> (AnyWindowHandle, Entity<Workspace>) {
        let machines = [self.entry.clone()];
        setup(
            cx,
            &settings(&self.fakes, Path::new(""), &machines, run_on, more),
        );
        window(cx, &self.root)
    }

    fn document(&self) -> serde_json::Value {
        glint_tasks::json::read(&self.task).expect("task.json")
    }

    /// The task's events of `kind`.
    fn events(&self, kind: &str) -> Vec<serde_json::Value> {
        let document = self.document();
        let events = document["activity"]["events"].as_array().expect("events");
        let of_kind = events.iter().filter(|event| event["kind"] == kind);
        of_kind.cloned().collect()
    }

    fn clone_there(&self) -> PathBuf {
        pc_folder(&self.root).join(self.root.file_name().expect("the project's name"))
    }

    fn worktree_there(&self) -> PathBuf {
        worktree_in(&pc_folder(&self.root), &self.root, NEW)
    }

    /// The agent's copy of the task's folder there.
    fn copy(&self) -> PathBuf {
        self.clone_there().join(".glint/guest-tasks").join(NEW)
    }
}

/// `commands` of `Glint task`, as an agent runs them one after another.
fn glint_task(commands: &[&str]) -> String {
    let lines: Vec<String> = commands
        .iter()
        .map(|command| format!("\"$GLINT\" task {command}"))
        .collect();
    lines.join(" && ")
}

fn chat_count(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> bool {
    cx.update(|cx| ws.read(cx).runner_chats(1).is_some())
}

/// A new task goes to the PC by its Where and through all its roles there: the planner's spec and
/// the plan come here, the approved plan is built there, the reviewer there passes it, and the
/// merge here leaves nothing there. The agents work with the PC's own Glint and the copy there, and
/// no commit holds a file of the task.
#[gpui_kit::test]
fn a_new_task_runs_on_the_pc(cx: &mut TestAppContext) {
    let sent = Sent::new("json-there", "stage: plan\nmachine: pc");
    let there = glint_task(&["step add 'Say hello'", "ready"]);
    let plan = format!("echo 'Say hello.' > \"$GLINT_TASK/spec.md\" && {there}");
    sent.fakes.chat(NEW, 1, false, Some(plan));
    let build = format!(
        "echo hello > hello.txt && git add hello.txt && git commit -q -m Hello && {}",
        glint_task(&["step 1 done", "status review"])
    );
    sent.fakes.chat(NEW, 2, false, Some(build));
    let review = glint_task(&["finding fixed 'It said nothing'", "reviewed"]);
    sent.fakes.chat(NEW, 3, false, Some(review));
    let (_window, ws) = sent.open(cx, r#"["local"]"#, r#", "glint.work.reviewer": true"#);

    until(cx, "the plan ready here", |cx| {
        cx.update(|cx| {
            let entry = ws.read(cx).work_snapshot().task(1);
            entry.is_some_and(|entry| entry.task.file.fields.ready)
        })
    });
    assert_eq!(on_machine(cx, &ws, 1).as_deref(), Some("pc"));
    assert_eq!(chat_machine(cx, &ws, 1).as_deref(), Some("Home PC"));
    assert!(!local_worktree(&sent.root, NEW).exists());
    let spec = std::fs::read_to_string(sent.task.join("spec.md")).expect("the spec here");
    assert_eq!(spec, "Say hello.\n");
    let prompt = sent.fakes.received(NEW, 1);
    let copy = sent.copy();
    assert!(prompt.contains(&copy.display().to_string()), "{prompt}");
    let here = sent.task.display().to_string();
    assert!(!prompt.contains(&here), "{prompt}");

    emit(cx, &ws, WorkEvent::ApprovePlan(1));
    until(cx, "reviewed there", |cx| {
        cx.update(|cx| {
            let entry = ws.read(cx).work_snapshot().task(1);
            entry.is_some_and(|entry| entry.task.file.fields.reviewed)
        })
    });
    let document = sent.document();
    assert_eq!(document["steps"][0]["done"], true);
    assert_eq!(document["review"][0]["text"], "It said nothing");
    let prompt = sent.fakes.received(NEW, 3);
    assert!(prompt.contains("origin/main...HEAD"), "{prompt}");

    emit(cx, &ws, WorkEvent::MergeTask(1));
    until(cx, "merged and done", |cx| {
        super::work_runner::stage(cx, &ws, 1) == Some(glint_tasks::Stage::Done)
            && on_machine(cx, &ws, 1).is_none()
    });
    let text = std::fs::read_to_string(sent.root.join("hello.txt")).expect("the work here");
    assert_eq!(text, "hello\n");
    let files = git(&sent.root, &["log", "--all", "--name-only", "--format="]);
    assert!(!files.contains(".glint"), "{files}");
    assert!(!files.contains(NEW), "{files}");
    assert!(!sent.worktree_there().exists(), "the worktree there went");
    assert!(!sent.copy().exists(), "the copy there went");
    assert!(sent.document().get("away").is_none());
    sent.host.stop();
}

/// Auto passes over a machine without Glint and a busy PC, and takes a new task to the PC once it
/// has room. One whose Where names the machine without Glint waits and says why.
#[gpui_kit::test]
fn auto_takes_a_new_task_there(cx: &mut TestAppContext) {
    let sent = Sent::new("json-auto", "stage: in-progress");
    let old = Pc::new(&sent.root).entry("old", "Old laptop", 2, &sent.fakes.program());
    super::work_runner::json_task(&sent.root, "002-old", 2, "stage: plan\nmachine: old");
    let cursor = "stage: in-progress\nmachine: pc\nagent: cursor";
    super::work_runner::json_task(&sent.root, "003-cursor", 3, cursor);
    sent.fakes.chat(NEW, 1, true, None);
    let machines = [old, sent.entry.clone()];
    let text = settings(
        &sent.fakes,
        Path::new(""),
        &machines,
        r#"["old", "pc"]"#,
        "",
    );
    setup(cx, &text);
    let root = sent.root.clone();
    let (_window, ws) = window(cx, &root);
    let why = "Old laptop: no Glint there: connect it by code";
    until(cx, "002 says why", |cx| {
        note(cx, &ws, 2) == Some(RunNote::HereOnly(why.into()))
    });
    until(
        cx,
        "003 says why",
        |cx| matches!(note(cx, &ws, 3), Some(RunNote::HereOnly(why)) if why.starts_with("Home PC: Cursor runs only on this")),
    );
    until(cx, "001 on the PC", |cx| {
        on_machine(cx, &ws, 1).as_deref() == Some("pc") && chat_count(cx, &ws)
    });
    assert!(sent.worktree_there().is_dir());
    for number in [2, 3] {
        assert!(!cx.update(|cx| ws.read(cx).runner_chats(number).is_some()));
    }
    sent.fakes.go(NEW, 1);
    sent.host.stop();
}

/// New Task open while somebody sits down at the PC: Auto names the machine it would take now, not the
/// one it would have taken when the dialog opened.
#[gpui_kit::test]
fn new_task_names_the_machine_of_now(cx: &mut TestAppContext) {
    let sent = Sent::new("auto-now", "stage: inbox");
    let (_window, ws) = sent.open(cx, r#"["pc", "local"]"#, "");
    emit(cx, &ws, WorkEvent::NewTask);
    for (in_use, machine) in [
        (false, "Home PC"),
        (true, this_machine()),
        (false, "Home PC"),
    ] {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.set_machine_load("pc", 10, 10, in_use, cx)));
        let now = format!("Auto · now: {machine}");
        until(cx, &now, |cx| {
            cx.update(|cx| {
                let dialog = ws.read(cx).new_task_dialog().expect("New Task");
                dialog.read(cx).where_choices(glint_l10n::Locale::En)[0].1 == now
            })
        });
    }
    sent.host.stop();
}

/// What the agent did while Glint here was closed is here once, in its order and with its time, as
/// it opens again: the task is in review and asks the owner once.
#[gpui_kit::test]
fn what_was_done_while_away_arrives_once(cx: &mut TestAppContext) {
    let sent = Sent::new("json-away", "stage: in-progress\nmachine: pc");
    let done = glint_task(&["step add 'First'", "step add 'Second'", "status review"]);
    sent.fakes.chat(NEW, 1, true, Some(done));
    let (first, ws) = sent.open(cx, r#"["pc"]"#, "");
    until(cx, "the agent there", |_| {
        !sent.fakes.received(NEW, 1).is_empty()
    });
    forget_window(&ws);
    drop(ws);
    cx.update_window(first, |_, window, _| window.remove_window())
        .expect("the window closes");
    cx.run_until_parked();

    sent.fakes.go(NEW, 1);
    let journal = sent.copy().join("journal.jsonl");
    let deadline = Instant::now() + HANG_GUARD;
    while std::fs::read_to_string(&journal).map_or(0, |text| text.lines().count()) < 3 {
        assert!(Instant::now() < deadline, "the commands there");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(sent.document()["stage"], "in-progress", "not here yet");

    let (_window, ws) = window(cx, &sent.root);
    until(cx, "in review here", |cx| {
        super::work_runner::stage(cx, &ws, 1) == Some(glint_tasks::Stage::Review)
    });
    // Two more exchanges bring nothing again.
    for _ in 0..70 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(cx);
    let document = sent.document();
    let steps: Vec<_> = document["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|step| step["text"].clone())
        .collect();
    assert_eq!(steps, ["First", "Second"]);
    let moved = sent.events("stage");
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0]["stage"], "review");
    let asked = cx.update(|cx| {
        let posted = glint_app::os_notifications::posted_task_notifications(cx);
        let asked = posted
            .iter()
            .filter(|(number, said)| *number == 1 && said.starts_with("Ready for review"));
        asked.count()
    });
    assert_eq!(asked, 1);
    sent.host.stop();
}

/// What the owner changes here is in the agent's copy before the next message reaches it, not
/// only at the next exchange by the clock.
#[gpui_kit::test]
fn an_edit_here_reaches_the_agent_first(cx: &mut TestAppContext) {
    let sent = Sent::new("json-edit", "stage: in-progress\nmachine: pc");
    std::fs::write(sent.task.join("spec.md"), "Say hello.\n").expect("the spec");
    let reads = "\"$GLINT\" task show > shown.txt && cat \"$GLINT_TASK/spec.md\" >> shown.txt";
    let turns = [None, Some(reads.to_owned())];
    sent.fakes.turns(NEW, 1, &turns);
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, "");
    turn_ended(cx, &ws, &sent.fakes, 1, NEW);
    settle(cx);

    std::fs::write(sent.task.join("spec.md"), "Say goodbye.\n").expect("the spec");
    glint_tasks::json::update(&sent.task, |document| {
        document["steps"] = serde_json::json!([{"text": "Wave", "done": false}]);
        Ok(())
    })
    .expect("a step");
    let view = cx
        .update(|cx| ws.read(cx).runner_chats(1))
        .expect("the chat")
        .0;
    cx.update(|cx| view.update(cx, |view, cx| view.send_text("Go on.", cx)));
    let shown = sent.worktree_there().join("shown.txt");
    // Not a hang guard: before the clock, which goes on by itself here, brings an exchange.
    super::work_runner::until_within(cx, "the second turn", Duration::from_secs(20), |_| {
        std::fs::read_to_string(&shown).is_ok_and(|text| text.contains("Say"))
    });
    let text = std::fs::read_to_string(&shown).expect("what the agent read");
    assert!(text.contains("Wave"), "{text}");
    assert!(text.ends_with("Say goodbye.\n"), "{text}");
    sent.host.stop();
}

/// Move to the PC and back: the state, the documents and work that is not committed go along each
/// way, and nothing stays there.
#[gpui_kit::test]
fn a_new_task_moves_there_and_back(cx: &mut TestAppContext) {
    let sent = Sent::new("json-move", "stage: in-progress\nmachine: local");
    std::fs::write(sent.task.join("spec.md"), "Say hello.\n").expect("the spec");
    sent.fakes
        .chat(NEW, 1, false, Some("echo half > work.txt".into()));
    let there = format!(
        "echo more >> work.txt && echo 'And wave.' >> \"$GLINT_TASK/spec.md\" && {}",
        glint_task(&["step add 'Wave'"])
    );
    sent.fakes.chat(NEW, 2, false, Some(there));
    sent.fakes.chat(NEW, 3, false, None);
    let (_window, ws) = sent.open(cx, r#"["local"]"#, "");
    turn_ended(cx, &ws, &sent.fakes, 1, NEW);
    let checkout = local_worktree(&sent.root, NEW);
    let may_move = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.move_refused(1, cx)))
            .is_none()
    };
    until(cx, "it may move", may_move);

    emit(cx, &ws, WorkEvent::MoveTask(1, "pc".into()));
    until(cx, "its chat on the PC", |cx| {
        on_machine(cx, &ws, 1).as_deref() == Some("pc")
            && chat_machine(cx, &ws, 1).as_deref() == Some("Home PC")
    });
    turn_ended(cx, &ws, &sent.fakes, 1, NEW);
    until(cx, "the turn there", |_| {
        !sent.fakes.received(NEW, 2).is_empty()
    });
    assert!(!checkout.exists(), "the worktree here went");
    let work = sent.worktree_there().join("work.txt");
    until(cx, "the work there", |_| {
        std::fs::read_to_string(&work).is_ok_and(|text| text == "half\nmore\n")
    });
    until(cx, "it may move back", may_move);

    emit(cx, &ws, WorkEvent::MoveTask(1, "local".into()));
    until(cx, "here again", |cx| {
        on_machine(cx, &ws, 1).is_none()
            && !cx.update(|cx| ws.read(cx).task_moving(1))
            && !sent.fakes.received(NEW, 3).is_empty()
    });
    let work = std::fs::read_to_string(checkout.join("work.txt")).expect("the work here");
    assert_eq!(work, "half\nmore\n");
    let spec = std::fs::read_to_string(sent.task.join("spec.md")).expect("the spec");
    assert_eq!(spec, "Say hello.\nAnd wave.\n");
    let document = sent.document();
    assert_eq!(document["steps"][0]["text"], "Wave");
    assert_eq!(document["stage"], "in-progress");
    assert!(document.get("away").is_none());
    assert!(!sent.copy().exists(), "the copy there went");
    assert!(!sent.worktree_there().exists(), "the worktree there went");
    assert_eq!(chat_machine(cx, &ws, 1), None);
    sent.host.stop();
}

/// A spec the planner there linked in the project's `docs/` opens here while the task is there,
/// though the file is only on the branch there.
#[gpui_kit::test]
fn the_spec_there_opens_here(cx: &mut TestAppContext) {
    let sent = Sent::new("json-spec", "stage: plan\nmachine: pc");
    let plan = format!(
        "mkdir -p docs && echo 'Say hello.' > docs/hello.md && {}",
        glint_task(&["spec docs/hello.md"])
    );
    sent.fakes.chat(NEW, 1, false, Some(plan));
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, "");
    let spec = |cx: &mut TestAppContext| {
        cx.update(|cx| ws.read(cx).work_snapshot().task(1).and_then(|e| e.spec()))
    };
    until(cx, "the spec here", |cx| spec(cx).is_some());
    let path = spec(cx).expect("the spec");
    let text = std::fs::read_to_string(&path).expect("the spec's text");
    assert_eq!(text, "Say hello.\n");
    assert!(!sent.root.join("docs/hello.md").exists());
    sent.host.stop();
}

/// Activity says what the agent there does not have: the commits here that are not pushed. While
/// the PC does not answer the task shows as it was, and as of when.
#[gpui_kit::test]
fn says_what_it_started_from(cx: &mut TestAppContext) {
    let sent = Sent::new("json-from", "stage: in-progress\nmachine: pc");
    for n in 1..=3 {
        std::fs::write(sent.root.join("README.md"), format!("{n}\n")).expect("an edit");
        git(&sent.root, &["commit", "-qam", "Not pushed"]);
    }
    sent.fakes.chat(NEW, 1, true, None);
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, "");
    until(cx, "the agent there", |_| {
        !sent.fakes.received(NEW, 1).is_empty()
    });
    let started = sent.events("started-from");
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["base"], "origin/main");
    assert_eq!(started[0]["commits"], 3);

    sent.host.stop();
    until(cx, "no answer", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        matches!(
            note(cx, &ws, 1),
            Some(RunNote::NoAnswer { machine, as_of: Some(_) }) if machine == "Home PC"
        )
    });
    let (meta, stage) = cx.update(|cx| {
        let snapshot = ws.read(cx).work_snapshot();
        let entry = snapshot.task(1).expect("the task");
        let meta = glint_work_ui::turn::meta(entry, &[], snapshot, glint_l10n::Locale::En);
        (meta.join(" · "), entry.stage())
    });
    assert_eq!(stage, glint_tasks::Stage::InProgress);
    let line = "Home PC does not answer · as of ";
    assert!(meta.contains(line), "{meta}");
}

/// A worktree setup that fails there opens the fixer there, with the task's copy: its `retry` comes
/// here, the take goes on from where it stopped, and the builder starts.
#[gpui_kit::test]
fn a_fixer_there_asks_for_the_retry(cx: &mut TestAppContext) {
    let sent = Sent::new("json-fix", "stage: in-progress\nmachine: pc");
    let fix = format!("touch ../fixed && {}", glint_task(&["retry"]));
    sent.fakes.chat(NEW, 1, false, Some(fix));
    sent.fakes.chat(NEW, 2, true, None);
    let more = r#", "glint.agent.worktreeSetup": ["test -f ../fixed"]"#;
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, more);
    until(cx, "the builder there", |cx| {
        !sent.fakes.received(NEW, 2).is_empty() && chat_count(cx, &ws)
    });
    let prompt = sent.fakes.received(NEW, 1);
    assert!(prompt.contains("task retry"), "{prompt}");
    assert_eq!(sent.events("failed").len(), 1);
    assert_eq!(sent.events("retry").len(), 1);
    assert_eq!(sent.events("started-from").len(), 0, "nothing was unpushed");
    assert!(sent.document()["run"]["failed"].is_null());
    assert_eq!(on_machine(cx, &ws, 1).as_deref(), Some("pc"));
    sent.host.stop();
}

/// The settings name another folder for tasks: the task stays where it is, so nothing of it there is
/// removed, and what the agent does goes on coming here.
#[gpui_kit::test]
fn another_folder_for_tasks_deletes_nothing_there(cx: &mut TestAppContext) {
    let sent = Sent::new("json-folder", "stage: in-progress\nmachine: pc");
    let done = glint_task(&["step add 'First'"]);
    sent.fakes.chat(NEW, 1, true, Some(done));
    let more = r#", "glint.work.folder": "backlog""#;
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, "");
    until(cx, "the agent there", |cx| {
        !sent.fakes.received(NEW, 1).is_empty() && chat_count(cx, &ws)
    });
    let machines = [sent.entry.clone()];
    let text = settings(&sent.fakes, Path::new(""), &machines, r#"["pc"]"#, more);
    cx.update(|cx| glint_base::config::set_user_settings_text(&text, cx));
    until(cx, "the other folder read", |cx| {
        cx.update(|cx| ws.read(cx).work_snapshot().folder == Path::new("backlog"))
    });
    sent.fakes.go(NEW, 1);
    until(cx, "the step here", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        sent.document()["steps"][0]["text"] == "First"
    });
    assert!(sent.copy().is_dir());
    assert!(sent.worktree_there().is_dir());
    sent.host.stop();
}

/// What stops the two from being brought together, while the PC answers, is said on the task, and
/// a task that leaves the PC then leaves the copy there with what the agent did.
#[gpui_kit::test]
fn a_task_that_cannot_be_read_says_so(cx: &mut TestAppContext) {
    let sent = Sent::new("json-unread", "stage: in-progress\nmachine: pc");
    sent.fakes.chat(NEW, 1, true, None);
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, "");
    until(cx, "the agent there", |cx| {
        !sent.fakes.received(NEW, 1).is_empty() && chat_count(cx, &ws)
    });
    let about = sent.copy().join("guest.json");
    let ours = std::fs::read_to_string(&about).expect("whose copy it is");
    let mut other: serde_json::Value = serde_json::from_str(&ours).expect("json");
    other["sender"] = "another".into();
    std::fs::write(&about, other.to_string()).expect("another machine's");
    let edit = |step: &str| {
        glint_tasks::json::update(&sent.task, |document| {
            document["steps"] = serde_json::json!([{"text": step, "done": false}]);
            Ok(())
        })
        .expect("an edit here");
    };
    edit("Wave");
    let unread = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        matches!(note(cx, &ws, 1), Some(RunNote::NotRead { why, .. }) if why.contains("another machine"))
    };
    until(cx, "why it is not read", unread);
    // That the owner stopped the task is said first: only they can start it.
    let stop = |stopped: bool| {
        glint_tasks::json::update(&sent.task, |document| {
            document["autostart"] = (!stopped).into();
            document["run"]["stopped"] = stopped.into();
            Ok(())
        })
        .expect("stopped here");
    };
    stop(true);
    until(cx, "stopped", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        note(cx, &ws, 1) == Some(RunNote::Stopped)
    });
    stop(false);
    until(cx, "not read again", unread);

    std::fs::write(&about, &ours).expect("ours again");
    until(cx, "read again", |cx| !unread(cx));

    std::fs::write(&about, other.to_string()).expect("another machine's");
    edit("Nod");
    let data = glint_base::persistence::data_dir().expect("the data folder");
    let ssh = PathBuf::new();
    let left = cx.update(|cx| {
        use glint_pickers::machines;
        let settings = glint_base::config::settings(cx);
        let (placed, dir) = machines::placed_task(&data, &sent.root, NEW).expect("its record");
        let exchange = machines::copies::Exchange {
            project: &sent.root,
            data: &data,
            tasks: Path::new("tasks"),
            settings: &settings.glint.machines[0],
            ssh: &ssh,
            git: &glint_project::git::GitOptions::default(),
        };
        machines::copies::leave(&exchange, &placed, &dir, true)
    });
    let left = left.expect_err("the copy stays").to_string();
    assert!(left.contains("guest-tasks"), "{left}");
    assert!(sent.copy().is_dir());
    assert!(sent.document().get("away").is_none());
    sent.host.stop();
}

/// A task deleted here takes its worktree and its copy there with it. Work that is not committed
/// there stays, and a notice names its folder. A folder that only got another name keeps its task
/// there.
#[gpui_kit::test]
fn a_deleted_task_leaves_the_pc(cx: &mut TestAppContext) {
    let sent = Sent::new("json-deleted", "stage: in-progress\nmachine: pc");
    let kept =
        super::work_runner::json_task(&sent.root, "002-kept", 2, "stage: in-progress\nmachine: pc");
    sent.fakes.chat(NEW, 1, false, None);
    sent.fakes
        .chat("002-kept", 1, false, Some("echo mine > mine.txt".into()));
    let (_window, ws) = sent.open(cx, r#"["pc"]"#, "");
    turn_ended(cx, &ws, &sent.fakes, 1, NEW);
    turn_ended(cx, &ws, &sent.fakes, 2, "002-kept");

    let renamed = sent.root.join("tasks/001-renamed");
    std::fs::rename(&sent.task, &renamed).expect("another name");
    let tick = |cx: &mut TestAppContext| cx.executor().advance_clock(Duration::from_secs(1));
    until(cx, "the renamed task there still", |cx| {
        tick(cx);
        cx.update(|cx| {
            let entry = ws.read(cx).work_snapshot().task(1);
            entry.is_some_and(|entry| {
                entry.task.name == "001-renamed" && entry.machine() == Some("pc")
            })
        })
    });
    assert!(sent.copy().is_dir());

    std::fs::remove_dir_all(&renamed).expect("deleted");
    std::fs::remove_dir_all(&kept).expect("deleted");
    let left = worktree_in(&pc_folder(&sent.root), &sent.root, "002-kept");
    until(cx, "the notice", |cx| {
        tick(cx);
        !sent.worktree_there().exists()
            && cx.update(|cx| {
                let workspace = ws.read(cx);
                let said = workspace.notifications().entries();
                said.iter()
                    .any(|entry| format!("{entry:?}").contains(&left.display().to_string()))
            })
    });
    assert!(!sent.copy().exists());
    assert!(left.join("mine.txt").is_file(), "the work there stayed");
    sent.host.stop();
}
