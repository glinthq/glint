//! The task folder's `README.md`: the format for any agent.

use std::path::Path;

use crate::Config;

/// The text of a project's task folder `README.md`, in English: the one of Glint's own tasks.
pub const README: &str = include_str!("../../../.glint/tasks/README.md");

/// Writes `README.md` into `project`'s task folder unless one is there. Returns whether it
/// wrote it. The Work tool and the board call this when they make a project's first task.
pub fn ensure_readme(project: &Path, config: &Config) -> std::io::Result<bool> {
    // Tasks in Glint's own folder stay out of git with the rest of it.
    if glint_project::glint_folder::is_inside(&config.folder) {
        glint_project::glint_folder::ensure_gitignore(project)?;
    }
    let folder = project.join(&config.folder);
    let path = folder.join("README.md");
    if path.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(&folder)?;
    std::fs::write(path, README)?;
    Ok(true)
}
