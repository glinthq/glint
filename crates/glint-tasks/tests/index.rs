//! The live copy, and writing to it only.

use crate::common;

use common::{commit_all, git, init, task, temp, worktree};
use glint_tasks::{Change, Config, Error, Index, Place, Stage};

fn task_md(stage: &str, branch: Option<&str>) -> String {
    let branch = branch.map(|b| format!("branch: {b}\n")).unwrap_or_default();
    format!("---\nstage: {stage}\n{branch}---\n# Feature\n")
}

/// The copy in the task's worktree is the one shown and written; the main checkout's stays as
/// it is, and so does what the agent staged there. The project is a folder of its repository.
#[test]
fn a_worktrees_copy_is_read_and_written_there() {
    let dir = temp("a_worktrees_copy_is_read_and_written_there");
    let repo = dir.join("repo");
    init(&repo);
    let project = repo.join("app");
    task(&project, "001-feature", &task_md("inbox", None));
    commit_all(&repo, "Task 1");
    task(&project, "002-here", &task_md("inbox", None));
    let wt = dir.join("wt");
    worktree(&repo, &wt, "glint/feature");
    let taken = task_md("plan", Some("glint/feature"));
    let folder = task(&wt.join("app"), "001-feature", &taken);
    std::fs::write(folder.join("research.md"), "found\n").expect("artifact");
    commit_all(&wt, "Taken");
    // The agent's work: one file staged, one changed and not staged.
    std::fs::write(wt.join("staged.txt"), "staged\n").expect("staged");
    git(&wt, &["add", "staged.txt"]);
    std::fs::write(wt.join("README.md"), "changed\n").expect("changed");

    let mut index = Index::load(&project, Config::legacy()).expect("index");
    let numbers: Vec<u32> = index.tasks().iter().map(|t| t.number).collect();
    assert_eq!(numbers, [1, 2]);
    let first = &index.tasks()[0];
    assert_eq!(first.title, "Feature");
    assert_eq!(first.file.fields.stage, Stage::Plan);
    assert!(matches!(&first.live, Place::Worktree { path, .. } if common::same_path(path, &wt)));
    assert!(first.places.contains(&Place::Main));
    let artifacts: Vec<_> = first.artifacts.iter().map(|a| (&*a.path, a.size)).collect();
    assert_eq!(artifacts, [("research.md", Some(6))]);
    assert!(first.problems.is_empty(), "{:?}", first.problems);

    for change in [
        Change::Stage(Stage::Review),
        Change::PainPoint("The build is slow.".into()),
    ] {
        index.write(1, &change).expect("write");
    }
    let first = index.with_number(1).next().expect("task");
    assert_eq!(first.file.fields.stage, Stage::Review);
    assert!(first.file.pain_points[0].ends_with(": The build is slow."));
    let here = std::fs::read_to_string(project.join("tasks/001-feature/task.md")).expect("main");
    assert_eq!(here, task_md("inbox", None), "the main checkout's copy");
    // Nothing is committed or staged for the agent.
    assert_eq!(common::last_subject(&wt), "Taken");
    let changed = |args: &[&str]| -> Vec<String> {
        let names = git(&wt, args);
        names.lines().map(str::to_owned).collect()
    };
    assert_eq!(
        changed(&["diff", "--cached", "--name-only"]),
        ["staged.txt"]
    );
    assert_eq!(
        changed(&["diff", "--name-only"]),
        ["README.md", "app/tasks/001-feature/task.md"]
    );

    // A task of the main checkout is written there, and not committed either.
    index
        .write(2, &Change::Decision("Keep it small.".into()))
        .expect("write");
    let second = index.with_number(2).next().expect("task");
    assert_eq!(second.live, Place::Main);
    assert_eq!(second.file.decisions, ["Keep it small."]);
    let text = std::fs::read_to_string(project.join("tasks/002-here/task.md")).expect("main");
    assert!(
        text.ends_with("## Decisions\n\n- Keep it small.\n"),
        "{text}"
    );
    assert_eq!(common::last_subject(&repo), "Task 1");
}

/// A task whose newest copy is on a branch nobody has checked out shows that branch's copy, and
/// a change to it is refused with the reason. Two folders with one number are both listed.
#[test]
fn a_copy_on_a_branch_is_read_and_not_written() {
    let dir = temp("a_copy_on_a_branch_is_read_and_not_written");
    let repo = dir.join("repo");
    init(&repo);
    let branch = Some("glint/feature");
    task(&repo, "002-feature", &task_md("inbox", branch));
    task(&repo, "003-one", &task_md("inbox", None));
    commit_all(&repo, "Tasks 2 and 3");
    git(&repo, &["checkout", "-q", "-b", "glint/feature"]);
    let folder = task(&repo, "002-feature", &task_md("review", branch));
    std::fs::create_dir(folder.join("research")).expect("a folder");
    for file in ["spec.md", "research/notes.md"] {
        std::fs::write(folder.join(file), "found\n").expect("artifact");
    }
    task(&repo, "003-two", "---\nstage: inbox\n---\n");
    commit_all(&repo, "To review");
    git(&repo, &["checkout", "-q", "main"]);

    let mut index = Index::load(&repo, Config::legacy()).expect("index");
    let listed: Vec<_> = index
        .tasks()
        .iter()
        .map(|t| (&*t.name, &*t.title, t.problems.clone()))
        .collect();
    let used_by = |name: &str| vec![format!("003 is also used by {name}")];
    assert_eq!(
        listed,
        [
            ("002-feature", "Feature", vec![]),
            ("003-one", "Feature", used_by("003-two")),
            ("003-two", "two", used_by("003-one")),
        ],
        "a task without a heading is called by its folder"
    );
    let artifacts = index.tasks()[0].artifacts.iter().map(|a| &*a.path);
    let artifacts: Vec<_> = artifacts.collect();
    assert_eq!(artifacts, ["research/notes.md", "spec.md"]);
    let live = |index: &Index| {
        let task = &index.tasks()[0];
        (task.file.fields.stage, task.live.clone())
    };
    let on_branch = |name: &str, remote| Place::Branch {
        name: name.into(),
        remote,
    };
    assert_eq!(
        live(&index),
        (Stage::Review, on_branch("glint/feature", false))
    );
    for (number, why) in [
        (
            2,
            "002 is on glint/feature, which has no worktree. Open its worktree to change it.",
        ),
        (
            3,
            "003 is used by 2 folders: 003-one, 003-two. Renumber one first.",
        ),
    ] {
        let Err(Error::Refused(said)) = index.write(number, &Change::Stage(Stage::Done)) else {
            panic!("{number} was written");
        };
        assert_eq!(said, why);
    }

    // Only a remote-tracking branch has it: that copy still wins over main.
    git(
        &repo,
        &[
            "update-ref",
            "refs/remotes/origin/glint/feature",
            "glint/feature",
        ],
    );
    git(&repo, &["branch", "-q", "-D", "glint/feature"]);
    let index = Index::load(&repo, Config::legacy()).expect("index");
    assert_eq!(
        live(&index),
        (Stage::Review, on_branch("origin/glint/feature", true))
    );
}

/// A task in a worktree on another machine is read from its mirror here, wins over the main
/// checkout's copy, and a change goes there first (written and committed there by the machine's
/// writer), then into the mirror. A machine that does not answer is named, with its own error.
#[test]
fn a_machine_copy_is_live_and_written_there() {
    use std::error::Error as _;
    use std::io::ErrorKind::TimedOut;
    use std::sync::{Arc, Mutex};
    let dir = temp("a_machine_copy_is_live_and_written_there");
    let repo = dir.join("repo");
    init(&repo);
    task(&repo, "001-feature", &task_md("inbox", None));
    commit_all(&repo, "Task 1");
    let mirror = dir.join("mirror");
    let there = task_md("plan", Some("glint/001-feature"));
    task(&mirror, "001-feature", &there);
    // The machine's file is ahead of the mirror: the agent there wrote to it.
    let ahead = format!("{there}Written there.\n");
    let written: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let log = written.clone();
    let config = Config {
        machines: vec![glint_tasks::MachineCopy {
            machine: "pc".into(),
            branch: "glint/001-feature".into(),
            mirror: mirror.clone(),
            // It takes the first change and does not answer the second.
            write: Arc::new(
                move |path: &str, change: &dyn Fn(&str) -> String, message: &str| {
                    let mut log = log.lock().expect("log");
                    if !log.is_empty() {
                        return Err(std::io::Error::from(TimedOut).into());
                    }
                    let text = change(&ahead);
                    log.push((path.into(), text.clone(), message.into()));
                    Ok(text)
                },
            ),
        }],
        ..Config::legacy()
    };
    let mut index = Index::load(&repo, config).expect("index");
    let live = &index.tasks()[0];
    assert_eq!(
        live.live,
        Place::Machine {
            machine: "pc".into(),
            branch: "glint/001-feature".into()
        }
    );
    assert_eq!(live.file.fields.stage, Stage::Plan);
    assert_eq!(
        index.folder_of(live),
        Some(mirror.join("tasks").join("001-feature"))
    );
    index
        .write(1, &Change::Stage(Stage::InProgress))
        .expect("write");
    let read = |checkout: &std::path::Path| {
        std::fs::read_to_string(checkout.join("tasks/001-feature/task.md")).expect("task.md")
    };
    let in_progress = format!(
        "{}Written there.\n",
        task_md("in-progress", Some("glint/001-feature"))
    );
    assert_eq!(
        *written.lock().expect("log"),
        [(
            "tasks/001-feature/task.md".to_owned(),
            in_progress.clone(),
            "Work: 001 to in-progress".to_owned()
        )]
    );
    assert_eq!(read(&mirror), in_progress);
    assert_eq!(
        read(&repo),
        task_md("inbox", None),
        "the main checkout's copy stays"
    );

    let error = index
        .write(1, &Change::Stage(Stage::Review))
        .expect_err("the machine does not answer");
    let Error::Machine { machine, .. } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(machine, "pc");
    let source = error
        .source()
        .and_then(|source| source.downcast_ref::<std::io::Error>())
        .expect("the app's own error");
    assert_eq!(source.kind(), TimedOut);
    assert_eq!(error.to_string(), source.to_string());
    assert_eq!(read(&mirror), in_progress);
}

/// A move to Done writes the day (`done:`), for the board's "Done · N this week"; a move out of
/// Done takes it away again. In a `task.md` and in a `task.json`.
#[test]
fn a_move_to_done_keeps_its_day() {
    let review = task_md("review", None);
    let today = glint_tasks::format::today();
    let done = Change::Stage(Stage::Done);
    let back = Change::Stage(Stage::InProgress);

    let text = done.apply(&review);
    let fields = glint_tasks::format::TaskFile::parse(&text).fields;
    assert_eq!(
        (fields.stage, fields.done.as_deref()),
        (Stage::Done, Some(&*today))
    );
    assert_eq!(back.apply(&text), task_md("in-progress", None));

    let dir = temp("a_move_to_done_keeps_its_day");
    glint_tasks::json::create(&dir, 1, &review, None).expect("task.json");
    for (change, stage, day) in [
        (&done, Stage::Done, Some(today)),
        (&back, Stage::InProgress, None),
    ] {
        glint_tasks::json::change(&dir, change).expect("the change");
        let fields = glint_tasks::json::task(&dir).fields;
        assert_eq!((fields.stage, fields.done), (stage, day));
    }
}
