//! The loop's record, its rules, and how its check is run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_tasks::loop_check::{self, CheckEnd};
use glint_tasks::loop_file::{self, Left};
use glint_tasks::rounds::{self, Loop, Next, Round, State, Why};
use glint_tasks::shell::Stopper;
use glint_tasks::{Change, Stage, json as document};
use serde_json::{Value, json};

const CHECK: &str = "cargo nextest run";

/// A task in progress with a loop of `rounds` rounds, whose first check has failed.
fn task(name: &str, rounds: u32) -> PathBuf {
    let dir = crate::common::temp(&format!("rounds-{name}")).join("001-task");
    std::fs::create_dir_all(&dir).unwrap();
    document::create(
        &dir,
        1,
        "---\nstage: in-progress\n---\n\n# Task\n\nBody\n",
        None,
    )
    .unwrap();
    loop_file::start(&dir, CHECK, rounds).unwrap();
    let next = loop_file::end_check(&dir, CHECK, &said(1, "9 tests failed"), false, true).unwrap();
    assert_eq!(next, Some(Next::Round));
    dir
}

fn said(exit: i32, output: &str) -> CheckEnd {
    CheckEnd::Ended {
        exit: Some(exit),
        output: output.into(),
    }
}

fn read(dir: &Path) -> Loop {
    Loop::of(&document::read(dir).unwrap()).unwrap().unwrap()
}

fn stage(dir: &Path) -> String {
    document::read(dir).unwrap()["stage"]
        .as_str()
        .unwrap()
        .into()
}

/// One round: `commits` made, and a check that ends as `end`.
fn round(dir: &Path, commits: u32, dirty: bool, end: &CheckEnd) -> Option<Next> {
    loop_file::begin(dir, CHECK, Some("c-1")).unwrap().unwrap();
    loop_file::end_round(dir, CHECK, Left { commits, dirty }, end, 3).unwrap()
}

/// What follows a round, and Continue after each stop.
#[test]
fn what_comes_next() {
    // Passed: the task goes to Review with it.
    let dir = task("passed", 20);
    assert_eq!(
        round(&dir, 1, false, &said(1, "3 tests failed")),
        Some(Next::Round)
    );
    assert_eq!(
        round(&dir, 1, false, &said(0, "all passed")),
        Some(Next::Passed)
    );
    assert_eq!(
        (read(&dir).state, stage(&dir)),
        (State::Passed, "review".into())
    );

    // A pass over uncommitted work does not end it.
    let dir = task("dirty", 20);
    assert_eq!(round(&dir, 1, true, &said(0, "ok")), Some(Next::Round));
    assert_eq!(stage(&dir), "in-progress");

    // Rounds used up, though each made progress; Continue gives as many again.
    let dir = task("used", 2);
    for (n, next) in [Next::Round, Next::Stop(Why::RoundsUsed { rounds: 2 })]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            round(&dir, 1, false, &said(1, &format!("{} failed", 8 - n))),
            Some(next)
        );
    }
    assert_eq!(read(&dir).last_round(), Some(2));
    loop_file::go_on(&dir).unwrap();
    assert_eq!(read(&dir).last_round(), Some(4));
    assert_eq!(
        round(&dir, 1, false, &said(1, "6 failed")),
        Some(Next::Round)
    );
    assert_eq!(
        round(&dir, 1, false, &said(1, "5 failed")),
        Some(Next::Stop(Why::RoundsUsed { rounds: 2 }))
    );

    // No limit goes on for as long as there is progress.
    let dir = task("endless", 0);
    for n in 0..40 {
        assert_eq!(
            round(&dir, 1, false, &said(1, &format!("{} failed", 100 - n))),
            Some(Next::Round)
        );
    }
    assert_eq!(read(&dir).last_round(), None);

    // Three in a row without progress stop it: no commit, or the same words. Progress
    // between them starts the count again, and so does Continue.
    let dir = task("stuck", 20);
    let same = said(1, "9 tests failed");
    assert_eq!(round(&dir, 1, false, &same), Some(Next::Round));
    assert_eq!(
        round(&dir, 0, false, &said(1, "8 tests failed")),
        Some(Next::Round)
    );
    assert_eq!(
        round(&dir, 1, false, &said(1, "7 tests failed")),
        Some(Next::Round)
    );
    let same = said(1, "7 tests failed");
    assert_eq!(round(&dir, 1, false, &same), Some(Next::Round));
    assert_eq!(round(&dir, 0, false, &same), Some(Next::Round));
    let stuck = Some(Next::Stop(Why::NoProgress { rounds: 3 }));
    assert_eq!(round(&dir, 1, false, &same), stuck);
    let progress: Vec<bool> = read(&dir).log.iter().map(|r| r.progress).collect();
    assert_eq!(progress, [false, false, true, false, false, false]);
    loop_file::go_on(&dir).unwrap();
    assert_eq!(round(&dir, 1, false, &same), Some(Next::Round));
    assert_eq!(round(&dir, 1, false, &same), Some(Next::Round));
    assert_eq!(round(&dir, 1, false, &same), stuck);

    // Too long is "not yet", and says so.
    let dir = task("late", 20);
    let late = CheckEnd::TooLong {
        given: Duration::from_secs(1800),
        output: "running".into(),
    };
    assert_eq!(round(&dir, 1, false, &late), Some(Next::Round));
    let l = read(&dir);
    assert_eq!(
        l.last_line(),
        Some(("The check ran longer than 30 min", Some(1800)))
    );

    // Blocked: with the agent's words, and the round that said it is not counted.
    let dir = task("blocked", 20);
    loop_file::begin(&dir, CHECK, None).unwrap();
    let blocked = ["blocked".to_owned(), "No key".to_owned()];
    document::command(&dir, &blocked, "Claude builder").unwrap();
    let l = read(&dir);
    assert_eq!(
        l.why,
        Some(Why::Blocked {
            words: "No key".into()
        })
    );
    assert_eq!((l.used(), l.open()), (0, None));
    document::command(&dir, &blocked, "Claude builder").expect_err("no loop runs");
    loop_file::go_on(&dir).unwrap();
    assert_eq!(loop_file::begin(&dir, CHECK, None).unwrap(), Some(2));

    // A check that cannot run is no round; Continue runs it before another.
    let dir = task("cannot", 20);
    let cannot = CheckEnd::CannotRun("sh: nope: not found".into());
    let why = Why::CannotRun {
        reason: "sh: nope: not found".into(),
    };
    assert_eq!(round(&dir, 1, false, &cannot), Some(Next::Stop(why)));
    assert_eq!(read(&dir).used(), 0);
    loop_file::go_on(&dir).unwrap();
    assert!(read(&dir).check_first);
    // It passes now: the round's work is done, so the task goes to Review.
    let next = loop_file::end_check(&dir, CHECK, &said(0, "ok"), false, true).unwrap();
    assert_eq!((next, stage(&dir)), (Some(Next::Passed), "review".into()));

    // Another command in the file stops it before anything runs.
    let dir = task("changed", 20);
    document::update(&dir, |v| {
        v["loop"]["check"] = json!("true");
        Ok(())
    })
    .unwrap();
    assert_eq!(loop_file::begin(&dir, CHECK, None).unwrap(), None);
    assert_eq!(read(&dir).why, Some(Why::CheckChanged));
}

/// The rules: a check that passes before any round leaves the task where it is.
#[test]
fn a_check_that_passes_first() {
    let dir = task("first", 20);
    loop_file::stop(&dir, &Why::LimitUnknown).unwrap();
    let next = loop_file::end_check(&dir, CHECK, &said(0, "ok"), false, false).unwrap();
    assert_eq!(next, None, "Check Now starts and ends nothing");
    assert_eq!(read(&dir).last_line(), Some(("ok", None)));
    loop_file::go_on(&dir).unwrap();
    let next = loop_file::end_check(&dir, CHECK, &said(0, "ok"), false, true).unwrap();
    assert_eq!(next, Some(Next::Stop(Why::AlreadyPasses)));
    assert_eq!(stage(&dir), "in-progress");
}

/// Stop, a move out of In Progress, Turn Off and a task sent back, in the record.
#[test]
fn the_person_and_the_review() {
    let dir = task("person", 20);
    loop_file::begin(&dir, CHECK, None).unwrap();
    let autostart = |on| {
        Change::Field(
            "autostart".into(),
            glint_tasks::format::FieldValue::Bool(on),
        )
    };
    document::change(&dir, &autostart(false)).unwrap();
    let l = read(&dir);
    assert_eq!((l.state, l.why), (State::Stopped, Some(Why::Stopped)));
    // A round that ends after the stop is not written over it.
    let left = Left::default();
    assert_eq!(
        loop_file::end_round(&dir, CHECK, left, &said(0, "ok"), 3).unwrap(),
        None
    );
    document::change(&dir, &autostart(true)).unwrap();
    assert_eq!(loop_file::begin(&dir, CHECK, None).unwrap(), Some(2));

    // Only its builder is refused.
    let review = ["status".to_owned(), "review".to_owned()];
    let refused = document::command(&dir, &review, "Claude builder").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The loop's check decides when this is done."
    );

    document::change(&dir, &Change::Stage(Stage::Review)).unwrap();
    assert_eq!(read(&dir).why, Some(Why::Moved));
    // Sent back, by the reviewer or the person: a round, before the check.
    loop_file::say(&dir, " Keep the old name ").unwrap();
    let back = ["status".to_owned(), "in-progress".to_owned()];
    document::command(&dir, &back, "Codex reviewer").unwrap();
    let l = read(&dir);
    assert_eq!((l.state, l.check_first), (State::Running, false));
    assert_eq!(l.words.as_deref(), Some("Keep the old name"));
    assert_eq!(l.last_round(), Some(22));
    assert_eq!(round(&dir, 1, false, &said(0, "ok")), Some(Next::Passed));
    assert_eq!(read(&dir).words, None);

    let dir = task("off", 20);
    loop_file::turn_off(&dir).unwrap();
    assert!(!read(&dir).is_on());
    // An ordinary task now: its agent says when it is done, and Autostart starts no loop.
    document::change(&dir, &autostart(true)).unwrap();
    document::command(&dir, &review, "Claude builder").unwrap();
    assert_eq!(read(&dir).why, Some(Why::Off));
}

/// Times, colours and order do not count; a number of tests does.
#[test]
fn the_same_output() {
    let same = [
        (
            "PASS [   0.012s] app one\nFAIL [   1.500s] app two\n3 tests failed",
            "FAIL [  12.010s] app two\nPASS [   0.4s] app one\n\n3 tests failed\n",
        ),
        (
            "\u{1b}[31merror\u{1b}[0m: x\nfinished in 1m 23s",
            "error: x\nfinished in 58.2s",
        ),
        (
            "2026-12-26T10:00:01.123Z start\nat 9:05:33 done (5 ms)",
            "2026-12-27T23:10:59Z start\nat 21:05:01.5 done (17 ms)",
        ),
        ("took 3 seconds", "took 41 seconds"),
        ("ran 3.52s, 100ms wall", "ran 1h2m3s, 8.1ms wall"),
    ];
    for (a, b) in same {
        assert!(loop_check::the_same_output(a, b), "{a:?} and {b:?}");
    }
    let other = [
        ("3 tests failed", "2 tests failed"),
        ("error at src/a.rs:12:34", "error at src/a.rs:15:34"),
        ("coverage 81.5%", "coverage 82.0%"),
        ("one\none", "one"),
        ("3 more", "4 more"),
        ("v1.2.3", "v1.2.4"),
        ("3 minor issues", "5 minor issues"),
    ];
    for (a, b) in other {
        assert!(!loop_check::the_same_output(a, b), "{a:?} and {b:?}");
    }
    // Any text is compared without a panic, multi-byte ones too.
    for text in [
        "1µ",
        "12:3é",
        "2026-12-é6",
        "5 µs",
        "9:",
        "\u{1b}[",
        "1.é",
        "23:59:6é",
    ] {
        assert!(loop_check::the_same_output(text, text));
    }
}

/// How a check ends.
#[cfg(unix)]
#[test]
fn a_check_ends() {
    let dir = crate::common::temp("rounds-check");
    let env = BTreeMap::from([("CHECKED".to_owned(), Some("yes".to_owned()))]);
    let run = |line: &str, timeout: Duration, stopper: &Stopper| {
        loop_check::run_check(line, &dir, Path::new("/the/task"), &env, timeout, stopper)
    };
    let long = Duration::from_secs(60);
    let go = |line: &str| run(line, long, &Stopper::default());

    assert_eq!(
        go("echo $CHECKED; echo $GLINT_TASK >&2; echo end"),
        said(0, "yes\n/the/task\nend")
    );
    assert_eq!(go("echo '3 failed'; exit 101"), said(101, "3 failed"));
    // What is not there, and what is there and is no program (a folder).
    for command in ["no-such-program --all", "/"] {
        let CheckEnd::CannotRun(reason) = go(command) else {
            panic!("{command} cannot run");
        };
        let named = command.split(' ').next().expect("a program");
        assert!(reason.contains(named), "{reason}");
    }
    let nowhere = loop_check::run_check(
        "true",
        &dir.join("gone"),
        &dir,
        &env,
        long,
        &Stopper::default(),
    );
    assert!(matches!(nowhere, CheckEnd::CannotRun(_)), "{nowhere:?}");

    // Only the end of a long output is kept, as a terminal would show it.
    let CheckEnd::Ended { output, .. } = go(
        "i=0; while [ $i -lt 500 ]; do echo line $i; i=$((i+1)); done; printf '10%%\\r100%%\\n'",
    ) else {
        panic!("it ends");
    };
    assert_eq!(output.lines().count(), loop_check::OUTPUT_LINES);
    assert_eq!(output.lines().last(), Some("100%"));

    // Too long, and stopped: what it started ends with it.
    let alive = dir.join("alive");
    let line = format!(
        "echo started; (sleep 2; touch '{}') & sleep 30",
        alive.display()
    );
    let given = Duration::from_millis(300);
    assert_eq!(
        run(&line, given, &Stopper::default()),
        CheckEnd::TooLong {
            given,
            output: "started".into()
        }
    );
    let stopper = Stopper::default();
    let other = stopper.clone();
    let stopping = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        other.stop();
    });
    assert_eq!(run(&line, long, &stopper), CheckEnd::Stopped);
    stopping.join().unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert!(!alive.exists(), "a program the check started lives on");

    // A program left running does not hold the check's end.
    let started = std::time::Instant::now();
    assert_eq!(go("echo ok; sleep 20 & exit 0"), said(0, "ok"));
    assert!(started.elapsed() < Duration::from_secs(15));
}

/// Windows says the same for a missing command as for a failed one: the word is looked up.
#[test]
fn the_first_word_of_a_check() {
    let dir = crate::common::temp("rounds-word");
    std::fs::write(dir.join("tool.exe"), "").unwrap();
    std::fs::write(dir.join("check.cmd"), "").unwrap();
    let folders = [dir];
    let missing =
        |line: &str| loop_check::first_word_missing(line, &folders, &[".COM", ".exe", ".cmd"]);
    for there in [
        "tool --all",
        "tool.exe",
        "check&&echo",
        "\"tool\" x",
        "IF 1==1 echo",
        "%RUNNER% x",
        "",
    ] {
        assert_eq!(missing(there), None, "{there}");
    }
    assert_eq!(missing("nope --all").as_deref(), Some("nope"));
    assert_eq!(missing("\"my tool\" x").as_deref(), Some("my tool"));
}

/// The record is written and read again, with what a newer Glint added; an unknown shape is
/// reported and stays as it was.
#[test]
fn the_record() {
    let dir = task("record", 20);
    document::update(&dir, |v| {
        v["loop"]["newer"] = json!({"x": 1});
        Ok(())
    })
    .unwrap();
    assert_eq!(
        round(&dir, 2, false, &said(101, "build\n\n3 tests failed\n")),
        Some(Next::Round)
    );
    let value = document::read(&dir).unwrap();
    let l = read(&dir);
    assert_eq!(value["loop"]["newer"]["x"], 1);
    let log = &value["loop"]["log"][0];
    assert_eq!(
        (&log["n"], &log["chat"], &log["commits"], &log["exit"]),
        (&json!(1), &json!("c-1"), &json!(2), &json!(101))
    );
    assert_eq!(
        (&log["last"], &log["progress"]),
        (&json!("3 tests failed"), &json!(true))
    );
    assert_eq!(serde_json::to_value(&l).unwrap(), value["loop"]);
    assert_eq!(loop_file::last_output(&dir, &l), "build\n\n3 tests failed");

    // The last twenty outputs are kept, and none is listed among the task's files.
    for n in 0..22 {
        round(&dir, 1, false, &said(1, &format!("{n} left")));
        loop_file::go_on(&dir).unwrap();
    }
    assert!(!rounds::output_file(&dir, Some(3)).exists());
    assert!(rounds::output_file(&dir, Some(4)).exists());
    assert!(rounds::output_file(&dir, Some(23)).exists());

    for (broken, said) in [
        (json!({"check":"x","state":"sleeping"}), "sleeping"),
        (json!({"check":" ","state":"running"}), "empty"),
        (json!("x"), "x"),
    ] {
        document::update(&dir, |v| {
            v["loop"] = broken.clone();
            Ok(())
        })
        .unwrap();
        let reason = Loop::of(&document::read(&dir).unwrap())
            .unwrap()
            .unwrap_err();
        assert!(reason.to_string().contains(said), "{reason}");
        assert!(loop_file::start(&dir, CHECK, 5).is_err());
        loop_file::begin(&dir, CHECK, None).expect_err("it cannot be read");
        document::change(&dir, &Change::Stage(Stage::Review)).unwrap();
        document::change(&dir, &Change::Stage(Stage::InProgress)).unwrap();
        assert_eq!(document::read(&dir).unwrap()["loop"], broken);
    }
    assert!(Loop::of(&Value::Null).is_none());
}

/// A check that no round ended with is the latest
/// only until a round's; the loop comes back with its task from an earlier stage and after Turn
/// Off with its check first; a wait that Stop cut short is no work.
#[test]
fn what_the_record_says_later() {
    let dir = task("later", 20);
    assert!(read(&dir).latest_check().is_some());
    round(&dir, 1, false, &said(1, "8 tests failed"));
    assert!(read(&dir).latest_check().is_none(), "a round ran it since");
    assert_eq!(read(&dir).last_line(), Some(("8 tests failed", None)));

    document::change(&dir, &Change::Stage(Stage::Plan)).unwrap();
    assert_eq!(read(&dir).why, Some(Why::Moved));
    document::change(&dir, &Change::Stage(Stage::InProgress)).unwrap();
    let l = read(&dir);
    assert_eq!(
        (l.state, l.why.clone(), l.check_first),
        (State::Running, None, true)
    );

    loop_file::turn_off(&dir).unwrap();
    loop_file::start(&dir, CHECK, 20).unwrap();
    assert!(read(&dir).check_first, "it may pass by now");

    loop_file::begin(&dir, CHECK, None).unwrap();
    document::change(
        &dir,
        &Change::Field(
            "autostart".into(),
            glint_tasks::format::FieldValue::Bool(false),
        ),
    )
    .unwrap();
    loop_file::waited(&dir, Duration::from_secs(90)).unwrap();
    let l = read(&dir);
    assert_eq!(l.why, Some(Why::Stopped));
    assert_eq!(
        l.log.last().map(|r| (r.stopped, r.waited)),
        Some((true, 90))
    );
}

/// What a plain reader of the spec keeps of a loop: numbers and flags, no record.
#[derive(Debug, PartialEq)]
struct Model {
    stage: Stage,
    /// The command in the file, and the one the person gave.
    file: String,
    given: String,
    limit: u32,
    state: State,
    /// Why it stopped, by its kind.
    why: Option<&'static str>,
    /// Rounds that ended with a check since the count began, and those without progress in a
    /// row up to the last.
    used: u32,
    row: u32,
    /// The number of the last round that ended, and whether one goes on.
    last: u32,
    open: bool,
    first: bool,
    words: bool,
}

impl Model {
    fn stop(&mut self, why: &'static str) {
        if self.open {
            // A stopped round keeps its number and is not counted.
            self.open = false;
            self.last += 1;
        }
        (self.state, self.why) = (State::Stopped, Some(why));
    }

    fn count_anew(&mut self) {
        (self.used, self.row) = (0, 0);
    }

    fn go_on(&mut self) {
        match self.why {
            Some("rounds-used" | "no-progress") => self.count_anew(),
            Some("cannot-run" | "check-changed" | "already-passes" | "off" | "moved") => {
                self.first = true;
            }
            _ => {}
        }
        (self.state, self.why) = (State::Running, None);
    }

    /// Whether a step of the loop may write: it runs, with the person's command.
    fn goes(&mut self) -> bool {
        if self.state != State::Running {
            return false;
        }
        if self.file != self.given {
            self.stop("check-changed");
            return false;
        }
        true
    }

    fn move_to(&mut self, to: Stage) {
        let from = std::mem::replace(&mut self.stage, to);
        if self.why == Some("off") || from == to {
            return;
        }
        if to != Stage::InProgress {
            let left = from == Stage::InProgress || matches!(to, Stage::Review | Stage::Done);
            if left && self.state != State::Passed {
                self.stop("moved");
            }
        } else if self.state == State::Passed
            || (from == Stage::Review && self.why == Some("moved"))
        {
            self.count_anew();
            (self.state, self.why, self.first) = (State::Running, None, false);
        } else if self.why == Some("moved") {
            self.go_on();
        }
    }
}

fn kind(why: &Why) -> String {
    serde_json::to_value(why).unwrap()["kind"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A loop that passed goes on with a round from wherever its task comes back, not only from
/// the review.
#[test]
fn a_passed_loop_comes_back_from_anywhere() {
    for from in [Stage::Review, Stage::Done, Stage::Plan] {
        let dir = task(&format!("back-{}", from.as_str()), 20);
        loop_file::begin(&dir, CHECK, None).unwrap();
        let left = Left {
            commits: 1,
            dirty: false,
        };
        loop_file::end_round(&dir, CHECK, left, &said(0, "all passed"), 3).unwrap();
        let the_loop = || Loop::of(&document::read(&dir).unwrap()).unwrap().unwrap();
        assert_eq!(the_loop().state, State::Passed);
        document::change(&dir, &Change::Stage(from)).unwrap();
        assert_eq!(the_loop().state, State::Passed);
        document::change(&dir, &Change::Stage(Stage::InProgress)).unwrap();
        let l = the_loop();
        assert_eq!(
            (l.state, l.check_first),
            (State::Running, false),
            "{from:?}"
        );
    }
}

/// The person, the agents, the review and the disk in any order: after every step the record
/// says what the model does.
#[test]
fn random_steps_keep_the_loop_s_rules() {
    use glint_platform::seeds;
    const STUCK: u32 = 3;
    let mut run = 0;
    seeds::run(
        "glint-tasks",
        "random_steps_keep_the_loop_s_rules",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            run += 1;
            let limit = u32::try_from(rng.below(5)).unwrap();
            let dir = task(&format!("random-{run}"), limit);
            let mut m = Model {
                stage: Stage::InProgress,
                file: CHECK.into(),
                given: CHECK.into(),
                limit,
                state: State::Running,
                why: None,
                used: 0,
                row: 0,
                last: 0,
                open: false,
                first: false,
                words: false,
            };
            let mut said_before = "9 tests failed".to_owned();
            let autostart = |on| {
                Change::Field(
                    "autostart".into(),
                    glint_tasks::format::FieldValue::Bool(on),
                )
            };
            let mut steps = Vec::new();
            for step in 0..60 {
                let what = rng.weighted(&[30, 30, 5, 10, 3, 4, 8, 4, 3, 3, 4]);
                steps.push(what);
                match what {
                    0 => {
                        let began = loop_file::begin(&dir, &m.given, None).unwrap();
                        // One that was cut off is begun anew under its number.
                        let goes = m.goes();
                        m.open |= goes;
                        assert_eq!(began, goes.then_some(m.last + 1), "{steps:?}");
                    }
                    1 => {
                        let commits = u32::try_from(rng.below(2)).unwrap();
                        let passes = rng.chance(20);
                        let dirty = rng.chance(20);
                        let text = if rng.chance(30) {
                            said_before.clone()
                        } else {
                            format!("{step} left")
                        };
                        let left = Left { commits, dirty };
                        let end = said(i32::from(!passes), &text);
                        let next = loop_file::end_round(&dir, &m.given, left, &end, STUCK).unwrap();
                        let counts = m.goes() && m.open;
                        assert_eq!(next.is_some(), counts, "{steps:?}");
                        if counts {
                            (m.open, m.words) = (false, false);
                            m.last += 1;
                            m.used += 1;
                            let progress = commits > 0 && text != said_before;
                            m.row = if progress { 0 } else { m.row + 1 };
                            said_before = text;
                            if passes && !dirty {
                                m.state = State::Passed;
                                m.stage = Stage::Review;
                            } else if m.row >= STUCK {
                                m.stop("no-progress");
                            } else if m.limit > 0 && m.used >= m.limit {
                                m.stop("rounds-used");
                            }
                        }
                    }
                    2 => {
                        document::change(&dir, &autostart(false)).unwrap();
                        if m.state == State::Running {
                            m.stop("stopped");
                        }
                    }
                    3 => {
                        document::change(&dir, &autostart(true)).unwrap();
                        if m.state == State::Stopped && m.why != Some("off") {
                            // The person has seen the command the card shows.
                            m.given.clone_from(&m.file);
                            m.go_on();
                        }
                    }
                    4 => {
                        loop_file::turn_off(&dir).unwrap();
                        if m.why != Some("off") {
                            m.stop("off");
                        }
                    }
                    5 => {
                        let words = ["blocked".to_owned(), "The key is missing".to_owned()];
                        let took = document::command(&dir, &words, "claude builder").is_ok();
                        let runs = m.state == State::Running && m.stage == Stage::InProgress;
                        assert_eq!(took, runs, "{steps:?}");
                        if runs {
                            m.stop("blocked");
                        }
                    }
                    6 => {
                        let to = *rng
                            .pick(&[
                                Stage::Plan,
                                Stage::InProgress,
                                Stage::InProgress,
                                Stage::Review,
                                Stage::Done,
                            ])
                            .unwrap();
                        document::change(&dir, &Change::Stage(to)).unwrap();
                        m.move_to(to);
                    }
                    7 => {
                        loop_file::say(&dir, "Name it better").unwrap();
                        m.words = true;
                    }
                    8 => {
                        m.file = format!("check-{step}");
                        document::update(&dir, |v| {
                            v["loop"]["check"] = json!(m.file);
                            Ok(())
                        })
                        .unwrap();
                    }
                    9 => {
                        // Check Now writes what it saw and changes nothing.
                        let end = said(0, &format!("{step} by hand"));
                        loop_file::end_check(&dir, &m.file, &end, false, false).unwrap();
                        said_before = format!("{step} by hand");
                    }
                    _ => {
                        m.limit = u32::try_from(rng.below(5)).unwrap();
                        let check = if rng.chance(50) {
                            m.file.clone()
                        } else {
                            format!("typed-{step}")
                        };
                        // The panel offers it only for a loop that stands.
                        if m.state == State::Stopped {
                            loop_file::start(&dir, &check, m.limit).unwrap();
                            m.go_on();
                            m.count_anew();
                            m.first |= check != m.file;
                            m.file.clone_from(&check);
                            m.given = check;
                        } else {
                            loop_file::set_rounds(&dir, m.limit).unwrap();
                        }
                    }
                }
                let l = read(&dir);
                let seen = Model {
                    stage: Stage::parse(&stage(&dir)).unwrap(),
                    file: l.check.clone(),
                    given: m.given.clone(),
                    limit: l.rounds,
                    state: l.state,
                    why: m
                        .why
                        .filter(|why| l.why.as_ref().map(kind).as_deref() == Some(why)),
                    used: l.used(),
                    row: l.without_progress(),
                    last: l.next_round() - 1,
                    open: l.open().is_some(),
                    first: l.check_first,
                    words: l.words.is_some(),
                };
                assert_eq!(seen, m, "after {steps:?}: {l:?}");
                assert_eq!(l.why.is_some(), m.why.is_some(), "after {steps:?}: {l:?}");
                let mut numbers: Vec<u32> = l.log.iter().map(|r| r.n).collect();
                let all = numbers.clone();
                numbers.sort_unstable();
                numbers.dedup();
                assert_eq!(numbers, all, "each number once and in order: {steps:?}");
            }
        },
    );
}

/// The time is the rounds' and their checks', without pauses and waits.
#[test]
fn the_time_worked() {
    let mut l = Loop::new(CHECK, 0);
    let round = |n, started: &str, ended: Option<&str>, waited| Round {
        n,
        chat: None,
        started: format!("2026-12-26T{started}:00+00:00"),
        ended: ended.map(|t| format!("2026-12-26T{t}:00+00:00")),
        commits: 0,
        exit: None,
        last: String::new(),
        progress: false,
        stopped: false,
        late: None,
        dirty: false,
        waited,
    };
    l.log = vec![
        round(1, "10:00", Some("11:00"), 1200),
        round(2, "13:00", None, 0),
    ];
    let now = "2026-12-26T13:30:00+00:00".parse().unwrap();
    assert_eq!(l.worked(now), Duration::from_secs(70 * 60));
}
