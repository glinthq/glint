//! A task kept in `task.md` goes to another machine.

use crate::common::{commit_all, git, init, task, temp};
use glint_tasks::{Config, Stage, TaskFile, files_to_take, release_main_copy};

const TASK: &str = "---\nstage: inbox\ncreated: 2026-12-15\n---\n# Feature\n";

/// Every file of the task goes there, with its branch and stage set. Then the main checkout
/// keeps a copy only as it is committed: what git does not have goes, a change is undone.
#[test]
fn the_main_copy_goes_only_when_git_does_not_have_it() {
    let repo = temp("take");
    init(&repo);
    // The project is a folder of its repository.
    let project = repo.join("app");
    task(&project, "001-committed", TASK);
    let changed = task(&project, "002-changed", TASK);
    commit_all(&repo, "Tasks 1 and 2");
    std::fs::write(changed.join("task.md"), format!("{TASK}\nMore.\n")).expect("change");
    std::fs::write(changed.join("notes.md"), "notes\n").expect("a new file");
    let new = task(&project, "003-new", TASK);
    std::fs::create_dir_all(new.join("shots")).expect("shots");
    std::fs::write(new.join("shots/a.png"), [0u8, 1, 2]).expect("a shot");

    let config = Config::legacy();
    for (number, files, description, stays) in [
        (1, &["tasks/001-committed/task.md"][..], "", true),
        (
            2,
            &["tasks/002-changed/notes.md", "tasks/002-changed/task.md"],
            "More.",
            true,
        ),
        (
            3,
            &["tasks/003-new/shots/a.png", "tasks/003-new/task.md"],
            "",
            false,
        ),
    ] {
        let taken = files_to_take(&project, number, "glint/x", Stage::Plan, &config);
        let (name, taken) = taken.expect("the files");
        let paths: Vec<&str> = taken.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(paths, files);
        let (_, text) = taken.last().expect("task.md");
        let file = TaskFile::parse(&String::from_utf8_lossy(text));
        assert_eq!(file.fields.stage, Stage::Plan, "{name}");
        assert_eq!(file.fields.branch.as_deref(), Some("glint/x"), "{name}");
        assert_eq!(file.fields.created.as_deref(), Some("2026-12-15"), "{name}");
        assert_eq!(file.description, description, "{name}");
        if number == 3 {
            assert_eq!(taken[0].1, [0, 1, 2]);
        }

        release_main_copy(&project, &name, &config).expect("released");
        let left = project.join("tasks").join(&name).join("task.md").is_file();
        assert_eq!(left, stays, "{name}");
        assert!(!project.join("tasks").join(&name).join("notes.md").exists());
    }
    assert!(!new.exists());
    assert_eq!(git(&repo, &["status", "--porcelain"]).trim(), "");
}
