//! Scheduled tasks in a project window: templates make runs on their schedule, the gate script, an
//! open run that waits, the catch-up, empty runs that close, Run Now, Pause and Resume, and the
//! setting that turns every schedule off. The clock is the test's (`Workspace::set_schedule_clock`,
//! read in UTC).
#![cfg(unix)]

extern crate gpui_kit as gpui;

use glint_app::workspace::work_asks::*;
use std::path::{Path, PathBuf};

use glint_l10n::Locale;
use glint_tasks::Stage;
use glint_work_ui::{Check, ScheduleNote, ScheduleState, WorkEvent};
use gpui_kit::TestAppContext;

use super::work_runner::{Board, Fakes, git, project, settings, setup, task, worktree};

/// Seconds since 1970 of `YYYY-MM-DD HH:MM` in UTC.
fn at(text: &str) -> i64 {
    glint_tasks::schedule::parse_local(text, &glint_tasks::schedule::FixedZone(0)).expect("a time")
}

/// A template in `tasks/`, committed; returns its `task.md`.
fn template(root: &Path, name: &str, front: &str) -> PathBuf {
    let dir = task(
        root,
        name,
        front,
        "Nightly deps\n\nUpdate what is outdated.",
    );
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "the template"]);
    dir.join("task.md")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("the file")
}

/// A shell line of an agent that moves its task to `stage`.
fn set_stage(stage: &str) -> String {
    format!(
        "f=\"$GLINT_TASK/task.md\"; sed 's/^stage: .*/stage: {stage}/' \"$f\" > \"$f.tmp\" && mv \"$f.tmp\" \"$f\""
    )
}

/// The app at `now`: the first look at the templates is on the test's clock too.
fn open<'a>(root: &Path, now: &str, settings: &str, cx: &'a mut TestAppContext) -> Board<'a> {
    setup(cx, settings);
    cx.update(|cx| glint_app::workspace::set_schedule_start_clock(at(now), cx));
    let mut board = Board::over(root, cx);
    board.clock(now);
    board
}

impl Board<'_> {
    /// It is `now`, and the schedules did what that asks of them.
    fn clock(&mut self, now: &str) {
        self.act(|ws, _, cx| ws.set_schedule_clock(at(now), cx));
        self.until("the schedules settled", |board| {
            board.read(|ws, _| !ws.schedules_busy())
        });
    }

    fn schedule(&mut self, template: u32) -> Option<ScheduleNote> {
        self.read(|ws, _| ws.work_snapshot().schedules.get(&template).cloned())
    }

    fn state(&mut self, template: u32) -> Option<ScheduleState> {
        self.schedule(template).map(|note| note.state)
    }

    /// Waits until the last check of `template` is said to have ended with `check`.
    #[track_caller]
    fn checked(&mut self, template: u32, check: &Check) {
        self.until(&format!("{check:?}"), |board| {
            board
                .schedule(template)
                .and_then(|note| note.check)
                .as_ref()
                == Some(check)
        });
    }

    /// The numbers of the runs of `template`, as the window read them.
    fn runs_of(&mut self, template: u32) -> Vec<u32> {
        self.read(|ws, _| {
            let tasks = &ws.work_snapshot().tasks;
            tasks
                .iter()
                .filter(|entry| entry.task.file.fields.from == Some(template))
                .map(|entry| entry.number())
                .collect()
        })
    }
}

/// When a due time passes a run is made and the runner starts it; two that are due at once get
/// numbers of their own.
#[gpui_kit::test]
fn a_due_template_makes_a_run(cx: &mut TestAppContext) {
    let root = project("due");
    let fakes = Fakes::new(&root);
    let nightly = template(&root, "105-nightly-deps", "every: day 09:00");
    template(&root, "106-weekly-triage", "every: day 09:00");
    for run in [
        "107-nightly-deps",
        "108-nightly-deps",
        "107-weekly-triage",
        "108-weekly-triage",
    ] {
        fakes.chat(run, 1, true, None);
    }
    let mut board = open(&root, "2026-12-17 08:00", &settings(&fakes, ""), cx);
    assert!(board.runs_of(105).is_empty());
    assert!(matches!(board.state(105), Some(ScheduleState::Next(_))));
    board.clock("2026-12-17 09:01");
    board.until("both runs taken", |board| {
        [107, 108]
            .iter()
            .all(|run| board.read(|ws, _| ws.runner_chats(*run).is_some()))
    });
    let mut runs = [board.runs_of(105), board.runs_of(106)].concat();
    let run = runs[0];
    runs.sort_unstable();
    assert_eq!(runs, [107, 108]);
    let name = format!("{run}-nightly-deps");
    assert!(worktree(&root, &name).is_dir());
    let text = read(&root.join("tasks").join(&name).join("task.md"));
    assert!(text.contains("# Nightly deps — 2026-12-17"), "{text}");
    let text = read(&nightly);
    let line = format!("- 2026-12-17 09:00: run {run}\n");
    assert!(text.contains(&line), "{text}");
}

/// A template is never taken, whatever its stage, and a move of it is refused.
#[gpui_kit::test]
fn a_template_is_never_taken(cx: &mut TestAppContext) {
    let root = project("never-taken");
    let fakes = Fakes::new(&root);
    let file = template(&root, "105-nightly-deps", "stage: in-progress\nevery: 2h");
    let mut board = open(&root, "2026-12-17 08:00", &settings(&fakes, ""), cx);
    board.reads_more();
    assert_eq!(board.stage(105), Some(Stage::Inbox));
    assert!(board.read(|ws, _| ws.runner_chats(105).is_none()));
    assert!(!worktree(&root, "105-nightly-deps").exists());
    board.emit(WorkEvent::Move(105, Stage::Review));
    board.until("the refusal", |board| {
        let said = board.said();
        said.iter()
            .any(|(title, _)| title.contains("a template stays in Inbox; its runs move"))
    });
    assert!(read(&file).contains("stage: in-progress\n"));
}

/// A gate that exits with 0 makes a run with what it printed, and has the environment of the
/// project's terminal; exit 1 makes no run and no `## Runs` line, and says so; any other, or a gate
/// that runs longer than `glint.work.gateTimeout`, pauses the template, says why and notifies.
#[gpui_kit::test]
fn a_gates_exit_decides(cx: &mut TestAppContext) {
    let root = project("gates");
    let fakes = Fakes::new(&root);
    let gate = "test \"$GATE_079\" = yes && echo 'serde 1.0.2 is out'\n";
    std::fs::write(root.join("gate.sh"), gate).expect("the gate");
    template(&root, "104-slow", "every: day 09:00\ngate: sleep 300");
    template(&root, "105-news", "every: day 09:00\ngate: sh gate.sh");
    let none = template(
        &root,
        "106-none",
        "every: day 09:00\ngate: echo asked >> none.log; exit 1",
    );
    let broken = template(
        &root,
        "107-broken",
        "every: day 09:00\ngate: \"echo asked >> broken.log; echo broken >&2; exit 2\"",
    );
    fakes.chat("108-news", 1, true, None);
    let env = r#"{ "GATE_079": "yes" }"#;
    let env = format!(
        r#", "terminal.integrated.env.osx": {env}, "terminal.integrated.env.linux": {env},
            "glint.work.gateTimeout": 5"#
    );
    let mut board = open(&root, "2026-12-17 08:00", &settings(&fakes, &env), cx);
    board.clock("2026-12-17 09:00");
    board.until("the run made", |board| board.runs_of(105) == [108]);
    let run = read(&root.join("tasks/108-news/task.md"));
    assert!(
        run.contains("## Gate output") && run.contains("serde 1.0.2 is out"),
        "{run}"
    );
    let nothing = Check::NothingToDo("09:00".into());
    board.checked(106, &nothing);
    assert_eq!(nothing.text(Locale::En), "09:00: nothing to do");
    assert!(!read(&none).contains("## Runs"));
    for (template, why) in [
        (107, "the gate exited with 2: broken"),
        (104, "the gate ran longer than 5 s"),
    ] {
        let failed = Some(ScheduleState::Failed(why.into()));
        board.until(why, |board| {
            board.state(template) == failed && board.notified(template, "Schedule paused")
        });
    }
    assert!(read(&broken).contains("paused: true"));

    // One look for one due time, and none at all until a paused template is resumed.
    let asked = |log: &str| read(&root.join(log)).lines().count();
    board.clock("2026-12-17 12:00");
    assert_eq!((asked("none.log"), asked("broken.log")), (1, 1));
    board.clock("2026-12-18 09:00");
    assert_eq!((asked("none.log"), asked("broken.log")), (2, 1));
    assert!(board.runs_of(106).is_empty() && board.runs_of(107).is_empty());
}

/// Run Now makes a run at once, by hand. While that is open neither another Run Now nor the next
/// due time makes one, and the card says which run is in the way.
#[gpui_kit::test]
fn run_now(cx: &mut TestAppContext) {
    let root = project("run-now");
    let fakes = Fakes::new(&root);
    let file = template(&root, "105-nightly-deps", "every: mon 09:00\ngate: exit 0");
    fakes.chat("106-nightly-deps", 1, true, None);
    let mut board = open(&root, "2026-12-17 14:37", &settings(&fakes, ""), cx);
    board.emit(WorkEvent::RunNow(105));
    board.until("the run made", |board| board.runs_of(105) == [106]);
    let text = read(&file);
    let line = "- 2026-12-17 14:37: run 106 (by hand)\n";
    assert!(text.contains(line), "{text}");

    board.emit(WorkEvent::RunNow(105));
    board.checked(105, &Check::Skipped("14:37".into(), 106));
    board.clock("2026-12-21 09:00");
    let skipped = Check::Skipped("09:00".into(), 106);
    board.checked(105, &skipped);
    let said = skipped.text(Locale::En);
    assert_eq!(said, "skipped 09:00: run 106 is still open");
    assert_eq!(board.runs_of(105), [106]);
}

/// A new template does not run at once, even past its time of day. Pause stops the runs, and Resume
/// starts them from now on: what the pause missed is not caught up. Three due times that passed
/// with the clock make one run, "caught up".
#[gpui_kit::test]
fn one_catch_up_run(cx: &mut TestAppContext) {
    let root = project("catch-up");
    let fakes = Fakes::new(&root);
    let file = template(&root, "105-nightly-deps", "every: day 09:00");
    fakes.chat("106-nightly-deps", 1, true, None);
    let mut board = open(&root, "2026-12-17 10:00", &settings(&fakes, ""), cx);
    board.clock("2026-12-17 10:30");
    assert!(board.runs_of(105).is_empty(), "a new one waits");
    match board.state(105) {
        Some(ScheduleState::Next(when)) => {
            assert_eq!((when.days, when.clock.as_str()), (1, "09:00"));
            assert_eq!(when.text(Locale::En), "tomorrow 09:00");
        }
        other => panic!("{other:?}"),
    }

    board.emit(WorkEvent::PauseSchedule(105, true));
    board.until("paused", |board| {
        board.state(105) == Some(ScheduleState::Paused)
    });
    assert!(read(&file).contains("paused: true"));
    board.clock("2026-12-18 10:00");
    assert!(board.runs_of(105).is_empty(), "a paused one makes none");
    board.emit(WorkEvent::PauseSchedule(105, false));
    board.until("resumed", |board| {
        matches!(board.state(105), Some(ScheduleState::Next(_)))
    });
    assert!(!read(&file).contains("paused"));
    board.clock("2026-12-18 10:30");
    assert!(board.runs_of(105).is_empty(), "the pause is not caught up");

    board.clock("2026-12-21 10:00");
    board.until("the run made", |board| board.runs_of(105) == [106]);
    let text = read(&file);
    let line = "- 2026-12-21 09:00: run 106 (caught up, 3 missed)\n";
    assert!(text.contains(line), "{text}");
}

/// A run that changed something outside its own folder goes to its review, committed or not. One
/// that changed nothing closes itself: no reviewer, no notification, its worktree and branch gone,
/// and its line says so.
#[gpui_kit::test]
fn a_run_with_changes_is_reviewed_and_an_empty_one_closes(cx: &mut TestAppContext) {
    let root = project("run-ends");
    let fakes = Fakes::new(&root);
    let commit = "git add Cargo.lock && git -c user.name=T -c user.email=t@example.invalid \
                  -c commit.gpgsign=false commit -q -m bump";
    let does = [
        (
            105,
            "empty",
            "echo '- Nothing was outdated.' >> \"$GLINT_TASK/task.md\"".to_owned(),
        ),
        (106, "loose", "echo bumped > Cargo.lock".to_owned()),
        (
            107,
            "commits",
            format!("echo bumped > Cargo.lock; {commit}"),
        ),
    ];
    let files: Vec<PathBuf> = does
        .iter()
        .map(|(number, name, shell)| {
            // Which run gets which number is the threads' choice.
            for run in 108..=110 {
                let run = format!("{run}-{name}");
                let shell = format!("{shell}; {}", set_stage("review"));
                fakes.chat(&run, 1, false, Some(shell));
                fakes.chat(&run, 2, true, None);
            }
            template(&root, &format!("{number}-{name}"), "every: day 09:00")
        })
        .collect();
    let more = r#", "glint.work.reviewer": true, "glint.work.maxAgents": 6"#;
    let mut board = open(&root, "2026-12-17 08:00", &settings(&fakes, more), cx);
    board.clock("2026-12-17 09:00");
    let runs = [105, 106, 107].map(|number| {
        board.until("its run", |board| board.runs_of(number).len() == 1);
        board.runs_of(number)[0]
    });
    let [empty, loose, committed] = runs;
    for (run, name) in [(loose, "loose"), (committed, "commits")] {
        board.until(&format!("the reviewer of {name}"), |board| {
            board.read(|ws, _| ws.reviewer_chat(run).is_some())
        });
        let tree = worktree(&root, &format!("{run}-{name}"));
        assert!(tree.join("Cargo.lock").is_file(), "{name}");
    }
    board.until("the empty run gone", |board| board.runs_of(105).is_empty());
    let line = format!("run {empty}, nothing changed");
    let texts: Vec<bool> = files
        .iter()
        .map(|file| read(file).contains("nothing changed"))
        .collect();
    assert_eq!(texts, [true, false, false]);
    assert!(read(&files[0]).contains(&line), "{}", read(&files[0]));
    let name = format!("{empty}-empty");
    assert!(!worktree(&root, &name).exists());
    assert!(!git(&root, &["branch", "--list"]).contains(&name));
    assert!(board.read(|ws, _| ws.reviewer_chat(empty).is_none()));
    assert!(!board.notified(empty, "Ready for review"));
}

/// With schedules off no run is made, and templates say so.
#[gpui_kit::test]
fn schedules_off(cx: &mut TestAppContext) {
    let root = project("off");
    let fakes = Fakes::new(&root);
    template(&root, "105-nightly-deps", "every: 30m");
    let off = r#", "glint.work.schedules": false"#;
    let mut board = open(&root, "2026-12-17 08:00", &settings(&fakes, off), cx);
    board.clock("2026-12-17 12:00");
    assert!(board.runs_of(105).is_empty());
    assert_eq!(board.state(105), Some(ScheduleState::Off));
    let line = board.read(|ws, _| {
        let snapshot = ws.work_snapshot();
        let entry = snapshot.task(105).expect("the template");
        glint_work_ui::schedule::card_line(entry, snapshot.schedules.get(&105), Locale::En)
    });
    let line = line.expect("the line");
    assert_eq!(line.text, "schedules are off");
    // A click on it opens the setting that turns schedules on.
    assert_eq!(line.setting, Some("glint.work.schedules"));
}
