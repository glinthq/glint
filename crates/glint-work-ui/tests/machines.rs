//! A file a chat on another machine names opens read-only, read over SSH; the task's Where, and the
//! board's cards of one machine.
#![cfg(unix)]

use crate::common;

use common::*;
use glint_l10n::Locale::En;
use glint_platform::Platform;
use glint_platform::remote::{Carrier, Machine, Shell, stand_in_ssh};
use glint_tasks::Place;
use glint_tools::remote_file::RemoteFileView;
use glint_tools::test_support::{TempDir, write};
use glint_work_ui::board::{BoardFilter, HeaderChips};
use glint_work_ui::panel::where_row;
use glint_work_ui::{ChatLinks, MachineCount, NewTask, RolesConfig, Snapshot, disk};
use gpui_kit::TestAppContext;
use serde_json::json;

/// A file there is read there and read-only here, and a bar names the machine; one that is not
/// there says so.
#[gpui_kit::test]
fn a_remote_file_is_read_only(cx: &mut TestAppContext) {
    let root = TempDir::new("machines").expect("a folder");
    let there = root.path().join("pc");
    let machine = Machine {
        ssh: stand_in_ssh(&root.path().join("bin"), &there).expect("ssh"),
        target: "pc".into(),
        platform: Platform::Linux,
        shell: Shell::Posix,
        carrier: Carrier::Ssh,
    };
    write(&there, "work/src/main.rs", "fn main() {}\n").expect("a file there");
    cx.executor().allow_parking();
    let gone = "work/src/gone.rs is not on Home PC.";
    for (path, text, error) in [
        ("work/src/main.rs", "fn main() {}\n", None),
        ("work/src/gone.rs", "", Some(gone)),
    ] {
        let machine = machine.clone();
        let (window, view) = open(cx, move |window, cx| {
            let options = glint_editor::EditorOptions::default();
            let [name, path, shown] = ["Home PC", path, "src/main.rs"];
            RemoteFileView::new(
                machine,
                name.into(),
                path.into(),
                shown.into(),
                options,
                window,
                cx,
            )
        });
        settle(cx, window);
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(view.is_loaded());
            assert_eq!((view.text(cx).as_str(), view.error()), (text, error));
            assert!(!view.is_editable(cx));
            assert_eq!(view.bar(cx), "On Home PC · read-only");
        });
        assert!(drawn(cx, window, "remote-file-bar"));
    }
}

fn counts() -> Vec<MachineCount> {
    [
        ("local", "This Mac", 1, 2, false),
        ("pc", "Home PC", 0, 3, true),
    ]
    .map(|(id, name, running, limit, in_use)| MachineCount {
        id: id.into(),
        name: name.into(),
        running,
        limit,
        in_use,
        has_glint: true,
    })
    .to_vec()
}

/// Moves the task `number` to the PC.
fn on_the_pc(snapshot: &mut Snapshot, number: u32) {
    let mut tasks = snapshot.tasks.iter_mut();
    let task = tasks
        .find(|task| task.number() == number)
        .expect("the task");
    task.task.live = Place::Machine {
        machine: "pc".into(),
        branch: "glint/started".into(),
    };
}

/// The panel's Where and the card's Run On… offer the same choices, each naming the value the
/// `machine` field gets; after the first chat Where shows the machine and offers Move to…. New Task
/// writes the same field.
#[test]
fn where_is_one_field() {
    let project = Project::folder();
    project.task("001-new", "stage: plan", "# New");
    project.task("002-pinned", "stage: plan\nmachine: pc", "# Pinned");
    project.task("003-unknown", "stage: plan\nmachine: laptop", "# Unknown");
    project.task("004-here", "stage: plan\nmachine: local", "# Here");
    let started = "stage: in-progress\nbranch: glint/started";
    project.task("005-started-here", started, "# Started");
    project.task("006-started-there", started, "# Started");
    let mut snap = project.read();
    on_the_pc(&mut snap, 6);
    let config = RolesConfig {
        machines: vec![("pc".into(), "Home PC".into())],
        ..Default::default()
    };
    let row = |number, counts: &[MachineCount], stay| {
        let entry = snap.task(number).expect("the task");
        where_row(entry, counts, &config, stay, En)
    };
    assert_eq!(row(1, &[], None), None, "no other machine is set up");

    let fresh = [
        ("auto", "Auto"),
        ("local", "This Mac · 1/2"),
        ("pc", "Home PC · 0/3 · in use"),
    ];
    let to_the_pc = [("pc", "Move to Home PC · 0/3 · in use")];
    let to_the_mac = [("local", "Move to This Mac · 1/2")];
    #[rustfmt::skip]
    let cases = [
        (1, "Auto", false, &fresh[..], Some("auto")),
        (2, "Home PC", false, &fresh, Some("pc")),
        (3, "Machine 'laptop' is not set up here", false, &fresh, None),
        (4, "This Mac", false, &fresh, Some("local")),
        (5, "This Mac", true, &to_the_pc, None),
        (6, "Home PC", true, &to_the_mac, None),
    ];
    // Why a task cannot move now: its agent is in a turn, its pull request is open.
    let why = "Its pull request is open, so it stays where it is.";
    for (number, label, started, choices, picked) in cases {
        let row = row(number, &counts(), Some(why)).expect("Where");
        assert_eq!((row.label.as_str(), row.started), (label, started));
        let shown: Vec<_> = row
            .choices
            .iter()
            .map(|(v, t, _)| (v.as_str(), t.as_str()))
            .collect();
        assert_eq!(shown, choices, "{number}");
        let checked = row.choices.iter().filter(|choice| choice.2);
        let checked: Vec<_> = checked.map(|choice| choice.0.as_str()).collect();
        assert_eq!(checked, Vec::from_iter(picked), "{number}");
        assert_eq!(row.stay.as_deref(), started.then_some(why), "{number}");
    }

    for (machine, line) in [
        (Some("pc"), Some("machine: pc")),
        (Some("auto"), None),
        (None, None),
    ] {
        let mut new = NewTask::inbox("Fix it", "");
        new.machine = machine.map(str::to_owned);
        let text = disk::task_text(&new);
        let written = text.lines().find(|line| line.starts_with("machine:"));
        assert_eq!(written, line);
    }
}

/// A machine that cannot take the task is dimmed and says why in place of its load: one without
/// Glint for a `task.json` task, any other machine for a loop or an agent that starts only here. A `task.md` task goes to any.
#[test]
fn where_says_why_not() {
    let project = Project::folder();
    project.json_task("001-new", "stage: plan", |_| {});
    project.json_task("002-loop", "stage: plan", |document| {
        document["loop"] = json!({
            "check": "cargo test", "rounds": 20, "state": "running", "why": null, "log": []
        });
    });
    project.task("003-old", "stage: plan", "# Old");
    project.json_task("004-there", "stage: in-progress", |_| {});
    project.json_task("005-cursor", "stage: plan", |document| {
        document["roles"] = json!({"builder": "cursor"});
    });
    let mut snap = project.read();
    on_the_pc(&mut snap, 4);
    let mut machines = counts();
    machines.push(MachineCount {
        id: "laptop".into(),
        name: "Old laptop".into(),
        running: 0,
        limit: 1,
        in_use: false,
        has_glint: false,
    });
    let platform = Platform::native();
    let this = match platform {
        Platform::Mac => "this Mac",
        Platform::Windows => "this PC",
        Platform::Linux => "this computer",
    };
    let on_both = |what: &str| {
        ["Home PC", "Old laptop"].map(|name| format!("{name} · {what} runs only on {this}"))
    };
    let [pc_loops, laptop_loops] = on_both("a loop");
    let [pc_agent, laptop_agent] = on_both("Cursor");
    let pc = "Home PC · 0/3 · in use";
    let no_glint = "Old laptop · no Glint there: connect it by code";
    #[rustfmt::skip]
    let cases = [
        (1, vec!["Auto", "This Mac · 1/2", pc, no_glint], vec!["laptop"]),
        (2, vec!["Auto", "This Mac · 1/2", &pc_loops, &laptop_loops], vec!["pc", "laptop"]),
        (3, vec!["Auto", "This Mac · 1/2", pc, "Old laptop · 0/1"], vec![]),
        (
            4,
            vec!["Move to This Mac · 1/2", "Move to Old laptop · no Glint there: connect it by code"],
            vec!["laptop"],
        ),
        (5, vec!["Auto", "This Mac · 1/2", &pc_agent, &laptop_agent], vec!["pc", "laptop"]),
    ];
    let config = RolesConfig {
        agents: vec![
            ("claude".into(), "Claude".into()),
            ("cursor".into(), "Cursor".into()),
        ],
        only_here: vec!["cursor".into()],
        ..Default::default()
    };
    for (number, texts, cannot) in cases {
        let entry = snap.task(number).expect("the task");
        let row = where_row(entry, &machines, &config, None, En).expect("Where");
        let shown: Vec<_> = row.choices.iter().map(|choice| choice.1.as_str()).collect();
        assert_eq!(shown, texts, "{number}");
        assert_eq!(row.cannot, cannot, "{number}");
    }
}

/// The Machine filter keeps one machine's cards, `local` this one's; the header's Agents chip
/// becomes one count per machine.
#[test]
fn machine_filter() {
    let project = Project::folder();
    for name in ["001-there", "002-here", "003-there"] {
        project.task(name, "stage: in-progress", "# A task");
    }
    let mut snap = project.read();
    on_the_pc(&mut snap, 1);
    on_the_pc(&mut snap, 3);
    let cards = cards(&snap, &[], &ChatLinks::default());
    for (machine, shown) in [
        (None, &[1, 2, 3][..]),
        (Some("pc"), &[1, 3]),
        (Some("local"), &[2]),
    ] {
        let filter = BoardFilter {
            machine: machine.map(str::to_owned),
            ..BoardFilter::default()
        };
        assert_eq!(filter.is_empty(), machine.is_none());
        let kept = cards.iter().filter(|card| filter.matches(card));
        let mut kept: Vec<u32> = kept.map(|card| card.number).collect();
        kept.sort();
        assert_eq!(kept, shown);
    }

    let chips = HeaderChips {
        waiting: 0,
        agents: 1,
        limit: Some(5),
        machines: counts(),
    };
    assert_eq!(chips.texts(En), ["This Mac 1/2 · Home PC 0/3 · in use"]);
}
