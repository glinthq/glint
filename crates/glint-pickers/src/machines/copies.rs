//! A `task.json` task on a machine paired by code: its folder stays here and the agent there works
//! with a copy ([`glint_tasks::guest`]). This takes such a task there, exchanges what happened on
//! both sides, and removes the copy when the task leaves.
//!
//! Every function here is blocking and goes over the network.

use std::path::{Path, PathBuf};

use glint_platform::remote::{self, Carrier, Command, Machine};
use glint_settings::settings::MachineSettings;
use glint_tasks::guest::{self, Document, FileThere};
use glint_tasks::{Error, MachineError};
use serde::{Deserialize, Serialize};

use super::{Placed, Refusal, git_on, machine_of, mirror_of, remove_there, write_record};

/// Where the exchanges of a task keep what they remember, beside its record.
const KEPT: &str = "exchange";

/// A task's copy on another machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyThere {
    /// The copy's id, new each time the task is put on a machine.
    pub guest: String,
    /// The copy's folder there, in full, as that machine writes it: the agent's `GLINT_TASK`.
    pub folder: String,
    /// The task's worktree there, in full.
    pub checkout: String,
}

/// What an exchange needs beside the task's record.
pub struct Exchange<'a> {
    /// The project's main checkout here.
    pub project: &'a Path,
    /// Glint's data folder.
    pub data: &'a Path,
    /// The folder of the tasks in the project (`.glint/tasks`).
    pub tasks: &'a Path,
    /// The machine.
    pub settings: &'a MachineSettings,
    /// The local `ssh`.
    pub ssh: &'a Path,
}

/// The copy there, as [`glint_tasks::guest`] reads and writes it.
struct Reached<'a> {
    machine: &'a Machine,
    copy: &'a CopyThere,
}

impl Reached<'_> {
    fn stat(&self, path: &str) -> Result<Vec<FileThere>, MachineError> {
        let text = self.machine.stat_text(path)?;
        text.lines()
            .map(|line| Ok(serde_json::from_str(line)?))
            .collect()
    }

    /// The path of `below`, with `/` between its folders, in `folder` there.
    fn path(&self, folder: &str, below: &str) -> String {
        self.machine
            .join(folder, &below.split('/').collect::<Vec<_>>())
    }
}

impl guest::Far for Reached<'_> {
    fn list(&self) -> Result<Vec<FileThere>, MachineError> {
        self.stat(&self.copy.folder)
    }

    fn find(&self, path: &str) -> Result<Option<FileThere>, MachineError> {
        let found = self.stat(&self.path(&self.copy.checkout, path))?;
        Ok(found.into_iter().next().map(|file| FileThere {
            name: path.to_owned(),
            ..file
        }))
    }

    fn read(&self, file: &Document) -> Result<Option<Vec<u8>>, MachineError> {
        let path = match file {
            Document::Task(name) => self.path(&self.copy.folder, name),
            Document::Project(path) => self.path(&self.copy.checkout, path),
        };
        Ok(self.machine.read_file(&path)?)
    }

    fn journal(&self) -> Result<Vec<u8>, MachineError> {
        let path = self.path(&self.copy.folder, guest::JOURNAL);
        Ok(self.machine.read_file(&path)?.unwrap_or_default())
    }

    fn receive(&self, bundle: &[u8]) -> Result<Vec<u8>, MachineError> {
        let command = Command::new(glint_link::host::OWN_GLINT)
            .args(["task", "receive"])
            .env("GLINT_TASK", self.copy.folder.clone());
        Ok(self.machine.run_with_input(&command, bundle)?.stdout)
    }
}

/// Whether the task `name` of `project` is a `task.json` one: it keeps its folder here.
pub fn keeps_its_folder(project: &Path, tasks: &Path, name: &str) -> bool {
    project
        .join(tasks)
        .join(name)
        .join(glint_tasks::json::FILE)
        .is_file()
}

/// A failure of the task's files as what it is of the machine: one that does not answer is no
/// failure of a step.
fn refusal(error: Error) -> Refusal {
    if let Error::Machine { source, .. } = &error {
        match source.downcast_ref::<remote::Error>() {
            Some(remote::Error::Unreachable(why)) => return Refusal::Unreachable(why.clone()),
            Some(remote::Error::VersionsDiffer(theirs)) => {
                return Refusal::VersionsDiffer(theirs.clone());
            }
            _ => {}
        }
    }
    Refusal::Failed(error.to_string())
}

fn here(exchange: &Exchange, placed: &Placed, dir: &Path) -> Result<guest::Here, Refusal> {
    let copy = placed
        .copy
        .as_ref()
        .ok_or_else(|| Refusal::Failed(format!("{} has no copy there.", placed.task)))?;
    let me = glint_base::link::me(exchange.data).map_err(|e| Refusal::Failed(e.to_string()))?;
    Ok(guest::Here {
        dir: exchange.project.join(exchange.tasks).join(&placed.task),
        project: exchange.project.to_path_buf(),
        kept: dir.join(KEPT),
        mirror: mirror_of(dir),
        about: guest::About {
            sender: me.info().key.to_hex(),
            guest: copy.guest.clone(),
            machine: exchange.settings.shown_name().to_owned(),
            checkout: copy.checkout.clone(),
            depth: exchange.tasks.components().count() + 1,
        },
    })
}

/// Whether the task's folder here says that it is in the copy `placed` names.
fn is_in(here: &guest::Here) -> bool {
    glint_tasks::json::read(&here.dir)
        .is_ok_and(|document| guest::away(&document).is_some_and(|(_, id)| id == here.about.guest))
}

/// Puts a copy of the task on the machine and writes its record: `placed` with the copy in it.
/// `edit` changes the task here in the same save that says where it is.
pub(super) fn place(
    exchange: &Exchange,
    machine: &Machine,
    mut placed: Placed,
    dir: &Path,
    edit: impl FnOnce(&mut serde_json::Value) -> glint_tasks::Result<()>,
) -> Result<Placed, Refusal> {
    if !matches!(machine.carrier, Carrier::Link { .. }) {
        return Err(Refusal::NoGlint);
    }
    let project = machine.absolute(&placed.project)?;
    let folder: Vec<&str> = guest::FOLDER
        .split('/')
        .chain([placed.task.as_str()])
        .collect();
    placed.copy = Some(CopyThere {
        guest: guest::new_id(),
        folder: machine.join(&project, &folder),
        checkout: machine.absolute(&placed.worktree)?,
    });
    let here = here(exchange, &placed, dir)?;
    // The chat of the task has this folder here before anything is read into it.
    std::fs::create_dir_all(&here.mirror).map_err(|e| Refusal::Failed(e.to_string()))?;
    let Some(copy) = &placed.copy else {
        return Err(Refusal::NoGlint);
    };
    guest::place(&here, &placed.machine, &Reached { machine, copy }, edit).map_err(refusal)?;
    write_record(dir, &placed).map_err(|error| Refusal::Failed(error.to_string()))?;
    Ok(placed)
}

/// Brings the task here and there together ([`guest::exchange`]); `true` when it changed here. A
/// copy that somebody removed there is put there again. A task that is no longer in that copy is
/// left alone.
pub fn exchange(exchange: &Exchange, placed: &Placed, dir: &Path) -> Result<bool, Refusal> {
    let here = here(exchange, placed, dir)?;
    if !is_in(&here) {
        return Ok(false);
    }
    let Some(copy) = &placed.copy else {
        return Ok(false);
    };
    let machine = machine_of(placed, exchange.settings, exchange.ssh);
    let far = Reached {
        machine: &machine,
        copy,
    };
    match guest::exchange(&here, &far) {
        Ok(done) => Ok(done.here),
        // Moved or ended while this exchange went on, or waited for another one.
        Err(_) if !is_in(&here) => Ok(false),
        Err(Error::CopyGone { .. }) => {
            log::warn!(
                "machines: the copy of {} on {} was gone; it is put there again",
                placed.task,
                placed.machine
            );
            place(exchange, &machine, placed.clone(), dir, |_| Ok(())).map(|_| true)
        }
        Err(error) => Err(refusal(error)),
    }
}

/// The task leaves the machine for good, merged or deleted: the last exchange, then its worktree
/// and its copy there and its record here go, and the task is here again. An error names what is
/// left there; the task has left all the same.
pub fn leave(
    exchange_: &Exchange,
    placed: &Placed,
    dir: &Path,
    force: bool,
) -> Result<(), Refusal> {
    if placed.copy.is_some()
        && let Err(why) = exchange(exchange_, placed, dir)
    {
        log::warn!("machines: the last exchange of {}: {why}", placed.task);
    }
    let machine = machine_of(placed, exchange_.settings, exchange_.ssh);
    // The task is here first: another exchange would put a copy that is gone there again.
    if let Some(copy) = &placed.copy {
        let folder = exchange_.project.join(exchange_.tasks).join(&placed.task);
        if folder.is_dir() {
            guest::end(&folder, &copy.guest).map_err(refusal)?;
        }
    }
    remove_there(&machine, placed, dir, force)
}

/// Follows a task folder that got another name here while the task is there: its record goes with
/// it. `None` when no task here is in that copy any more: it was deleted.
pub fn follow(exchange: &Exchange, placed: &Placed, dir: &Path) -> Option<(Placed, PathBuf)> {
    let id = &placed.copy.as_ref()?.guest;
    let folders = std::fs::read_dir(exchange.project.join(exchange.tasks)).ok()?;
    let name = folders.flatten().find_map(|folder| {
        let document = glint_tasks::json::read(&folder.path()).ok()?;
        guest::away(&document)
            .is_some_and(|(_, theirs)| theirs == id)
            .then(|| folder.file_name().to_str().map(str::to_owned))
            .flatten()
    })?;
    let placed = Placed {
        task: name,
        ..placed.clone()
    };
    let to = super::task_dir(exchange.data, exchange.project, &placed.task);
    let moved = std::fs::rename(dir, &to).and_then(|()| write_record(&to, &placed));
    if let Err(error) = moved {
        log::warn!("machines: could not follow {}: {error}", placed.task);
    }
    Some((placed, to))
}

/// When the last exchange of the task with its machine ended, from its folder in Glint's data.
pub fn last_exchange(dir: &Path) -> Option<std::time::SystemTime> {
    guest::last_exchange(&dir.join(KEPT))
}

/// What a new branch there does not have: the commits of `project`'s branch that are not in `base`
/// (`origin/main`), as this machine knows it.
pub(super) fn unpushed(
    project: &Path,
    base: &str,
    git: &glint_project::git::GitOptions,
) -> Option<u32> {
    let repo = glint_project::git::Repository::discover_with(project, git.clone())
        .ok()
        .flatten()?;
    let count = repo
        .run(["rev-list", "--count", &format!("{base}..HEAD")])
        .ok()?;
    String::from_utf8_lossy(&count)
        .trim()
        .parse()
        .ok()
        .filter(|n| *n > 0)
}

/// The commit the worktree there is at.
pub(super) fn head_there(machine: &Machine, worktree: &str) -> Result<String, remote::Error> {
    let head = git_on(machine).run(worktree, ["rev-parse", "HEAD"])?;
    Ok(head.trim().to_owned())
}

/// Removes the copy there.
pub(super) fn remove_copy(machine: &Machine, copy: &CopyThere) -> Result<(), remote::Error> {
    machine.remove_dir(&copy.folder)
}
