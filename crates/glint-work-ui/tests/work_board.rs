//! The board and New Task: the columns and their cards, their order, the List, the filter, the
//! empty board and the dialog's fields.

extern crate gpui_kit as gpui;

use crate::common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use glint_agent::Agent::Claude;
use glint_l10n::Locale::En;
use glint_tasks::Stage::{self, Done, Inbox, Plan, Review};
use glint_tasks::roles::RoleDefaults;
use glint_tasks::{Config, format_number};
use glint_work_ui::board::{self, BoardFilter, BoardView, BoardViewMode, Card, GroupBy, Slot};
use glint_work_ui::new_task::{NewTaskDialog, NewTaskEvent, NewTaskOptions};
use glint_work_ui::{ChatLinks, NewTask, Snapshot, WorkEvent};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, Modifiers, MouseButton, TestAppContext,
    VisualTestContext, point, px, size,
};

type Events = Rc<RefCell<Vec<WorkEvent>>>;

fn numbers(cards: &[Card]) -> Vec<u32> {
    cards.iter().map(|card| card.number).collect()
}

/// A board that shows these tasks, with what it asks the window for.
fn show(
    cx: &mut TestAppContext,
    snapshot: Snapshot,
    places: &[u32],
) -> (AnyWindowHandle, Entity<BoardView>, Events) {
    let (window, view) = open(cx, BoardView::new);
    let events = record(cx, &view);
    let places = places.to_vec();
    cx.update(|cx| {
        view.update(cx, |board, cx| {
            board.set_places(places, cx);
            board.set_snapshot(snapshot, cx);
        })
    });
    frame(cx, window);
    (window, view, events)
}

fn asked(events: &Events) -> Vec<String> {
    let events = events.borrow();
    let asked = events
        .iter()
        .filter(|e| !matches!(e, WorkEvent::BoardChanged));
    asked.map(|event| format!("{event:?}")).collect()
}

/// The numbers of the cards in the columns that have any.
fn columns(cx: &mut TestAppContext, view: &Entity<BoardView>) -> Vec<(Stage, Vec<u32>)> {
    let columns = cx.update(|cx| view.read(cx).columns()).into_iter();
    let shown = columns.map(|column| (column.stage, numbers(&column.cards)));
    shown.filter(|(_, cards)| !cards.is_empty()).collect()
}

/// The same of the List's groups.
fn groups(cx: &mut TestAppContext, view: &Entity<BoardView>) -> Vec<(Stage, Vec<u32>)> {
    let groups = cx.update(|cx| view.read(cx).groups()).into_iter();
    groups
        .map(|(stage, cards)| (stage, numbers(&cards)))
        .collect()
}

/// A button's words and whether it is dimmed.
fn button(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: impl Into<ElementId>,
) -> (String, bool) {
    frame(cx, window);
    let found = cx.update_window(window, |_, window, _| window.find(id));
    let button = found.expect("the window");
    let label = button.label().map(|label| label.to_string());
    (label.unwrap_or_default(), button.disabled() == Some(true))
}

/// A column for each stage, with its count, a glyph of its own and "+" where a task can start. Done
/// shows the five latest cards and "N more", which opens the List with every done task.
#[gpui_kit::test]
fn five_columns_with_counts(cx: &mut TestAppContext) {
    let project = Project::folder();
    for number in 1..=12 {
        let stage = match number {
            1 => "inbox",
            2 | 3 => "plan",
            4 => "in-progress",
            5 => "review",
            _ => "done",
        };
        let name = format!("{}-task", format_number(number));
        project.task(&name, &format!("stage: {stage}"), "# A task");
    }
    let (window, view, events) = show(cx, project.read(), &[]);
    let columns = cx.update(|cx| view.read(cx).columns());
    let texts = columns
        .iter()
        .map(|column| format!("{}: {:?}", column.describe(), numbers(&column.cards)));
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [
            "Inbox 1 +: [1]",
            "Plan 2 +: [2, 3]",
            "In Progress 1 +: [4]",
            "Review 1: [5]",
            "Done 7 (2 more): [12, 11, 10, 9, 8]",
        ]
    );
    let theme = glint_theme::Theme::dark();
    let mut glyphs: Vec<String> = columns
        .iter()
        .map(|column| format!("{:?}", glint_work_ui::stage_glyph(column.stage, &theme).0))
        .collect();
    glyphs.sort();
    glyphs.dedup();
    assert_eq!(glyphs.len(), 5, "a glyph for each stage: {glyphs:?}");

    click_id(cx, window, ("work-column-plus", 1_usize));
    assert_eq!(asked(&events), ["NewTaskIn(Some(Plan))"]);
    click(cx, window, "work-done-strip");
    click_id(cx, window, "work-done-more");
    assert_eq!(cx.update(|cx| view.read(cx).mode()), BoardViewMode::List);
    let all = vec![12, 11, 10, 9, 8, 7, 6];
    assert_eq!(groups(cx, &view), [(Done, all)]);
}

/// Placed cards come in the machine's order, the others after them by number; in Done those with no
/// place come first, the newest of them first. A move gives every card its place, column by column:
/// a card that enters a column goes to its end, in Done to its top.
#[test]
fn unplaced_cards_follow_by_number() {
    assert_eq!(board::order(&[1, 2, 3, 4, 5], &[4, 2]), [4, 2, 1, 3, 5]);
    // A number placed but gone from the column is passed over.
    assert_eq!(board::order(&[3, 1], &[9, 3]), [3, 1]);
    assert_eq!(board::order_in(Done, &[1, 2, 3], &[2, 1]), [3, 2, 1]);
    assert_eq!(board::order_in(Plan, &[1, 2, 3], &[2, 1]), [2, 1, 3]);

    let project = Project::folder();
    for (name, stage) in [
        ("001-a", "plan"),
        ("002-b", "plan"),
        ("003-c", "plan"),
        ("004-d", "inbox"),
        ("005-e", "done"),
    ] {
        project.task(name, &format!("stage: {stage}"), "# A task");
    }
    let mut inputs = board::Inputs {
        snapshot: &project.read(),
        chats: &[],
        links: &ChatLinks::default(),
        places: &[3],
        pending: &std::collections::HashMap::new(),
        locale: En,
    };
    let all = inputs.cards();
    assert_eq!(numbers(&all), [4, 3, 1, 2, 5]);
    inputs.places = &[];
    assert_eq!(numbers(&inputs.cards()), [4, 1, 2, 3, 5]);
    for (number, stage, slot, places) in [
        (1, Plan, Slot::Before(3), [4, 1, 3, 2, 5]),
        (2, Plan, Slot::After(3), [4, 3, 2, 1, 5]),
        (3, Plan, Slot::Default, [4, 1, 2, 3, 5]),
        (4, Plan, Slot::Default, [3, 1, 2, 4, 5]),
        (4, Done, Slot::Default, [3, 1, 2, 4, 5]),
        (5, Inbox, Slot::Before(4), [5, 4, 3, 1, 2]),
    ] {
        let arranged = board::arrange(&all, number, stage, slot);
        assert_eq!(arranged, places, "{number} to {stage:?} at {slot:?}");
    }
}

/// The List has the board's cards in the board's order. A row let go over another goes before it,
/// into its stage: that is asked for once, and shown before it is written. Let go over itself, a
/// card stays. The column a card is asked to stand in is the one the board shows: the new one while
/// the stage is not written yet, Inbox for a template whatever its file says.
#[gpui_kit::test]
fn a_moved_card_is_written_once_and_shown_at_once(cx: &mut TestAppContext) {
    let project = Project::folder();
    for (name, stage) in [
        ("001-a", "plan"),
        ("002-b", "plan"),
        ("003-c", "review"),
        ("004-d", "inbox"),
        ("005-e", "done"),
        ("006-f", "plan\nevery: day 09:00"),
    ] {
        project.task(name, &format!("stage: {stage}"), "# A task");
    }
    let (window, view, events) = show(cx, project.read(), &[2]);
    cx.update(|cx| {
        view.update(cx, |board, cx| {
            board.set_mode(BoardViewMode::List, cx);
            board.set_group_by(GroupBy::Stage, cx);
            board.move_card(1, Plan, Slot::Before(1), cx);
            board.move_card(2, Plan, Slot::After(2), cx);
            board.move_card(5, Done, Slot::Before(5), cx);
        })
    });
    frame(cx, window);
    let before = [
        (Inbox, vec![4, 6]),
        (Plan, vec![2, 1]),
        (Review, vec![3]),
        (Done, vec![5]),
    ];
    assert_eq!(columns(cx, &view), before);
    assert_eq!(groups(cx, &view), before);
    assert_eq!(asked(&events), [""; 0]);

    drag(cx, window, "work-list-row-3", "work-list-row-1");
    let after = [(Inbox, vec![4, 6]), (Plan, vec![2, 3, 1]), (Done, vec![5])];
    assert_eq!(groups(cx, &view), after);
    cx.update(|cx| {
        view.update(cx, |board, cx| {
            board.move_selected_place(true, cx);
            board.move_card(4, Inbox, Slot::After(6), cx);
        })
    });
    let moved = [
        "Arrange(3, Some(Plan), [2, 3, 1] of [4, 6, 2, 3, 1, 5])",
        "Arrange(3, None, [3, 2, 1] of [4, 6, 3, 2, 1, 5])",
        "Arrange(4, None, [6, 4] of [6, 4, 3, 2, 1, 5])",
    ];
    assert_eq!(asked(&events), moved);
}

/// The card in the hand is the one of the board (the owner, 2026-12-17): as wide as in its column, also in a wider
/// window, with whose turn it is and its branch's changes. Let go where it was, nothing moves.
#[gpui_kit::test]
fn a_lifted_card_looks_like_the_board_card(cx: &mut TestAppContext) {
    let project = Project::repository();
    project.git(&["checkout", "-q", "-b", "glint/001-one"]);
    project.write("changed.txt", "line\n");
    project.commit("work");
    project.git(&["checkout", "-q", "main"]);
    let front = "stage: in-progress\nbranch: glint/001-one";
    project.task("001-one", front, "# Typed errors in library crates");
    let (window, _, events) = show(cx, project.read(), &[]);
    let mut widths = Vec::new();
    for width in [900., 2200.] {
        let visual = VisualTestContext::from_window(window, cx);
        visual.simulate_resize(size(px(width), px(700.)));
        frame(cx, window);
        assert!(drawn(cx, window, "work-card-meta-1"), "{width}");
        let card = bounds(cx, window, "work-card-1").expect("the card");
        let (start, none) = (card.center(), Modifiers::none());
        let mut visual = VisualTestContext::from_window(window, cx);
        // Over the card first, as a hand would be: the press lands on what the pointer is over.
        visual.simulate_mouse_move(start, None, none);
        visual.simulate_mouse_down(start, MouseButton::Left, none);
        for step in [20., 40.] {
            let at = start + point(px(step), px(step));
            visual.simulate_mouse_move(at, Some(MouseButton::Left), none);
        }
        frame(cx, window);
        let lifted = bounds(cx, window, "work-card-drag-1").expect("the lifted card");
        assert_eq!(lifted.size.width, card.size.width, "{width}");
        for part in ["work-card-drag-turn-1", "work-card-drag-meta-1"] {
            assert!(drawn(cx, window, part), "{part} at {width}");
        }
        let mut visual = VisualTestContext::from_window(window, cx);
        visual.simulate_mouse_up(start, MouseButton::Left, none);
        settle(cx, window);
        widths.push(card.size.width);
    }
    assert!(widths[0] < widths[1], "{widths:?}");
    assert_eq!(asked(&events), [""; 0]);
}

/// What is typed into the filter is looked for in the number and the title, and the agent's menu
/// narrows it more.
#[gpui_kit::test]
fn the_filter_narrows_the_cards(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-alpha", "stage: plan\nagent: codex", "# Alpha search");
    project.task("002-beta", "stage: plan", "# Beta");
    project.task("012-gamma", "stage: inbox\nagent: claude", "# Gamma search");
    let snap = project.read();
    let all = cards(&snap, &[], &ChatLinks::default());
    for (text, agent, shown) in [
        ("", None, vec![12, 1, 2]),
        ("002", None, vec![2]),
        ("BET", None, vec![2]),
        ("", Some("codex"), vec![1]),
        ("nothing", None, vec![]),
    ] {
        let filter = BoardFilter {
            text: text.into(),
            agent: agent.map(str::to_owned),
            ..BoardFilter::default()
        };
        let columns = board::board(&all, &filter);
        let left: Vec<u32> = columns.iter().flat_map(|c| numbers(&c.cards)).collect();
        assert_eq!(left, shown, "{text:?} by {agent:?}");
        assert_eq!(filter.is_empty(), text.is_empty() && agent.is_none());
    }

    let (window, view, _) = show(cx, snap, &[]);
    let everything = [(Inbox, vec![12]), (Plan, vec![1, 2])];
    assert_eq!(columns(cx, &view), everything);
    click_id(cx, window, "work-board-filter");
    type_text(cx, window, "search");
    settle(cx, window);
    assert_eq!(columns(cx, &view), [(Inbox, vec![12]), (Plan, vec![1])]);
    // Any agent, then those of the cards in the board's order.
    choose(cx, window, "work-board-agent", 1);
    assert_eq!(columns(cx, &view), [(Inbox, vec![12])]);
    choose(cx, window, "work-board-agent", 0);
    assert_eq!(columns(cx, &view), [(Inbox, vec![12]), (Plan, vec![1])]);
    click_id(cx, window, "work-board-clear-filter");
    assert_eq!(columns(cx, &view), everything);
}

/// A board with no tasks offers New Task, the project's chats of no task by their count, and
/// YouTrack. With no such chat that button is dimmed and why stands under it. Until the tasks are
/// read it says nothing.
#[gpui_kit::test]
fn the_empty_board_says_what_to_do(cx: &mut TestAppContext) {
    let project = Project::folder();
    let (window, view) = open(cx, BoardView::new);
    let events: Events = record(cx, &view);
    frame(cx, window);
    assert!(!drawn(cx, window, "work-board-empty"));
    let snap = project.read();
    cx.update(|cx| view.update(cx, |board, cx| board.set_snapshot(snap.clone(), cx)));
    let chat = |id: &str| project.chat(Claude, id, None);
    // One with no session yet cannot be made a task.
    let mut fresh = chat("three");
    fresh.session = None;
    for (chats, label, none) in [
        (vec![], "Make Task from Chat (0)", true),
        (vec![chat("one"), fresh], "Make Task from Chat (1)", false),
        (
            vec![chat("one"), chat("two")],
            "Make Task from Chat (2)",
            false,
        ),
    ] {
        cx.update(|cx| {
            view.update(cx, |board, cx| {
                board.set_chats(chats, ChatLinks::default(), cx)
            })
        });
        let from_chat = button(cx, window, "work-board-from-chat");
        assert_eq!(from_chat, (label.to_owned(), none));
        assert_eq!(drawn(cx, window, "work-board-no-chats"), none, "{label}");
    }
    assert!(drawn(cx, window, "work-board-empty"));
    click_id(cx, window, "work-board-empty-new");
    click_id(cx, window, "work-board-from-chat");
    click_id(cx, window, "work-board-from-youtrack");
    assert_eq!(
        asked(&events),
        ["NewTaskIn(None)", "PickLooseChat", "TakeFromYouTrack"]
    );

    let failed = Snapshot {
        problem: Some("no permission".into()),
        ..snap
    };
    cx.update(|cx| view.update(cx, |board, cx| board.set_snapshot(failed, cx)));
    frame(cx, window);
    assert!(drawn(cx, window, "work-board-problem"));
    assert!(!drawn(cx, window, "work-board-empty"));
}

/// The keys act only on a card that is drawn: one the filter hides is not selected, and ⌥↓ does not
/// move a card behind Done's "N more".
#[gpui_kit::test]
fn the_keys_act_on_drawn_cards(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-alpha", "stage: plan", "# Alpha");
    project.task("002-beta", "stage: plan", "# Beta");
    for number in 3..=8 {
        project.task(&format!("00{number}-done"), "stage: done", "# Done");
    }
    let (window, view, events) = show(cx, project.read(), &[]);
    let selected = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).selected());
    cx.update(|cx| view.update(cx, |board, cx| board.select(2, cx)));
    let alpha = BoardFilter {
        text: "alpha".into(),
        ..BoardFilter::default()
    };
    with_window(cx, window, &view, |board, window, cx| {
        board.set_filter(alpha, window, cx)
    });
    assert_eq!(selected(cx), None);
    with_window(cx, window, &view, |board, window, cx| {
        board.clear_filter(window, cx)
    });

    // Done shows five of its six.
    cx.update(|cx| {
        view.update(cx, |board, cx| {
            board.select(4, cx);
            board.move_selected_place(false, cx);
        })
    });
    let shown = [(Plan, vec![1, 2]), (Done, vec![8, 7, 6, 5, 4])];
    assert_eq!(columns(cx, &view), shown);
    assert_eq!(selected(cx), Some(4));
    assert_eq!(asked(&events), ["Selected(2)", "Selected(4)"]);
}

fn options(stage: Stage, autostart: bool) -> NewTaskOptions {
    let agents = [("codex", "Codex"), ("claude", "Claude")];
    NewTaskOptions {
        stage,
        agents: agents.map(|(id, name)| (id.into(), name.into())).to_vec(),
        autostart,
        config: Config::legacy(),
        stage_chosen: true,
        roles: RoleDefaults {
            default: "codex".into(),
            ..RoleDefaults::default()
        },
        assembler: "Codex".into(),
        machines: Vec::new(),
        cannot: Vec::new(),
        roles_config: Default::default(),
    }
}

/// The title has the keyboard, the path follows it and the next number, and the stage and Autostart
/// are those it was opened with. ⌘↵ makes the task once it has a title, and once for one press; a
/// Create that failed says why and can be pressed again; Esc cancels.
#[gpui_kit::test]
fn new_task_fields(cx: &mut TestAppContext) {
    let (window, dialog) = open(cx, |window, cx| {
        NewTaskDialog::new(options(Plan, false), window, cx)
    });
    let events: Rc<RefCell<Vec<NewTaskEvent>>> = record(cx, &dialog);
    // The text step comes first.
    click_id(cx, window, "new-task-by-hand");
    let path = |cx: &mut TestAppContext| cx.update(|cx| dialog.read(cx).path(cx));
    let dimmed = |cx: &mut TestAppContext| button(cx, window, "new-task-create").1;
    assert_eq!(path(cx), "tasks/…-…/task.json");
    assert_eq!(button(cx, window, "new-task-role-build").0, "Build: Codex");
    assert!(dimmed(cx));
    press(cx, window, "cmd-enter");
    assert_eq!(*events.borrow(), []);

    cx.update(|cx| dialog.update(cx, |dialog, cx| dialog.set_next(67, cx)));
    for (key, text) in [
        ("tab", "Five columns."),
        ("shift-tab", "The board"),
        ("tab", " No more"),
    ] {
        press(cx, window, key);
        type_text(cx, window, text);
    }
    assert_eq!(path(cx), "tasks/067-the-board/task.json");
    assert!(!dimmed(cx));
    let create = NewTaskEvent::Create(NewTask {
        title: "The board".into(),
        description: "Five columns. No more".into(),
        stage: Plan,
        planner: None,
        builder: None,
        reviewer: None,
        autostart: false,
        attachments: Vec::new(),
        machine: None,
    });
    press(cx, window, "cmd-enter");
    press(cx, window, "cmd-enter");
    assert_eq!(*events.borrow(), std::slice::from_ref(&create));
    assert!(!drawn(cx, window, "new-task-error"));
    cx.update(|cx| dialog.update(cx, |dialog, cx| dialog.set_error("disk full".into(), cx)));
    frame(cx, window);
    assert!(drawn(cx, window, "new-task-error"));
    press(cx, window, "cmd-enter");
    press(cx, window, "escape");
    assert_eq!(
        *events.borrow(),
        [create.clone(), create, NewTaskEvent::Cancel]
    );

    for (stage, says) in [
        (
            Inbox,
            "The agent starts by itself once the task leaves the inbox",
        ),
        (Plan, "The agent starts by itself once you approve the plan"),
    ] {
        let (_, dialog) = open(cx, move |window, cx| {
            NewTaskDialog::new(options(stage, true), window, cx)
        });
        let dialog = cx.update(|cx| {
            let dialog = dialog.read(cx);
            (dialog.autostart(), dialog.autostart_label(En))
        });
        assert_eq!(dialog, (true, says));
    }
}

/// The keys are the dialog's again after its stage was picked from the list with the pointer.
#[gpui_kit::test]
fn a_picked_stage_leaves_the_keys_to_the_dialog(cx: &mut TestAppContext) {
    let (window, dialog) = open(cx, |window, cx| {
        NewTaskDialog::new(options(Plan, false), window, cx)
    });
    let events: Rc<RefCell<Vec<NewTaskEvent>>> = record(cx, &dialog);
    click_id(cx, window, "new-task-by-hand");
    type_text(cx, window, "The board");
    click_id(cx, window, "new-task-stage");
    let mut view = VisualTestContext::from_window(window, cx);
    let first = view.debug_bounds("select-option 0").expect("the list");
    view.simulate_click(first.center(), Modifiers::none());
    frame(cx, window);
    assert_eq!(cx.update(|cx| dialog.read(cx).stage()), Inbox);
    type_text(cx, window, "!");
    press(cx, window, "cmd-enter");
    let events = events.borrow();
    let [NewTaskEvent::Create(task)] = events.as_slice() else {
        panic!("one task is made: {events:?}");
    };
    assert_eq!(task.title, "The board!");
}
