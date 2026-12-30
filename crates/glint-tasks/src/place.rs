//! Where a project's tasks are: `.glint/tasks` by default, or `tasks/` in a project made before,
//! until its tasks are moved.

use std::path::{Path, PathBuf};

use crate::{Config, DEFAULT_FOLDER, Error, LEGACY_FOLDER, Result, json, roles};

/// Whether `folder` holds a task: a folder with `task.md` or `task.json` in it.
pub fn has_tasks(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            path.join(crate::TASK_FILE).is_file() || path.join(json::FILE).is_file()
        })
    })
}

/// The task folder `config` names in `project`, and whether it is the legacy one. A folder the
/// settings set is used as it is. The default is `.glint/tasks`, unless that has no task and
/// `tasks/` has one, here or in a branch or worktree (where tasks an earlier version kept in git
/// still are): then the tasks are read where they are, so none disappears, and the lessons default
/// follows them. Reads the disk and runs git: call it off the UI thread.
pub fn resolve(project: &Path, config: Config) -> (Config, bool) {
    if !is_default(&config.folder) || has_tasks(&project.join(DEFAULT_FOLDER)) {
        return (config, false);
    }
    let old = legacy(config.clone());
    let found = has_tasks(&project.join(LEGACY_FOLDER))
        || crate::Index::load(project, old.clone()).is_ok_and(|index| !index.tasks().is_empty());
    if found { (old, true) } else { (config, false) }
}

/// `config` with the legacy folder when it names the default one: what [`resolve`] gives for
/// a project it found legacy, without reading the disk again.
pub fn legacy(mut config: Config) -> Config {
    if !is_default(&config.folder) {
        return config;
    }
    config.folder = PathBuf::from(LEGACY_FOLDER);
    if config.lessons == Path::new(roles::DEFAULT_LESSONS) {
        config.lessons = PathBuf::from(roles::LEGACY_LESSONS);
    }
    config
}

fn is_default(folder: &Path) -> bool {
    let parts = |p: &Path| {
        p.components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .map(|c| c.as_os_str().to_owned())
            .collect::<Vec<_>>()
    };
    parts(folder) == parts(Path::new(DEFAULT_FOLDER))
}

/// Moves `project`'s `tasks/` into `.glint/tasks/`: every file, tracked or not, and nothing is
/// committed. Writes `.glint/.gitignore` when it is missing, so the moved tasks stay out of
/// git. When `.glint/tasks` exists, each entry moves on its own after a check that none is in
/// the way; a `README.md` there that Glint wrote and nobody changed gives way to the old one.
/// Refused, with nothing moved, when `.glint/tasks` already has a task or an entry is in the
/// way. Returns how many entries moved: none when there is no `tasks/` here.
pub fn move_into_glint(project: &Path) -> Result<usize> {
    let from = project.join(LEGACY_FOLDER);
    let to = project.join(DEFAULT_FOLDER);
    if !from.is_dir() {
        // The old tasks are only in branches or worktrees: Move Tasks to the New Format
        // takes those, and nothing here is in the way.
        return Ok(0);
    }
    if has_tasks(&to) {
        return Err(Error::Refused(format!(
            "{DEFAULT_FOLDER} already has tasks, so nothing was moved."
        )));
    }
    let names = std::fs::read_dir(&from)
        .map_err(|e| Error::File(from.clone(), e))?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| Error::File(from.clone(), e))?;
    let ignore = |project: &Path| {
        glint_project::glint_folder::ensure_gitignore(project)
            .map(|_| ())
            .map_err(|e| Error::File(project.join(glint_project::glint_folder::FOLDER), e))
    };
    if !to.exists() {
        ignore(project)?;
        std::fs::rename(&from, &to).map_err(|e| Error::File(from.clone(), e))?;
        return Ok(names.len());
    }
    let readme = |path: &Path| std::fs::read(path).ok();
    let mut in_the_way = Vec::new();
    let mut replace = Vec::new();
    for name in &names {
        let target = to.join(name);
        if target.symlink_metadata().is_err() {
            continue;
        }
        let ours = name == "README.md"
            && readme(&target).is_some_and(|text| text == crate::README.as_bytes());
        if ours {
            replace.push(target);
        } else {
            in_the_way.push(name.to_string_lossy().into_owned());
        }
    }
    if !in_the_way.is_empty() {
        in_the_way.sort();
        return Err(Error::Refused(format!(
            "{DEFAULT_FOLDER} already has {}, so nothing was moved.",
            in_the_way.join(", ")
        )));
    }
    ignore(project)?;
    for target in replace {
        std::fs::remove_file(&target).map_err(|e| Error::File(target.clone(), e))?;
    }
    for (moved, name) in names.iter().enumerate() {
        let source = from.join(name);
        if let Err(error) = std::fs::rename(&source, to.join(name)) {
            // A file held open (Windows) stops the move part way: say where things are.
            return Err(Error::Refused(format!(
                "Moved {moved} of {} entries to {DEFAULT_FOLDER}; {} and the rest are still in {LEGACY_FOLDER}/: {error}",
                names.len(),
                name.to_string_lossy()
            )));
        }
    }
    std::fs::remove_dir(&from).map_err(|e| Error::File(from.clone(), e))?;
    Ok(names.len())
}

/// Whether a task folder of `project`, `.glint/tasks` or `tasks`, has a `task.md` with no
/// `task.json` next to it. Cheap: it reads no other checkout and no branch
/// ([`old_format_left`] does).
pub fn has_markdown_tasks(project: &Path) -> bool {
    [crate::DEFAULT_FOLDER, crate::LEGACY_FOLDER]
        .iter()
        .filter_map(|folder| std::fs::read_dir(project.join(folder)).ok())
        .flat_map(|entries| entries.flatten())
        .any(|entry| {
            entry.path().join(crate::TASK_FILE).is_file()
                && !entry.path().join(crate::json::FILE).exists()
        })
}

/// Whether `project` still has tasks in the old format that **Move Tasks to the New Format** takes
/// with this `config`: the same rule, so a notice never offers a move that does nothing. A project
/// whose tasks cannot be read has none to offer. Runs git.
pub fn old_format_left(project: &Path, config: &Config) -> bool {
    json::old_folders(config)
        .iter()
        .any(|base| json::old_tasks(project, config, base).is_ok_and(|tasks| !tasks.is_empty()))
}
