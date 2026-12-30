//! Where a project's tasks are, and moving old ones into `.glint`.

use std::path::Path;

use glint_tasks::{Config, Error, place};

use crate::common::{commit_all, git, init, task, temp};

fn defaults() -> Config {
    Config::new(glint_tasks::DEFAULT_FOLDER, &[]).with_lessons(glint_tasks::roles::DEFAULT_LESSONS)
}

fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::write(path, text).expect("write");
}

/// Which folder a project's tasks and lessons are in, and whether that is an earlier Glint's, by
/// what is on the disk and what the settings say.
#[test]
fn where_a_projects_tasks_are() {
    const OLD: &str = "tasks/001-old/task.md";
    const OLD_JSON: &str = "tasks/002-old/task.json";
    const NEW: &str = ".glint/tasks/003-new/task.json";
    let own_lessons = defaults().with_lessons("docs/LESSONS.md");
    for (row, (files, config, folder, lessons, legacy)) in [
        (
            &[][..],
            defaults(),
            ".glint/tasks",
            ".glint/tasks/LESSONS.md",
            false,
        ),
        (&[OLD], defaults(), "tasks", "tasks/LESSONS.md", true),
        (&[OLD_JSON], defaults(), "tasks", "tasks/LESSONS.md", true),
        // The new folder's tasks win.
        (
            &[OLD, NEW],
            defaults(),
            ".glint/tasks",
            ".glint/tasks/LESSONS.md",
            false,
        ),
        // A lessons file the settings set is not moved with the folder.
        (&[OLD], own_lessons, "tasks", "docs/LESSONS.md", true),
        // A folder the settings set is used as it is.
        (
            &[OLD],
            Config::new("tasks", &[]),
            "tasks",
            ".glint/tasks/LESSONS.md",
            false,
        ),
        (
            &[OLD],
            Config::new("work", &[]),
            "work",
            ".glint/tasks/LESSONS.md",
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let project = temp(&format!("place-{row}"));
        for file in files {
            write(&project.join(file), "{}\n");
        }
        let (config, found_legacy) = place::resolve(&project, config);
        assert_eq!(
            (&*config.folder, &*config.lessons, found_legacy),
            (Path::new(folder), Path::new(lessons), legacy),
            "row {row}: {files:?}"
        );
    }
}

/// Tasks an earlier version kept in git may be only in a worktree's `tasks/`.
#[test]
fn old_tasks_in_a_worktree_are_legacy_too() {
    let root = temp("place-legacy-worktree");
    let repo = root.join("repo");
    init(&repo);
    let tree = root.join("tree");
    crate::common::worktree(&repo, &tree, "glint/one");
    task(
        &tree,
        "001-one",
        "---\nstage: review\nbranch: glint/one\n---\n# One\n",
    );
    commit_all(&tree, "Task");
    let (config, legacy) = place::resolve(&repo, defaults());
    assert!(legacy);
    assert_eq!(config.folder, Path::new("tasks"));
    assert!(place::old_format_left(&repo, &config));
}

#[test]
fn move_takes_every_file_and_commits_nothing() {
    let project = temp("place-move");
    init(&project);
    task(&project, "001-old", "---\nstage: inbox\n---\n# Old\n");
    write(&project.join("tasks/README.md"), glint_tasks::README);
    commit_all(&project, "Tasks");
    let head = git(&project, &["rev-parse", "HEAD"]);
    write(&project.join("tasks/001-old/notes.md"), "untracked\n");
    write(&project.join("tasks/LESSONS.md"), "- a lesson\n");

    let moved = place::move_into_glint(&project).expect("moved");
    assert_eq!(moved, 3);
    assert!(!project.join("tasks").exists());
    let to = project.join(".glint/tasks");
    assert!(to.join("001-old/task.md").is_file());
    assert_eq!(
        std::fs::read_to_string(to.join("001-old/notes.md")).expect("notes"),
        "untracked\n"
    );
    assert!(to.join("LESSONS.md").is_file());
    assert_eq!(
        std::fs::read_to_string(project.join(".glint/.gitignore")).expect("ignore"),
        glint_project::glint_folder::GITIGNORE
    );
    assert_eq!(
        git(&project, &["rev-parse", "HEAD"]),
        head,
        "nothing committed"
    );
    // git sees the old tracked files as deleted and nothing new under `.glint`.
    let status = git(
        &project,
        &["status", "--porcelain", "--untracked-files=all"],
    );
    assert!(
        status.lines().all(|line| line.starts_with(" D tasks/")),
        "{status}"
    );
    let (config, legacy) = place::resolve(&project, defaults());
    assert!(!legacy);
    assert_eq!(config.folder, Path::new(".glint/tasks"));
    assert_eq!(config.lessons, Path::new(".glint/tasks/LESSONS.md"));
}

#[test]
fn move_refuses_what_is_in_the_way() {
    // Only Glint's own README there: it gives way.
    let project = temp("place-move-readme");
    task(&project, "001-old", "---\nstage: inbox\n---\n# Old\n");
    write(
        &project.join("tasks/README.md"),
        "the project's own notes\n",
    );
    write(&project.join(".glint/tasks/README.md"), glint_tasks::README);
    place::move_into_glint(&project).expect("moved");
    assert_eq!(
        std::fs::read_to_string(project.join(".glint/tasks/README.md")).expect("readme"),
        "the project's own notes\n"
    );
    assert!(project.join(".glint/tasks/001-old/task.md").is_file());
    assert!(!project.join("tasks").exists());

    // Something of the user's in the way: nothing moves, and the answer names it.
    let blocked = temp("place-move-blocked");
    task(&blocked, "001-old", "---\nstage: inbox\n---\n# Old\n");
    write(&blocked.join("tasks/LESSONS.md"), "old\n");
    write(&blocked.join(".glint/tasks/LESSONS.md"), "new\n");
    let Err(Error::Refused(why)) = place::move_into_glint(&blocked) else {
        panic!("refused");
    };
    assert!(why.contains("LESSONS.md"), "{why}");
    assert!(blocked.join("tasks/001-old/task.md").is_file());
    assert!(blocked.join("tasks/LESSONS.md").is_file());
    assert!(!blocked.join(".glint/tasks/001-old").exists());
    assert!(
        !blocked.join(".glint/.gitignore").exists(),
        "a refused move writes nothing"
    );

    // Tasks already in `.glint/tasks`: nothing moves.
    let both = temp("place-move-both");
    task(&both, "001-old", "---\nstage: inbox\n---\n# Old\n");
    write(&both.join(".glint/tasks/002-new/task.json"), "{}\n");
    assert!(matches!(
        place::move_into_glint(&both),
        Err(Error::Refused(_))
    ));
    assert!(both.join("tasks/001-old/task.md").is_file());

    // No old folder here (old tasks only in branches): nothing to move.
    assert_eq!(
        place::move_into_glint(&temp("place-move-none")).expect("nothing"),
        0
    );
}

/// The old format is offered only when Move Tasks to the New Format would move something. A task it
/// already moved keeps its `task.md` in its worktree, and one on another machine is not moved:
/// neither is offered again and again.
#[test]
fn only_what_can_be_moved_is_offered() {
    let root = temp("place-offer");
    let repo = root.join("repo");
    init(&repo);
    let tree = root.join("tree");
    crate::common::worktree(&repo, &tree, "glint/001-one");
    task(
        &tree,
        "001-one",
        "---\nstage: review\nbranch: glint/001-one\n---\n# One\n",
    );
    let mirror = root.join("mirror");
    write(
        &mirror.join(".glint/tasks/002-two/task.md"),
        "---\nstage: plan\nbranch: glint/002-two\n---\n# Two\n",
    );
    let config = Config {
        machines: vec![glint_tasks::MachineCopy {
            machine: "pc".into(),
            branch: "glint/002-two".into(),
            mirror,
            write: std::sync::Arc::new(|_: &str, _: &dyn Fn(&str) -> String, _: &str| {
                Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into())
            }),
        }],
        ..defaults()
    };
    let links = glint_tasks::Links::at(root.join("links"));
    assert!(place::old_format_left(&repo, &config));
    let moved = glint_tasks::json::convert_project(&repo, &config, &links).expect("moved");
    assert_eq!(moved, 1);
    assert!(
        tree.join("tasks/001-one/task.md").is_file(),
        "the source stays"
    );
    assert!(!place::old_format_left(&repo, &config));
    assert_eq!(
        glint_tasks::json::convert_project(&repo, &config, &links).expect("nothing"),
        0
    );
}
