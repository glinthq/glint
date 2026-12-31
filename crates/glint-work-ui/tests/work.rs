//! The Work tool and the task panel: the list's order and rows, a task opened to its documents and
//! chats, the Overview and the panel's tabs, and the empty states.
//!
//! Each test makes a project of its own and reads it as the window does. Chats are stand-in
//! rows: past chats with the state a live chat would have.

extern crate gpui_kit as gpui;

use crate::common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use glint_agent::Agent::{Claude, Codex};
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_l10n::Locale::En;
use glint_tasks::{Config, Stage};
use glint_work_ui::list::{self, ListState};
use glint_work_ui::panel::{self, BranchState, Fold, PainPoint, tabs};
use glint_work_ui::{
    BranchInfo, ChatLinks, Group, Line, Loading, NewTask, Overview, PanelTab, SPINNER_DELAY,
    Snapshot, TaskPanel, WorkEvent, WorkList, make_task, make_task_with, read_snapshot,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Entity, ScrollStrategy, TestAppContext, VisualTestContext, px, size,
};

fn describe(lines: &[Line]) -> Vec<String> {
    lines.iter().map(Line::describe).collect()
}

/// Opens the Work tool with these tasks and chats.
fn tool(
    cx: &mut TestAppContext,
    snapshot: Snapshot,
    chats: Vec<Row>,
    links: ChatLinks,
) -> (gpui_kit::AnyWindowHandle, Entity<WorkList>) {
    let (window, list) = open(cx, WorkList::new);
    cx.update(|cx| {
        list.update(cx, |list, cx| {
            list.set_snapshot(snapshot, cx);
            list.set_chats(chats, links, cx);
        })
    });
    settle(cx, window);
    (window, list)
}

/// Its rows.
fn rows(list: &Entity<WorkList>, cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| list.read(cx).describe())
}

/// Every task that is not done, newest first: whose turn it is changes the chip, never the
/// place (the owner, 2026-12-17: rows jumped between whose-turn groups).
#[test]
fn tasks_keep_the_order_they_were_made_in() {
    let project = Project::folder();
    for (name, front, title) in [
        ("001-alpha", "stage: plan", "# Alpha"),
        ("002-beta", "stage: in-progress", "# Beta"),
        ("003-gamma", "stage: plan\nready: true", "# Gamma"),
        ("004-delta", "stage: review", "# Delta"),
        ("005-epsilon", "stage: plan", "# Epsilon"),
    ] {
        project.task(name, front, title);
    }
    let snap = project.read();
    let rows = |of_beta, of_epsilon| {
        let beta = project.chat(Claude, "beta", Some(of_beta));
        let epsilon = project.chat(Claude, "epsilon", Some(of_epsilon));
        let links = links(&[(&beta, 2), (&epsilon, 5)]);
        describe(&list::lines(
            &snap,
            &[beta, epsilon],
            &links,
            &ListState::default(),
        ))
    };
    assert_eq!(
        rows(State::Working, State::NeedsYou),
        [
            "task 005 Epsilon [You: answer Claude]",
            "task 004 Delta [You: review]",
            "task 003 Gamma [You: approve plan]",
            "task 002 Beta [Claude · building]",
            "task 001 Alpha [Not started]",
            "board",
        ]
    );
    assert_eq!(
        rows(State::Idle, State::Working),
        [
            "task 005 Epsilon [Claude · research]",
            "task 004 Delta [You: review]",
            "task 003 Gamma [You: approve plan]",
            "task 002 Beta [Claude stopped]",
            "task 001 Alpha [Not started]",
            "board",
        ]
    );
}

/// The calm note wraps in a narrow Work tool and the row under it moves down: it is drawn
/// above the list's rows, which all share one height (the owner, 2026-12-17: "now." was
/// drawn over "Chats without a task").
#[gpui_kit::test]
fn the_calm_note_wraps_above_the_rows(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-one", "stage: done", "# One");
    let (window, _) = tool(cx, project.read(), Vec::new(), ChatLinks::default());
    let visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(160.), px(400.)));
    visual.run_until_parked();
    let note = bounds(cx, window, "work-calm").expect("the calm note");
    let board = bounds(cx, window, "work-open-board-row").expect("the board row");
    assert!(note.size.height > px(40.), "it wraps at 160 px: {note:?}");
    assert!(board.top() >= note.bottom(), "note {note:?}, row {board:?}");
}

/// A new read of the tasks leaves the list where it was scrolled to, and the row that was clicked
/// stays the selected one when a task is added above it: Enter opens that task.
#[gpui_kit::test]
fn a_refresh_keeps_scroll_and_selection(cx: &mut TestAppContext) {
    let project = Project::folder();
    for number in 1..=100 {
        let title = format!("# Task {number}");
        project.task(&format!("{number:03}-task"), "stage: plan", &title);
    }
    let (window, list) = tool(cx, project.read(), Vec::new(), ChatLinks::default());
    let events = record(cx, &list);
    let listed = rows(&list, cx);
    let row = listed.iter().position(|row| row.starts_with("task 040"));
    let row = row.expect("task 40");
    cx.update(|cx| {
        list.update(cx, |list, cx| {
            list.scroll_handle()
                .scroll_to_item(row, ScrollStrategy::Top);
            list.activate(row, cx);
        })
    });
    settle(cx, window);
    let offset = |cx: &mut TestAppContext| {
        let of = |list: &WorkList| list.scroll_handle().0.borrow().base_handle.offset();
        cx.update(|cx| of(list.read(cx)))
    };
    let before = offset(cx);
    assert!(before.y < px(0.), "{before:?}");
    project.task("101-new", "stage: plan", "# New");
    let read = project.read();
    cx.update(|cx| list.update(cx, |list, cx| list.set_snapshot(read, cx)));
    settle(cx, window);
    assert!(rows(&list, cx)[row].starts_with("task 041"));
    assert_eq!(offset(cx), before);
    focus(cx, window, &list);
    press(cx, window, "enter");
    let asked = events.borrow();
    let asked: Vec<String> = asked.iter().map(|event| format!("{event:?}")).collect();
    let shown = asked.iter().filter(|event| event.starts_with("ShowTask"));
    assert_eq!(
        Vec::from_iter(shown),
        ["ShowTask(40, false)", "ShowTask(40, true)"]
    );
}

/// The list's keys act on its rows, from the task of the tab in front, and never on the note above
/// them. Enter opens a row with the keyboard in the panel, Space leaves it in the list. A button of
/// the header that has the keyboard is pressed by both.
#[gpui_kit::test]
fn the_lists_keys_act_on_its_rows(cx: &mut TestAppContext) {
    let project = Project::folder();
    for name in ["001-one", "002-two", "003-three"] {
        project.task(name, "stage: plan", "# X");
    }
    project.write("tasks/003-three/research.md", "# Found");
    let (window, list) = tool(cx, project.read(), Vec::new(), ChatLinks::default());
    let first = rows(&list, cx);
    assert!(
        first[0] == "calm" && first[1].starts_with("task 003"),
        "{first:?}"
    );
    let events = record::<_, WorkEvent>(cx, &list);
    let last = || {
        let events = events.borrow();
        events
            .last()
            .map(|event| format!("{event:?}"))
            .unwrap_or_default()
    };
    focus(cx, window, &list);
    for (current, keys, opens) in [
        (None, "down enter", "ShowTask(3, true)"),
        (None, "up enter", "ShowTask(3, true)"),
        (None, "down enter", "ShowTask(2, true)"),
        (Some(1), "enter", "ShowTask(1, true)"),
        (Some(3), "down space", "ShowTask(2, false)"),
        (None, "end enter", "OpenBoard"),
        (None, "home space", "ShowTask(3, false)"),
        (None, "pagedown enter", "OpenBoard"),
        (None, "pageup enter", "ShowTask(3, true)"),
        // Opened, its first row, back, and closed.
        (None, "right down enter", "research.md\")"),
        (None, "left enter", "ShowTask(3, true)"),
        (None, "right enter", "research.md\")"),
        (None, "left left down enter", "ShowTask(2, true)"),
    ] {
        if let Some(current) = current {
            cx.update(|cx| list.update(cx, |list, cx| list.set_current(Some(current), cx)));
        }
        for key in keys.split(' ') {
            press(cx, window, key);
        }
        assert!(last().ends_with(opens), "{current:?} {keys}: {}", last());
    }

    let button_focused = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("work-new-task").focused() == Some(true)
        })
        .expect("the window")
    };
    for key in ["enter", "space"] {
        events.borrow_mut().clear();
        for _ in 0..8 {
            if !button_focused(cx) {
                press(cx, window, "tab");
            }
        }
        assert!(button_focused(cx));
        press(cx, window, key);
        assert_eq!(last(), "NewTask", "{key}");
    }
}

/// The search is in the tool's top with no button pressed first: what is typed there narrows the
/// tasks, and Esc empties it.
#[gpui_kit::test]
fn the_search_is_always_there(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-parser", "stage: plan", "# Parser");
    project.task("002-caret", "stage: plan", "# Caret");
    let (window, list) = tool(cx, project.read(), Vec::new(), ChatLinks::default());
    let tasks = |cx: &mut TestAppContext| {
        let rows = rows(&list, cx).into_iter();
        rows.filter(|row| row.starts_with("task")).count()
    };
    assert_eq!(tasks(cx), 2);
    click(cx, window, "tool-search");
    VisualTestContext::from_window(window, cx).simulate_input("pars");
    settle(cx, window);
    let found = rows(&list, cx);
    assert!(
        found.iter().any(|row| row.starts_with("task 001 Parser")),
        "{found:?}"
    );
    assert_eq!(tasks(cx), 1);
    press(cx, window, "escape");
    assert_eq!(tasks(cx), 2);
}

/// A task opens to what it has by a click on its mark, where its chevron comes under the pointer,
/// and by →. The click opens nothing else.
#[gpui_kit::test]
fn a_task_opens_by_its_mark(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-one", "stage: plan", "# One");
    project.write("tasks/001-one/research.md", "# Found");
    let (window, list) = tool(cx, project.read(), Vec::new(), ChatLinks::default());
    let row = rows(&list, cx)
        .iter()
        .position(|row| row.starts_with("task"));
    let mark = format!("work-row-{}-mark", row.expect("the task")).leak();
    let events = record::<_, WorkEvent>(cx, &list);
    let opened = |cx: &mut TestAppContext| rows(&list, cx).contains(&"doc research.md".to_owned());
    for open in [true, false] {
        click(cx, window, mark);
        assert_eq!(opened(cx), open);
    }
    let shown = |event: &WorkEvent| matches!(event, WorkEvent::ShowTask(..));
    assert!(!events.borrow().iter().any(shown), "{:?}", events.borrow());
    focus(cx, window, &list);
    press(cx, window, "down");
    press(cx, window, "right");
    assert!(opened(cx));
}

/// The chats of no task stand in a group that is folded until it is clicked, and is remembered;
/// `glint.work.looseChats` off takes it away. What is done is on the board.
#[gpui_kit::test]
fn chats_of_no_task_stay_in_a_folded_group(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-one", "stage: inbox", "# One");
    project.task("002-two", "stage: plan", "# Two");
    project.task("003-three", "stage: done", "# Three");
    let of_two = project.chat(Claude, "of two", None);
    let loose = project.chat(Claude, "loose", None);
    let of_a_removed_task = project.chat(Claude, "of a removed task", None);
    let links = links(&[(&of_two, 2), (&of_a_removed_task, 9)]);
    let chats = vec![of_two, loose, of_a_removed_task];
    let tasks = ["calm", "task 002 Two [Idle]", "task 001 One [Not started]"];
    let group = "group Chats without a task 2";
    let folded = [&tasks[..], &[group, "board"]].concat();
    let unfolded = [group, "chat loose", "chat of a removed task", "board"];
    let unfolded = [&tasks[..], &unfolded].concat();

    let snap = project.read();
    let (window, list) = tool(cx, snap.clone(), chats.clone(), links.clone());
    let events = record::<_, WorkEvent>(cx, &list);
    assert_eq!(rows(&list, cx), folded);
    click(cx, window, "section-label-Chats without a task");
    assert_eq!(rows(&list, cx), unfolded);
    let remembered = cx.update(|cx| list.read(cx).open_groups());
    assert_eq!(remembered, ["chats"]);
    assert!(matches!(events.borrow()[..], [WorkEvent::GroupsChanged]));

    let (_, list) = tool(cx, snap, chats, links);
    let remembered: Vec<String> = remembered.into_iter().map(str::to_owned).collect();
    cx.update(|cx| list.update(cx, |list, cx| list.restore_groups(&remembered, cx)));
    assert_eq!(rows(&list, cx), unfolded);
    cx.update(|cx| list.update(cx, |list, cx| list.set_loose_chats(false, cx)));
    assert_eq!(rows(&list, cx), [&tasks[..], &["board"]].concat());
    let by_default = glint_settings::Settings::default().glint;
    assert!(by_default.work_loose_chats, "glint.work.looseChats");
}

/// The chats a chat started stand under it, in the group of the chats of no task and under a task,
/// linked to it or not; the task's own chat is still the one that builds it.
#[test]
fn started_chats_stand_under_their_parent() {
    let project = Project::folder();
    project.task("001-one", "stage: in-progress", "# One");
    let parent = |id: &str, family: &str| Row {
        family: Some(family.to_owned()),
        ..project.chat(Claude, id, Some(State::Idle))
    };
    let started = |id: &str, by: &str| Row {
        child: Some((by.to_owned(), 1)),
        under_first: true,
        ..project.chat(Claude, id, Some(State::Idle))
    };
    let builds = parent("builds it", "a");
    let reviews = Row {
        agent: Codex,
        state: Some(State::NeedsYou),
        ..started("reviews it", "a")
    };
    let of_another = started("of another task", "a");
    let chats = vec![
        builds.clone(),
        reviews.clone(),
        of_another.clone(),
        parent("a question", "b"),
        started("looks it up", "b"),
        started("its parent is closed", "c"),
    ];
    let mut open = ListState {
        loose_chats: true,
        ..ListState::default()
    };
    open.open_groups.insert(Group::Chats);
    open.expanded.insert("001-one".into());
    let snap = project.read();
    // Task 9 is not in the list: its chat stays among those of no task. Linked by the person as
    // well, a started chat is listed once, in the same place.
    let by_the_task = links(&[(&builds, 1), (&of_another, 9)]);
    let linked = links(&[(&reviews, 1), (&builds, 1), (&of_another, 9)]);
    for links in [&by_the_task, &linked] {
        let lines = list::lines(&snap, &chats, links, &open);
        let chats = lines.iter().filter_map(|line| match line {
            Line::Chat { row, task } => Some((*task, row.title.as_ref(), row.under_first)),
            _ => None,
        });
        assert_eq!(
            chats.collect::<Vec<_>>(),
            [
                (Some(1), "builds it", false),
                (Some(1), "reviews it", true),
                (None, "of another task", false),
                (None, "a question", false),
                (None, "looks it up", true),
                (None, "its parent is closed", false),
            ]
        );
    }

    // What the started one needs is the task's; what builds the task is its own chat, though the
    // started one is the one that is not done.
    let of_task = list::chats_of(1, &chats, &linked);
    let own = glint_work_ui::build_chat(&of_task, None).expect("a chat");
    assert_eq!(own.title, "builds it");
    assert_eq!(glint_work_ui::agent_of(&of_task), Some(Claude));
    let entry = snap.task(1).expect("the task");
    let need = glint_work_ui::need_of(entry, &of_task, None);
    assert_eq!(need, Some(glint_work_ui::Need::NeedsYou));
}

/// A task's documents and chats are rows under it. A task shows in the panel, a document opens as a
/// file, a chat as a chat.
#[gpui_kit::test]
fn a_task_opens_to_its_documents_and_chats(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-one", "stage: plan", "# One");
    for document in ["notes.txt", "research.md", "spec.md"] {
        project.write(&format!("tasks/001-one/{document}"), "text\n");
    }
    project.task("002-two", "stage: plan", "# Two");
    let first = project.chat(Claude, "first", None);
    let second = project.chat(Claude, "second", Some(State::Working));
    let links = links(&[(&first, 1), (&second, 1)]);
    let (window, list) = tool(cx, project.read(), vec![first, second], links);
    let events = record::<_, WorkEvent>(cx, &list);
    let tasks = [
        "task 002 Two [Not started]",
        "task 001 One [Claude · research]",
    ];
    assert_eq!(rows(&list, cx), [&tasks[..], &["board"]].concat());
    click_id(cx, window, ("work-chevron", 1_usize));
    let under = [
        "doc research.md",
        "doc spec.md",
        "doc notes.txt",
        "chat first",
        "chat second",
    ];
    assert_eq!(rows(&list, cx), [&tasks[..], &under, &["board"]].concat());

    for row in [
        "work-row-1",
        "work-row-2",
        "work-row-6",
        "work-open-board-row",
    ] {
        click(cx, window, row);
    }
    let seen = events.borrow();
    let [task, panel, document, chat, board] = &seen[..] else {
        panic!("{seen:?}");
    };
    assert!(matches!(task, WorkEvent::Selected(1)), "{task:?}");
    assert!(matches!(panel, WorkEvent::ShowTask(1, false)), "{panel:?}");
    assert!(
        matches!(document, WorkEvent::OpenFile(path) if path.ends_with("001-one/research.md")),
        "{document:?}"
    );
    assert!(
        matches!(chat, WorkEvent::OpenChat(row) if row.title == "second"),
        "{chat:?}"
    );
    assert!(matches!(board, WorkEvent::OpenBoard), "{board:?}");
}

/// What the Overview says of a task. What the task is about, the owner's decisions, the builder's
/// notes and the settings are folds of their own, closed until a click.
#[gpui_kit::test]
fn the_overview_shows_the_task(cx: &mut TestAppContext) {
    let project = Project::repository();
    project.git(&["checkout", "-q", "-b", "glint/001-work-tool"]);
    project.write("work.rs", "line\n");
    project.commit("work");
    project.git(&["checkout", "-q", "main"]);
    // The base moves on after the branch left it: the branch is one commit behind.
    project.write("main.txt", "main\n");
    project.commit("main moves");
    project.task(
        "001-work-tool",
        "stage: in-progress\nagent: claude\nautostart: false\nowns: [crates/glint-tools/src/work/, docs/specs/066-work.md, crates/glint-app/src/workspace/work/]\nbranch: glint/001-work-tool",
        "# Work tool\n\nThe list and the panel.\n\n## Decisions\n\n1. Left island.\n2. Right island.\n\n## Notes\n\n- Used the kit's Tag.\n\n## Pain points\n\n- 2026-12-10: Slow index.\n- Flaky test.\n\n## Open questions\n\n- Which keys?",
    );
    project.write("tasks/001-work-tool/research.md", "# Research\n");
    project.task("002-bare", "stage: plan", "# Bare");
    let snap = project.read();
    let waiting = project.chat(Claude, "asks", Some(State::NeedsYou));
    let overview = Overview::of(snap.task(1).expect("the task"), &[&waiting]);
    assert_eq!(
        (overview.title.as_str(), overview.number.as_str()),
        ("Work tool", "001")
    );
    let branch_line = overview.branch_line.as_deref();
    assert_eq!(branch_line, Some("main ← glint/001-work-tool"));
    assert_eq!(overview.branch, BranchState::Behind(1));
    assert_eq!(
        (overview.stage, overview.agent),
        (Stage::InProgress, Some(Claude))
    );
    assert!(overview.needs_you);
    assert!(!overview.autostart);
    assert_eq!(
        overview.owns,
        [
            "crates/glint-tools/src/work/",
            "docs/specs/066-work.md",
            "…/src/workspace/work/"
        ]
    );
    assert_eq!(overview.description.trim(), "The list and the panel.");
    assert_eq!(overview.decisions, ["Left island.", "Right island."]);
    let point = |date: Option<&str>, text: &str| PainPoint {
        date: date.map(str::to_owned),
        text: text.to_owned(),
    };
    assert_eq!(
        overview.pain_points,
        [
            point(Some("2026-12-10"), "Slow index."),
            point(None, "Flaky test.")
        ]
    );
    assert_eq!(overview.notes, ["Used the kit's Tag."]);
    assert_eq!(overview.open_questions, ["Which keys?"]);
    let [(artifact, Some(_))] = &overview.artifacts[..] else {
        panic!("{:?}", overview.artifacts);
    };
    assert_eq!(artifact, "research.md");
    assert_eq!(overview.read_only, None);

    let owns = overview.owns.join(", ");
    let settings = [
        ("Autostart", "off"),
        ("Owns", &owns),
        ("Checks", "none: no pull request"),
    ];
    let settings = settings.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(panel::settings_rows(&overview, En), settings);
    let folds = panel::folds(&overview, En);
    let folds = folds
        .iter()
        .map(|line| (line.fold, line.count, line.hint.as_str()));
    let of_settings = format!("autostart off, owns {owns}");
    assert_eq!(
        folds.collect::<Vec<_>>(),
        [
            (Fold::About, None, "1 line"),
            (Fold::Decisions, Some(2), "yours"),
            (Fold::Notes, Some(3), "the builder's"),
            (Fold::Settings, None, &of_settings),
        ]
    );
    let (window, view) = open(cx, TaskPanel::new);
    let entry = snap.task(1).cloned();
    cx.update(|cx| view.update(cx, |panel, cx| panel.set_task(entry, Vec::new(), cx)));
    frame(cx, window);
    let opened = |cx: &mut TestAppContext| -> Vec<Fold> {
        let opened = Fold::ALL.into_iter();
        cx.update(|cx| {
            opened
                .filter(|fold| view.read(cx).fold_open(*fold))
                .collect()
        })
    };
    assert_eq!(opened(cx), []);
    for fold in Fold::ALL {
        click(cx, window, fold.id());
        assert_eq!(opened(cx), [fold]);
        click(cx, window, fold.id());
    }

    let bare = Overview::of(snap.task(2).expect("the task"), &[]);
    assert_eq!(bare.branch, BranchState::NoneYet);
    assert_eq!(bare.branch_line, None);
    assert!(!bare.needs_you);
}

/// A tab for each document the task has and for its branch's changes; another task starts at its
/// Overview.
#[gpui_kit::test]
fn tabs_only_when_there_is_something(cx: &mut TestAppContext) {
    let project = Project::repository();
    project.git(&["checkout", "-q", "-b", "glint/002-branch"]);
    project.write("b.txt", "line\nline\n");
    project.commit("work");
    project.git(&["checkout", "-q", "main"]);
    project.task("001-bare", "stage: plan", "# Bare");
    project.write("docs/specs/002-x.md", "# X\n");
    project.task(
        "002-branch",
        "stage: in-progress\nbranch: glint/002-branch\nspec: docs/specs/002-x.md",
        "# Branch",
    );
    project.task("003-documents", "stage: plan", "# Documents");
    project.write("tasks/003-documents/research.md", "# R\n");
    project.write("tasks/003-documents/spec.md", "# S\n");
    project.task("004-found", "stage: plan", "# Found");
    project.write("tasks/004-found/research.md", "# R\n");
    let snap = project.read();
    let branch = snap.task(2).and_then(|entry| entry.branch.as_ref());
    assert_eq!(branch.map(BranchInfo::totals), Some((2, 0)));
    let changed = branch.expect("the branch").files.iter();
    let changed: Vec<_> = changed.map(|file| file.path.as_path()).collect();
    assert_eq!(changed, [Path::new("b.txt")]);
    let of = |number: u32| tabs(snap.task(number).expect("the task"));
    let overview = PanelTab::Overview;
    assert_eq!(of(1), [overview]);
    assert_eq!(of(2), [overview, PanelTab::Spec, PanelTab::Changes]);
    assert_eq!(of(3), [overview, PanelTab::Research, PanelTab::Spec]);
    assert_eq!(of(4), [overview, PanelTab::Research]);

    let (window, panel) = open(cx, TaskPanel::new);
    let show = |number: Option<u32>, cx: &mut TestAppContext| {
        let entry = number.and_then(|number| snap.task(number).cloned());
        cx.update(|cx| panel.update(cx, |panel, cx| panel.set_task(entry, Vec::new(), cx)));
        frame(cx, window);
        cx.update(|cx| panel.read(cx).tab())
    };
    show(Some(2), cx);
    cx.update(|cx| panel.update(cx, |panel, cx| panel.show_tab(PanelTab::Spec, cx)));
    assert_eq!(show(Some(2), cx), PanelTab::Spec, "read again");
    assert_eq!(show(Some(3), cx), overview);
    assert!(!drawn(cx, window, "task-not-a-task"));
    show(None, cx);
    assert!(drawn(cx, window, "task-not-a-task"));
}

/// With nothing to list, the list says why: no tasks yet, a read that failed (it never looks like
/// an empty project), or a read that has gone on for 300 ms.
#[gpui_kit::test]
fn an_empty_list_says_why(cx: &mut TestAppContext) {
    let project = Project::folder();
    let snap = project.read();
    let failed = Snapshot {
        problem: Some("permission denied".into()),
        ..Snapshot::default()
    };
    let state = ListState {
        loose_chats: true,
        ..ListState::default()
    };
    let loose = project.chat(Claude, "loose", None);
    let lines = |snap| {
        let chats = std::slice::from_ref(&loose);
        describe(&list::lines(snap, chats, &ChatLinks::default(), &state))
    };
    let group = "group Chats without a task 1";
    assert_eq!(lines(&snap), ["empty", group, "board"]);
    assert_eq!(lines(&failed), ["problem permission denied", group]);

    assert_eq!(SPINNER_DELAY, Duration::from_millis(300));
    let (window, list) = open(cx, WorkList::new);
    let shown = |cx: &mut TestAppContext| {
        settle(cx, window);
        ["work-reading", "work-empty"].map(|note| drawn(cx, window, note))
    };
    assert_eq!(cx.update(|cx| list.read(cx).loading()), Loading::Quiet);
    assert_eq!(shown(cx), [false, false]);
    cx.update(|cx| list.update(cx, |list, cx| list.set_loading(Loading::Spinner, cx)));
    assert_eq!(shown(cx), [true, false]);
    cx.update(|cx| list.update(cx, |list, cx| list.set_snapshot(snap, cx)));
    assert_eq!(shown(cx), [false, true]);
}

/// What is wrong with a task's file is on its row, behind a warning.
#[gpui_kit::test]
fn problems_have_a_tooltip(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-odd", "stage: plan\nready: maybe", "# Odd");
    project.task("002-even", "stage: plan", "# Even");
    let (window, list) = tool(cx, project.read(), Vec::new(), ChatLinks::default());
    let problems = cx.update(|cx| {
        let lines = list.read(cx).lines().iter();
        let problems = lines.filter_map(|line| match line {
            Line::Task {
                number, problems, ..
            } => Some((*number, problems.join("\n"))),
            _ => None,
        });
        problems.collect::<Vec<_>>()
    });
    let [(2, none), (1, odd)] = &problems[..] else {
        panic!("{problems:?}");
    };
    assert_eq!(none, "");
    assert!(odd.contains("maybe"), "{odd}");
    assert!(drawn(cx, window, "work-problems-1"));
    assert!(!drawn(cx, window, "work-problems-2"));
}

/// Tasks made at once get numbers of their own, also past a folder that appeared meanwhile; the
/// README comes with the first alone. A project that never had tasks keeps them in `.glint`, out of
/// git.
#[test]
fn a_new_task_gets_a_folder_of_its_own() {
    let project = Project::folder();
    let readme = project.root().join("tasks/README.md");
    let make = || make_task(project.root(), &Config::legacy(), "New task", "").expect("a task");
    let (first, first_file) = make();
    std::fs::remove_file(&readme).expect("the README came with the first");
    let (second, second_file) = make();
    assert_eq!((first, second), (1, 2));
    assert!(first_file.is_file() && second_file.is_file());
    assert_ne!(first_file, second_file);
    assert!(
        !readme.exists(),
        "a README the person removed stays removed"
    );
    project.write("tasks/003-other/task.md", "# Other\n");
    assert_eq!(make().0, 4);

    let project = Project::repository();
    let config = Config::new(glint_tasks::DEFAULT_FOLDER, &[]);
    let (number, file) = make_task(project.root(), &config, "Fix it", "").expect("a task");
    assert_eq!(number, 1);
    assert!(
        file.starts_with(project.root().join(".glint/tasks")),
        "{file:?}"
    );
    let status = project.git(&["status", "--porcelain", "--untracked-files=all"]);
    assert_eq!(status, "");
}

/// Files attached in New Task are copied next to `task.md` and linked under the
/// description: a picture as an image, a name taken (or `task.md`) gets `-2`, and a folder is
/// linked where it is.
#[test]
fn attachments_are_saved_with_the_task() {
    let project = Project::folder();
    let from = Project::folder();
    let logs = from.root().join("logs dir");
    std::fs::create_dir_all(&logs).expect("a folder");
    let mut new = NewTask::inbox("Card opens chat", "See the picture.");
    new.attachments = vec![
        from.write("image.png", "one"),
        from.write("again/image.png", "two"),
        from.write("task.md", "notes"),
        logs.clone(),
    ];
    let (_, file) = make_task_with(project.root(), &Config::legacy(), &new).expect("the task");
    assert!(file.ends_with("task.json"), "{file:?}");
    let folder = file.parent().expect("its folder");
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).expect(name);
    let copies = ["image.png", "image-2.png", "task-2.md"].map(read);
    assert_eq!(copies, ["one", "two", "notes"]);
    let linked = format!(
        "See the picture.\n\nAttachments:\n- ![image.png](image.png)\n- ![image.png](image-2.png)\n- [task.md](task-2.md)\n- [logs dir](<{}>)",
        logs.display()
    );
    let description = read("description.md");
    assert!(description.contains(&linked), "{description}");
}

/// A file is a task's in this project's checkouts only: not in another folder that has the same
/// task, but in the task's worktree, also when the project was opened through a symbolic link
/// (macOS's `/var` is
/// `/private/var`; git names the worktree by its real path).
#[test]
fn a_file_belongs_to_its_task() {
    let project = Project::repository();
    let task = project.task("001-one", "stage: plan", "# One");
    let next = project.task("003-three", "stage: plan", "# Three");
    let elsewhere = Project::folder();
    let snap = project.read();
    let notes = elsewhere.write("tasks/001-one/notes.md", "");
    assert_eq!(snap.task_of_path(&task.join("task.md")), Some(1));
    assert_eq!(snap.task_of_path(&next.join("task.md")), Some(3));
    assert_eq!(snap.task_of_path(&notes), None);

    #[cfg(unix)]
    {
        let root = elsewhere.root().join("linked");
        std::os::unix::fs::symlink(project.root(), &root).expect("the link");
        let tree = root.join(".glint/worktrees/two");
        let path = tree.to_string_lossy();
        project.git(&["worktree", "add", "-q", "-b", "glint/two", &path]);
        project.write(".glint/worktrees/two/code.rs", "fn main() {}\n");
        project.write(
            ".glint/worktrees/two/tasks/002-two/task.md",
            "---\nstage: in-progress\nbranch: glint/two\n---\n# Two\n",
        );
        let snap = read_snapshot(&root, Config::legacy());
        assert_eq!(snap.task_of_path(&tree.join("code.rs")), Some(2));
    }
}

/// A project that is a folder of its repository has the same folder in every worktree.
/// `Glint task spec`, the index and the panel all mean the spec there.
#[test]
fn a_nested_project_has_one_spec() {
    let repository = Project::repository();
    repository.write("apps/one/app.txt", "one\n");
    repository.commit("App");
    let root = repository.root().join("apps/one");
    let task = root.join(".glint/tasks/080-task");
    std::fs::create_dir_all(&task).expect("the folder");
    let front = "---\nstage: plan\nbranch: glint/080-task\n---\n# Task";
    glint_tasks::json::create(&task, 80, front, None).expect("the task");
    let spec = "docs/specs/120-example.md";
    // A worktree in the project's own folder, as Glint makes it, and one beside the repository.
    let beside = Project::folder();
    for tree in [
        root.join(".glint/worktrees/080-task"),
        beside.root().join("tree"),
    ] {
        let path = tree.to_string_lossy();
        repository.git(&["worktree", "add", "-qB", "glint/080-task", &path]);
        let inside: PathBuf = tree.join("apps/one");
        glint_tools::test_support::write(&inside, spec, "# Plan").expect("the spec");
        // The planner's own command, run where the planner works.
        std::env::set_current_dir(&inside).expect("the worktree");
        glint_tasks::json::command(&task, &["spec".into(), spec.into()], "claude planner")
            .expect("the spec is found");
        std::env::set_current_dir(repository.root()).expect("back");
        let snap = read_snapshot(&root, Config::new(".glint/tasks", &[]));
        let entry = snap.task(80).expect("the task");
        assert!(entry.task.problems.is_empty(), "{:?}", entry.task.problems);
        let expected = inside.join(spec).canonicalize().expect("the spec");
        assert_eq!(entry.spec(), Some(expected));
        repository.git(&["worktree", "remove", "--force", &path]);
    }
}
