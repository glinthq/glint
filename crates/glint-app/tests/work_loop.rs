//! A task that works in rounds until its check passes, in a project window.
//!
//! The agents are the stand-ins of `work_runner`, one script a chat. The check is a script
//! beside the project that says and answers what the test wrote for its n-th run, so nothing
//! of it lies in the worktree. The executor's clock is the tests' own: the waits of a minute
//! and of an hour pass at once.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{Activity, AgentView};
use glint_app::os_notifications::posted_task_notifications;
use glint_app::workspace::Workspace;
use glint_tabs::items::tools::AgentItem;
use glint_tasks::rounds::{Loop, State, Why};
use glint_tasks::{Change, Stage};
use glint_work::host::work_asks::*;
use glint_work::host::work_loop;
use glint_work_ui::{LoopNote, RunNote, Turn, WorkEvent};
use gpui_kit::{AppContext as _, Entity, TestAppContext};

use super::work_runner::{
    Fakes, emit, forget_window, git, project, settings, setup, stage, until, window,
};

const TASK: &str = "070-x";

/// A project with the JSON task 070 in progress, its stand-in agents and its check.
struct World {
    root: PathBuf,
    dir: PathBuf,
    fakes: Fakes,
    check: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let root = project(name);
        glint_base::persistence::trust_folder(&root).expect("trusted");
        let dir = add_task(&root, 70, TASK);
        let check = root.with_extension("check");
        std::fs::remove_dir_all(&check).ok();
        std::fs::create_dir_all(&check).expect("the check's folder");
        std::fs::write(
            check.join("check.sh"),
            r#"d=$(dirname "$0")
n=$(cat "$d/count" 2>/dev/null || echo 0)
n=$((n+1))
echo $n > "$d/count"
pwd > "$d/where"
echo $$ > "$d/pid"
if [ -e "$d/hold-$n" ]; then
  while [ ! -e "$d/go-$n" ]; do sleep 0.02; done
fi
cat "$d/say-$n" 2>/dev/null
[ -e "$d/pass-$n" ] && exit 0
exit 1
"#,
        )
        .expect("the check");
        let fakes = Fakes::new(&root);
        World {
            root,
            dir,
            fakes,
            check,
        }
    }

    fn command(&self) -> String {
        format!("sh '{}'", self.check.join("check.sh").display())
    }

    /// What the `n`-th run of the check prints, and whether it passes.
    fn run(&self, n: usize, says: &str, passes: bool) -> &World {
        std::fs::write(self.check.join(format!("say-{n}")), format!("{says}\n")).expect("say");
        if passes {
            std::fs::write(self.check.join(format!("pass-{n}")), "").expect("pass");
        }
        self
    }

    /// The `n`-th run waits for [`World::let_check_go`].
    fn hold_check(&self, n: usize) -> &World {
        std::fs::write(self.check.join(format!("hold-{n}")), "").expect("hold");
        self
    }

    fn let_check_go(&self, n: usize) {
        std::fs::write(self.check.join(format!("go-{n}")), "").expect("go");
    }

    fn checks(&self) -> usize {
        std::fs::read_to_string(self.check.join("count"))
            .ok()
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(0)
    }

    fn doc(&self) -> serde_json::Value {
        glint_tasks::json::read(&self.dir).expect("task.json")
    }

    fn the_loop(&self) -> Loop {
        Loop::of(&self.doc()).expect("a loop").expect("readable")
    }

    fn state(&self) -> (State, Option<Why>) {
        let l = self.the_loop();
        (l.state, l.why)
    }

    /// How many of the task's agents were sent their first message.
    fn agents(&self) -> usize {
        (1..20).take_while(|n| prompted(&self.fakes, *n)).count()
    }

    fn start(&self, cx: &mut TestAppContext, ws: &Entity<Workspace>, rounds: u32) {
        emit(cx, ws, WorkEvent::StartLoop(70, self.command(), rounds));
    }
}

fn add_task(root: &Path, number: u32, name: &str) -> PathBuf {
    let dir = root.join("tasks").join(name);
    std::fs::create_dir_all(&dir).expect("the task's folder");
    // Off, so nothing takes it before its loop is started.
    let front = "---\nstage: in-progress\nautostart: false\n---\n# X";
    glint_tasks::json::create(&dir, number, front, None).expect("the task");
    dir
}

fn prompted(fakes: &Fakes, n: usize) -> bool {
    fakes.received(TASK, n).contains("\"role\":\"user\"")
}

fn say(text: &str) -> Step {
    Step::Say(format!(
        r#"{{"type":"assistant","message":{{"id":"m","content":[{{"type":"text","text":"{text}"}}]}}}}"#
    ))
}

fn done() -> Step {
    Step::Say(
        r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"total_cost_usd":0.01}"#
            .into(),
    )
}

/// A chat's start, up to its first message.
fn opening(n: usize) -> Vec<Step> {
    vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(&format!("{TASK}-{n}")),
        Step::Read,
    ]
}

/// A commit that changes something, whatever was committed before.
fn commit(n: usize) -> String {
    format!(
        "echo {n} > work-{n}.txt && git add -A && git -c user.name=T -c user.email=t@example.invalid commit -q -m 'round {n}'"
    )
}

fn note(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<LoopNote> {
    cx.update(|cx| ws.read(cx).work_snapshot().loops.get(&70).cloned())
}

fn turn(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Option<Turn> {
    cx.update(|cx| {
        let snapshot = ws.read(cx).work_snapshot();
        Some(Turn::of(snapshot.task(70)?, &[], snapshot))
    })
}

fn tabs(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Vec<Entity<AgentItem>> {
    cx.update(|cx| ws.read(cx).items_of::<AgentItem>(cx))
}

fn chat(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> Entity<AgentView> {
    cx.update(|cx| ws.read(cx).runner_chats(70).expect("the round's chat").0)
}

fn posted(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        posted_task_notifications(cx)
            .into_iter()
            .map(|(_, title)| title)
            .collect()
    })
}

/// Lets what is on its way settle: some reads of the tasks and passes of the runner.
fn settle(cx: &mut TestAppContext, ws: &Entity<Workspace>) {
    let from = cx.update(|cx| ws.read(cx).work_reads());
    until(cx, "a few more reads", |cx| {
        cx.update(|cx| ws.read(cx).work_reads()) >= from + 3
    });
}

/// A check that fails twice, then passes: three chats in one worktree, each given the last output
/// and none the earlier chat. The task is in Review and nothing is merged.
#[gpui_kit::test]
fn rounds_until_it_passes(cx: &mut TestAppContext) {
    let w = World::new("loop-passes");
    w.run(1, "3 tests failed", false)
        .run(2, "2 tests failed", false)
        .run(3, "1 test failed", false)
        .run(4, "all passed", true);
    for n in 1..=3 {
        w.fakes.chat(TASK, n, false, Some(commit(n)));
    }
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the task in Review", |cx| {
        stage(cx, &ws, 70) == Some(Stage::Review)
    });
    let l = w.the_loop();
    assert_eq!(l.state, State::Passed);
    assert_eq!(l.log.iter().map(|r| r.n).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(l.log.iter().all(|r| r.commits == 1), "{:?}", l.log);
    assert_eq!(l.log[1].last, "1 test failed");
    let chats: Vec<_> = l.log.iter().map(|r| r.chat.clone()).collect();
    assert!(chats[0] != chats[1] && chats[1] != chats[2], "{chats:?}");
    // Each was given what the check printed last, and nothing of the chat before it.
    for (n, output, before) in [
        (1, "3 tests failed", "nothing"),
        (2, "2 tests failed", "3 tests failed"),
        (3, "1 test failed", "2 tests failed"),
    ] {
        let sent = w.fakes.received(TASK, n);
        assert!(sent.contains(output), "{n}: {sent}");
        assert!(!sent.contains(before), "{n}: {sent}");
        assert!(sent.contains(&format!("round {n}")), "{n}: {sent}");
        assert!(sent.contains("check.sh"), "{n}: {sent}");
    }
    // One worktree, the check's too.
    let tree = w.root.join(".glint/worktrees").join(TASK);
    let ran = std::fs::read_to_string(w.check.join("where")).expect("where");
    assert_eq!(
        Path::new(ran.trim()).canonicalize().expect("there"),
        tree.canonicalize().expect("the worktree")
    );
    assert_eq!(
        git(&tree, &["rev-list", "--count", "main..HEAD"]).trim(),
        "3"
    );
    settle(cx, &ws);
    assert_eq!(stage(cx, &ws, 70), Some(Stage::Review), "nothing merges it");
    assert_eq!(git(&w.root, &["rev-list", "--count", "main"]).trim(), "1");
    assert_eq!(w.agents(), 3);
}

/// A check that passes at once starts no agent, and the task stays; one that cannot run stops the
/// loop and starts none.
#[gpui_kit::test]
fn the_check_comes_first(cx: &mut TestAppContext) {
    let w = World::new("loop-first");
    w.run(1, "all passed", true);
    w.fakes.chat(TASK, 1, false, None);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the loop stopped", |_| {
        w.state() == (State::Stopped, Some(Why::AlreadyPasses))
    });
    settle(cx, &ws);
    assert_eq!(stage(cx, &ws, 70), Some(Stage::InProgress));
    assert_eq!((w.agents(), w.checks()), (0, 1));
    let missing = "glint-no-such-command --all".to_owned();
    emit(cx, &ws, WorkEvent::StartLoop(70, missing, 20));
    until(cx, "the check that cannot run", |_| {
        matches!(w.state(), (State::Stopped, Some(Why::CannotRun { .. })))
    });
    settle(cx, &ws);
    assert_eq!(w.agents(), 0);
    assert!(w.the_loop().log.is_empty(), "it is no round");
}

/// An agent that says it is done while the check fails gets another round, and its
/// `task status review` is refused.
#[gpui_kit::test]
fn the_agent_does_not_decide(cx: &mut TestAppContext) {
    let w = World::new("loop-decides");
    w.run(1, "3 failed", false).run(2, "2 failed", false);
    let mut steps = opening(1);
    steps.push(Step::Wait("go".into()));
    steps.push(Step::Shell(commit(1)));
    steps.extend([say("Everything is done."), done(), Step::Read]);
    w.fakes.script(TASK, 1, &steps);
    w.fakes.chat(TASK, 2, true, None);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the first round", |_| prompted(&w.fakes, 1));
    let refused = glint_tasks::json::command(
        &w.dir,
        &["status".into(), "review".into()],
        "claude builder",
    )
    .expect_err("refused");
    assert_eq!(
        refused.to_string(),
        "The loop's check decides when this is done."
    );
    w.fakes.go(TASK, 1);
    until(cx, "the second round", |_| prompted(&w.fakes, 2));
    assert_eq!(stage(cx, &ws, 70), Some(Stage::InProgress));
}

/// Uncommitted work is asked for once in the same chat, and a pass over it does not end the loop.
#[gpui_kit::test]
fn uncommitted_work_is_not_done(cx: &mut TestAppContext) {
    let w = World::new("loop-dirty");
    w.run(1, "3 failed", false).run(2, "all passed", true);
    let mut steps = opening(1);
    steps.push(Step::Shell("echo half > half.txt".into()));
    steps.extend([say("Done."), done()]);
    // The one ask to commit, which it does not follow.
    steps.push(Step::Read);
    steps.extend([say("No."), done(), Step::Read]);
    w.fakes.script(TASK, 1, &steps);
    w.fakes.chat(TASK, 2, true, None);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the second round", |_| prompted(&w.fakes, 2));
    let sent = w.fakes.received(TASK, 1);
    assert_eq!(sent.matches(work_loop::COMMIT_ASK).count(), 1, "{sent}");
    let l = w.the_loop();
    assert_eq!(l.log[0].exit, Some(0));
    assert!(l.log[0].dirty);
    assert_eq!(l.state, State::Running);
    assert_eq!(stage(cx, &ws, 70), Some(Stage::InProgress));
    let next = w.fakes.received(TASK, 2);
    assert!(next.contains("work was left uncommitted"), "{next}");
}

/// Stop during a turn and during a check ends both and starts no round; Continue goes on with the
/// next number.
#[gpui_kit::test]
fn stop_and_continue(cx: &mut TestAppContext) {
    let w = World::new("loop-stop");
    w.run(1, "3 failed", false).run(2, "2 failed", false);
    w.hold_check(2);
    // Its turn ends only when it is told to.
    let mut steps = opening(1);
    steps.extend([Step::Read, done(), Step::Read]);
    w.fakes.script(TASK, 1, &steps);
    w.fakes.chat(TASK, 2, false, Some(commit(2)));
    w.fakes.chat(TASK, 3, true, None);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the first round", |cx| {
        prompted(&w.fakes, 1) && note(cx, &ws) == Some(LoopNote::Working)
    });
    let first = chat(cx, &ws);
    emit(cx, &ws, WorkEvent::StopTask(70));
    until(cx, "the loop stopped", |_| {
        w.state() == (State::Stopped, Some(Why::Stopped))
    });
    until(cx, "its turn's end", |cx| {
        cx.update(|cx| !first.read(cx).is_working())
    });
    let sent = w.fakes.received(TASK, 1);
    assert!(sent.contains("interrupt"), "{sent}");
    settle(cx, &ws);
    assert_eq!(w.agents(), 1);
    assert!(w.the_loop().log[0].stopped);
    assert!(
        matches!(turn(cx, &ws), Some(Turn::Loop(l)) if l.note == LoopNote::Stopped),
        "{:?}",
        turn(cx, &ws)
    );

    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the second round's check", |_| w.checks() == 2);
    assert_eq!(w.the_loop().round(), 2, "the next number");
    until(cx, "the card says so", |cx| {
        note(cx, &ws) == Some(LoopNote::Checking)
    });
    let pid = std::fs::read_to_string(w.check.join("pid")).expect("the check's process");
    emit(cx, &ws, WorkEvent::StopTask(70));
    until(cx, "the loop stopped again", |_| {
        w.state() == (State::Stopped, Some(Why::Stopped))
    });
    until(cx, "the check ended", |_| {
        use glint_platform::process::Spawn as _;
        !glint_platform::command("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status_alone()
            .expect("kill runs")
            .success()
    });
    settle(cx, &ws);
    assert_eq!((w.agents(), w.checks()), (2, 2));
    assert_eq!(w.the_loop().used(), 0, "a stopped round is not counted");

    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the third round", |_| prompted(&w.fakes, 3));
    assert_eq!(w.the_loop().round(), 3);
}

/// After a restart nothing starts until Continue, though Autostart is on; another window of the
/// same Glint goes on with it.
#[gpui_kit::test]
fn a_restart_pauses(cx: &mut TestAppContext) {
    let w = World::new("loop-restart");
    w.run(1, "3 failed", false);
    w.fakes.chat(TASK, 1, true, None);
    // As the run of Glint before left it: round 1 was under way.
    glint_tasks::loop_file::start(&w.dir, &w.command(), 20).expect("the loop");
    glint_tasks::loop_file::begin(&w.dir, &w.command(), None).expect("its round");
    setup(cx, &settings(&w.fakes, ""));
    let (first, ws) = window(cx, &w.root);
    until(cx, "the loop paused", |cx| {
        note(cx, &ws) == Some(LoopNote::Paused)
    });
    settle(cx, &ws);
    assert_eq!((w.agents(), w.checks()), (0, 0));
    assert_eq!(w.doc()["autostart"], true);

    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the round", |_| prompted(&w.fakes, 1));
    let l = w.the_loop();
    assert_eq!(
        (l.log.len(), l.round()),
        (1, 1),
        "the cut round is begun anew"
    );

    // The first window goes, with its agent; the second has the same Glint's loop.
    w.fakes.chat(TASK, 2, true, None);
    let (_second, other) = window(cx, &w.root);
    settle(cx, &other);
    assert_eq!(w.agents(), 1, "one window works on it at a time");
    cx.update_window(first, |_, window, _| window.remove_window())
        .expect("the first window");
    forget_window(&ws);
    drop(ws);
    until(cx, "the round in the other window", |_| {
        prompted(&w.fakes, 2)
    });
    assert_eq!(w.the_loop().round(), 1);
}

/// Claude Code's words when the plan's limit is spent, resetting at `resets` (Unix time).
fn limit(resets: Option<u64>) -> Vec<Step> {
    let window = resets.map_or(String::new(), |at| {
        format!(r#","resetsAt":{at},"rateLimitType":"five_hour""#)
    });
    let words = resets.map_or("You are out of usage".to_owned(), |at| {
        format!("Claude AI usage limit reached|{at}")
    });
    vec![
        Step::Say(format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected"{window}}}}}"#
        )),
        Step::Say(format!(
            r#"{{"type":"assistant","error":"rate_limit","message":{{"id":"x","content":[{{"type":"text","text":"{words}"}}]}}}}"#
        )),
        Step::Say(format!(
            r#"{{"type":"result","subtype":"success","is_error":true,"result":"{words}"}}"#
        )),
    ]
}

/// A limit with no profile left goes on at the reset in the same round; an unknown reset stops the
/// loop.
#[gpui_kit::test]
fn a_limit_waits(cx: &mut TestAppContext) {
    let w = World::new("loop-limit");
    w.run(1, "3 failed", false).run(2, "2 failed", false);
    let resets = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("now")
        .as_secs()
        + 20;
    let mut steps = opening(1);
    steps.extend(limit(Some(resets)));
    steps.push(Step::Read);
    steps.push(Step::Shell(commit(1)));
    steps.extend([say("Done."), done(), Step::Read]);
    w.fakes.script(TASK, 1, &steps);
    let mut steps = opening(2);
    steps.extend(limit(None));
    steps.push(Step::Read);
    w.fakes.script(TASK, 2, &steps);
    // The limits' card is off: the loop waits all the same.
    setup(
        cx,
        &settings(&w.fakes, r#", "glint.agent.usageLimits": "off""#),
    );
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the wait", |cx| {
        matches!(note(cx, &ws), Some(LoopNote::ResetsAt(_)))
    });
    assert_eq!(w.agents(), 1);
    assert_eq!(w.the_loop().round(), 1);
    // The tests' clock runs on by itself while they wait.
    until(cx, "the loop stopped at the second limit", |_| {
        w.state() == (State::Stopped, Some(Why::LimitUnknown))
    });
    let l = w.the_loop();
    assert_eq!(l.log[0].commits, 1, "the same round went on");
    assert_eq!(l.round(), 2);
}

/// A failed turn is tried after 1, 5 and 15 minutes, uses no round, and then stops the loop.
#[gpui_kit::test]
fn a_failed_turn_is_tried_again(cx: &mut TestAppContext) {
    let w = World::new("loop-fails");
    w.run(1, "3 failed", false);
    let failed = || {
        Step::Say(
            r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: 529 overloaded"}"#
                .into(),
        )
    };
    let mut steps = opening(1);
    steps.push(failed());
    for _ in 0..3 {
        steps.extend([Step::Read, failed()]);
    }
    steps.push(Step::Read);
    w.fakes.script(TASK, 1, &steps);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    for minutes in [1, 5, 15] {
        until(cx, "the wait for another try", |cx| {
            let Some(LoopNote::TriesAgainAt(at, why)) = note(cx, &ws) else {
                return false;
            };
            let wait = at.duration_since(SystemTime::now()).unwrap_or_default();
            // A little of it has passed.
            wait > Duration::from_secs(minutes * 60 - 30)
                && wait <= Duration::from_secs(minutes * 60)
                && why.contains("529")
        });
        assert_eq!(w.the_loop().used(), 0);
        cx.executor()
            .advance_clock(Duration::from_secs(minutes * 60));
    }
    until(
        cx,
        "the loop stopped",
        |_| matches!(w.state(), (State::Stopped, Some(Why::Failed { words })) if words.contains("529")),
    );
    let l = w.the_loop();
    assert_eq!((l.log.len(), l.used()), (1, 0));
    assert!(l.log[0].waited >= 21 * 60, "{:?}", l.log);
    assert_eq!((w.agents(), w.checks()), (1, 1));
}

/// `task blocked` stops the loop with its words; a check changed in the file stops it too.
#[gpui_kit::test]
fn it_stops_and_says_why(cx: &mut TestAppContext) {
    let w = World::new("loop-blocked");
    w.run(1, "3 failed", false).run(2, "2 failed", false);
    w.fakes.chat(TASK, 1, true, None);
    w.fakes.chat(TASK, 2, true, Some(commit(2)));
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the first round", |_| prompted(&w.fakes, 1));
    glint_tasks::json::command(
        &w.dir,
        &["blocked".into(), "The key is missing".into()],
        "claude builder",
    )
    .expect("blocked");
    until(cx, "the notification", |cx| {
        posted(cx) == ["The loop stopped: The key is missing"]
    });
    w.fakes.go(TASK, 1);
    settle(cx, &ws);
    assert_eq!((w.agents(), w.checks()), (1, 1));

    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the second round", |_| prompted(&w.fakes, 2));
    glint_tasks::json::update(&w.dir, |v| {
        v["loop"]["check"] = "true".into();
        Ok(())
    })
    .expect("the file");
    w.fakes.go(TASK, 2);
    until(cx, "the changed check", |_| {
        w.state() == (State::Stopped, Some(Why::CheckChanged))
    });
    settle(cx, &ws);
    assert_eq!(stage(cx, &ws, 70), Some(Stage::InProgress));
    assert_eq!(w.agents(), 2);
}

/// A task sent back by the reviewer, and by the person, gets a round with the findings or the words
/// before the check runs again; the reviewer's prompt names the check.
#[gpui_kit::test]
fn sent_back_goes_on(cx: &mut TestAppContext) {
    let w = World::new("loop-review");
    w.run(1, "1 failed", false);
    for n in 2..=4 {
        w.run(n, "all passed", true);
    }
    // The chats of the worktree in the order they come: round, reviewer, round, reviewer,
    // round.
    w.fakes.chat(TASK, 1, false, Some(commit(1)));
    w.fakes.chat(TASK, 2, true, None);
    w.fakes.chat(TASK, 3, true, Some(commit(3)));
    w.fakes.chat(TASK, 4, true, None);
    w.fakes.chat(TASK, 5, true, None);
    setup(cx, &settings(&w.fakes, r#", "glint.work.reviewer": true"#));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the reviewer", |_| prompted(&w.fakes, 2));
    let review = w.fakes.received(TASK, 2);
    assert!(review.contains("in a loop until"), "{review}");
    assert!(review.contains("check.sh"), "{review}");
    assert_eq!(posted(cx), ["The check passed after 1 round"]);
    let reviewer = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        glint_tasks::json::command(&w.dir, &args, "claude reviewer").expect("the reviewer's word");
    };
    reviewer(&["finding", "open", "A test was weakened"]);
    reviewer(&["status", "in-progress"]);
    w.fakes.go(TASK, 2);
    until(cx, "the round after the review", |_| prompted(&w.fakes, 3));
    assert_eq!(
        w.checks(),
        2,
        "the check passed before: the round comes first"
    );
    let sent = w.fakes.received(TASK, 3);
    assert!(sent.contains("A test was weakened"), "{sent}");
    glint_tasks::json::command(
        &w.dir,
        &[
            "finding".into(),
            "fixed".into(),
            "A test was weakened".into(),
        ],
        "claude builder",
    )
    .expect("fixed");
    w.fakes.go(TASK, 3);
    until(cx, "the second reviewer", |_| prompted(&w.fakes, 4));
    assert_eq!(w.checks(), 3);
    // The person reads on their own; the reviewer has nothing to say.
    w.fakes.go(TASK, 4);
    settle(cx, &ws);

    emit(
        cx,
        &ws,
        WorkEvent::SendBack(70, "Name the flag better".into()),
    );
    until(cx, "the person's round", |_| prompted(&w.fakes, 5));
    assert_eq!(w.checks(), 3);
    let sent = w.fakes.received(TASK, 5);
    assert!(sent.contains("Name the flag better"), "{sent}");
    assert!(!sent.contains("A test was weakened"), "{sent}");
    assert_eq!(w.the_loop().round(), 3);
}

/// With `maxAgents` 1 a second task waits until the loop ends or stops; a stopped loop holds no
/// slot.
#[gpui_kit::test]
fn it_holds_one_slot(cx: &mut TestAppContext) {
    let w = World::new("loop-slot");
    w.run(1, "3 failed", false).run(2, "2 failed", false);
    w.hold_check(2);
    w.fakes.chat(TASK, 1, false, Some(commit(1)));
    setup(cx, &settings(&w.fakes, r#", "glint.work.maxAgents": 1"#));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the check, with no chat at work", |_| w.checks() == 2);
    let other = add_task(&w.root, 71, "071-y");
    w.fakes.chat("071-y", 1, true, None);
    glint_tasks::json::change(
        &other,
        &Change::Field(
            "autostart".into(),
            glint_tasks::format::FieldValue::Bool(true),
        ),
    )
    .expect("it may start");
    until(cx, "the second task waits", |cx| {
        cx.update(|cx| {
            matches!(
                ws.read(cx).work_snapshot().runs.get(&71),
                Some(RunNote::Queued(_))
            )
        })
    });
    settle(cx, &ws);
    assert_eq!(cx.update(|cx| ws.read(cx).agents_working()), (1, 1));
    emit(cx, &ws, WorkEvent::StopTask(70));
    until(cx, "the second task's agent", |_| {
        w.fakes.received("071-y", 1).contains("\"role\":\"user\"")
    });
}

/// A finished round's tab closes when the next begins, not when it is in front or the person wrote
/// in it; its chat opens from the round's row.
#[gpui_kit::test]
fn old_rounds_close(cx: &mut TestAppContext) {
    let w = World::new("loop-tabs");
    for n in 1..=5 {
        w.run(n, &format!("{} failed", 9 - n), false);
    }
    w.fakes.chat(TASK, 1, false, Some(commit(1)));
    w.fakes.chat(TASK, 2, true, Some(commit(2)));
    // The person writes in the third, which is part of the round.
    let mut steps = opening(3);
    steps.push(Step::Wait("go".into()));
    steps.push(Step::Shell(commit(3)));
    steps.extend([say("Done."), done(), Step::Read, say("Yes."), done()]);
    steps.push(Step::Read);
    w.fakes.script(TASK, 3, &steps);
    w.fakes.chat(TASK, 4, true, None);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the second round", |_| prompted(&w.fakes, 2));
    let open = |cx: &mut TestAppContext| -> Vec<Option<String>> {
        tabs(cx, &ws)
            .iter()
            .map(|tab| {
                cx.update(|cx| {
                    let view = tab.read(cx).tool().clone();
                    view.read(cx).session().session_id().map(str::to_owned)
                })
            })
            .collect()
    };
    until(cx, "only the second round's tab", |cx| {
        open(cx) == [Some(format!("{TASK}-2"))]
    });
    // The person brings the second to the front: it stays.
    let second = tabs(cx, &ws)[0].entity_id();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            for (_, pane) in ws.all_panes() {
                pane.update(cx, |pane, cx| {
                    if let Some(ix) = pane.index_of(second) {
                        pane.activate(ix, cx);
                    }
                });
            }
        });
    });
    w.fakes.go(TASK, 2);
    until(cx, "the third round", |_| prompted(&w.fakes, 3));
    until(cx, "both tabs", |cx| {
        open(cx).contains(&Some(format!("{TASK}-3")))
    });
    assert!(open(cx).contains(&Some(format!("{TASK}-2"))));

    let third = chat(cx, &ws);
    cx.update(|cx| third.update(cx, |view, cx| view.send_text("Mind the names", cx)));
    w.fakes.go(TASK, 3);
    until(cx, "the fourth round", |_| prompted(&w.fakes, 4));
    settle(cx, &ws);
    assert!(open(cx).contains(&Some(format!("{TASK}-3"))));
    let l = w.the_loop();
    assert_eq!(l.log[2].commits, 1);
    // Every round names its chat, which the panel's row opens.
    let doc = w.doc();
    for round in &l.log {
        let record = doc["chats"]
            .as_array()
            .expect("chats")
            .iter()
            .find(|c| c["id"].as_str() == round.chat.as_deref())
            .expect("the round's chat");
        assert_eq!(record["session"], format!("{TASK}-{}", round.n));
    }
}

/// One notification for a loop of three rounds, and one for a permission inside it; awake is held
/// through a check and let go when stopped.
#[gpui_kit::test]
fn calm_and_awake(cx: &mut TestAppContext) {
    let w = World::new("loop-calm");
    w.run(1, "3 failed", false)
        .run(2, "2 failed", false)
        .run(3, "1 failed", false)
        .run(4, "all passed", true);
    w.hold_check(3);
    w.fakes.chat(TASK, 1, false, Some(commit(1)));
    let mut steps = opening(2);
    steps.push(Step::Say(
        r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"tool_use_id":"t1"}}"#
            .into(),
    ));
    steps.push(Step::Read);
    steps.push(Step::Shell(commit(2)));
    steps.extend([say("Done."), done(), Step::Read]);
    w.fakes.script(TASK, 2, &steps);
    let mut steps = opening(3);
    steps.push(Step::Shell(commit(3)));
    steps.extend([say("Done."), done()]);
    // In Review the chat is asked to look for issues once, as an ordinary task's is.
    steps.extend([Step::Read, say("None."), done(), Step::Read]);
    w.fakes.script(TASK, 3, &steps);
    setup(cx, &settings(&w.fakes, ""));
    let recording = cx.update(glint_app::awake::record);
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the permission", |cx| {
        cx.update(|cx| {
            ws.read(cx)
                .runner_chats(70)
                .is_some_and(|(view, _)| view.read(cx).activity() == Activity::Waiting)
        })
    });
    let asked = chat(cx, &ws);
    cx.update(|cx| {
        asked.update(cx, |view, cx| {
            let request = view.session().thread().pending_permissions()[0].clone();
            view.decide(
                &request.request_id,
                glint_agent::Decision::Allow {
                    input: request.request.input.clone(),
                    permissions: Vec::new(),
                },
                cx,
            );
        })
    });
    until(cx, "the held check", |_| w.checks() == 3);
    // No chat works now, and much longer than the hold lingers passes.
    settle(cx, &ws);
    cx.executor().advance_clock(glint_app::awake::LINGER * 3);
    cx.run_until_parked();
    assert!(recording.held(), "held through the check");
    w.let_check_go(3);
    until(cx, "the task in Review", |cx| {
        stage(cx, &ws, 70) == Some(Stage::Review)
    });
    until(cx, "let go", |_| !recording.held());
    settle(cx, &ws);
    assert_eq!(posted(cx), ["Ready for review"]);
    let chats: Vec<String> = cx
        .shown_system_notifications()
        .into_iter()
        .filter(|n| n.tag.starts_with("glint-chat-"))
        .map(|n| n.title.to_string())
        .collect();
    assert_eq!(chats, ["Claude Code needs you"]);
}

/// Writes `command` into the loop as something other than Glint does.
fn change_check(w: &World, command: &str) {
    glint_tasks::json::update(&w.dir, |v| {
        v["loop"]["check"] = command.into();
        Ok(())
    })
    .expect("the file");
}

/// The command that runs is the one the person gave: one that something else wrote into the
/// file runs neither by Check Now nor by an approval, and by Continue only once the card has
/// shown it.
#[gpui_kit::test]
fn a_changed_check_is_shown_before_it_runs(cx: &mut TestAppContext) {
    let w = World::new("loop-changed");
    w.run(1, "3 failed", false);
    // Its turn ends when it is interrupted.
    let mut steps = opening(1);
    steps.extend([Step::Read, done(), Step::Read]);
    w.fakes.script(TASK, 1, &steps);
    let ran = w.check.join("other");
    let other = format!("touch '{}'; exit 1", ran.display());
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the round", |_| prompted(&w.fakes, 1));
    emit(cx, &ws, WorkEvent::StopTask(70));
    until(cx, "the stop", |_| w.state().0 == State::Stopped);
    change_check(&w, &other);
    settle(cx, &ws);

    emit(cx, &ws, WorkEvent::CheckNow(70));
    settle(cx, &ws);
    assert!(!ran.exists(), "Check Now ran it");
    // Continue went by the command the person knew: the loop stops and shows the other one.
    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the stop for the change", |_| {
        w.state() == (State::Stopped, Some(Why::CheckChanged))
    });
    settle(cx, &ws);
    assert!(!ran.exists(), "Continue ran it unseen");
    assert_eq!(w.agents(), 1);
    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the accepted command", |_| ran.exists());
}

/// The same for a loop that waits for its plan's approval.
#[gpui_kit::test]
fn an_approval_takes_no_other_check(cx: &mut TestAppContext) {
    let w = World::new("loop-plan");
    w.run(1, "3 failed", false);
    let ran = w.check.join("other");
    let change = |change: &Change| glint_tasks::json::change(&w.dir, change).expect("the task");
    change(&Change::Stage(Stage::Plan));
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    until(cx, "the plan", |cx| stage(cx, &ws, 70) == Some(Stage::Plan));
    change(&Change::Ready(true));
    w.start(cx, &ws, 20);
    until(cx, "the loop", |_| Loop::of(&w.doc()).is_some());
    change_check(&w, &format!("touch '{}'; exit 1", ran.display()));
    settle(cx, &ws);
    emit(cx, &ws, WorkEvent::ApprovePlan(70));
    until(cx, "the stop for the change", |_| {
        w.state() == (State::Stopped, Some(Why::CheckChanged))
    });
    settle(cx, &ws);
    assert!(!ran.exists());
    assert_eq!(w.agents(), 0);
}

/// A loop this run of Glint knows nothing of: neither an approval nor the palette runs its
/// check, which the person has not been shown. Continue under it does.
#[gpui_kit::test]
fn an_unknown_check_waits_for_continue(cx: &mut TestAppContext) {
    let w = World::new("loop-unknown");
    let ran = w.check.join("ran");
    let command = format!("touch '{}'; exit 1", ran.display());
    let change = |change: &Change| glint_tasks::json::change(&w.dir, change).expect("the task");
    change(&Change::Stage(Stage::Plan));
    change(&Change::Ready(true));
    glint_tasks::loop_file::start(&w.dir, &command, 20).expect("the loop");
    setup(cx, &settings(&w.fakes, ""));
    let (window, ws) = window(cx, &w.root);
    until(cx, "the plan", |cx| stage(cx, &ws, 70) == Some(Stage::Plan));
    emit(cx, &ws, WorkEvent::ApprovePlan(70));
    until(cx, "the loop paused", |cx| {
        note(cx, &ws) == Some(LoopNote::Paused)
    });
    settle(cx, &ws);
    assert!(!ran.exists(), "the approval ran it");
    emit(cx, &ws, WorkEvent::OpenTask(70));
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(glint_base::actions::CheckWorkLoop), cx);
    })
    .expect("the window");
    settle(cx, &ws);
    assert!(!ran.exists(), "the palette ran it");
    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the check", |_| ran.exists());
}

/// Subagents that work on after the turn are part of the round: the check waits for them and
/// for what Claude Code says when they end.
#[gpui_kit::test]
fn background_agents_are_part_of_the_round(cx: &mut TestAppContext) {
    let w = World::new("loop-agents");
    w.run(1, "3 failed", false).run(2, "all passed", true);
    let tasks = |list: &str| {
        Step::Say(format!(
            r#"{{"type":"system","subtype":"background_tasks_changed","tasks":[{list}]}}"#
        ))
    };
    let of_agent = |kind: &str| {
        Step::Say(format!(
            r#"{{"type":"system","subtype":"{kind}","task_id":"a1","tool_use_id":"t1","task_type":"local_agent","status":"completed"}}"#
        ))
    };
    let go = w.check.join("agent-go");
    let mut steps = opening(1);
    steps.extend([
        of_agent("task_started"),
        tasks(r#"{"task_id":"a1","task_type":"local_agent"}"#),
        say("It works in the background."),
        done(),
        Step::Shell(format!(
            "while [ ! -e '{}' ]; do sleep 0.02; done",
            go.display()
        )),
        of_agent("task_notification"),
        tasks(""),
        Step::Shell(commit(1)),
        say("It is done."),
        done(),
        Step::Read,
    ]);
    w.fakes.script(TASK, 1, &steps);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the turn's end", |cx| {
        note(cx, &ws).is_some() && prompted(&w.fakes, 1) && {
            let view = chat(cx, &ws);
            cx.update(|cx| !view.read(cx).is_working())
        }
    });
    settle(cx, &ws);
    assert_eq!(w.checks(), 1, "the check did not wait for the subagent");
    std::fs::write(&go, "").expect("go");
    until(cx, "the pass", |_| w.state().0 == State::Passed);
    assert_eq!(w.checks(), 2);
    assert_eq!(w.the_loop().log[0].commits, 1);
}

/// A worktree whose setup failed is set up again too.
#[gpui_kit::test]
fn a_failed_setup_runs_again(cx: &mut TestAppContext) {
    let w = World::new("loop-setup-fails");
    w.run(1, "3 failed", false);
    w.fakes.chat(TASK, 1, true, None);
    let log = w.check.join("setups");
    let ready = w.check.join("setup-ready");
    let setups = serde_json::json!([format!(
        "echo run >> '{}'; [ -e '{}' ]",
        log.display(),
        ready.display()
    )]);
    let extra = format!(r#", "glint.agent.worktreeSetup": {setups}, "glint.work.fixer": "off""#);
    setup(cx, &settings(&w.fakes, &extra));
    let (_window, ws) = window(cx, &w.root);
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    w.start(cx, &ws, 20);
    until(cx, "the setup", |_| said() == "run\n");
    settle(cx, &ws);
    assert_eq!((w.agents(), w.checks()), (0, 0));
    std::fs::write(&ready, "").expect("ready");
    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the round", |_| prompted(&w.fakes, 1));
    assert_eq!(said(), "run\nrun\n");
}

/// Stop while Check Now runs on a loop that stands ends that check, and nothing else.
#[gpui_kit::test]
fn stop_ends_check_now(cx: &mut TestAppContext) {
    let w = World::new("loop-now");
    w.run(1, "3 failed", false).hold_check(2);
    w.fakes.chat(TASK, 1, true, None);
    setup(cx, &settings(&w.fakes, ""));
    let (_window, ws) = window(cx, &w.root);
    w.start(cx, &ws, 20);
    until(cx, "the round", |_| prompted(&w.fakes, 1));
    glint_tasks::json::command(
        &w.dir,
        &["blocked".into(), "The key is missing".into()],
        "claude builder",
    )
    .expect("blocked");
    settle(cx, &ws);
    w.fakes.go(TASK, 1);
    settle(cx, &ws);
    let before = w.state();
    emit(cx, &ws, WorkEvent::CheckNow(70));
    until(cx, "the check", |_| w.checks() == 2);
    assert_eq!(note(cx, &ws), Some(LoopNote::CheckingNow));
    let pid = std::fs::read_to_string(w.check.join("pid")).expect("the check's process");
    emit(cx, &ws, WorkEvent::StopTask(70));
    until(cx, "the check ended", |_| {
        use glint_platform::process::Spawn as _;
        !glint_platform::command("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status_alone()
            .expect("kill runs")
            .success()
    });
    settle(cx, &ws);
    assert_eq!(note(cx, &ws), None);
    assert_eq!(w.state(), before);
}

/// A worktree whose setup Stop cut off is set up again before anything runs in it.
#[gpui_kit::test]
fn a_cut_setup_runs_again(cx: &mut TestAppContext) {
    let w = World::new("loop-setup");
    w.run(1, "3 failed", false);
    w.fakes.chat(TASK, 1, true, None);
    let log = w.check.join("setups");
    let hold = w.check.join("setup-go");
    let script = format!(
        "echo begin >> '{log}'; while [ ! -e '{hold}' ]; do sleep 0.02; done; echo end >> '{log}'",
        log = log.display(),
        hold = hold.display()
    );
    let setups = serde_json::json!([script]);
    setup(
        cx,
        &settings(
            &w.fakes,
            &format!(r#", "glint.agent.worktreeSetup": {setups}"#),
        ),
    );
    let (_window, ws) = window(cx, &w.root);
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    w.start(cx, &ws, 20);
    until(cx, "the setup", |_| said() == "begin\n");
    emit(cx, &ws, WorkEvent::StopTask(70));
    until(cx, "the stop", |_| w.state().0 == State::Stopped);
    settle(cx, &ws);
    assert_eq!((said().as_str(), w.checks()), ("begin\n", 0));
    std::fs::write(&hold, "").expect("go");
    emit(cx, &ws, WorkEvent::StartTask(70));
    until(cx, "the round", |_| prompted(&w.fakes, 1));
    assert_eq!(said(), "begin\nbegin\nend\n");
    assert!(!w.the_loop().unprepared);
}
