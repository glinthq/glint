//! Temporary git repositories for the tests.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use glint_platform::process::{Spawn as _, command};

/// A fresh folder for one test, inside this run's temporary folder.
pub fn temp(name: &str) -> PathBuf {
    let dir = glint_platform::temp::run_dir("glint-tasks").join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("temp dir");
    // The canonical path: macOS's /var is /private/var, and git prints the latter. On
    // Windows without the `\\?\` prefix that canonicalizing adds, which git does not take.
    let canonical = std::fs::canonicalize(&dir).expect("canonical temp dir");
    let text = canonical.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => canonical,
    }
}

/// Runs git in `dir` and returns what it printed; panics when git fails.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = command("git")
        .current_dir(dir)
        .args(args)
        .output_alone()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A repository in `dir` on `main` with one commit.
pub fn init(dir: &Path) {
    std::fs::create_dir_all(dir).expect("repo dir");
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), "x\n").expect("readme");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "First"]);
}

/// Writes `tasks/<name>/task.md` in `checkout`.
pub fn task(checkout: &Path, name: &str, text: &str) -> PathBuf {
    let folder = checkout.join("tasks").join(name);
    std::fs::create_dir_all(&folder).expect("task folder");
    std::fs::write(folder.join("task.md"), text).expect("task.md");
    folder
}

/// Commits everything in `dir`.
pub fn commit_all(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

/// A linked worktree of `repo` at `path` on a new branch `branch`.
pub fn worktree(repo: &Path, path: &Path, branch: &str) {
    git(
        repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            branch,
            &path.to_string_lossy(),
        ],
    );
}

/// The subject of the last commit in `dir`.
pub fn last_subject(dir: &Path) -> String {
    git(dir, &["log", "-1", "--format=%s"]).trim().to_owned()
}

/// Whether `a` and `b` name one folder, however each is spelled (`\\?\C:\…` and `C:/…` on
/// Windows, `/private/var` and `/var` on macOS).
pub fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}
