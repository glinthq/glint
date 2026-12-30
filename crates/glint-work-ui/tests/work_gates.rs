//! The loop's two gates in the task panel: a plan that waits for Approve, and a task in review that
//! waits for its merge or for one more round.

extern crate gpui_kit as gpui;

use crate::common;

use common::*;
use glint_l10n::Locale::En;
use glint_tasks::Stage;
use glint_work_ui::gates::ReviewLineState::{FixedByBuilder, FixedByReviewer, Open};
use glint_work_ui::gates::{
    PullRequestInfo, PullRequestState, ReviewFinding, ReviewerRounds, review_part,
};
use glint_work_ui::{
    BranchInfo, MergeProgress, ReviewData, TaskChecks, TaskEntry, TaskPanel, WorkEvent,
};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

type Events = std::rc::Rc<std::cell::RefCell<Vec<WorkEvent>>>;

fn show(
    panel: &Entity<TaskPanel>,
    entry: &TaskEntry,
    review: Option<&ReviewData>,
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            panel.set_task(Some(entry.clone()), Vec::new(), cx);
            panel.set_review(review.cloned(), cx);
        })
    });
}

/// Opens the field under the card by its button, types into it and presses a key.
fn answer(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    button: &'static str,
    text: &str,
    key: &str,
) {
    click(cx, window, button);
    type_text(cx, window, text);
    press(cx, window, key);
    settle(cx, window);
}

fn asked(events: &Events) -> Vec<String> {
    events.borrow().iter().map(|e| format!("{e:?}")).collect()
}

/// A plan that is ready waits on the card with Approve, Open Spec and Back to Research; one still
/// being written has no such card. What is typed under Back to Research goes out by Enter, and Esc
/// drops it.
#[gpui_kit::test]
fn the_plan_gate(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("070-plan", "stage: plan\nready: true", "# Plan it");
    let spec = project.write("tasks/070-plan/spec.md", "# Spec\n");
    project.task("071-writing", "stage: plan", "# Still writing");
    let snap = project.read();
    let (window, panel) = open(cx, TaskPanel::new);
    let events: Events = record(cx, &panel);
    for (number, gate) in [(71, false), (70, true)] {
        show(&panel, snap.task(number).expect("the task"), None, cx);
        frame(cx, window);
        assert_eq!(drawn(cx, window, "task-plan-gate"), gate, "task {number}");
    }
    let height = |cx: &mut TestAppContext| {
        let card = bounds(cx, window, "task-next-step").expect("the card");
        card.size.height
    };
    let without_a_field = height(cx);
    click(cx, window, "task-approve-plan");
    click(cx, window, "task-open-spec");
    answer(cx, window, "task-back-to-research", "Never mind", "escape");
    assert_eq!(height(cx), without_a_field, "Esc closes the field");
    answer(cx, window, "task-back-to-research", " ", "enter");
    answer(
        cx,
        window,
        "task-back-to-research",
        " Cover Windows too ",
        "enter",
    );
    assert_eq!(height(cx), without_a_field, "it is gone with its words");
    let open_spec = format!("OpenFile({spec:?})");
    assert_eq!(
        asked(&events),
        [
            "ApprovePlan(70)",
            open_spec.as_str(),
            "BackToResearch(70, \"Cover Windows too\")",
        ]
    );
}

/// A task in review says what is left, goes back to its builder with what to do and merges into its
/// base. While its merge waits for the checks, the button does nothing more.
#[gpui_kit::test]
fn the_review_part(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("072-review", "stage: review", "# Review it");
    let mut entry = project.read().task(72).expect("the task").clone();
    let finding = |open| ReviewFinding {
        title: "Unwrap on user input".into(),
        place: "src/a.rs:3".into(),
        open,
    };
    let mut data = ReviewData {
        pull_request: Some(PullRequestInfo {
            number: 12,
            url: "https://github.example/pull/12".into(),
            state: PullRequestState::Open,
        }),
        findings: vec![finding(true), finding(false)],
        ..ReviewData::default()
    };
    let part = review_part(&entry, Some(&data), En).expect("a review");
    assert_eq!(part.base, "main");
    assert_eq!(part.pull_request.map(|pr| pr.number), Some(12));
    assert_eq!(part.findings.len(), 2);
    entry.branch = Some(BranchInfo {
        base: Some("release".into()),
        checks: Some(TaskChecks::Done {
            passed: 4,
            total: 4,
        }),
        ..BranchInfo::default()
    });
    let part = review_part(&entry, Some(&data), En).expect("a review");
    assert_eq!(part.base, "release");
    assert_eq!(
        part.sentence,
        "Checks passed. One finding is open: you can send it back to the agent or merge as is."
    );
    // Only in review, and only where the task can be written.
    let mut plan = entry.clone();
    plan.task.file.fields.stage = Stage::Plan;
    let mut on_a_branch = entry.clone();
    on_a_branch.folder = None;
    for entry in [plan, on_a_branch] {
        assert_eq!(review_part(&entry, Some(&data), En), None);
    }

    let (window, panel) = open(cx, TaskPanel::new);
    let events: Events = record(cx, &panel);
    show(&panel, &entry, Some(&data), cx);
    frame(cx, window);
    assert!(drawn(cx, window, "task-review"));
    assert!(drawn(cx, window, "task-ready-to-merge"));
    answer(cx, window, "task-send-back", "Fix the unwrap", "enter");
    click(cx, window, "task-merge");
    data.merge = MergeProgress::WhenReady;
    show(&panel, &entry, Some(&data), cx);
    frame(cx, window);
    click(cx, window, "task-merge");
    assert_eq!(
        asked(&events),
        ["SendBack(72, \"Fix the unwrap\")", "MergeTask(72)"]
    );
}

/// With the reviewer on, the lines of `## Review` say who fixed them (one sent back open and fixed
/// since is the builder's), and its round and the lessons the branch adds are drawn.
#[gpui_kit::test]
fn findings_and_new_lessons(cx: &mut TestAppContext) {
    let project = Project::folder();
    let lines = "- fixed: an unwrap in src/a.rs\n- open: no test for the empty list\n- fixed: the title wraps";
    let text = format!("# Reviewed\n\n## Review\n\n{lines}");
    project.task("080-review", "stage: review", &text);
    let mut entry = project.read().task(80).expect("the task").clone();
    entry.branch = Some(BranchInfo {
        lessons: vec!["- Test the empty list. (080)".into()],
        ..BranchInfo::default()
    });
    let reviewed = |sent_back| ReviewData {
        reviewer: Some(ReviewerRounds {
            round: 2,
            sent_back,
            limit: 3,
            working: false,
            sent_open: vec!["the title wraps".into()],
        }),
        ..ReviewData::default()
    };
    let part = review_part(&entry, Some(&reviewed(1)), En).expect("a review");
    let reviewer = part.reviewer.expect("the reviewer's part");
    assert_eq!(reviewer.round, 2);
    let lines = reviewer.lines.iter();
    let lines: Vec<_> = lines.map(|line| (line.text.as_str(), line.state)).collect();
    assert_eq!(
        lines,
        [
            ("an unwrap in src/a.rs", FixedByReviewer),
            ("no test for the empty list", Open),
            ("the title wraps", FixedByBuilder),
        ]
    );
    let sentence = |entry: &TaskEntry, sent_back| {
        let part = review_part(entry, Some(&reviewed(sent_back)), En);
        part.expect("a review").sentence
    };
    let mut approved = entry.clone();
    approved.task.file.fields.reviewed = true;
    let says = [
        sentence(&entry, 1),
        sentence(&entry, 3),
        sentence(&approved, 3),
    ];
    assert_eq!(
        says,
        [
            "1 finding is open: the builder fixes it, then a new reviewer looks again.",
            "The reviewer sent it back 3 times and stopped: send it back with what to do, or merge as is.",
            "The reviewer fixed 1 and added 1 lesson.",
        ]
    );

    let (window, panel) = open(cx, TaskPanel::new);
    show(&panel, &entry, Some(&reviewed(1)), cx);
    frame(cx, window);
    assert!(drawn(cx, window, "task-reviewer-round"));
    assert!(drawn(cx, window, "task-new-lessons"));
}
