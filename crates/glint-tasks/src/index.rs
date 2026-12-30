//! Every task of a project, the copy of each that is live, and writing to that copy only.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use glint_project::git::Repository;

use crate::format::{self, FieldValue, SectionKind, Stage, TaskFile};
use crate::git::{Batch, join, prefix_of, tips};
use crate::{Config, Error, Result, TASK_FILE, format_number, number_of, slug_of};

/// Where a copy of a task is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the main checkout, on disk.
    Main,
    /// In a linked worktree, on disk.
    Worktree {
        /// The worktree's folder.
        path: PathBuf,
        /// Its branch; `None` when detached.
        branch: Option<String>,
    },
    /// In a worktree on another machine: a `task.md` task's files are read from its local mirror,
    /// a `task.json` task's folder stays in the main checkout ([`crate::guest`]).
    Machine {
        /// The machine's id.
        machine: String,
        /// The worktree's branch there.
        branch: String,
    },
    /// Committed on a branch.
    Branch {
        /// `glint/065-tasks-format`, `origin/glint/065-tasks-format`.
        name: String,
        /// A remote-tracking branch.
        remote: bool,
    },
}

/// A file of a task other than `task.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    /// The path inside the task's folder, with `/` between folders.
    pub path: String,
    /// Its size; `None` for a copy that is only on a branch.
    pub size: Option<u64>,
    /// When it last changed; `None` for a copy that is only on a branch.
    pub modified: Option<SystemTime>,
}

/// One task.
#[derive(Clone, Debug)]
pub struct Task {
    /// Its number.
    pub number: u32,
    /// Its folder's name, `065-tasks-format`.
    pub name: String,
    /// The live copy's `task.md`.
    pub file: TaskFile,
    /// The title, or the slug's words.
    pub title: String,
    /// The live copy's other files.
    pub artifacts: Vec<Artifact>,
    /// The copy that is live: the one that is read and written.
    pub live: Place,
    /// Every place a copy was seen, the live one included.
    pub places: Vec<Place>,
    /// What is wrong with it, for the person: the file's problems and a number used twice.
    pub problems: Vec<String>,
    /// Its branch is already in the project's base branch (merged on GitHub's site, by hand,
    /// or by Glint). This observation never changes the stage.
    pub merged: bool,
}

impl Task {
    /// The slug: the folder's name after `NNN-`.
    pub fn slug(&self) -> &str {
        slug_of(&self.name)
    }
}

/// A change to a task's `task.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A step that failed, with which step, where and what it said. A failed take turns Autostart
    /// off until the person retries.
    StepFailed(Box<crate::fix::Failure>),
    /// The failure was retried: `run.failed` and `run.retry` go.
    Retried,
    /// `stage`.
    Stage(Stage),
    /// `ready`.
    Ready(bool),
    /// Any front matter key.
    Field(String, FieldValue),
    /// A front matter key taken out (a role picker set back to the project's choice).
    Remove(String),
    /// A list item at the end of `## Decisions`.
    Decision(String),
    /// A dated list item at the end of `## Pain points` (today's date).
    PainPoint(String),
    /// A list item at the end of `## Open questions`.
    OpenQuestion(String),
    /// A line at the end of a template's `## Runs`.
    RunLine(String),
    /// The `## Runs` line of a run, by its number, replaced.
    SetRunLine(u32, String),
    /// An open finding of `## Review` marked moved to the task with this number.
    MoveFinding(String, u32),
}

impl Change {
    /// What changed, for a commit's subject: `to review`, `decision added`.
    pub fn summary(&self) -> String {
        match self {
            Change::StepFailed(_) => "failed".into(),
            Change::Retried => "retried".into(),
            Change::Stage(stage) => format!("to {stage}"),
            Change::Ready(true) => "plan ready".into(),
            Change::Ready(false) => "plan not ready".into(),
            Change::Field(key, _) => format!("{key} set"),
            Change::Remove(key) => format!("{key} removed"),
            Change::Decision(_) => "decision added".into(),
            Change::PainPoint(_) => "pain point added".into(),
            Change::OpenQuestion(_) => "open question added".into(),
            Change::RunLine(_) => "run added".into(),
            Change::SetRunLine(..) => "run closed".into(),
            Change::MoveFinding(_, to) => format!("finding moved to {}", format_number(*to)),
        }
    }

    /// `text` with the change made.
    pub fn apply(&self, text: &str) -> String {
        match self {
            // Only a failed take turns Autostart off: a push or a gate that failed leaves it.
            Change::StepFailed(failure) if failure.step.is_taking() => {
                format::set_field(text, "autostart", &FieldValue::Bool(false))
            }
            // A task.md keeps no record of a failure: the runner keeps it in memory.
            Change::StepFailed(_) | Change::Retried => text.to_owned(),
            Change::Stage(stage) => {
                let text =
                    format::set_field(text, "stage", &FieldValue::Text(stage.as_str().into()));
                // The day it reached Done, for the board's "Done · N this week"; a task that leaves
                // Done is not done on that day any more.
                if *stage == Stage::Done {
                    format::set_field(&text, "done", &FieldValue::Text(format::today()))
                } else {
                    format::remove_field(&text, "done")
                }
            }
            Change::Ready(ready) => format::set_field(text, "ready", &FieldValue::Bool(*ready)),
            Change::Field(key, value) => format::set_field(text, key, value),
            Change::Remove(key) => format::remove_field(text, key),
            Change::Decision(item) => format::add_item(text, SectionKind::Decisions, item),
            Change::PainPoint(item) => format::add_pain_point(text, &format::today(), item),
            Change::OpenQuestion(item) => format::add_item(text, SectionKind::OpenQuestions, item),
            Change::RunLine(line) => crate::runs::add_run_line(text, line),
            Change::SetRunLine(run, line) => crate::runs::set_run_line(text, *run, line),
            Change::MoveFinding(finding, to) => crate::roles::move_finding(text, finding, *to),
        }
    }
}

/// Every task of a project.
#[derive(Debug)]
pub struct Index {
    project: PathBuf,
    /// Where the project is inside its repository (empty when it is the repository's root),
    /// so the same folder is found in every worktree.
    subfolder: PathBuf,
    config: Config,
    tasks: Vec<Task>,
}

/// Where `project` is inside `repo`: the same folder of every worktree is the project there.
/// Empty when the project is the repository's root.
pub(crate) fn subfolder_in(repo: &Repository, project: &Path) -> PathBuf {
    repo.relative_path(project).unwrap_or_default()
}

/// Where one copy is and how to read it.
struct Copy {
    place: Place,
    /// The folder on disk.
    disk: Option<PathBuf>,
    /// The folder's tree id, for a copy on a branch.
    tree: Option<String>,
    /// Its `task.md`'s id, for a copy on a branch: branches that share the file read it once.
    blob: Option<String>,
}

impl Index {
    /// Lists every task of `project` (its main checkout) from disk, its worktrees and its
    /// branches.
    pub fn load(project: &Path, mut config: Config) -> Result<Index> {
        if let Some(source) = config.machine_source.take() {
            let found = (source.0)();
            config.machines.extend(found);
        }
        let subfolder = Repository::discover_with(project, config.git.clone())?
            .map(|repo| subfolder_in(&repo, project))
            .unwrap_or_default();
        let mut index = Index {
            project: project.to_path_buf(),
            subfolder,
            config,
            tasks: Vec::new(),
        };
        index.tasks = index.read_all()?;
        Ok(index)
    }

    /// The project's folder in the worktree `tree` of its repository.
    pub fn project_in(&self, tree: &Path) -> PathBuf {
        tree.join(&self.subfolder)
    }

    /// The project's main checkout.
    pub fn project(&self) -> &Path {
        &self.project
    }

    /// Every task, by number, then by folder name.
    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    /// The tasks with `number`: one, or several when the number is used twice.
    pub fn with_number(&self, number: u32) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |t| t.number == number)
    }

    /// The task folder of `task`'s live copy on disk; `None` when it is only on a branch.
    pub fn folder_of(&self, task: &Task) -> Option<PathBuf> {
        let checkout = match &task.live {
            Place::Machine { .. } if task.file.document.is_some() => self.project.clone(),
            Place::Main => self.project.clone(),
            Place::Worktree { path, .. } => path.join(&self.subfolder),
            Place::Machine { machine, branch } => self.mirror_of(machine, branch)?.to_path_buf(),
            Place::Branch { .. } => return None,
        };
        Some(checkout.join(&self.config.folder).join(&task.name))
    }

    /// The mirror here of the project's folder in the worktree of `task` on another machine, where
    /// the documents it links in the project are; `None` for a task that is on this one.
    pub fn mirror(&self, task: &Task) -> Option<&Path> {
        match &task.live {
            Place::Machine { machine, branch } => self.mirror_of(machine, branch),
            _ => None,
        }
    }

    /// The mirror of the worktree on `branch` of the machine `machine`.
    fn mirror_of(&self, machine: &str, branch: &str) -> Option<&Path> {
        self.config
            .machines
            .iter()
            .find(|copy| copy.machine == machine && copy.branch == branch)
            .map(|copy| copy.mirror.as_path())
    }

    /// Reloads the task `number`, or every task when `None`.
    pub fn refresh(&mut self, number: Option<u32>) -> Result<()> {
        let all = self.read_all()?;
        match number {
            None => self.tasks = all,
            Some(number) => {
                self.tasks.retain(|t| t.number != number);
                self.tasks
                    .extend(all.into_iter().filter(|t| t.number == number));
                self.tasks
                    .sort_by(|a, b| (a.number, &a.name).cmp(&(b.number, &b.name)));
            }
        }
        Ok(())
    }

    /// Change only the live copy. Leave the repository's index and history alone.
    pub fn write(&mut self, number: u32, change: &Change) -> Result<()> {
        let tasks: Vec<&Task> = self.with_number(number).collect();
        let task = match tasks.as_slice() {
            [task] => (*task).clone(),
            [] => {
                return Err(Error::Refused(format!(
                    "There is no task {}.",
                    format_number(number)
                )));
            }
            several => {
                let names: Vec<&str> = several.iter().map(|t| t.name.as_str()).collect();
                return Err(Error::Refused(format!(
                    "{} is used by {} folders: {}. Renumber one first.",
                    format_number(number),
                    names.len(),
                    names.join(", ")
                )));
            }
        };
        let Some(folder) = self.folder_of(&task) else {
            let branch = match &task.live {
                Place::Branch { name, .. } => name.clone(),
                _ => String::new(),
            };
            return Err(Error::Refused(format!(
                "{} is on {branch}, which has no worktree. Open its worktree to change it.",
                format_number(number)
            )));
        };
        if folder.join(crate::json::FILE).is_file() {
            crate::json::change(&folder, change)?;
            return self.refresh(Some(number));
        }
        let file = folder.join(TASK_FILE);
        let text = std::fs::read_to_string(&file)?;
        if let Place::Machine { machine, branch } = &task.live {
            // There first: the mirror only follows what the machine has.
            let copy = self
                .config
                .machines
                .iter()
                .find(|copy| &copy.machine == machine && &copy.branch == branch)
                .ok_or_else(|| Error::Refused(format!("{machine} is not set up.")))?;
            let relative = format!("{}/{}/{TASK_FILE}", self.config.git_folder(), task.name);
            let message = format!("Work: {} {}", format_number(number), change.summary());
            let written = (copy.write)(&relative, &|there| change.apply(there), &message).map_err(
                |source| Error::Machine {
                    machine: machine.clone(),
                    file: relative.clone(),
                    source,
                },
            )?;
            std::fs::write(&file, written)?;
            return self.refresh(Some(number));
        }
        let changed = change.apply(&text);
        std::fs::write(&file, changed)?;
        self.refresh(Some(number))
    }

    fn read_all(&self) -> Result<Vec<Task>> {
        let config = &self.config;
        let mut copies: BTreeMap<String, Vec<Copy>> = BTreeMap::new();
        for (name, disk) in disk_tasks(&self.project, config) {
            copies.entry(name).or_default().push(Copy {
                place: Place::Main,
                disk: Some(disk),
                tree: None,
                blob: None,
            });
        }
        let repo = Repository::discover_with(&self.project, config.git.clone())?;
        let Some(repo) = repo else {
            return Ok(self.build(copies, None, &BTreeMap::new(), &BTreeMap::new()));
        };
        let merged = merged_branches(&repo);
        for copy in &config.machines {
            for (name, disk) in disk_tasks(&copy.mirror, config) {
                copies.entry(name).or_default().push(Copy {
                    place: Place::Machine {
                        machine: copy.machine.clone(),
                        branch: copy.branch.clone(),
                    },
                    disk: Some(disk),
                    tree: None,
                    blob: None,
                });
            }
        }
        let mut trees = BTreeMap::new();
        for worktree in repo.linked_worktrees()? {
            if worktree.prunable {
                continue;
            }
            if let Some(branch) = &worktree.branch {
                trees.insert(branch.clone(), self.project_in(&worktree.path));
            }
            for (name, disk) in disk_tasks(&self.project_in(&worktree.path), config) {
                copies.entry(name).or_default().push(Copy {
                    place: Place::Worktree {
                        path: worktree.path.clone(),
                        branch: worktree.branch.clone(),
                    },
                    disk: Some(disk),
                    tree: None,
                    blob: None,
                });
            }
        }
        let folder = join(&prefix_of(&repo, &self.project), &config.git_folder());
        let mut batch = Batch::new(&repo);
        for tip in tips(&repo)? {
            let spec = format!("{}:{folder}", tip.commit);
            for entry in batch.tree(&spec)?.unwrap_or_default() {
                if !entry.is_dir || number_of(&entry.name).is_none() {
                    continue;
                }
                let task_blob = batch
                    .tree(&entry.oid)?
                    .unwrap_or_default()
                    .into_iter()
                    .find(|e| !e.is_dir && e.name == TASK_FILE)
                    .map(|e| e.oid);
                if let Some(blob) = task_blob {
                    copies.entry(entry.name.clone()).or_default().push(Copy {
                        place: Place::Branch {
                            name: tip.name.clone(),
                            remote: tip.remote,
                        },
                        disk: None,
                        tree: Some(entry.oid.clone()),
                        blob: Some(blob),
                    });
                }
            }
        }
        Ok(self.build(copies, Some(&mut batch), &merged, &trees))
    }

    fn build(
        &self,
        copies: BTreeMap<String, Vec<Copy>>,
        mut batch: Option<&mut Batch>,
        merged: &BTreeMap<String, String>,
        trees: &BTreeMap<String, PathBuf>,
    ) -> Vec<Task> {
        // Older tasks have no recorded start. Only a merge parent proves that
        // their tip came from a side branch. Read this history once, if needed.
        let parents = std::cell::OnceCell::new();
        let merged_tip = |branch: &str, start: Option<&str>| {
            let Some(tip) = merged.get(branch) else {
                return false;
            };
            if let Some(start) = start {
                return start != tip;
            }
            parents
                .get_or_init(|| merge_parents(&self.project, &self.config))
                .contains(tip)
        };
        let mut tasks = Vec::new();
        for (name, copies) in copies {
            let Some(number) = number_of(&name) else {
                continue;
            };
            if let Some(dir) = copies
                .iter()
                .filter(|c| c.place == Place::Main)
                .filter_map(|c| c.disk.as_ref())
                .find(|d| d.join(crate::json::FILE).is_file())
            {
                // A copy there without a record here, or of a machine that is not set up any more, is
                // none: the task is here then.
                let away = crate::json::read(dir).ok().and_then(|document| {
                    let (machine, _) = crate::guest::away(&document)?;
                    let branch = document["branch"].as_str()?;
                    let mirror = self.mirror_of(machine, branch)?;
                    Some((machine.to_owned(), branch.to_owned(), mirror))
                });
                let file = crate::json::task_in(dir, |branch, name| {
                    let tree = match &away {
                        Some((_, _, mirror)) => *mirror,
                        None => trees.get(branch)?,
                    };
                    Some(tree.join(crate::json::project_spec(
                        dir,
                        &self.project,
                        Path::new(name),
                    )?))
                });
                let live = match away {
                    Some((machine, branch, _)) => Place::Machine { machine, branch },
                    None => Place::Main,
                };
                if file
                    .document
                    .as_ref()
                    .is_some_and(|v| v["run"]["empty"] == true)
                {
                    continue;
                }
                let is_merged = file.document.as_ref().is_some_and(|v| {
                    v["pull_request"]["state"] == "merged"
                        || file
                            .fields
                            .branch
                            .as_ref()
                            .is_some_and(|b| merged_tip(b, v["branch_start"].as_str()))
                });
                let mut artifacts = disk_artifacts(dir);
                artifacts.retain(|a| {
                    !matches!(
                        a.path.as_str(),
                        "task.json.lock"
                            | "task.json.owner"
                            | "task.md.old"
                            | "task.json"
                            | "description.md"
                            | "notes.md"
                            | "task.md"
                    )
                });
                tasks.push(Task {
                    number,
                    title: file.title_or_slug(slug_of(&name)),
                    problems: file.problems.iter().map(ToString::to_string).collect(),
                    file,
                    name,
                    artifacts,
                    places: if live == Place::Main {
                        vec![Place::Main]
                    } else {
                        vec![live.clone(), Place::Main]
                    },
                    live,
                    merged: is_merged,
                });
                continue;
            }
            let mut read = |copy: &Copy| -> Option<String> {
                if let Some(disk) = &copy.disk {
                    return std::fs::read_to_string(disk.join(TASK_FILE)).ok();
                }
                let blob = copy.blob.as_ref()?;
                batch.as_deref_mut()?.text(blob).ok().flatten()
            };
            // The task's branch, from the copies that can say: a worktree's, the main
            // checkout's, then any branch's.
            let disk_first = copies
                .iter()
                .filter(|c| matches!(c.place, Place::Machine { .. }))
                .chain(
                    copies
                        .iter()
                        .filter(|c| matches!(c.place, Place::Worktree { .. })),
                )
                .chain(copies.iter().filter(|c| c.place == Place::Main))
                .chain(
                    copies
                        .iter()
                        .filter(|c| matches!(c.place, Place::Branch { .. })),
                );
            let mut branch = None;
            let mut start = None;
            for copy in disk_first {
                if let Some(text) = read(copy)
                    && let fields = TaskFile::parse(&text).fields
                    && let Some(b) = fields.branch
                {
                    start = fields
                        .other
                        .into_iter()
                        .find(|(key, _)| key == "branch_start")
                        .map(|(_, value)| value);
                    branch = Some(b);
                    break;
                }
            }
            let is_merged = branch
                .as_ref()
                .is_some_and(|b| merged_tip(b, start.as_deref()));
            let live = if is_merged {
                // A merged branch is no longer where the task lives: the main checkout has its work
                // now.
                copies
                    .iter()
                    .find(|c| c.place == Place::Main)
                    .or_else(|| live_copy(&copies, branch.as_deref()))
            } else {
                live_copy(&copies, branch.as_deref())
            };
            let Some(live) = live else {
                continue;
            };
            let text = read(live).unwrap_or_default();
            let file = TaskFile::parse(&text);
            let artifacts = match (&live.disk, &live.tree, batch.as_deref_mut()) {
                (Some(disk), _, _) => disk_artifacts(disk),
                (None, Some(tree), Some(batch)) => batch
                    .files(tree)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|path| path != TASK_FILE)
                    .map(|path| Artifact {
                        path,
                        size: None,
                        modified: None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let mut places: Vec<Place> = Vec::new();
            for copy in &copies {
                if !places.contains(&copy.place) {
                    places.push(copy.place.clone());
                }
            }
            tasks.push(Task {
                number,
                title: file.title_or_slug(slug_of(&name)),
                problems: file.problems.iter().map(ToString::to_string).collect(),
                file,
                name,
                artifacts,
                live: live.place.clone(),
                places,
                merged: is_merged,
            });
        }
        // One number on two folders: both are listed, each saying so.
        let names: Vec<(u32, String)> = tasks.iter().map(|t| (t.number, t.name.clone())).collect();
        for task in &mut tasks {
            for (number, other) in &names {
                if *number == task.number && *other != task.name {
                    task.problems.push(format!(
                        "{} is also used by {other}",
                        format_number(task.number)
                    ));
                }
            }
        }
        tasks.sort_by(|a, b| (a.number, &a.name).cmp(&(b.number, &b.name)));
        tasks
    }
}

/// The live copy: the worktree on the task's branch, else that branch (local, then
/// remote-tracking), else the main checkout. A task none of these has is live where it was
/// seen first: a worktree, a local branch, a remote-tracking one.
fn live_copy<'a>(copies: &'a [Copy], branch: Option<&str>) -> Option<&'a Copy> {
    // A worktree on another machine is where its branch's work goes on.
    let on_machine = |copy: &&Copy| match (&copy.place, branch) {
        (Place::Machine { branch: b, .. }, Some(want)) => b == want,
        _ => false,
    };
    let on_branch = |copy: &&Copy| match (&copy.place, branch) {
        (
            Place::Worktree {
                branch: Some(b), ..
            },
            Some(want),
        ) => b == want,
        _ => false,
    };
    let local = |copy: &&Copy| match (&copy.place, branch) {
        (
            Place::Branch {
                name,
                remote: false,
            },
            Some(want),
        ) => name == want,
        _ => false,
    };
    let remote = |copy: &&Copy| match (&copy.place, branch) {
        (Place::Branch { name, remote: true }, Some(want)) => {
            name.split_once('/').is_some_and(|(_, rest)| rest == want)
        }
        _ => false,
    };
    copies
        .iter()
        .find(on_machine)
        .or_else(|| copies.iter().find(on_branch))
        .or_else(|| copies.iter().find(local))
        .or_else(|| copies.iter().find(remote))
        .or_else(|| copies.iter().find(|c| c.place == Place::Main))
        .or_else(|| {
            copies
                .iter()
                .find(|c| matches!(c.place, Place::Worktree { .. }))
        })
        .or_else(|| {
            copies
                .iter()
                .find(|c| matches!(c.place, Place::Branch { remote: false, .. }))
        })
        .or_else(|| copies.first())
}

fn merge_parents(project: &Path, config: &Config) -> HashSet<String> {
    let Some(repo) = Repository::discover_with(project, config.git.clone())
        .ok()
        .flatten()
    else {
        return HashSet::new();
    };
    let Ok(Some(base)) = repo.default_base() else {
        return HashSet::new();
    };
    let Ok(out) = repo.run(["log", "--first-parent", "--merges", "--format=%P", &base]) else {
        return HashSet::new();
    };
    String::from_utf8_lossy(&out)
        .lines()
        .flat_map(|line| line.split_whitespace().skip(1))
        .map(str::to_owned)
        .collect()
}

/// The local branches whose tips are in the project's base branch (`main`, or
/// `origin/main` when there is no local one). A branch at the base's own commit made no work
/// of its own and is left out. Empty when git cannot say.
fn merged_branches(repo: &Repository) -> BTreeMap<String, String> {
    let Ok(Some(base)) = repo.default_base() else {
        return BTreeMap::new();
    };
    let Ok(base_commit) = repo.run(["rev-parse", "--verify", "-q", &format!("{base}^{{commit}}")])
    else {
        return BTreeMap::new();
    };
    let base_commit = String::from_utf8_lossy(&base_commit).trim().to_owned();
    let Ok(out) = repo.run([
        "for-each-ref",
        &format!("--merged={base}"),
        "--format=%(objectname) %(refname:short)",
        "refs/heads",
    ]) else {
        return BTreeMap::new();
    };
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(commit, name)| *commit != base_commit && *name != base)
        .map(|(commit, name)| (name.to_owned(), commit.to_owned()))
        .collect()
}

/// The task folders on disk in `checkout`: name and path, for folders with a `task.md`.
pub(crate) fn disk_tasks(checkout: &Path, config: &Config) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(checkout.join(&config.folder)) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, path)| {
            number_of(name).is_some()
                && (path.join(TASK_FILE).is_file() || path.join(crate::json::FILE).is_file())
        })
        .collect();
    found.sort();
    found
}

/// Every file below `folder` but its `task.md`, with size and time.
fn disk_artifacts(folder: &Path) -> Vec<Artifact> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(folder.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                // A link can lead back up; each real folder is walked once.
                if let Ok(real) = std::fs::canonicalize(entry.path())
                    && seen.insert(real)
                {
                    stack.push((entry.path(), path));
                }
            } else if !crate::rounds::is_output(&path) && path != TASK_FILE {
                let meta = entry.metadata().ok();
                out.push(Artifact {
                    path,
                    size: meta.as_ref().map(|m| m.len()),
                    modified: meta.and_then(|m| m.modified().ok()),
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Commits `paths` alone (`git commit --only`): what else is staged stays staged.
pub(crate) fn commit_only(repo: &Repository, message: &str, paths: &[String]) -> Result<()> {
    let mut args = vec![
        "commit".to_owned(),
        "--only".to_owned(),
        "-m".to_owned(),
        message.to_owned(),
        "--".to_owned(),
    ];
    args.extend(paths.iter().cloned());
    repo.run(&args)?;
    Ok(())
}
