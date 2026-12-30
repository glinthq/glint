//! The project's `.glint` folder: Glint's own files in a project, all in one place and out of git
//! except the shared `settings.json`.

use std::io;
use std::path::{Component, Path};

/// The folder in a project that holds Glint's own files.
pub const FOLDER: &str = ".glint";

/// The text of `.glint/.gitignore`: everything in `.glint` is this machine's own (tasks,
/// worktrees, screenshots), except the settings a team may share, like `.vscode/settings.json`.
/// The file ignores itself too, so making a task or a worktree never leaves a change in the
/// project's git status.
pub const GITIGNORE: &str = "# Written by Glint. Everything here is this machine's own, except the shared settings.\n*\n!settings.json\n";

/// Writes `<project>/.glint/.gitignore` when it is missing, making `.glint` if needed. An
/// existing file is the user's choice and is never rewritten. Returns whether it wrote one.
pub fn ensure_gitignore(project: &Path) -> io::Result<bool> {
    let folder = project.join(FOLDER);
    let path = folder.join(".gitignore");
    if path.symlink_metadata().is_ok() {
        return Ok(false);
    }
    std::fs::create_dir_all(&folder)?;
    // `create_new`: two windows making their first task at once write it once.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            io::Write::write_all(&mut file, GITIGNORE.as_bytes())?;
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether `relative` (a path relative to the project) is inside `.glint`: `.glint/tasks`
/// is, `tasks` and `../.glint` are not.
pub fn is_inside(relative: &Path) -> bool {
    let mut parts = relative
        .components()
        .filter(|c| !matches!(c, Component::CurDir));
    matches!(parts.next(), Some(Component::Normal(first)) if first == FOLDER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ignore_file_is_written_once() {
        let dir = crate::test_support::TempDir::new("glint-folder");
        assert!(ensure_gitignore(dir.path()).expect("first"));
        let path = dir.path().join(".glint/.gitignore");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), GITIGNORE);
        assert!(!ensure_gitignore(dir.path()).expect("second"));
        std::fs::write(&path, "worktrees\n").expect("the user's own");
        assert!(!ensure_gitignore(dir.path()).expect("third"));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "worktrees\n",
            "a user's file is kept"
        );
        // This repository's own file is the one Glint writes.
        let ours = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.glint/.gitignore");
        assert_eq!(std::fs::read_to_string(ours).expect("read"), GITIGNORE);
    }

    #[test]
    fn inside_is_by_the_first_folder() {
        assert!(is_inside(Path::new(".glint/tasks")));
        assert!(is_inside(Path::new("./.glint/worktrees")));
        assert!(!is_inside(Path::new("tasks")));
        assert!(!is_inside(Path::new("../.glint/tasks")));
        assert!(!is_inside(Path::new("docs/.glint")));
    }
}
