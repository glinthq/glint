//! A template's ⟳ line, a run's `⟳ from NNN`, the Schedule part and Make Recurring….

extern crate gpui_kit as gpui;

use crate::common;

use common::*;
use glint_tasks::Stage;
use glint_tasks::schedule::{FixedZone, parse_local};
use glint_work_ui::schedule::{RepeatCheck, When};
use glint_work_ui::{
    ChatLinks, Check, ScheduleNote, ScheduleState, TaskEntry, TaskPanel, Turn, WorkEvent,
};
use gpui_kit::base::input::SelectAll;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

fn tomorrow() -> ScheduleState {
    let zone = FixedZone(0);
    let time = |text| parse_local(text, &zone).expect("a time");
    let (at, now) = (time("2026-12-18 09:00"), time("2026-12-17 10:00"));
    ScheduleState::Next(When::of(at, now, &zone))
}

/// A template's card shows ⟳ with the next time, "paused" or the error, sits in Inbox and does not
/// move; a run's card shows "⟳ from 105".
#[test]
fn the_card_line() {
    use ScheduleState::{Failed, Paused};
    let no_network = "the gate exited with 2: no network";
    #[rustfmt::skip]
    let cases = [
        ("105-nightly-deps", "stage: plan\nevery: day 09:00\nagent: codex", Some(tomorrow()),
            Some(("every day 09:00 · next tomorrow 09:00", false))),
        ("106-weekly-triage", "every: mon 09:00\npaused: true", Some(Paused), Some(("paused", false))),
        ("107-typo", "every: dayly 9", None, Some(("every: can't read 'dayly 9'", true))),
        ("108-ci", "every: 2h\ngate: scripts/ci.sh\npaused: true", Some(Failed(no_network.into())),
            Some((no_network, true))),
        ("110-nightly-deps", "stage: in-progress\nfrom: 105", None, None),
        ("111-plain", "stage: plan", None, None),
    ];
    let project = Project::folder();
    for (name, front, ..) in &cases {
        project.task(name, front, &format!("# {name}"));
    }
    let mut snap = project.read();
    for (name, _, state, _) in &cases {
        if let Some(state) = state.clone() {
            let number = name[..3].parse().expect("a number");
            let note = ScheduleNote { state, check: None };
            snap.schedules.insert(number, note);
        }
    }
    let cards = cards(&snap, &[], &ChatLinks::default());
    assert_eq!(cards.len(), cases.len());
    for (name, _, _, line) in cases {
        let card = card(&cards, name[..3].parse().expect("a number"));
        let shown = card.schedule.as_ref().map(|l| (l.text.as_str(), l.error));
        assert_eq!(shown, line, "{name}");
    }

    let template = card(&cards, 105);
    assert_eq!(template.stage, Stage::Inbox);
    assert_eq!(template.agent, None);
    // Its chip is the schedule's line, and nothing else is under it.
    assert!(matches!(template.turn, Turn::Template { .. }));
    assert!(template.meta.is_empty(), "{:?}", template.meta);
    let line = "105 105-nightly-deps · every day 09:00 · next tomorrow 09:00";
    assert_eq!(template.describe(), line);
    let stays = "a template stays in Inbox; its runs move";
    assert_eq!(template.read_only.as_deref(), Some(stays));
    assert_eq!(
        card(&cards, 106).describe(),
        "106 106-weekly-triage · paused"
    );
    let run = card(&cards, 110);
    assert_eq!(run.from, Some(105));
    assert!(run.describe().ends_with("⟳ from 105"), "{}", run.describe());
}

/// The panel with the task `entry`, and what it asks for.
fn panel(
    cx: &mut TestAppContext,
    entry: TaskEntry,
    note: Option<ScheduleNote>,
) -> (
    AnyWindowHandle,
    Entity<TaskPanel>,
    impl Fn() -> Vec<String> + use<>,
) {
    let (window, panel) = open(cx, TaskPanel::new);
    let events = record::<TaskPanel, WorkEvent>(cx, &panel);
    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            panel.set_task(Some(entry), Vec::new(), cx);
            panel.set_schedule(note, cx);
        })
    });
    settle(cx, window);
    let asked = move || {
        events
            .borrow()
            .iter()
            .map(|event| format!("{event:?}"))
            .collect()
    };
    (window, panel, asked)
}

/// Types `text` over what the field with this selector holds.
fn fill(cx: &mut TestAppContext, window: AnyWindowHandle, field: &'static str, text: &str) {
    click(cx, window, field);
    cx.dispatch_action(window, SelectAll);
    press(cx, window, "backspace");
    type_text(cx, window, text);
    settle(cx, window);
}

/// The Schedule part shows Repeat with the next three times, Gate, the last check, Run Now, Pause
/// and the last five runs. What is typed is checked as typed, and only a value that can be read is
/// written.
#[gpui_kit::test]
fn the_schedule_part(cx: &mut TestAppContext) {
    let project = Project::folder();
    let runs: String = (1..=7)
        .map(|day| format!("- 2026-12-{:02} 09:00: run {}\n", 10 + day, 110 + day))
        .collect();
    let front = "every: weekdays 09:00\ngate: scripts/outdated.sh";
    let text = format!("# Nightly deps\n\nUpdate.\n\n## Runs\n\n{runs}");
    project.task("105-nightly-deps", front, &text);
    let entry = project.read().task(105).expect("the template").clone();
    let note = ScheduleNote {
        state: tomorrow(),
        check: Some(Check::NothingToDo("09:00".into())),
    };
    let (window, panel, asked) = panel(cx, entry, Some(note));
    let part = |cx: &mut TestAppContext| {
        let zone = FixedZone(0);
        let now = parse_local("2026-12-17 10:00", &zone).expect("a time");
        cx.update(|cx| panel.read(cx).schedule_part(now, &zone, cx))
            .expect("a Schedule part")
    };
    let shown = part(cx);
    assert_eq!(shown.repeat, "weekdays 09:00");
    let next = [
        "Fri 2026-12-18 09:00",
        "Mon 2026-12-21 09:00",
        "Tue 2026-12-22 09:00",
    ];
    let next = RepeatCheck::Next(next.map(str::to_owned).to_vec());
    assert_eq!(shown.repeat_check, next);
    assert_eq!(shown.gate, "scripts/outdated.sh");
    assert_eq!(shown.last_check.as_deref(), Some("09:00: nothing to do"));
    let line = shown.line.map(|line| line.text);
    assert_eq!(
        line.as_deref(),
        Some("every weekdays 09:00 · next tomorrow 09:00")
    );
    assert!(!shown.paused);
    let runs: Vec<_> = shown.runs.iter().map(|run| run.run).collect();
    assert_eq!(runs, [113, 114, 115, 116, 117].map(Some));

    fill(cx, window, "task-schedule-repeat", "dayly 9");
    let why = RepeatCheck::Invalid("every: can't read 'dayly 9'".into());
    assert_eq!(part(cx).repeat_check, why);
    press(cx, window, "enter");
    settle(cx, window);
    assert_eq!(asked(), [""; 0]);
    // A field that is left is saved as Enter saves it.
    fill(cx, window, "task-schedule-repeat", "mon,thu 08:30");
    fill(cx, window, "task-schedule-gate", "");
    press(cx, window, "enter");
    click_id(cx, window, "task-run-now");
    click_id(cx, window, "task-pause");
    let [every, gate] = [
        r#"SetEvery(105, Some("mon,thu 08:30"))"#,
        "SetGate(105, None)",
    ];
    assert_eq!(
        asked(),
        [every, gate, "RunNow(105)", "PauseSchedule(105, true)"]
    );
}

/// Make Recurring… on a task that is not a template adds an empty Repeat field with the keyboard in
/// it; saving a value that can be read writes `every:`.
#[gpui_kit::test]
fn make_recurring(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("111-plain", "stage: inbox", "# Plain");
    let entry = project.read().task(111).expect("the task").clone();
    let (window, _, asked) = panel(cx, entry, None);
    assert!(!drawn(cx, window, "task-schedule"));
    // Under the five stages.
    choose(cx, window, "task-menu", 5);
    assert!(drawn(cx, window, "task-schedule-repeat"));
    assert!(
        !drawn(cx, window, "task-schedule-gate"),
        "a template has one"
    );
    // Empty: nothing is written.
    press(cx, window, "enter");
    assert_eq!(asked(), [""; 0]);
    type_text(cx, window, "day 07:00");
    press(cx, window, "enter");
    settle(cx, window);
    assert_eq!(asked(), [r#"SetEvery(111, Some("day 07:00"))"#]);
}
