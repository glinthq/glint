//! Task numbers: the next free one in the task folder, a new task's folder, and the folder a number
//! names.

use std::path::{Path, PathBuf};

use crate::{Config, Error, Result, format_number, number_of};

/// Count only task directories. A branch cannot reserve a local task number.
pub fn next_number(project: &Path, config: &Config) -> Result<u32> {
    let entries = match std::fs::read_dir(project.join(&config.folder)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(1),
        Err(e) => return Err(e.into()),
    };
    let mut max = 0;
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some(n) = number_of(&entry.file_name().to_string_lossy())
        {
            max = max.max(n);
        }
    }
    max.checked_add(1)
        .ok_or_else(|| Error::Refused("No task numbers left".into()))
}

/// Whether the task folder at `folder` has a folder numbered `number` (`NNN-…`).
fn number_taken(folder: &Path, number: u32) -> bool {
    let prefix = format!("{}-", format_number(number));
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
    })
}

/// Makes the empty folder of a new task titled `title` in `project`'s main checkout, with the
/// next number. Two tasks made at once (two quick clicks on "+") get different numbers: a
/// number whose folder appeared meanwhile is passed over, and the folder is made only if it is
/// not there, so a task is never written over.
pub fn claim(project: &Path, config: &Config, title: &str) -> Result<(u32, PathBuf)> {
    let tasks = project.join(&config.folder);
    let mut number = next_number(project, config)?;
    std::fs::create_dir_all(&tasks).map_err(|e| Error::File(tasks.clone(), e))?;
    loop {
        if !number_taken(&tasks, number) {
            let folder = tasks.join(crate::folder_name(number, title));
            match std::fs::create_dir(&folder) {
                Ok(()) => return Ok((number, folder)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(Error::File(folder, e)),
            }
        }
        number = number
            .checked_add(1)
            .ok_or_else(|| Error::Refused("No task numbers left".into()))?;
    }
}

/// The one task folder in `checkout` with `number`, by name.
pub(crate) fn folder_with(checkout: &Path, config: &Config, number: u32) -> Result<String> {
    let mut found: Vec<String> = std::fs::read_dir(checkout.join(&config.folder))
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| number_of(name) == Some(number))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(Error::Refused(format!(
            "There is no task {} in {}.",
            format_number(number),
            checkout.join(&config.folder).display()
        ))),
        _ => Err(Error::Refused(format!(
            "{} is used by {} folders: {}.",
            format_number(number),
            found.len(),
            found.join(", ")
        ))),
    }
}
