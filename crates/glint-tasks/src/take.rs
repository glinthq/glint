//! What a task needs when an agent takes it: its branch, and for a machine that keeps the task
//! itself its files as they go there.

use std::path::Path;

use glint_project::git::{Head, Repository};

use crate::format::{FieldValue, Stage, set_field};
use crate::git::{join, prefix_of};
use crate::numbers::folder_with;
use crate::{Config, Error, Result, TASK_FILE};

fn step<T>(step: &'static str, result: Result<T>) -> Result<T> {
    result.map_err(|cause| Error::Step {
        step,
        cause: Box::new(cause),
    })
}

/// Record the branch at creation without moving the task or changing its stage.
pub fn bind_worktree(project: &Path, number: u32, worktree: &Path, config: &Config) -> Result<()> {
    let dir = project
        .join(&config.folder)
        .join(folder_with(project, config, number)?);
    let repo = open(worktree, config)?;
    let branch = branch_of(&repo)?;
    let head = repo.run(["rev-parse", "HEAD"])?;
    let start = String::from_utf8_lossy(&head).trim().to_owned();
    if dir.join(crate::json::FILE).is_file() {
        return crate::json::record_branch(&dir, &branch, &start);
    }
    let path = dir.join(TASK_FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| Error::File(path.clone(), e))?;
    let text = set_field(&text, "branch", &FieldValue::Text(branch));
    std::fs::write(
        &path,
        set_field(&text, "branch_start", &FieldValue::Text(start)),
    )
    .map_err(|e| Error::File(path, e))
}

/// The name of the folder of the task `number` in `project`'s main checkout
/// (`065-tasks-format`).
pub fn folder_of_number(project: &Path, number: u32, config: &Config) -> Result<String> {
    folder_with(project, config, number)
}

/// A file of a task as it goes to another machine: its path there (with `/`) and its bytes.
pub type FileThere = (String, Vec<u8>);

/// The task `number` of `project`'s main checkout as it goes into a worktree on another machine:
/// its folder's name, and each of its files (relative to the project's folder there, with `/`) with
/// `branch` and `stage` set in its `task.md`. The caller writes them there, commits them there
/// alone, and then calls [`release_main_copy`].
pub fn files_to_take(
    project: &Path,
    number: u32,
    branch: &str,
    stage: Stage,
    config: &Config,
) -> Result<(String, Vec<FileThere>)> {
    let name = step(
        "find the task in the main checkout",
        folder_with(project, config, number),
    )?;
    let source = project.join(&config.folder).join(&name);
    require_legacy(&source)?;
    let mut files = Vec::new();
    step(
        "read the task's files",
        list_files(&source, "", &mut files).map_err(Error::from),
    )?;
    files.sort();
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let mut bytes = step(
            "read the task's files",
            std::fs::read(source.join(&file)).map_err(Error::from),
        )?;
        if file == TASK_FILE {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let text = set_field(&text, "branch", &FieldValue::Text(branch.to_string()));
            let text = set_field(&text, "stage", &FieldValue::Text(stage.as_str().into()));
            bytes = text.into_bytes();
        }
        out.push((format!("{}/{name}/{file}", config.git_folder()), bytes));
    }
    Ok((name, out))
}

/// The main checkout's copy of the task folder `name` once its task lives in a worktree
/// elsewhere ([`files_to_take`]): it is kept only as it is committed there.
pub fn release_main_copy(project: &Path, name: &str, config: &Config) -> Result<()> {
    require_legacy(&project.join(&config.folder).join(name))?;
    step(
        "remove it from the main checkout",
        remove_uncommitted(project, name, config),
    )
}

// The legacy handoff commits the folder on the PC and deletes the host copy.
fn require_legacy(source: &Path) -> Result<()> {
    match source.join(crate::json::FILE).symlink_metadata() {
        Ok(_) => Err(Error::Refused(
            "A JSON task must stay on this machine.".into(),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn open(path: &Path, config: &Config) -> Result<Repository> {
    Repository::discover_with(path, config.git.clone())?
        .ok_or_else(|| Error::Refused(format!("{} is not a git repository.", path.display())))
}

fn branch_of(repo: &Repository) -> Result<String> {
    match repo.head()? {
        Head::Branch { name, .. } | Head::Unborn { name } => Ok(name),
        _ => Err(Error::Refused(
            "The worktree has no branch checked out.".into(),
        )),
    }
}

fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.file_type()?.is_dir() {
            list_files(&entry.path(), &path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

/// The main checkout keeps a copy only as it is committed there.
fn remove_uncommitted(project: &Path, name: &str, config: &Config) -> Result<()> {
    let folder = project.join(&config.folder).join(name);
    let Some(repo) = Repository::discover_with(project, config.git.clone())? else {
        std::fs::remove_dir_all(&folder)?;
        return Ok(());
    };
    let relative = join(
        &prefix_of(&repo, project),
        &format!("{}/{name}", config.git_folder()),
    );
    let tracked = repo
        .run([
            "ls-tree",
            "-r",
            "--name-only",
            "HEAD",
            "--",
            relative.as_str(),
        ])
        .map(|out| !out.is_empty())
        .unwrap_or(false);
    if !tracked {
        std::fs::remove_dir_all(&folder)?;
        return Ok(());
    }
    // Committed: undo changes to it and remove files git does not have.
    repo.run(["checkout", "HEAD", "--", relative.as_str()])?;
    let others = repo.run(["ls-files", "-z", "--others", "--", relative.as_str()])?;
    let root = repo.work_dir().to_path_buf();
    for path in others.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        // `ls-files` names paths from the work tree's root, inside the task's folder.
        if path.starts_with(&format!("{relative}/")) {
            std::fs::remove_file(root.join(&path))?;
        }
    }
    Ok(())
}
