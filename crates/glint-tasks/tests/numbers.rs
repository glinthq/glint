//! A new task's number. Only the task folder of the main checkout counts.

use std::path::{Path, PathBuf};

use crate::common::{commit_all, git, init, task, temp, worktree};
use glint_tasks::{Config, format_number, next_number};

const TASK: &str = "---\nstage: inbox\n---\n# A task\n";

/// Branches, worktrees, specs and files do not use up numbers; a folder does, whatever is in it
/// and whether git knows it or not.
#[test]
fn the_next_number_is_one_past_the_largest_folder() {
    let next = |project: &Path| {
        let config = Config {
            also_numbered: vec![PathBuf::from("docs/specs")],
            ..Config::legacy()
        };
        next_number(project, &config).expect("next")
    };
    let dir = temp("numbers");
    let repo = dir.join("repo");
    init(&repo);
    assert_eq!(next(&repo), 1);
    assert_eq!(format_number(1), "001");
    task(&repo, "003-in-main", TASK);
    commit_all(&repo, "Task 3");

    // A local branch and a remote-tracking one, not checked out anywhere.
    git(&repo, &["checkout", "-q", "-b", "local"]);
    task(&repo, "020-on-a-branch", TASK);
    commit_all(&repo, "Task 20");
    git(
        &repo,
        &["update-ref", "refs/remotes/origin/feature", "local"],
    );
    git(&repo, &["checkout", "-q", "main"]);
    // A worktree, with its task not committed.
    let tree = dir.join("tree");
    worktree(&repo, &tree, "w");
    task(&tree, "015-in-a-worktree", TASK);
    // Files, not task folders.
    std::fs::create_dir_all(repo.join("docs/specs")).expect("specs");
    std::fs::write(repo.join("docs/specs/030-on-disk.md"), "# x\n").expect("a spec");
    std::fs::write(repo.join("tasks/040-notes.md"), "x\n").expect("a file");
    assert_eq!(next(&repo), 4);

    task(&repo, "007-not-committed", TASK);
    assert_eq!(next(&repo), 8);

    // Outside git; the largest folder holds no task.
    let plain = dir.join("plain");
    task(&plain, "004-plain", TASK);
    std::fs::create_dir_all(plain.join("tasks/005-empty")).expect("empty");
    assert_eq!(next(&plain), 6);
}
