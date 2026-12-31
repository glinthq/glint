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
    /// The folder of the tasks here that the task's own is in (`.glint/tasks`), from the project.
    /// The settings may name another one later: the task stays where it is.
    pub tasks: PathBuf,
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
    /// How the project's git runs.
    pub git: &'a glint_project::git::GitOptions,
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
        dir: exchange.project.join(&copy.tasks).join(&placed.task),
        project: exchange.project.to_path_buf(),
        kept: dir.join(KEPT),
        mirror: mirror_of(dir),
        about: guest::About {
            sender: me.info().key.to_hex(),
            guest: copy.guest.clone(),
            machine: exchange.settings.shown_name().to_owned(),
            checkout: copy.checkout.clone(),
            depth: copy.tasks.components().count() + 1,
        },
        git: exchange.git.clone(),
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
        tasks: exchange.tasks.to_path_buf(),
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
    let far = Reached { machine, copy };
    guest::place(&here, &placed.machine, &far, edit).map_err(refusal)?;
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
            match guest::place_again(&here, &far) {
                Err(_) if !is_in(&here) => Ok(false),
                done => done.map(|()| true).map_err(refusal),
            }
        }
        Err(error) => Err(refusal(error)),
    }
}

/// The copy an earlier take of the task made on `machine`, when the task is still in it.
pub(super) fn made_before(
    exchange: &Exchange,
    before: &Placed,
    dir: &Path,
    machine: &str,
) -> Option<CopyThere> {
    let copy = before.copy.clone()?;
    let here = here(exchange, before, dir).ok()?;
    (before.machine == machine && is_in(&here)).then_some(copy)
}

/// The task leaves the machine for good, merged or deleted: the last exchange, then its worktree
/// and its copy there and its record here go, and the task is here again. An error names what is
/// left there; the task has left all the same. When the last exchange failed the copy stays: it has
/// what the agent did that is not here.
pub fn leave(
    exchange_: &Exchange,
    placed: &Placed,
    dir: &Path,
    force: bool,
) -> Result<(), Refusal> {
    let unread = placed
        .copy
        .as_ref()
        .and_then(|copy| Some((copy, exchange(exchange_, placed, dir).err()?)));
    let machine = machine_of(placed, exchange_.settings, exchange_.ssh);
    // The task is here first: another exchange would put a copy that is gone there again.
    if let Some(copy) = &placed.copy {
        let folder = exchange_.project.join(&copy.tasks).join(&placed.task);
        if folder.is_dir() {
            guest::end(&folder, &copy.guest).map_err(refusal)?;
        }
    }
    let Some((copy, why)) = unread else {
        return remove_there(&machine, placed, dir, force);
    };
    let without_copy = Placed {
        copy: None,
        ..placed.clone()
    };
    let removed = remove_there(&machine, &without_copy, dir, force);
    Err(Refusal::Failed(format!(
        "What the agent did last could not be read, and is in {}: {}",
        copy.folder,
        removed.err().unwrap_or(why)
    )))
}

/// Where a task that has a copy on another machine is here.
pub enum Whereabouts {
    /// Its folder is where its record says, or it was found under another name or in another
    /// folder of tasks, and its record followed it.
    Here(Box<Placed>, PathBuf),
    /// No task here is in that copy any more, and its folder is gone: it was deleted.
    Deleted,
    /// Its folder is not where it was, and nothing says that it was deleted.
    Unknown,
}

/// Looks for the task of `placed` here. It counts as deleted only when its folder of tasks is there
/// and no task that cannot be read may be the one: the folder may be on its way to another place.
pub fn whereabouts(exchange: &Exchange, placed: &Placed, dir: &Path) -> Whereabouts {
    let Some(copy) = &placed.copy else {
        return Whereabouts::Unknown;
    };
    if keeps_its_folder(exchange.project, &copy.tasks, &placed.task) {
        return Whereabouts::Here(Box::new(placed.clone()), dir.to_path_buf());
    }
    let mut roots = vec![
        exchange.project.join(&copy.tasks),
        exchange.project.join(exchange.tasks),
    ];
    roots.extend(glint_tasks::json::task_roots(exchange.project));
    let mut sure = roots[0].is_dir() && !roots[0].join(&placed.task).exists();
    for root in &roots {
        let folders = match std::fs::read_dir(root) {
            Ok(folders) => folders,
            Err(error) => {
                sure &= error.kind() == std::io::ErrorKind::NotFound;
                continue;
            }
        };
        for folder in folders {
            let Ok(folder) = folder else {
                sure = false;
                continue;
            };
            if !folder.path().join(glint_tasks::json::FILE).is_file() {
                continue;
            }
            let Ok(document) = glint_tasks::json::read(&folder.path()) else {
                let text = std::fs::read(folder.path().join(glint_tasks::json::FILE));
                sure &=
                    text.is_ok_and(|text| !String::from_utf8_lossy(&text).contains(&*copy.guest));
                continue;
            };
            let theirs = guest::away(&document).is_some_and(|(_, id)| id == copy.guest);
            if theirs
                && let Ok(tasks) = root.strip_prefix(exchange.project)
                && let Some(name) = folder.file_name().to_str()
            {
                return followed(exchange, placed, copy, dir, tasks, name);
            }
        }
    }
    if sure {
        Whereabouts::Deleted
    } else {
        Whereabouts::Unknown
    }
}

/// The task's folder is now `tasks/name` here: its record goes with it.
fn followed(
    exchange: &Exchange,
    placed: &Placed,
    copy: &CopyThere,
    dir: &Path,
    tasks: &Path,
    name: &str,
) -> Whereabouts {
    let placed = Placed {
        task: name.to_owned(),
        copy: Some(CopyThere {
            tasks: tasks.to_path_buf(),
            ..copy.clone()
        }),
        ..placed.clone()
    };
    let to = super::task_dir(exchange.data, exchange.project, &placed.task);
    let moved = if to == dir {
        Ok(())
    } else {
        std::fs::rename(dir, &to)
    };
    if let Err(error) = moved.and_then(|()| write_record(&to, &placed)) {
        log::warn!("machines: could not follow {}: {error}", placed.task);
        return Whereabouts::Unknown;
    }
    Whereabouts::Here(Box::new(placed), to)
}

/// When the last exchange of the task with its machine ended, from its folder in Glint's data.
pub fn last_exchange(dir: &Path) -> Option<std::time::SystemTime> {
    guest::last_exchange(&dir.join(KEPT))
}

/// The commits of `project`'s branch that are on no branch of `origin`, as this machine knows it:
/// no agent there can have them.
pub(super) fn unpushed(project: &Path, git: &glint_project::git::GitOptions) -> Option<u32> {
    let repo = glint_project::git::Repository::discover_with(project, git.clone())
        .ok()
        .flatten()?;
    let count = repo
        .run(["rev-list", "--count", "HEAD", "--not", "--remotes=origin"])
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
