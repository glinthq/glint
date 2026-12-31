//! Task chats on another machine over SSH or a link to Glint there: what the runner does there, off
//! the UI thread.
//!
//! - **Reaching a machine.** [`reach`] asks a machine of `glint.machines` its system and
//!   shell once and keeps the answer in `<data>/machines/<id>.json`; every command there is
//!   quoted for it ([`glint_platform::remote`]).
//! - **Taking a task there** ([`take_there`]): the project is cloned there from `origin`, or
//!   fetched; a worktree on the task's branch is made there from `origin/<base>`; the task's folder
//!   is written and committed there, as `take` does locally; the worktree's setup runs there; the
//!   main checkout's copy goes.
//! - **The mirror.** Each task there has a folder here,
//!   `<data>/machines/projects/<project id>/<task folder>/`, with its record
//!   (`glint-machine.json`: the machine, the branch, the folders there) and a mirror of the
//!   task's folder (`checkout/<tasks>/<task folder>/`). [`sync`] reads the files there into
//!   the mirror; the index reads the mirror as it reads a worktree ([`machine_copies`]),
//!   and a change is written and committed there first.
//! - **A `task.json` task** keeps its folder here, and a copy of it goes to the machine instead
//!   ([`copies`]): nothing of it is committed there, and its mirror holds only the documents it
//!   links in the project.
//! - **The branch comes back through `origin`** ([`push_there`]); after the merge the
//!   worktree there and the mirror go ([`remove_there`]).
//!
//! An ordinary chat goes to a machine in a way of its own ([`chats`]).
//!
//! Every function here is blocking and most go over the network.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use glint_agent::remote::Remote;
use glint_platform::Platform;
use glint_platform::remote::{self, Command, Machine, Shell};
use glint_project::git::remote_machine::{self, Git};
use glint_settings::settings::{MachineKind, MachineSettings};
use serde::{Deserialize, Serialize};

pub mod chats;
pub mod copies;

use glint_base::known_machines::{Known, machines_dir, platform_name, platform_of, remember};

/// The record of a task on another machine, beside its mirror.
pub const RECORD: &str = "glint-machine.json";

/// The folder under a task's mirror folder that mirrors the project's folder there.
const CHECKOUT: &str = "checkout";

/// A task on another machine: where it is there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    /// The machine's id (`glint.machines`).
    pub machine: String,
    /// The task's folder name (`065-tasks-format`).
    pub task: String,
    /// The task's branch (`glint/065-tasks-format`).
    pub branch: String,
    /// The project's folder there.
    pub project: String,
    /// The task's worktree there.
    pub worktree: String,
    /// Its system and shell, as they were when it was taken.
    pub shell: String,
    /// The copy of a `task.json` task there; `None` for a `task.md` one, whose files are in the
    /// worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<copies::CopyThere>,
    /// The worktree's setup there did not end well yet: the next take goes on from here. Only for
    /// a task with a copy, which its fixer there works with meanwhile.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
}

/// Why a machine cannot take a task now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The project has no `origin` both machines reach: its tasks run only here.
    NoOrigin,
    /// The machine did not answer, with `ssh`'s reason.
    Unreachable(String),
    /// A step there failed.
    Failed(String),
    /// A step there failed, with what ran and what it said: a fixer can be told.
    Step(Box<glint_tasks::fix::Failure>),
    /// The Glint there runs another version: its version.
    VersionsDiffer(String),
    /// There is no Glint on the machine, which a `task.json` task needs.
    NoGlint,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoOrigin => write!(
                f,
                "The project has no origin remote, so its tasks run only on this machine."
            ),
            Refusal::Unreachable(why) | Refusal::Failed(why) => write!(f, "{why}"),
            Refusal::Step(failure) => write!(f, "{}", failure.summary()),
            Refusal::NoGlint => write!(
                f,
                "There is no Glint on that machine, which this task needs. Connect it by code."
            ),
            Refusal::VersionsDiffer(theirs) => write!(
                f,
                "The Glint there runs version {theirs}, this one {}. Update the older one.",
                glint_link::VERSION
            ),
        }
    }
}

impl std::error::Error for Refusal {}

impl Refusal {
    /// A failure of `step`, run as `command` in `folder` there, from what the machine said. The
    /// machine is named by [`Refusal::on`]; a lost machine stays lost.
    fn of_step(
        step: glint_tasks::fix::Step,
        folder: &str,
        command: String,
        error: remote::Error,
    ) -> Refusal {
        let (output, code) = match error {
            remote::Error::Unreachable(why) => return Refusal::Unreachable(why),
            remote::Error::VersionsDiffer(why) => return Refusal::VersionsDiffer(why),
            remote::Error::Failed { code, stderr } => (stderr, code),
            other => (other.to_string(), None),
        };
        Refusal::Step(Box::new(glint_tasks::fix::Failure::new(
            step, "", folder, command, &output, code,
        )))
    }

    /// The refusal with its failure said to be of `settings`' machine.
    pub fn on(self, settings: &MachineSettings) -> Refusal {
        match self {
            Refusal::Step(mut failure) => {
                failure.machine = settings.id.clone();
                failure.machine_name = settings.shown_name().to_owned();
                Refusal::Step(failure)
            }
            other => other,
        }
    }
}

/// The clone step's failure, for the machine's folder for projects `folder`: with the command that
/// ran, or with none when the folder was refused before git ran.
fn clone_refused(folder: &str, error: remote_machine::ProjectError) -> Refusal {
    use remote_machine::ProjectError;
    let (folder, command, error) = match error {
        ProjectError::Git {
            folder,
            command,
            source,
        } => (folder, command, source),
        ProjectError::Machine(error) => (folder.to_owned(), String::new(), error),
        refused @ (ProjectError::NoName { .. } | ProjectError::OtherRepository { .. }) => (
            folder.to_owned(),
            String::new(),
            remote::Error::Failed {
                code: None,
                stderr: refused.to_string(),
            },
        ),
    };
    Refusal::of_step(glint_tasks::fix::Step::Clone, &folder, command, error)
}

impl From<remote_machine::ProjectError> for Refusal {
    fn from(error: remote_machine::ProjectError) -> Self {
        use remote_machine::ProjectError;
        match error {
            ProjectError::Git { source, .. } | ProjectError::Machine(source) => source.into(),
            refused => Refusal::Failed(refused.to_string()),
        }
    }
}

impl From<remote::Error> for Refusal {
    fn from(error: remote::Error) -> Self {
        match error {
            remote::Error::Unreachable(why) => Refusal::Unreachable(why),
            remote::Error::VersionsDiffer(why) => Refusal::VersionsDiffer(why),
            other => Refusal::Failed(other.to_string()),
        }
    }
}

/// The `ssh` program: `glint.sshPath`, else `ssh` on the `PATH`; empty when there is none
/// (the start then says so).
pub fn ssh_program(configured: &str) -> PathBuf {
    let configured = configured.trim();
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    glint_platform::find_executable("ssh").unwrap_or_default()
}

/// A link machine: its system as remembered from pairing, else asked of it now.
fn reach_link(settings: &MachineSettings, data: &Path) -> Result<Machine, Refusal> {
    let file = machines_dir(data).join(format!("{}.json", settings.id));
    let known = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str::<Known>(&text).ok())
        .filter(|known| known.target == settings.key.trim())
        .and_then(|known| platform_of(&known.platform));
    if let Some(platform) = known {
        return Ok(glint_base::link::machine(settings, data, platform));
    }
    let key = glint_link::PublicKey::from_hex(&settings.key)
        .ok_or_else(|| Refusal::Failed(format!("{} has no key.", settings.shown_name())))?;
    let me = glint_base::link::me(data).map_err(|error| Refusal::Failed(error.to_string()))?;
    let remembered: Vec<std::net::SocketAddr> = settings
        .addresses
        .iter()
        .filter_map(|address| address.parse().ok())
        .collect();
    let session = glint_link::find::locate(
        &me,
        key,
        &remembered,
        glint_link::DEFAULT_PORT,
        glint_link::find::tailscale_program().as_deref(),
    )
    .map_err(|error| match error {
        glint_link::Error::Unreachable(why) => Refusal::Unreachable(why),
        glint_link::Error::VersionsDiffer(theirs) => Refusal::VersionsDiffer(theirs),
        other => Refusal::Failed(other.to_string()),
    })?;
    let platform =
        glint_link::host::platform_of(&session.welcome().platform).unwrap_or(Platform::Linux);
    remember(
        data,
        &settings.id,
        settings.key.trim(),
        platform,
        glint_base::link::shell_of(platform),
    );
    Ok(glint_base::link::machine(settings, data, platform))
}

/// How an agent's own commands (its account, its sign-in) run on `machine`: in no project's
/// folder.
pub fn remote_for(settings: &MachineSettings, machine: Machine) -> Remote {
    Remote {
        machine,
        id: settings.id.clone(),
        name: settings.shown_name().to_owned(),
        cwd: String::new(),
        folder: settings.folder.clone(),
        claude: settings.claude_path.clone(),
        codex: settings.codex_path.clone(),
        session: None,
        max: 0,
        chat: false,
    }
}

/// The machine `settings` with its system and shell: remembered from an earlier answer to
/// the same target, else asked now ([`remote::detect`]) and remembered.
pub fn reach(settings: &MachineSettings, ssh: &Path, data: &Path) -> Result<Machine, Refusal> {
    if settings.kind == MachineKind::Link {
        return reach_link(settings, data);
    }
    let file = machines_dir(data).join(format!("{}.json", settings.id));
    let known = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str::<Known>(&text).ok())
        .filter(|known| known.target == settings.ssh.trim());
    if let Some(known) = known
        && let (Some(platform), Some(shell)) =
            (platform_of(&known.platform), Shell::parse(&known.shell))
    {
        return Ok(Machine {
            ssh: ssh.to_path_buf(),
            target: settings.ssh.trim().to_string(),
            platform,
            shell,
            carrier: glint_platform::remote::Carrier::Ssh,
        });
    }
    let (platform, shell) = remote::detect(ssh, settings.ssh.trim())?;
    remember(data, &settings.id, settings.ssh.trim(), platform, shell);
    Ok(Machine {
        ssh: ssh.to_path_buf(),
        target: settings.ssh.trim().to_string(),
        platform,
        shell,
        carrier: glint_platform::remote::Carrier::Ssh,
    })
}

/// Asks the machine whether it answers at all: one empty command over `ssh`.
pub fn ping(machine: &Machine) -> Result<(), Refusal> {
    let command = match machine.shell {
        Shell::Posix => Command::new("true"),
        Shell::Cmd | Shell::PowerShell => Command::new("hostname"),
    };
    machine.run(&command).map(|_| ()).map_err(Refusal::from)
}

/// The folder of this project's tasks on other machines.
pub fn project_dir(data: &Path, project: &Path) -> PathBuf {
    machines_dir(data)
        .join("projects")
        .join(glint_base::persistence::workspace_id(project))
}

/// The mirror folder of the task folder `task` of `project`.
pub fn task_dir(data: &Path, project: &Path, task: &str) -> PathBuf {
    project_dir(data, project).join(task)
}

/// The mirror of the project's folder in the task's worktree there: what the index reads.
pub fn mirror_of(task_dir: &Path) -> PathBuf {
    task_dir.join(CHECKOUT)
}

/// Every task of `project` on another machine, with its mirror folder.
pub fn placed_tasks(data: &Path, project: &Path) -> Vec<(Placed, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(project_dir(data, project)) else {
        return Vec::new();
    };
    let mut out: Vec<(Placed, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let text = std::fs::read_to_string(dir.join(RECORD)).ok()?;
            let placed = serde_json::from_str::<Placed>(&text).ok()?;
            Some((placed, dir))
        })
        .collect();
    out.sort_by(|a, b| a.0.task.cmp(&b.0.task));
    out
}

impl Placed {
    /// The system and the shell of the machine, as they were when the task was taken.
    fn system(&self) -> (Platform, Shell) {
        self.shell
            .split_once(':')
            .and_then(|(platform, shell)| Some((platform_of(platform)?, Shell::parse(shell)?)))
            .unwrap_or((Platform::Linux, Shell::Posix))
    }

    /// The path there of `below`, with `/` between its folders, in the copy of a `task.json` task.
    pub fn in_copy(&self, below: &str) -> Option<String> {
        let copy = self.copy.as_ref()?;
        Some(remote::join(self.system().0, &copy.folder, &[below]))
    }
}

/// The record of the task `name` on another machine, with its folder here.
pub fn placed_task(data: &Path, project: &Path, name: &str) -> Option<(Placed, PathBuf)> {
    placed_tasks(data, project)
        .into_iter()
        .find(|(placed, _)| placed.task == name)
}

/// The machine a record names, as it was when the task was taken, reached through `ssh`.
pub fn machine_of(placed: &Placed, settings: &MachineSettings, ssh: &Path) -> Machine {
    let (platform, shell) = placed.system();
    // A link machine is reached through Glint itself, whatever `ssh` is.
    if settings.kind == MachineKind::Link
        && let Some(data) = glint_base::persistence::data_dir()
    {
        return glint_base::link::machine(settings, &data, platform);
    }
    Machine {
        ssh: ssh.to_path_buf(),
        target: settings.ssh.trim().to_string(),
        platform,
        shell,
        carrier: glint_platform::remote::Carrier::Ssh,
    }
}

/// git on `machine` as the runner runs it.
pub fn git_on(machine: &Machine) -> Git {
    Git::new(machine.clone())
}

/// The index's copies of `project`'s tasks on other machines: each read from its mirror, and
/// a change written and committed there. A task on a machine `machines` no longer has is
/// left out: the index then reads its branch or the main checkout.
pub fn machine_copies(
    data: &Path,
    project: &Path,
    machines: &[MachineSettings],
    ssh: &Path,
) -> Vec<glint_tasks::MachineCopy> {
    placed_tasks(data, project)
        .into_iter()
        .filter_map(|(placed, dir)| {
            let settings = machines.iter().find(|m| m.id == placed.machine)?;
            let machine = machine_of(&placed, settings, ssh);
            let worktree = placed.worktree.clone();
            let write: glint_tasks::MachineWrite = Arc::new(
                move |path: &str, change: &dyn Fn(&str) -> String, message: &str| {
                    let git = git_on(&machine);
                    let file = machine.join(&worktree, &[path]);
                    let there = machine
                        .read_file(&file)?
                        .ok_or_else(|| format!("{path} is not there any more."))?;
                    let text = change(&String::from_utf8_lossy(&there));
                    machine.write_file(&file, text.as_bytes())?;
                    remote_machine::commit_paths(&git, &worktree, message, &[path.to_string()])?;
                    Ok(text)
                },
            );
            Some(glint_tasks::MachineCopy {
                machine: placed.machine.clone(),
                branch: placed.branch.clone(),
                mirror: mirror_of(&dir),
                write,
            })
        })
        .collect()
}

/// The URL of the project's `origin`, if it has one.
pub fn origin_url(project: &Path, git: &glint_project::git::GitOptions) -> Option<String> {
    glint_project::git::Repository::discover_with(project, git.clone())
        .ok()
        .flatten()?
        .remote_url("origin")
        .ok()
        .flatten()
        .filter(|url| !url.trim().is_empty())
}

/// What [`take_there`] is given.
#[derive(Clone)]
pub struct Take {
    /// The project's main checkout here.
    pub project: PathBuf,
    /// Glint's data folder.
    pub data: PathBuf,
    /// The task's number.
    pub number: u32,
    /// The stage it goes to.
    pub stage: glint_tasks::Stage,
    /// The task config.
    pub config: glint_tasks::Config,
    /// The machine.
    pub settings: MachineSettings,
    /// The local `ssh`.
    pub ssh: PathBuf,
    /// What each branch name starts with (`glint/`).
    pub branch_prefix: String,
    /// `glint.agent.worktreeSetup`, if set: the setup there.
    pub setup: Option<glint_settings::settings::worktree_setup::WorktreeCommands>,
    /// The language of what a failure says.
    pub locale: glint_l10n::Locale,
}

impl Take {
    fn exchange(&self) -> copies::Exchange<'_> {
        copies::Exchange {
            project: &self.project,
            data: &self.data,
            tasks: &self.config.folder,
            settings: &self.settings,
            ssh: &self.ssh,
            git: &self.config.git,
        }
    }
}

/// Takes the task into a worktree on the machine (see the module's notes); its record and
/// mirror are written here. A project without `origin` is refused before anything is done.
pub fn take_there(take: &Take) -> Result<(Placed, PathBuf), Refusal> {
    take_steps(take).map_err(|refusal| refusal.on(&take.settings))
}

fn take_steps(take: &Take) -> Result<(Placed, PathBuf), Refusal> {
    use glint_tasks::fix::Step;
    let url = origin_url(&take.project, &take.config.git).ok_or(Refusal::NoOrigin)?;
    let repo =
        glint_project::git::Repository::discover_with(&take.project, take.config.git.clone())
            .ok()
            .flatten()
            .ok_or_else(|| Refusal::Failed("The project is not a git repository.".into()))?;
    // The base the branch starts from: the project's own branch, as `origin` has it.
    let base = match repo.head() {
        Ok(glint_project::git::Head::Branch { name, .. }) => format!("origin/{name}"),
        _ => repo
            .default_base()
            .ok()
            .flatten()
            .map(|base| {
                if base.starts_with("origin/") {
                    base
                } else {
                    format!("origin/{base}")
                }
            })
            .unwrap_or_else(|| "origin/main".into()),
    };
    let name = glint_tasks::folder_of_number(&take.project, take.number, &take.config)
        .map_err(|error| Refusal::Failed(error.to_string()));
    let keeps_folder = name
        .as_ref()
        .is_ok_and(|name| copies::keeps_its_folder(&take.project, &take.config.folder, name));
    if keeps_folder && take.settings.kind != MachineKind::Link {
        return Err(Refusal::NoGlint);
    }
    let machine = reach(&take.settings, &take.ssh, &take.data)?;
    // A machine that is away, or runs another Glint, takes nothing: asked once before any step, so
    // the refusal says which it is.
    ping(&machine)?;
    let name = name?;
    // A `task.json` task that worked on a branch before goes on there: what the branch has here
    // is not lost.
    let worked_on = keeps_folder
        .then(|| branch_of_document(&take.project.join(&take.config.folder).join(&name)))
        .flatten();
    if let Some(branch) = &worked_on
        && repo
            .run([
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ])
            .is_ok()
    {
        repo.run([
            "push".to_string(),
            "--set-upstream".into(),
            "origin".into(),
            format!("{branch}:{branch}"),
        ])
        .map_err(|error| Refusal::Failed(error.to_string()))?;
    }
    let mut git = git_on(&machine);
    git.program = "git".into();
    // Two tasks taken on one machine at once would clone into the same folder, or add
    // worktrees to one repository together: git's own locks refuse one of them.
    let lock = machine_lock(&take.settings.id);
    let _one_at_a_time = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let project = remote_machine::clone_or_fetch(&git, &take.settings.folder, &url)
        .map_err(|error| clone_refused(&take.settings.folder, error))?;
    let branch = worked_on
        .clone()
        .unwrap_or_else(|| format!("{}{name}", take.branch_prefix));
    let worktree = task_worktree_there(&machine, &project.path, &name);
    remote_machine::worktree_add(&git, &project.path, &worktree, &branch, &base).map_err(
        |error| {
            Refusal::of_step(
                Step::Worktree,
                &project.path,
                format!("git worktree add -b {branch} {worktree} {base}"),
                error,
            )
        },
    )?;
    let placed = Placed {
        machine: take.settings.id.clone(),
        task: name.clone(),
        branch: branch.clone(),
        project: project.path,
        worktree: worktree.clone(),
        shell: format!(
            "{}:{}",
            platform_name(machine.platform),
            machine.shell.as_str()
        ),
        copy: None,
        unfinished: keeps_folder,
    };
    let dir = task_dir(&take.data, &take.project, &name);
    if keeps_folder {
        // The take before this one failed at the setup: what its fixer did in the copy comes here
        // first, and that copy stays.
        let mut made = None;
        if let Some((before, dir)) = placed_task(&take.data, &take.project, &name)
            && before.copy.is_some()
        {
            copies::exchange(&take.exchange(), &before, &dir)?;
            made = copies::made_before(&take.exchange(), &before, &dir, &take.settings.id);
        }
        if let Some(copy) = made {
            let mut placed = Placed {
                copy: Some(copy),
                ..placed
            };
            run_setup(take, &machine, &worktree)?;
            placed.unfinished = false;
            write_record(&dir, &placed).map_err(|error| Refusal::Failed(error.to_string()))?;
            return Ok((placed, dir));
        }
        let start = copies::head_there(&machine, &worktree)?;
        let lacks = copies::unpushed(&take.project, &take.config.git);
        let placed = copies::place(&take.exchange(), &machine, placed, &dir, |document| {
            if worked_on.is_some() {
                return Ok(());
            }
            glint_tasks::guest::started(document, &branch, &start, lacks.map(|n| (&*base, n)))
        })?;
        run_setup(take, &machine, &worktree)?;
        let placed = Placed {
            unfinished: false,
            ..placed
        };
        write_record(&dir, &placed).map_err(|error| Refusal::Failed(error.to_string()))?;
        return Ok((placed, dir));
    }
    // The task's folder there, committed alone.
    let (name, files) = glint_tasks::files_to_take(
        &take.project,
        take.number,
        &branch,
        take.stage,
        &take.config,
    )
    .map_err(|error| Refusal::Failed(error.to_string()))?;
    let mut paths = Vec::with_capacity(files.len());
    for (path, bytes) in &files {
        let there = machine.join(&worktree, &[path.as_str()]);
        machine.write_file(&there, bytes).map_err(|error| {
            Refusal::of_step(Step::TaskFiles, &worktree, format!("write {there}"), error)
        })?;
        paths.push(path.clone());
    }
    let commit = |error| {
        Refusal::of_step(
            Step::TaskFiles,
            &worktree,
            format!("git commit -- {}", paths.join(" ")),
            error,
        )
    };
    remote_machine::commit_paths(
        &git,
        &worktree,
        &format!(
            "Work: {} to {}",
            glint_tasks::format_number(take.number),
            take.stage
        ),
        &paths,
    )
    .map_err(commit)?;
    // The worktree's setup, there.
    run_setup(take, &machine, &worktree)?;
    write_record(&dir, &placed).map_err(|error| Refusal::Failed(error.to_string()))?;
    // The mirror starts as what was written there.
    let mirror = mirror_of(&dir);
    for (path, bytes) in &files {
        let local = mirror.join(path);
        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Refusal::Failed(e.to_string()))?;
        }
        std::fs::write(&local, bytes).map_err(|e| Refusal::Failed(e.to_string()))?;
    }
    glint_tasks::release_main_copy(&take.project, &name, &take.config)
        .map_err(|error| Refusal::Failed(error.to_string()))?;
    Ok((placed, dir))
}

/// The branch the `task.json` in `folder` names.
fn branch_of_document(folder: &Path) -> Option<String> {
    let document = glint_tasks::json::read(folder).ok()?;
    document["branch"].as_str().map(str::to_owned)
}

/// Where the worktree of the task `name` goes in the clone `project` there: in the clone's
/// `.glint/worktrees`, as on this machine, with the clone's `.glint` kept out of git the same way.
/// A worktree made at the old place, beside the clone, keeps its recorded path. Blocking: it may
/// write the ignore file there.
fn task_worktree_there(machine: &Machine, project: &str, name: &str) -> String {
    let glint = machine.join(project, &[glint_project::glint_folder::FOLDER]);
    let ignore = machine.join(&glint, &[".gitignore"]);
    // Best effort: a clone whose `.glint` shows in its own status there still works.
    match machine.read_file(&ignore) {
        Ok(Some(_)) => {}
        Ok(None) => {
            if let Err(error) =
                machine.write_file(&ignore, glint_project::glint_folder::GITIGNORE.as_bytes())
            {
                log::warn!("could not write {ignore} there: {error}");
            }
        }
        Err(error) => log::warn!("could not read {ignore} there: {error}"),
    }
    worktree_path(machine, project, name)
}

/// The path of [`task_worktree_there`], without touching the machine.
fn worktree_path(machine: &Machine, project: &str, name: &str) -> String {
    let glint = glint_project::glint_folder::FOLDER;
    machine.join(project, &[glint, "worktrees", name])
}

fn write_record(dir: &Path, placed: &Placed) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(placed).map_err(std::io::Error::other)?;
    std::fs::write(dir.join(RECORD), text)
}

/// The lock that keeps a machine's clone and worktree steps one at a time in this process.
fn machine_lock(id: &str) -> Arc<std::sync::Mutex<()>> {
    static LOCKS: std::sync::OnceLock<
        std::sync::Mutex<HashMap<String, Arc<std::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let locks = LOCKS.get_or_init(Default::default);
    let mut locks = locks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks.entry(id.to_string()).or_default().clone()
}

/// Runs the project's worktree setup in `worktree` there, each command through that machine's
/// shell, one after another; the first that fails stops it.
fn run_setup(take: &Take, machine: &Machine, worktree: &str) -> Result<(), Refusal> {
    setup_there(
        take.setup.as_ref(),
        &take.project,
        take.locale,
        machine,
        worktree,
        &|_| {},
    )
    .map(drop)
}

/// What became of a worktree's setup there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetUp {
    /// It ran, or there was none.
    Done,
    /// The project's own files name one, and the project is not trusted.
    NotTrusted,
}

/// [`run_setup`] with what it reads of a [`Take`] given apart (a moved task's, a chat's). `say` is
/// told each command before it runs.
fn setup_there(
    setup: Option<&glint_settings::settings::worktree_setup::WorktreeCommands>,
    project: &Path,
    locale: glint_l10n::Locale,
    machine: &Machine,
    worktree: &str,
    say: &dyn Fn(&str),
) -> Result<SetUp, Refusal> {
    use glint_settings::settings::worktree_setup::find_setup;
    let setup = find_setup(setup, project, project, machine.platform, locale)
        .map_err(|error| Refusal::Failed(error.message))?;
    let Some(setup) = setup else {
        return Ok(SetUp::Done);
    };
    // The same rule as here: a setup the repository's own files name runs only in a folder the
    // person trusted. The clone there is this project, so its trust is this project's.
    if !glint_agent::acp::starts_in(project) {
        log::warn!(
            "machines: worktree setup not run on {}: {} is not trusted",
            machine.target,
            project.display()
        );
        return Ok(SetUp::NotTrusted);
    }
    for line in &setup.commands {
        say(line);
        let shell = machine.platform.command_shell();
        let command = Command::new(shell.program)
            .args(shell.args.iter().copied())
            .arg(line.clone())
            .current_dir(worktree.to_string());
        machine.run(&command).map_err(|error| {
            Refusal::of_step(glint_tasks::fix::Step::Setup, worktree, line.clone(), error)
        })?;
    }
    Ok(SetUp::Done)
}

/// Reads the task's folder there into its mirror; `true` when something changed. A file
/// gone there goes from the mirror too.
pub fn sync(
    machine: &Machine,
    placed: &Placed,
    dir: &Path,
    folder: &Path,
) -> Result<bool, Refusal> {
    let tasks = folder_text(folder);
    let there = machine.join(&placed.worktree, &[tasks.as_str(), placed.task.as_str()]);
    let files = machine.list_files(&there)?;
    // No folder there (the worktree went by hand, or a moment of a rename): the mirror stays
    // as it was, rather than the task leaving the board.
    if files.is_empty() {
        return Ok(false);
    }
    let mirror = mirror_of(dir).join(folder).join(&placed.task);
    let mut changed = false;
    for file in &files {
        let Some(bytes) = machine.read_file(&machine.join(&there, &[file.as_str()]))? else {
            continue;
        };
        let local = mirror.join(file);
        if std::fs::read(&local).ok().as_deref() != Some(bytes.as_slice()) {
            if let Some(parent) = local.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Refusal::Failed(e.to_string()))?;
            }
            std::fs::write(&local, &bytes).map_err(|e| Refusal::Failed(e.to_string()))?;
            changed = true;
        }
    }
    // What is no longer there.
    let mut here = Vec::new();
    list_local(&mirror, "", &mut here);
    for file in here {
        if !files.contains(&file) {
            std::fs::remove_file(mirror.join(&file)).ok();
            changed = true;
        }
    }
    Ok(changed)
}

fn folder_text(folder: &Path) -> String {
    folder
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn list_local(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.path().is_dir() {
            list_local(&entry.path(), &path, out);
        } else {
            out.push(path);
        }
    }
}

/// Pushes the task's branch from there to `origin`, then fetches it here, so that review
/// and merge work on it as on any branch.
pub fn push_there(
    machine: &Machine,
    placed: &Placed,
    project: &Path,
    git: &glint_project::git::GitOptions,
) -> Result<(), Refusal> {
    remote_machine::push(&git_on(machine), &placed.worktree, &placed.branch)?;
    let repo = glint_project::git::Repository::discover_with(project, git.clone())
        .ok()
        .flatten()
        .ok_or_else(|| Refusal::Failed("The project is not a git repository.".into()))?;
    repo.run(["fetch", "--prune", "origin"])
        .map_err(|error| Refusal::Failed(error.to_string()))?;
    Ok(())
}

/// A worktree here on the task's branch, fetched from `origin`, for its merge: the one at
/// `path` when it is already there.
pub fn worktree_here(
    project: &Path,
    path: &Path,
    branch: &str,
    git: &glint_project::git::GitOptions,
) -> Result<PathBuf, Refusal> {
    let repo = glint_project::git::Repository::discover_with(project, git.clone())
        .ok()
        .flatten()
        .ok_or_else(|| Refusal::Failed("The project is not a git repository.".into()))?;
    let fast_forward = |path: &Path| {
        let args: Vec<std::ffi::OsString> = vec![
            "-C".into(),
            path.as_os_str().into(),
            "merge".into(),
            "--ff-only".into(),
            format!("origin/{branch}").into(),
        ];
        repo.run(args)
    };
    if path.is_dir() {
        fast_forward(path).map_err(|error| Refusal::Failed(error.to_string()))?;
        return Ok(path.to_path_buf());
    }
    let has_local = repo
        .run([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])
        .is_ok();
    let result = if has_local {
        let args: Vec<std::ffi::OsString> = vec![
            "worktree".into(),
            "add".into(),
            "-q".into(),
            path.as_os_str().into(),
            branch.into(),
        ];
        repo.run(args).and_then(|_| fast_forward(path))
    } else {
        let args: Vec<std::ffi::OsString> = vec![
            "worktree".into(),
            "add".into(),
            "-q".into(),
            "--track".into(),
            "-b".into(),
            branch.into(),
            path.as_os_str().into(),
            format!("origin/{branch}").into(),
        ];
        repo.run(args)
    };
    result.map_err(|error| Refusal::Failed(error.to_string()))?;
    Ok(path.to_path_buf())
}

/// After the merge: the worktree here that the merge was made in goes.
pub fn remove_here(project: &Path, path: &Path, git: &glint_project::git::GitOptions) {
    let Some(repo) = glint_project::git::Repository::discover_with(project, git.clone())
        .ok()
        .flatten()
    else {
        return;
    };
    let args: Vec<std::ffi::OsString> = vec![
        "worktree".into(),
        "remove".into(),
        "--force".into(),
        path.as_os_str().into(),
    ];
    if let Err(error) = repo.run(args) {
        log::warn!("machines: could not remove {}: {error}", path.display());
    }
}

/// After the merge: the worktree there goes (with changes too when `force`) with the copy of a
/// `task.json` task, and the task's record and mirror here.
pub fn remove_there(
    machine: &Machine,
    placed: &Placed,
    dir: &Path,
    force: bool,
) -> Result<(), Refusal> {
    // The mirror goes even when the machine does not answer: the task is merged, and a mirror
    // left behind would keep showing it as it was there. The worktree there is then left for
    // the person (the warning names it).
    let there = remove_worktree_there(machine, placed, force);
    let here = std::fs::remove_dir_all(dir);
    there?;
    here.map_err(|error| Refusal::Failed(error.to_string()))
}

/// The task's worktree there goes, and its copy with it.
fn remove_worktree_there(
    machine: &Machine,
    placed: &Placed,
    force: bool,
) -> Result<(), remote::Error> {
    // The task's sessions there end with it: an agent left waiting there would hold one of the
    // machine's slots.
    end_sessions_of(machine, &placed.task);
    remote_machine::worktree_remove(&git_on(machine), &placed.project, &placed.worktree, force)?;
    match &placed.copy {
        Some(copy) => copies::remove_copy(machine, copy),
        None => Ok(()),
    }
}

/// What Check found on a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// `ssh` reached it; else why not.
    pub reached: Result<(), Refusal>,
    /// Its system, when reached.
    pub platform: Option<Platform>,
    /// `git --version` there.
    pub git: Option<String>,
    /// Claude Code's version there.
    pub claude: Option<String>,
    /// Codex's version there.
    pub codex: Option<String>,
    /// The Glint there runs another version: its version.
    pub other_version: Option<String>,
}

impl Checked {
    /// What is missing, one name per thing: the machine itself, git, Claude Code, Codex.
    pub fn missing(&self) -> Vec<&'static str> {
        if self.reached.is_err() {
            return vec!["ssh"];
        }
        let mut missing = Vec::new();
        if self.git.is_none() {
            missing.push("git");
        }
        if self.claude.is_none() {
            missing.push("Claude Code");
        }
        if self.codex.is_none() {
            missing.push("Codex");
        }
        missing
    }
}

/// What `program --version` says on `machine`; `None` when it is not there. An error only when the
/// machine itself does not answer. Blocking.
pub fn version_there(machine: &Machine, program: &str) -> Result<Option<String>, Refusal> {
    let output = match machine.run(&Command::new(program).arg("--version")) {
        Ok(output) => output,
        Err(
            lost @ (remote::Error::Unreachable(_)
            | remote::Error::VersionsDiffer(_)
            | remote::Error::Start(_)),
        ) => return Err(lost.into()),
        Err(_) => return Ok(None),
    };
    let said = String::from_utf8_lossy(&output.stdout);
    let first = said.lines().next().unwrap_or_default().trim();
    Ok((!first.is_empty()).then(|| first.to_owned()))
}

/// Machines: Check — `ssh` to the machine, then `git --version` and each CLI's version
/// there.
pub fn check(settings: &MachineSettings, ssh: &Path, data: &Path) -> Checked {
    let machine = match reach(settings, ssh, data).and_then(|machine| {
        ping(&machine)?;
        Ok(machine)
    }) {
        Ok(machine) => machine,
        Err(why) => {
            return Checked {
                platform: None,
                git: None,
                claude: None,
                codex: None,
                other_version: match &why {
                    Refusal::VersionsDiffer(theirs) => Some(theirs.clone()),
                    _ => None,
                },
                reached: Err(why),
            };
        }
    };
    let version = |program: &str| version_there(&machine, program).ok().flatten();
    let program = |configured: &str, name: &str| {
        if configured.trim().is_empty() {
            name.to_string()
        } else {
            configured.trim().to_string()
        }
    };
    Checked {
        reached: Ok(()),
        platform: Some(machine.platform),
        git: version("git"),
        claude: version(&program(&settings.claude_path, "claude")),
        codex: version(&program(&settings.codex_path, "codex")),
        other_version: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_lives_in_the_clone() {
        let machine = Machine {
            ssh: PathBuf::new(),
            target: "pc".into(),
            platform: Platform::Windows,
            shell: Shell::Cmd,
            carrier: glint_platform::remote::Carrier::Ssh,
        };
        assert_eq!(
            worktree_path(&machine, r"D:\glint-work\glint", "065-x"),
            r"D:\glint-work\glint\.glint\worktrees\065-x"
        );
        let posix = Machine {
            platform: Platform::Linux,
            shell: Shell::Posix,
            ..machine
        };
        assert_eq!(
            worktree_path(&posix, "/home/t/work/glint", "065-x"),
            "/home/t/work/glint/.glint/worktrees/065-x"
        );
    }
}

/// The file beside a task's record that names, by stage, the session its chat runs in on a machine
/// paired by code.
pub const SESSIONS: &str = "glint-sessions.json";

/// The session the task's chat of `stage` runs in, as last started.
pub fn session_of(task_dir: &Path, stage: &str) -> Option<String> {
    let text = std::fs::read_to_string(task_dir.join(SESSIONS)).ok()?;
    let sessions: std::collections::BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
    sessions.get(stage).cloned()
}

/// Remembers the session of the task's chat of `stage`; `None` forgets it.
pub fn remember_session(task_dir: &Path, stage: &str, id: Option<&str>) {
    let mut sessions: std::collections::BTreeMap<String, String> =
        std::fs::read_to_string(task_dir.join(SESSIONS))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
    match id {
        Some(id) => sessions.insert(stage.to_string(), id.to_string()),
        None => sessions.remove(stage),
    };
    let written = serde_json::to_string_pretty(&sessions)
        .map_err(std::io::Error::other)
        .and_then(|text| std::fs::write(task_dir.join(SESSIONS), text));
    if let Err(error) = written {
        log::warn!("machines: could not keep the task's session: {error}");
    }
}

/// A new session id for the task's chat of `stage`: the task, the stage and the time, so
/// that two projects' tasks of one number, or two rounds of one stage, never share one.
pub fn new_session_id(task: &str, stage: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    format!("{}{stage}-{now}", session_prefix(task))
}

/// What every session id of the task starts with: its folder name, kept to what an id may
/// hold, and `-`.
fn session_prefix(task: &str) -> String {
    let task: String = task
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(80)
        .collect();
    format!("{task}-")
}

/// This machine's sessions on `machine`, a machine paired by code; none over SSH. Blocking.
pub fn sessions_there(machine: &Machine) -> Result<Vec<glint_link::wire::SessionInfo>, Refusal> {
    let text = machine.sessions_text().map_err(Refusal::from)?;
    serde_json::from_str(&text)
        .map_err(|error| Refusal::Failed(format!("Could not read the sessions there: {error}")))
}

/// How busy a machine paired by code is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    /// CPU in use over the last minute, 0–100.
    pub cpu: u8,
    /// Memory in use, 0–100.
    pub memory: u8,
    /// Its host says someone uses it (`glint.host.onlyWhenIdle`).
    pub in_use: bool,
}

impl Busy {
    /// Whether Auto passes the machine by: CPU or memory at `busy_at` percent or more, or
    /// someone uses it.
    pub fn too_busy(&self, busy_at: u32) -> bool {
        self.in_use || u32::from(self.cpu) >= busy_at || u32::from(self.memory) >= busy_at
    }
}

/// How busy `machine` is; `None` over SSH or when it does not answer. Blocking.
pub fn load_there(machine: &Machine) -> Option<Busy> {
    let text = machine.load_text().ok()??;
    busy_of(&text)
}

/// A host's reading as the helper prints it.
pub fn busy_of(text: &str) -> Option<Busy> {
    match serde_json::from_str::<glint_link::wire::Msg>(text).ok()? {
        glint_link::wire::Msg::Load {
            cpu,
            memory,
            in_use,
            ..
        } => Some(Busy {
            cpu,
            memory,
            in_use,
        }),
        _ => None,
    }
}

/// What [`move_task`] is given.
pub struct Move {
    /// The project's main checkout here.
    pub project: PathBuf,
    /// Glint's data folder.
    pub data: PathBuf,
    /// The task's number.
    pub number: u32,
    /// The task's folder name (`065-tasks-format`).
    pub name: String,
    /// Its stage.
    pub stage: glint_tasks::Stage,
    /// Its branch, once it was taken.
    pub branch: Option<String>,
    /// Its worktree here, when it is here.
    pub here: Option<PathBuf>,
    /// The machine it is on, when not this one.
    pub from: Option<MachineSettings>,
    /// Its record there, with its folder here.
    pub from_placed: Option<(Placed, PathBuf)>,
    /// The machine it goes to; `None`: this one.
    pub to: Option<MachineSettings>,
    /// That machine's name, for the commit message.
    pub to_name: String,
    /// The task config.
    pub config: glint_tasks::Config,
    /// `glint.sshPath`.
    pub ssh_path: String,
    /// `glint.agent.worktreeFolder` and the rest, for a worktree here.
    pub worktree: glint_project::git::worktree::WorktreeSettings,
    /// How git runs here.
    pub git: glint_project::git::GitOptions,
    /// `glint.agent.worktreeSetup`, if set.
    pub setup: Option<glint_settings::settings::worktree_setup::WorktreeCommands>,
    /// The language of what a failure says.
    pub locale: glint_l10n::Locale,
}

/// What a step of a move says when it fails: the step, and why.
pub type MoveError = (String, String);

impl Move {
    fn exchange<'a>(
        &'a self,
        settings: &'a MachineSettings,
        ssh: &'a Path,
    ) -> copies::Exchange<'a> {
        copies::Exchange {
            project: &self.project,
            data: &self.data,
            tasks: &self.config.folder,
            settings,
            ssh,
            git: &self.config.git,
        }
    }
}

/// Moves a task between turns: (0) a `task.json` task and its copy are brought together; (1) everything in its worktree is committed and its branch pushed;
/// (2) a worktree on its branch is made where it goes (there: the project fetched, the worktree,
/// the setup, its record and mirror); (3, the caller) its chats carry their history into the next
/// chat started there; (4) the old worktree goes. A failure in (1) or (2) stops the move with
/// nothing removed; one in (4) is only logged, since the task already runs where it went.
/// `Ok(Some(..))`: it is on another machine now, with its record, its folder here and the `ssh`
/// program; `Ok(None)`: it is here, or was never taken.
pub fn move_task(job: &Move) -> Result<Option<(Placed, PathBuf, PathBuf)>, MoveError> {
    let locale = job.locale;
    let push_step = glint_l10n::tr!(locale, "Commit and push the branch").to_string();
    let make_step = glint_l10n::tr!(
        locale,
        "Make the worktree on {machine}",
        machine = job.to_name
    );
    let Some(branch) = job.branch.clone() else {
        return Ok(None);
    };
    let ssh = ssh_program(&job.ssh_path);
    let message = format!(
        "WIP: {} moved to {}",
        glint_tasks::format_number(job.number),
        job.to_name
    );
    let fail = |step: &str| {
        let step = step.to_string();
        move |why: String| (step, why)
    };
    // (1) Commit and push where it is.
    let from = match (&job.from, &job.from_placed) {
        (Some(settings), Some((placed, dir))) => {
            let machine = reach(settings, &ssh, &job.data)
                .map_err(|refusal| fail(&push_step)(refusal.to_string()))?;
            if placed.copy.is_some() {
                copies::exchange(&job.exchange(settings, &ssh), placed, dir)
                    .map_err(|refusal| fail(&push_step)(refusal.to_string()))?;
            }
            let git = git_on(&machine);
            commit_all_there(&git, &placed.worktree, &message)
                .map_err(|error| fail(&push_step)(error.to_string()))?;
            push_there(&machine, placed, &job.project, &job.git)
                .map_err(|refusal| fail(&push_step)(refusal.to_string()))?;
            Some((machine, placed, dir))
        }
        _ => {
            if let Some(here) = &job.here {
                commit_and_push_here(here, &branch, &message, &job.git)
                    .map_err(|error| fail(&push_step)(error.to_string()))?;
            }
            None
        }
    };
    // (2) The worktree where it goes.
    let placed = match &job.to {
        None => {
            let folder = glint_project::git::worktree::worktrees_folder(
                &job.project,
                &job.worktree.folder,
                job.worktree.home.as_deref(),
            )
            .map_err(|error| fail(&make_step)(error.to_string()))?;
            worktree_here(
                &job.project,
                &folder.path.join(&job.name),
                &branch,
                &job.git,
            )
            .map_err(|refusal| fail(&make_step)(refusal.to_string()))?;
            if let Some((_, placed, _)) = &from
                && let Some(copy) = &placed.copy
            {
                let folder = job.project.join(&job.config.folder).join(&job.name);
                glint_tasks::guest::end(&folder, &copy.guest)
                    .map_err(|error| fail(&make_step)(error.to_string()))?;
            }
            None
        }
        Some(settings) => Some(
            worktree_there(job, settings, &branch, &ssh)
                .map_err(|refusal| fail(&make_step)(refusal.to_string()))?,
        ),
    };
    // (4) The old worktree goes.
    match from {
        Some((machine, old, dir)) => {
            // On its way to a third machine its folder here is that machine's already.
            let removed = if job.to.is_some() {
                remove_worktree_there(&machine, old, true).map_err(Refusal::from)
            } else {
                remove_there(&machine, old, dir, true)
            };
            if let Err(refusal) = removed {
                log::warn!(
                    "machines: moved {} but could not remove its worktree there: {refusal}",
                    job.name
                );
            }
        }
        None => {
            if let Some(here) = &job.here {
                remove_here(&job.project, here, &job.git);
            }
        }
    }
    Ok(placed.map(|(placed, dir)| (placed, dir, ssh)))
}

/// Commits everything changed in `folder` there with `message`; nothing is no error.
fn commit_all_there(git: &Git, folder: &str, message: &str) -> Result<(), remote::Error> {
    git.run(folder, ["add", "-A"])?;
    let staged = git.run(folder, ["diff", "--cached", "--name-only"])?;
    if staged.trim().is_empty() {
        return Ok(());
    }
    git.run(folder, ["commit", "--no-verify", "-m", message])?;
    Ok(())
}

/// Commits everything changed in the worktree `here` and pushes `branch` to `origin`.
fn commit_and_push_here(
    here: &Path,
    branch: &str,
    message: &str,
    git: &glint_project::git::GitOptions,
) -> anyhow::Result<()> {
    let repo = glint_project::git::Repository::discover_with(here, git.clone())
        .ok()
        .flatten()
        .context("The worktree is not a git repository.")?;
    repo.run(["add", "-A"])?;
    let staged = repo.run(["diff", "--cached", "--name-only"])?;
    if !String::from_utf8_lossy(&staged).trim().is_empty() {
        repo.run(["commit", "--no-verify", "-m", message])?;
    }
    repo.run([
        "push".to_string(),
        "--set-upstream".into(),
        "origin".into(),
        format!("{branch}:{branch}"),
    ])?;
    Ok(())
}

/// A moved task's worktree on the machine, on its pushed branch, with the setup there, its
/// record, and its mirror read from what the branch has.
fn worktree_there(
    job: &Move,
    settings: &MachineSettings,
    branch: &str,
    ssh: &Path,
) -> Result<(Placed, PathBuf), Refusal> {
    let url = origin_url(&job.project, &job.git).ok_or(Refusal::NoOrigin)?;
    let keeps_folder = copies::keeps_its_folder(&job.project, &job.config.folder, &job.name);
    if keeps_folder && settings.kind != MachineKind::Link {
        return Err(Refusal::NoGlint);
    }
    let machine = reach(settings, ssh, &job.data)?;
    ping(&machine)?;
    let mut git = git_on(&machine);
    git.program = "git".into();
    let lock = machine_lock(&settings.id);
    let _one_at_a_time = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let project = remote_machine::clone_or_fetch(&git, &settings.folder, &url)?;
    let worktree = task_worktree_there(&machine, &project.path, &job.name);
    // The branch was just pushed: it is taken from `origin` as it is.
    remote_machine::worktree_add(
        &git,
        &project.path,
        &worktree,
        branch,
        &format!("origin/{branch}"),
    )?;
    setup_there(
        job.setup.as_ref(),
        &job.project,
        job.locale,
        &machine,
        &worktree,
        &|_| {},
    )?;
    let placed = Placed {
        machine: settings.id.clone(),
        task: job.name.clone(),
        branch: branch.to_string(),
        project: project.path,
        worktree,
        shell: format!(
            "{}:{}",
            platform_name(machine.platform),
            machine.shell.as_str()
        ),
        copy: None,
        unfinished: false,
    };
    let dir = task_dir(&job.data, &job.project, &job.name);
    if keeps_folder {
        let exchange = job.exchange(settings, ssh);
        let placed = copies::place(&exchange, &machine, placed, &dir, |_| Ok(()))?;
        return Ok((placed, dir));
    }
    write_record(&dir, &placed).map_err(|error| Refusal::Failed(error.to_string()))?;
    sync(&machine, &placed, &dir, &job.config.folder)?;
    Ok((placed, dir))
}

/// Ends this machine's sessions there of the task `task`: their ids start with its folder name
/// ([`new_session_id`]). Nothing over SSH; a failure is only logged.
pub fn end_sessions_of(machine: &Machine, task: &str) {
    if !matches!(machine.carrier, remote::Carrier::Link { .. }) {
        return;
    }
    let prefix = session_prefix(task);
    let Ok(sessions) = sessions_there(machine) else {
        return;
    };
    for session in sessions.iter().filter(|s| s.id.starts_with(&prefix)) {
        if let Err(error) = machine.end_session(&session.id) {
            log::warn!("machines: could not end session {}: {error}", session.id);
        }
    }
}
