//! A done task's worktree: it goes when the task moves to Done, unless something in it would be
//! lost, and comes back with Undo or when the task is reopened.
//!
//! Everything removed here is in the test's own temp folder. The agents are the stand-ins of
//! `work_runner.rs`.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use glint_app::workspace::work_asks::*;
use std::path::{Path, PathBuf};

use glint_l10n::Locale;
use glint_project::git::GitOptions;
use glint_project::git::worktree::{self as git_worktree, WorktreeSettings};
use glint_tabs::items::work::TaskItem;
use glint_tasks::Stage;
use glint_tasks::cleanup::{Busy, Kept};
use glint_work_ui::{WorkEvent, WorktreeAction, WorktreeNote, WorktreePart};
use gpui_kit::TestAppContext;

use super::work_runner::{Board, Fakes, git, project, settings, worktree};

const BRANCH: &str = "glint/070-x";
const NAME: &str = "070-x";

/// A project that ignores its build folder.
fn repo(name: &str) -> PathBuf {
    let root = project(&format!("cleanup-{name}"));
    std::fs::write(root.join(".gitignore"), "target/\n").expect("the ignore file");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "Ignore the build"]);
    root
}

/// The folder of the task `name`, which no agent takes by itself.
fn task(root: &Path, name: &str, stage: &str, branch: Option<&str>) -> PathBuf {
    let dir = root.join(".glint/tasks").join(name);
    std::fs::create_dir_all(&dir).expect("the task's folder");
    let number = name[..3].parse().expect("the task's number");
    let branch = branch
        .map(|branch| format!("branch: {branch}\n"))
        .unwrap_or_default();
    glint_tasks::json::create(
        &dir,
        number,
        &format!("---\nstage: {stage}\nautostart: false\n{branch}---\n# Task {name}\n"),
        None,
    )
    .expect("task.json");
    dir
}

/// From now on an agent takes the task `name`.
fn autostart(root: &Path, name: &str) {
    glint_tasks::json::update(&root.join(".glint/tasks").join(name), |task| {
        task["autostart"] = true.into();
        Ok(())
    })
    .expect("autostart");
}

/// A task taken before: its worktree `folder`, made by Glint, with one commit and a build of
/// 3 MB.
fn taken_into(folder: &str, root: &Path, name: &str, stage: &str) -> PathBuf {
    let made = git_worktree::create_named(
        root,
        folder,
        &WorktreeSettings::default(),
        &GitOptions::default(),
    )
    .expect("the worktree");
    assert_eq!(made.path, worktree(root, folder));
    std::fs::write(made.path.join(format!("{name}.txt")), "done\n").expect("work");
    git(&made.path, &["add", "-A"]);
    git(&made.path, &["commit", "-q", "-m", "Work"]);
    std::fs::create_dir_all(made.path.join("target")).expect("the build folder");
    std::fs::write(made.path.join("target/big"), vec![7_u8; 3 * 1024 * 1024]).expect("a build");
    task(root, name, stage, Some(&made.branch));
    made.path
}

fn taken(root: &Path, name: &str, stage: &str) -> PathBuf {
    taken_into(name, root, name, stage)
}

fn has_branch(root: &Path, branch: &str) -> bool {
    !git(root, &["branch", "--list", branch]).trim().is_empty()
}

fn branch_of(worktree: &Path) -> String {
    git(worktree, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_owned()
}

impl Board<'_> {
    /// What is said of the worktree of `task`.
    fn kept(&mut self, task: u32) -> Option<WorktreeNote> {
        self.read(|ws, _| ws.work_snapshot().worktrees.get(&task).cloned())
    }

    /// The line or card about the worktree of `task` in its Overview.
    #[track_caller]
    fn worktree_part(&mut self, task: u32) -> WorktreePart {
        self.act(|ws, window, cx| ws.show_task(task, window, cx));
        self.read(|ws, cx| {
            let panel = ws.items_of::<TaskItem>(cx)[0].read(cx).panel();
            panel.read(cx).worktree_part(Locale::En)
        })
        .expect("the Overview speaks of the worktree")
    }

    /// Presses a button of that line or card.
    fn worktree_does(&mut self, task: u32, action: WorktreeAction) {
        self.emit(WorkEvent::Worktree(task, action));
    }
}

/// Done removes a worktree with only committed work and keeps its branch. Undo, and a move back to
/// In Progress, bring the folder back under the name it had, on the branch it was on.
#[gpui_kit::test]
fn undo_brings_it_back(cx: &mut TestAppContext) {
    let root = repo("undo");
    let path = taken(&root, NAME, "in-progress");
    let switched = taken(&root, "071-y", "in-progress");
    git(&switched, &["checkout", "-q", "-b", "feature/other"]);
    let named = taken_into("fix-caret", &root, "072-z", "in-progress");
    let all = [&path, &switched, &named];
    let fakes = Fakes::new(&root);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.reads_more();
    assert!(
        all.iter().all(|path| path.is_dir()),
        "nothing goes before the tasks are done"
    );

    for number in [70, 71, 72] {
        board.moves(number, Stage::Done);
    }
    board.until("the worktrees gone", |_| {
        all.iter().all(|path| !path.exists())
    });
    let removed = "Removed the worktree of 070 Task 070-x · 3.0 MB freed.";
    board.until("the notification", |board| {
        board.said().contains(&(
            removed.to_owned(),
            "The branch glint/070-x keeps its 1 commit.".to_owned(),
        ))
    });
    board.until("the tasks in Done", |board| {
        [70, 71, 72]
            .iter()
            .all(|number| board.stage(*number) == Some(Stage::Done))
    });
    let task = glint_tasks::json::read(&root.join(".glint/tasks/070-x")).expect("task.json");
    assert_eq!(task["stage"], "done");
    assert!(!root.join("070-x.txt").exists(), "nothing was merged");
    for branch in [BRANCH, "glint/071-y", "feature/other", "glint/fix-caret"] {
        assert!(has_branch(&root, branch), "{branch}");
    }
    board.reads_more();
    assert_eq!(board.kept(70), None);

    board.press("Removed the worktree of 070");
    board.press("Removed the worktree of 072");
    board.until("both worktrees back", |_| {
        path.join("070-x.txt").is_file() && named.join("072-z.txt").is_file()
    });
    board.until("the notification gone", |board| {
        !board.said().iter().any(|(title, _)| title == removed)
    });
    assert_eq!(branch_of(&path), BRANCH);
    assert!(
        git_worktree::record_of(&path, &GitOptions::default()).is_some(),
        "it is still a worktree of Glint's"
    );
    assert!(!worktree(&root, "072-z").exists());
    // The task stays done, and its worktree is not taken again behind the person's back.
    board.reads_more();
    assert!(path.is_dir());
    assert_eq!(board.stage(70), Some(Stage::Done));

    board.moves(71, Stage::InProgress);
    board.until("the reopened task's worktree back", |_| {
        switched.join("071-y.txt").is_file()
    });
    assert_eq!(branch_of(&switched), "feature/other");
}

/// With `onMerge` a worktree goes once its branch is merged, by Glint with no chat of the task open
/// or elsewhere. One that was merged nowhere stays, and nothing is said.
#[gpui_kit::test]
fn on_merge_removes_only_merged_work(cx: &mut TestAppContext) {
    let root = repo("merge");
    let by_glint = taken(&root, NAME, "review");
    let elsewhere = taken(&root, "071-y", "in-progress");
    git(
        &root,
        &["merge", "-q", "--no-ff", "--no-edit", "glint/071-y"],
    );
    let nowhere = taken(&root, "072-z", "in-progress");
    let fakes = Fakes::new(&root);
    let more = r#", "glint.work.pullRequest": "never", "glint.work.removeWorktree": "onMerge""#;
    let mut board = Board::open(&root, &settings(&fakes, more), cx);
    board.reads_more();
    assert!(elsewhere.is_dir(), "a merge outside Glint moves nothing");
    assert_eq!(board.stage(71), Some(Stage::InProgress));

    board.emit(WorkEvent::MergeTask(70));
    board.moves(71, Stage::Done);
    board.moves(72, Stage::Done);
    board.until("the merged ones gone", |_| {
        !by_glint.exists() && !elsewhere.exists()
    });
    board.until("both notifications", |board| {
        let said = board.said();
        [BRANCH, "glint/071-y"].iter().all(|branch| {
            let line = format!("Its branch {branch} is merged and deleted.");
            said.iter().any(|(_, message)| *message == line)
        })
    });
    assert!(root.join("070-x.txt").is_file());
    assert_eq!(board.stage(70), Some(Stage::Done));
    assert!(!has_branch(&root, BRANCH) && !has_branch(&root, "glint/071-y"));
    board.reads_more();
    assert!(nowhere.is_dir());
    assert_eq!((board.stage(72), board.kept(72)), (Some(Stage::Done), None));
}

/// What is not committed, and commits on no branch, keep the worktree. Its card names what would be
/// lost, and removes no more than the person was asked about.
#[gpui_kit::test]
fn uncommitted_work_is_kept(cx: &mut TestAppContext) {
    let root = repo("uncommitted");
    let path = taken(&root, NAME, "in-progress");
    std::fs::write(path.join("070-x.txt"), "changed\n").expect("a change");
    std::fs::write(path.join("new.txt"), "new\n").expect("a new file");
    let committed = taken(&root, "071-y", "in-progress");
    std::fs::write(committed.join("new.txt"), "new\n").expect("a new file");
    let detached = taken(&root, "072-z", "in-progress");
    git(&detached, &["checkout", "-q", "--detach"]);
    git(&detached, &["commit", "-q", "--allow-empty", "-m", "Loose"]);
    let fakes = Fakes::new(&root);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    for number in [70, 71, 72] {
        board.moves(number, Stage::Done);
    }
    board.until("why they stay", |board| {
        board.kept(70) == Some(WorktreeNote::Kept(Kept::Uncommitted(2)))
            && board.kept(71) == Some(WorktreeNote::Kept(Kept::Uncommitted(1)))
            && matches!(
                board.kept(72),
                Some(WorktreeNote::Kept(Kept::LooseCommits(_)))
            )
    });

    let line = board.worktree_part(70);
    assert_eq!(
        line.text,
        "Worktree kept: 2 changed files are not committed."
    );
    let button = ("Remove Worktree…".to_owned(), WorktreeAction::Remove);
    assert_eq!(line.buttons, [button]);
    let asks_about = |files: usize| move |board: &mut Board| matches!(board.kept(70), Some(WorktreeNote::Asking(loses)) if loses.files.len() == files);
    board.worktree_does(70, WorktreeAction::Remove);
    board.until("the question", asks_about(2));
    let card = board.worktree_part(70);
    assert!(card.card);
    assert_eq!(
        card.lines[..3],
        [
            "2 changed files that are not committed will be lost, with the files copied from .worktreeinclude:",
            "070-x.txt",
            "new.txt"
        ]
    );
    // A file saved after the question was not agreed to.
    std::fs::write(path.join("later.txt"), "later\n").expect("a later file");
    board.worktree_does(70, WorktreeAction::Confirm);
    board.until("asked again", asks_about(3));
    assert!(path.join("later.txt").is_file());
    board.worktree_does(70, WorktreeAction::Cancel);
    board.until("kept again", |board| {
        board.kept(70) == Some(WorktreeNote::Kept(Kept::Uncommitted(3)))
    });
    board.worktree_does(70, WorktreeAction::Remove);
    board.until("the question again", asks_about(3));
    board.worktree_does(70, WorktreeAction::Confirm);
    board.until("the worktree gone", |_| !path.exists());
    assert!(has_branch(&root, BRANCH));

    // Once the person has committed what kept a worktree, it goes without a question.
    git(&committed, &["add", "-A"]);
    git(&committed, &["commit", "-q", "-m", "More"]);
    board.until("nothing to lose", |board| {
        board.kept(71) == Some(WorktreeNote::OnDisk)
    });
    board.worktree_does(71, WorktreeAction::Remove);
    board.until("the committed one gone", |_| !committed.exists());

    // A reopened task goes on in the worktree that stayed.
    board.moves(72, Stage::InProgress);
    board.until("in progress", |board| {
        board.stage(72) == Some(Stage::InProgress)
    });
    board.reads_more();
    assert!(detached.is_dir() && !worktree(&root, "072-z-2").exists());
}

/// An agent at work in the worktree holds the removal up. "Remove Done Worktrees", run meanwhile,
/// does not call the wait off; the setting `never` does.
#[gpui_kit::test]
fn a_working_agent_delays_it(cx: &mut TestAppContext) {
    let root = repo("agent");
    let fakes = Fakes::new(&root);
    for name in [NAME, "071-y"] {
        task(&root, name, "in-progress", None);
        autostart(&root, name);
        fakes.chat(name, 1, true, None);
    }
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.until("the agents at work", |board| {
        board.read(|ws, _| ws.agents_working()).0 == 2
            && [NAME, "071-y"]
                .iter()
                .all(|name| !fakes.received(name, 1).is_empty())
    });
    let waits = Some(WorktreeNote::Waiting(Busy::Agent));
    let both_wait = |board: &mut Board| board.kept(70) == waits && board.kept(71) == waits;
    board.moves(70, Stage::Done);
    board.moves(71, Stage::Done);
    board.until("the wait", both_wait);
    board.run("glint.work.removeDoneWorktrees");
    board.until("the summary", |board| {
        let said = board.said();
        said.iter()
            .any(|(title, _)| title == "No worktree removed, 2 kept.")
    });
    board.reads_more();
    board.until("still waiting", both_wait);
    let path = worktree(&root, NAME);
    assert!(path.is_dir());

    fakes.go(NAME, 1);
    board.until("the worktree gone", |_| !path.exists());
    // The agent committed nothing, so its branch has nothing to keep.
    board.until("the empty branch gone", |_| !has_branch(&root, BRANCH));

    let never = settings(&fakes, r#", "glint.work.removeWorktree": "never""#);
    board
        .cx
        .update(|cx| glint_base::config::set_user_settings_text(&never, cx));
    board.until("no promise", |board| board.kept(71).is_none());
    fakes.go("071-y", 1);
    board.until("the other agent done", |board| {
        board.read(|ws, _| ws.agents_working()).0 == 0
    });
    board.reads_more();
    assert!(worktree(&root, "071-y").is_dir());
}

/// Tasks that were done when the window opened keep their worktrees until the person asks. "Remove
/// Done Worktrees" removes the safe ones whatever the setting says, and one card says what went,
/// what stayed and why.
#[gpui_kit::test]
fn the_backlog_command(cx: &mut TestAppContext) {
    let root = repo("backlog");
    let first = taken(&root, NAME, "done");
    let second = taken(&root, "071-y", "done");
    let third = taken(&root, "072-z", "done");
    std::fs::write(third.join("new.txt"), "new\n").expect("a new file");
    let moved = taken(&root, "073-w", "in-progress");
    let at_work = taken(&root, "074-v", "in-progress");
    let all = [&first, &second, &third, &moved, &at_work];
    let fakes = Fakes::new(&root);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.reads_more();
    assert!(all.iter().all(|path| path.is_dir()));
    assert_eq!(
        board.worktree_part(70).text,
        "Its worktree is still on disk."
    );

    let never = settings(&fakes, r#", "glint.work.removeWorktree": "never""#);
    board
        .cx
        .update(|cx| glint_base::config::set_user_settings_text(&never, cx));
    board.moves(73, Stage::Done);
    board.until("Done", |board| board.stage(73) == Some(Stage::Done));
    board.reads_more();
    assert!(moved.is_dir());
    assert_eq!(board.kept(73), None);

    const COMMAND: &str = "glint.work.removeDoneWorktrees";
    board.run(COMMAND);
    let summary = (
        "Removed 3 worktrees · 9.0 MB freed.".to_owned(),
        "Kept 1: 072 has 1 uncommitted file.".to_owned(),
    );
    board.until("the summary", |board| board.said().contains(&summary));
    assert!(!first.exists() && !second.exists() && !moved.exists());
    assert!(third.join("new.txt").is_file() && at_work.is_dir());
    assert!(has_branch(&root, BRANCH) && has_branch(&root, "glint/071-y"));
    assert_eq!(board.said(), [summary], "one card, not one a task");
    board.press("Removed 3 worktrees");
    assert!(board.read(|ws, _| ws.work_picker().is_some()));
    assert_eq!(
        board.read(|ws, _| ws.kept_worktrees()),
        [(72, "Task 072-z".to_owned(), "1 uncommitted file".to_owned())]
    );

    std::fs::remove_file(third.join("new.txt")).expect("the change undone");
    board.run(COMMAND);
    board.until("the last one gone", |_| !third.exists());
    board.until("nothing more to do", |board| {
        board.run(COMMAND);
        let said = board.said();
        said.iter()
            .any(|(title, _)| title == "No done task has a worktree.")
    });
}

/// The clean-up commands run in the worktree before it goes, and one that fails keeps it. Remove
/// Anyway runs none again.
#[gpui_kit::test]
fn cleanup_commands_run_first(cx: &mut TestAppContext) {
    let root = repo("cleanup");
    let path = taken(&root, NAME, "in-progress");
    let anyway = taken(&root, "071-y", "in-progress");
    let ran = root.with_extension("cleanup-ran");
    std::fs::remove_file(&ran).ok();
    let gate = root.with_extension("cleanup-ok");
    std::fs::remove_file(&gate).ok();
    // The command sees the worktree still there, and fails until the test lets it pass.
    let command = format!(
        "test -d target && basename \"$PWD\" >> '{}' && echo stopping the database && test -f '{}'",
        ran.display(),
        gate.display()
    );
    let runs = |name: &str| {
        let text = std::fs::read_to_string(&ran).unwrap_or_default();
        text.lines().filter(|line| *line == name).count()
    };
    let fakes = Fakes::new(&root);
    let more = format!(r#", "glint.agent.worktreeCleanup": [{command:?}]"#);
    let mut board = Board::open(&root, &settings(&fakes, &more), cx);
    board.moves(70, Stage::Done);
    board.moves(71, Stage::Done);
    board.until("the failed cleanups", |board| {
        [70, 71].iter().all(|number| {
            matches!(
                board.kept(*number),
                Some(WorktreeNote::CleanupFailed { .. })
            )
        })
    });
    assert!(path.is_dir() && anyway.is_dir());
    let card = board.worktree_part(70);
    assert!(card.text.starts_with("Cleanup failed: "), "{}", card.text);
    let printed = "stopping the database".to_owned();
    assert!(card.lines.contains(&printed), "{:?}", card.lines);
    let actions: Vec<_> = card.buttons.iter().map(|(_, action)| *action).collect();
    assert_eq!(
        actions,
        [WorktreeAction::RemoveAnyway, WorktreeAction::Keep]
    );

    board.worktree_does(71, WorktreeAction::RemoveAnyway);
    board.until("the worktree gone anyway", |_| !anyway.exists());
    assert_eq!(runs("071-y"), 1);

    board.worktree_does(70, WorktreeAction::Keep);
    board.until("the plain line", |board| {
        board.kept(70) == Some(WorktreeNote::OnDisk)
    });
    std::fs::write(&gate, "").expect("the gate");
    board.worktree_does(70, WorktreeAction::Remove);
    board.until("the worktree gone", |_| !path.exists());
    assert_eq!(runs(NAME), 2);
}

/// An agent takes a reopened task on its branch, though its worktree went long before this window
/// opened. With the branch merged and deleted it takes it as a new one.
#[gpui_kit::test]
fn a_reopened_task_is_taken_again(cx: &mut TestAppContext) {
    let root = repo("reopen");
    let path = taken(&root, NAME, "done");
    git_worktree::remove(&root, &path, &GitOptions::default()).expect("removed");
    let merged = taken(&root, "071-y", "in-progress");
    git(
        &root,
        &["merge", "-q", "--no-ff", "--no-edit", "glint/071-y"],
    );
    let fakes = Fakes::new(&root);
    fakes.chat(NAME, 1, true, None);
    fakes.chat("071-y", 1, true, None);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.moves(71, Stage::Done);
    board.until("the merged worktree and its branch gone", |_| {
        !merged.exists() && !has_branch(&root, "glint/071-y")
    });

    for (number, name) in [(70, NAME), (71, "071-y")] {
        autostart(&root, name);
        board.moves(number, Stage::InProgress);
    }
    board.until("the agents at work", |_| {
        [NAME, "071-y"]
            .iter()
            .all(|name| !fakes.received(name, 1).is_empty())
    });
    assert!(path.join("070-x.txt").is_file(), "its work is there");
    assert_eq!(branch_of(&path), BRANCH);
    assert!(!worktree(&root, "070-x-2").exists());
    assert_eq!(
        git(&merged, &["rev-parse", "HEAD"]),
        git(&root, &["rev-parse", "HEAD"])
    );
}
