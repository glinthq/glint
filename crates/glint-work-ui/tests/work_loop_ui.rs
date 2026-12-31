//! A task's loop in the task panel: the Loop part of the Overview, from a task without a loop to
//! one with many rounds.

extern crate gpui_kit as gpui;

use crate::common;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use common::*;
use glint_agent_ui::agent::chats_list::Row;
use glint_tasks::Config;
use glint_work_ui::{
    LoopNote, LoopSetup, Snapshot, TaskEntry, TaskPanel, WorkEvent, read_snapshot,
};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, px, size,
};

fn project(name: &str) -> PathBuf {
    let root = glint_platform::temp::run_dir(&format!("glint-work-ui-loop-{name}"));
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).expect("the project");
    root
}

/// The JSON task `number` with `front` as its fields.
fn task(root: &Path, number: u32, front: &str) -> PathBuf {
    let dir = root.join("tasks").join(format!("{number:03}-x"));
    std::fs::create_dir_all(&dir).expect("the task's folder");
    glint_tasks::json::create(&dir, number, &format!("---\n{front}\n---\n# X"), None)
        .expect("the task");
    dir
}

fn entry(root: &Path, number: u32) -> TaskEntry {
    let snap: Snapshot = read_snapshot(root, Config::legacy());
    snap.task(number).expect("the task").clone()
}

fn setup_of(asks: Option<&str>) -> LoopSetup {
    LoopSetup {
        trusted: true,
        rounds: 20,
        asks: asks.map(str::to_owned),
    }
}

/// Shows `entry` in `panel` as the host does.
fn show(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    panel: &Entity<TaskPanel>,
    entry: TaskEntry,
    chats: Vec<Row>,
    note: Option<LoopNote>,
    asks: Option<&str>,
) {
    let setup = setup_of(asks);
    cx.update(|cx| {
        panel.update(cx, |p, cx| {
            p.set_loop(note, setup, cx);
            p.set_task(Some(entry), chats, cx);
        })
    });
    frame(cx, window);
    frame(cx, window);
}

#[gpui_kit::test]
fn the_loop_part(cx: &mut TestAppContext) {
    let root = project("part");
    let dir = task(&root, 70, "stage: in-progress");
    let (window, panel) = open(cx, TaskPanel::new);
    // High enough for all eight rounds under what stands over them.
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(900.), px(900.)));
    let events = record::<TaskPanel, WorkEvent>(cx, &panel);

    // Off: one line, closed; opened, it wants a command.
    show(cx, window, &panel, entry(&root, 70), Vec::new(), None, None);
    assert!(drawn(cx, window, "task-loop-heading"));
    assert!(!drawn(cx, window, "task-loop-check"));
    click(cx, window, "task-loop-heading");
    assert!(drawn(cx, window, "task-loop-check"));
    let part = |cx: &mut TestAppContext| {
        cx.update(|cx| panel.read(cx).loop_part(cx))
            .expect("a Loop part")
    };
    assert_eq!(part(cx).start.as_deref(), Some("Start Loop"));
    click(cx, window, "task-loop-start");
    assert!(events.borrow().is_empty(), "no command, no loop");
    let write = |cx: &mut TestAppContext, check: &str, rounds: &str| {
        cx.update_window(window, |_, window, cx| {
            panel.update(cx, |p, cx| p.type_loop(check, rounds, window, cx))
        })
        .expect("the window");
        frame(cx, window);
    };
    write(cx, "make check", "many");
    click(cx, window, "task-loop-start");
    assert!(events.borrow().is_empty(), "rounds are a number");
    write(cx, " make check ", "");
    click(cx, window, "task-loop-start");
    assert!(
        matches!(
            events.borrow().as_slice(),
            [WorkEvent::StartLoop(70, check, 0)] if check == "make check"
        ),
        "{:?}",
        events.borrow()
    );
    events.borrow_mut().clear();

    // An agent that asks before it acts: said before the loop starts.
    show(
        cx,
        window,
        &panel,
        entry(&root, 70),
        Vec::new(),
        None,
        Some("Codex"),
    );
    assert_eq!(
        part(cx).asks.as_deref(),
        Some("Codex asks before acting here, so the loop will wait for you.")
    );

    // Seven rounds and an eighth at work: five shown, newest first, then all.
    let started = "2026-12-26T10:00:00+00:00";
    let mut log: Vec<serde_json::Value> = (1..=7)
        .map(|n| {
            serde_json::json!({
                "n": n, "chat": format!("c-{n}"), "started": started,
                "ended": "2026-12-26T10:14:00+00:00", "commits": n % 3,
                "exit": 1, "last": format!("{} tests failed", 9 - n), "progress": n != 6
            })
        })
        .collect();
    log.push(serde_json::json!({ "n": 8, "chat": "c-8", "started": started, "commits": 0 }));
    let write_loop = |state: &str, log: &[serde_json::Value]| {
        glint_tasks::json::update(&dir, |v| {
            v["loop"] = serde_json::json!({
                "check": "make check", "rounds": 20, "state": state, "log": log,
                "why": if state == "stopped" { serde_json::json!({ "kind": "stopped" }) }
                       else { serde_json::Value::Null }
            });
            v["chats"] = (1..=8)
                .map(|n| {
                    serde_json::json!({
                        "id": format!("c-{n}"), "agent": "claude", "role": "builder",
                        "session": format!("s-{n}")
                    })
                })
                .collect();
            Ok(())
        })
        .expect("the loop");
    };
    write_loop("running", &log);
    let chats: Vec<Row> = (1..=8)
        .map(|n| {
            let summary = glint_agent::history::SessionSummary {
                id: format!("s-{n}"),
                title: format!("round {n}"),
                modified: SystemTime::now(),
                path: root.join(format!("s-{n}.jsonl")),
                agent: glint_agent::Agent::Claude,
                folder: root.clone(),
                branch: None,
                profile: None,
                machine: None,
            };
            Row::past(&summary, &root)
        })
        .collect();
    show(
        cx,
        window,
        &panel,
        entry(&root, 70),
        chats.clone(),
        Some(LoopNote::Working),
        None,
    );
    let now = part(cx);
    assert!(now.on && now.start.is_none() && !now.check_now && !now.editable);
    assert_eq!(
        now.rounds.iter().map(|r| r.n).collect::<Vec<_>>(),
        [8, 7, 6, 5, 4, 3, 2, 1]
    );
    assert_eq!(now.rounds[0].how, "Now");
    assert_eq!(
        (
            now.rounds[1].how.as_str(),
            now.rounds[1].about.as_str(),
            now.rounds[1].last.as_str()
        ),
        ("Not yet", "14m · 1 commit", "2 tests failed")
    );
    assert_eq!(now.rounds[2].how, "No progress");
    assert!(drawn(cx, window, "task-loop-round-4"));
    assert!(!drawn(cx, window, "task-loop-round-3"));
    click(cx, window, "task-loop-all");
    assert!(drawn(cx, window, "task-loop-round-1"));

    // A row opens its round's chat, Output what the check printed.
    click(cx, window, "task-loop-round-7");
    let opened = events.borrow_mut().drain(..).collect::<Vec<_>>();
    assert!(
        matches!(opened.as_slice(), [WorkEvent::OpenChat(row)] if row.session.as_deref() == Some("s-7")),
        "{opened:?}"
    );
    // So does its name, which is a link, and once.
    click(cx, window, "task-loop-round-7-name");
    let opened = events.borrow_mut().drain(..).collect::<Vec<_>>();
    assert!(
        matches!(opened.as_slice(), [WorkEvent::OpenChat(row)] if row.session.as_deref() == Some("s-7")),
        "{opened:?}"
    );
    let output = now.rounds[1].output.clone().expect("its output");
    assert_eq!(
        output,
        entry(&root, 70).folder.expect("json").join("loop/7.txt")
    );
    click(cx, window, "task-loop-output-7");
    assert_eq!(events.borrow().len(), 1, "{:?}", events.borrow());
    assert!(
        format!("{:?}", events.borrow()[0]).contains("7.txt"),
        "{:?}",
        events.borrow()
    );
    events.borrow_mut().clear();

    // Stopped: the same check continues, another one starts anew.
    write_loop("stopped", &log[..7]);
    show(cx, window, &panel, entry(&root, 70), chats, None, None);
    assert_eq!(part(cx).start.as_deref(), Some("Continue"));
    click(cx, window, "task-loop-start");
    assert!(matches!(
        events.borrow().as_slice(),
        [WorkEvent::StartTask(70)]
    ));
    events.borrow_mut().clear();
    // Check Now needs a worktree, and only then is offered.
    assert!(!part(cx).check_now);
    let mut with_tree = entry(&root, 70);
    with_tree.branch = Some(glint_work_ui::BranchInfo {
        worktree: Some(root.clone()),
        ..Default::default()
    });
    show(cx, window, &panel, with_tree, Vec::new(), None, None);
    click(cx, window, "task-loop-check-now");
    assert!(matches!(
        events.borrow().as_slice(),
        [WorkEvent::CheckNow(70)]
    ));
    events.borrow_mut().clear();
    click(cx, window, "task-loop-off");
    assert!(matches!(
        events.borrow().as_slice(),
        [WorkEvent::TurnLoopOff(70)]
    ));

    // The check that ran before the first round is shown until a round has run it again.
    let checked = |cx: &mut TestAppContext, output: &str| {
        glint_tasks::json::update(&dir, |v| {
            v["loop"]["checked"] = serde_json::json!({ "at": started, "exit": 1, "last": "old" });
            v["loop"]["output"] = output.into();
            Ok(())
        })
        .expect("the check");
        show(cx, window, &panel, entry(&root, 70), Vec::new(), None, None);
        part(cx).checked.is_some()
    };
    assert!(checked(cx, "check.txt"));
    assert!(!checked(cx, "7.txt"));

    // A task whose work is over and that never had a loop shows none.
    task(&root, 73, "stage: review");
    show(cx, window, &panel, entry(&root, 73), Vec::new(), None, None);
    assert!(!drawn(cx, window, "task-loop"));

    // No Loop on a template, on a `task.md` task, on another machine or in a folder that is
    // not trusted.
    task(&root, 71, "every: day 09:00");
    let markdown = root.join("tasks/072-y");
    std::fs::create_dir_all(&markdown).expect("the task's folder");
    std::fs::write(
        markdown.join("task.md"),
        "---\nstage: in-progress\n---\n# Y\n",
    )
    .expect("task.md");
    let mut away = entry(&root, 70);
    away.task.live = glint_tasks::Place::Machine {
        machine: "pc".into(),
        branch: "glint/070-x".into(),
    };
    for (what, entry) in [
        ("a template", entry(&root, 71)),
        ("a task.md task", entry(&root, 72)),
        ("another machine", away),
    ] {
        show(cx, window, &panel, entry, Vec::new(), None, None);
        assert!(
            cx.update(|cx| panel.read(cx).loop_part(cx).is_none()),
            "{what}"
        );
        assert!(!drawn(cx, window, "task-loop"), "{what}");
    }
    cx.update(|cx| {
        panel.update(cx, |p, cx| {
            p.set_loop(None, LoopSetup::default(), cx);
            p.set_task(Some(entry(&root, 70)), Vec::new(), cx);
        })
    });
    assert!(cx.update(|cx| panel.read(cx).loop_part(cx).is_none()));
}
