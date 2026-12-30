//! The fixer of a failed step in a project window: a failed step is written in `task.json`, a Fixer
//! chat opens on the same machine in the failure's folder, and `Glint task retry` runs the step
//! again.
//!
//! The failing step is the worktree: `.glint/worktrees` is a file, so no worktree can be made
//! under it, and the nearest folder that is there is `.glint`. The stand-in Claude Code
//! starts the script written for the folder it runs in (`glint_agent::fake`), so the fixer's
//! chats are the scripts of `.glint`.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use glint_app::workspace::work_asks::*;
use std::path::{Path, PathBuf};

use glint_agent::{Agent, PermissionMode};
use glint_agent_ui::agent::AgentView;
use glint_tasks::Stage;
use glint_tasks::fix::{Failure, Step};
use glint_work_ui::{FixNote, RunNote, Turn, WorkEvent};
use gpui_kit::{Entity, TestAppContext};

use super::work_runner::{Board, Fakes, field, json_task, project, settings, task};

/// Where the fixer runs: the nearest folder of the worktree that could not be made.
const FIXER: &str = ".glint";

/// A JSON task 070 in Plan whose worktree cannot be made.
fn failing_task(name: &str) -> (PathBuf, PathBuf) {
    let root = project(name);
    let dir = json_task(&root, "070-x", 70, "stage: plan");
    std::fs::create_dir_all(root.join(".glint")).expect(".glint");
    std::fs::write(root.join(".glint/worktrees"), "").expect("a file in the way");
    (root, dir)
}

fn doc(dir: &Path) -> serde_json::Value {
    glint_tasks::json::read(dir).expect("task.json")
}

/// What the runner wrote of the failure.
fn failed(dir: &Path) -> Option<Failure> {
    Failure::from_value(&doc(dir)["run"]["failed"])
}

/// Whether the task's history has an event `kind` with this `key`.
#[track_caller]
fn has_event(dir: &Path, kind: &str, key: &str, value: &str) {
    let doc = doc(dir);
    let events = &doc["activity"]["events"];
    let mut all = events.as_array().expect("events").iter();
    assert!(
        all.any(|event| event["kind"] == kind && event[key] == value),
        "{events}"
    );
}

/// `Glint task retry`, as the fixer runs it.
fn retry(dir: &Path) {
    glint_tasks::json::command(dir, &["retry".to_owned()], "claude fixer").expect("retry");
}

/// Whether the fixer was sent its prompt. What Claude Code is sent first is `initialize`, so
/// a chat that has received something may not have its prompt yet.
fn prompted(fakes: &Fakes) -> bool {
    fakes.received(FIXER, 1).contains("\"role\":\"user\"")
}

impl Board<'_> {
    fn fix(&mut self, task: u32) -> Option<FixNote> {
        self.read(|ws, _| ws.work_snapshot().fixes.get(&task).cloned())
    }

    fn turn(&mut self, task: u32) -> Option<Turn> {
        self.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            Some(Turn::of(snapshot.task(task)?, &[], snapshot))
        })
    }

    fn fixer(&mut self, task: u32) -> Option<Entity<AgentView>> {
        self.read(|ws, _| ws.fixer_chat(task))
    }

    #[track_caller]
    fn could_not_fix(&mut self) {
        self.until("couldn't fix", |board| {
            matches!(board.fix(70), Some(FixNote::CouldntFix(_)))
                && matches!(board.turn(70), Some(Turn::FixFailed(_, true)))
        });
        assert_eq!(self.stage(70), Some(Stage::Plan));
    }
}

/// A worktree that could not be made leaves the task where it is, says why on its card, turns its
/// Autostart off and notifies. `run.failed` names the step, the folder that is there, the command
/// and what git said. With the fixer off nothing is offered; with "ask" Fix… is, and opens the
/// fixer.
#[gpui_kit::test]
fn a_failed_take_is_recorded_and_offers_a_fixer(cx: &mut TestAppContext) {
    let (root, dir) = failing_task("fix-recorded");
    let markdown = task(&root, "071-y", "stage: plan", "Y");
    let fakes = Fakes::new(&root);
    fakes.chat(FIXER, 1, true, None);
    let fixer = |mode: &str| settings(&fakes, &format!(r#", "glint.work.fixer": "{mode}""#));
    let mut board = Board::open(&root, &fixer("off"), cx);
    for number in [70, 71] {
        board.until(&format!("the failure of {number}"), |board| {
            matches!(board.note(number), Some(RunNote::Failed(_)))
                && board.notified(number, "Could not start the task")
        });
        assert_eq!(board.stage(number), Some(Stage::Plan), "{number}");
    }
    board.until("Autostart off in both", |_| {
        let markdown = field(&markdown.join("task.md"), "autostart");
        doc(&dir)["autostart"] == false && markdown.as_deref() == Some("false")
    });
    let failure = failed(&dir).expect("the failure");
    assert_eq!(failure.step, Step::Worktree);
    assert_eq!(failure.machine, "local");
    assert_eq!(Path::new(&failure.folder), root.join(FIXER));
    assert!(failure.command.contains("worktree add"), "{failure:?}");
    assert!(!failure.output.is_empty());
    has_event(&dir, "failed", "step", "worktree");
    assert_eq!(board.fix(70), None, "off shows no Fix…");

    board.set_settings(&fixer("ask"));
    board.until("Fix… offered", |board| {
        matches!(board.fix(70), Some(FixNote::Offered(_)))
            && matches!(board.turn(70), Some(Turn::FixFailed(_, false)))
    });
    assert_eq!(board.chats(), 0, "ask opens no chat by itself");
    board.emit(WorkEvent::FixTask(70));
    board.until("the fixer's prompt", |_| prompted(&fakes));
    assert!(board.fixer(70).is_some());
}

/// With "auto" one Fixer chat opens by itself in the failure's folder, in ask-before-acting mode,
/// linked in `chats[]` as `fixer`, with the failure in its prompt. Its `Glint task retry` clears
/// the failure and runs the step again: the task goes on to its planner's chat, and its stage never
/// moved.
#[gpui_kit::test]
fn a_fixer_opens_there_and_its_retry_goes_on(cx: &mut TestAppContext) {
    let (root, dir) = failing_task("fix-auto");
    let fakes = Fakes::new(&root);
    fakes.chat(FIXER, 1, true, None);
    fakes.chat("070-x", 1, true, None);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.until("the fixer's prompt", |_| prompted(&fakes));
    let prompt = fakes.received(FIXER, 1);
    let folder = root.join(FIXER).display().to_string();
    for part in ["worktree add", "task retry", folder.as_str()] {
        assert!(prompt.contains(part), "no {part:?} in {prompt}");
    }
    let fixer = board.fixer(70).expect("the fixer's chat");
    let mode = board.cx.update(|cx| fixer.read(cx).session().mode());
    assert_eq!(mode, PermissionMode::Ask);
    board.until("the fixer linked", |_| {
        doc(&dir)["chats"][0]["role"] == "fixer"
    });
    board.until("the card says it is fixing", |board| {
        matches!(board.fix(70), Some(FixNote::Fixing(_)))
            && matches!(board.turn(70), Some(Turn::Fixing(_)))
    });
    assert_eq!(board.chats(), 1, "one fixer");

    // The fixer's work: the file in the way goes, and it asks for the step again.
    std::fs::remove_file(root.join(".glint/worktrees")).expect("fixed");
    retry(&dir);
    board.until("the planner's chat", |_| {
        !fakes.received("070-x", 1).is_empty()
    });
    assert!(root.join(".glint/worktrees/070-x").is_dir());
    let task = doc(&dir);
    let run = &task["run"];
    assert!(run["failed"].is_null() && run["retry"] != true, "{run}");
    has_event(&dir, "retry", "actor", "claude fixer");
    assert_eq!(board.stage(70), Some(Stage::Plan));
    assert_eq!(task["stage"], "plan");
    board.until("the fixer's note gone", |board| board.fix(70).is_none());
}

/// The same step failing again goes to the same fixer as a message; after `glint.work.fixerRounds`
/// it says "Couldn't fix" and starts no new round.
#[gpui_kit::test]
fn rounds_are_capped(cx: &mut TestAppContext) {
    let (root, dir) = failing_task("fix-rounds");
    let fakes = Fakes::new(&root);
    fakes.chat(FIXER, 1, true, None);
    let two = r#", "glint.work.fixerRounds": 2"#;
    let mut board = Board::open(&root, &settings(&fakes, two), cx);
    board.until("the fixer works", |board| board.fixer(70).is_some());
    // Round 1 fails again: the fixer hears of it in its chat.
    retry(&dir);
    board.until("failed again", |_| {
        failed(&dir).is_some_and(|failure| failure.rounds == 1)
    });
    fakes.go(FIXER, 1);
    board.until("the fixer told", |_| {
        let sent = fakes.received(FIXER, 1);
        sent.contains("failed again (round 1 of 2)")
    });
    assert_eq!(board.chats(), 1, "the same chat");
    // Round 2 fails too: no third round.
    retry(&dir);
    board.could_not_fix();
    assert!(!fakes.received(FIXER, 1).contains("round 2 of 2"));
    assert_eq!(board.chats(), 1);
}

/// A fixer whose turn ends without a retry leaves the task to the person.
#[gpui_kit::test]
fn a_silent_fixer_leaves_it_to_you(cx: &mut TestAppContext) {
    let (root, _dir) = failing_task("fix-silent");
    let fakes = Fakes::new(&root);
    fakes.chat(FIXER, 1, false, None);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.could_not_fix();
    assert!(board.fixer(70).is_some(), "its chat stays to open");
}

/// Failures written before Glint started are read back: the cards say what failed, nothing starts
/// by itself, and Fix… opens the fixer. An agent that would not start is fixed by the other of
/// Claude Code and Codex.
#[gpui_kit::test]
fn a_recorded_failure_opens_its_fixer(cx: &mut TestAppContext) {
    let (root, dir) = failing_task("fix-restart");
    let agent = json_task(&root, "071-y", 71, "stage: plan");
    let at = |folder: PathBuf| folder.display().to_string();
    for (dir, failure) in [
        (
            &dir,
            Failure::new(
                Step::Worktree,
                "local",
                at(root.join(FIXER)),
                "git worktree add",
                "fatal: could not create leading directories",
                Some(128),
            ),
        ),
        (
            &agent,
            Failure::new(
                Step::AgentStart,
                "local",
                at(root.clone()),
                "claude",
                "Could not start the agent.",
                None,
            ),
        ),
    ] {
        glint_tasks::json::change(dir, &glint_tasks::Change::StepFailed(Box::new(failure)))
            .expect("the failure");
    }
    let fakes = Fakes::new(&root);
    fakes.chat(FIXER, 1, true, None);
    let more = format!(
        r#", "glint.work.fixer": "ask", "glint.agent.codexPath": {:?}"#,
        at(root.join("no-codex"))
    );
    let mut board = Board::open(&root, &settings(&fakes, &more), cx);
    for (number, step) in [(70, Step::Worktree), (71, Step::AgentStart)] {
        board.until(&format!("{number} read back"), |board| {
            matches!(board.fix(number), Some(FixNote::Offered(failure)) if failure.step == step)
        });
    }
    assert_eq!(board.chats(), 0, "Autostart is off");
    board.emit(WorkEvent::FixTask(70));
    board.until("the fixer's prompt", |_| {
        fakes.received(FIXER, 1).contains("leading directories")
    });
    board.emit(WorkEvent::FixTask(71));
    board.until("the other fixer", |board| board.fixer(71).is_some());
    for (number, agent) in [(70, Agent::Claude), (71, Agent::Codex)] {
        let fixer = board.fixer(number).expect("the fixer's chat");
        let runs = board.cx.update(|cx| fixer.read(cx).session().agent());
        assert_eq!(runs, agent, "{number}");
    }
}
