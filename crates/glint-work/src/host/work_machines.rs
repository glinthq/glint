//! The runner's other machines: where a task goes by `glint.work.runOn` and each machine's limit,
//! whether a machine answers, the sync of the task files there into their mirrors here, and the
//! lost machine's retry. What goes over SSH runs off the main thread ([`glint_pickers::machines`]);
//! this keeps what came back.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use glint_agent::remote::Remote;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::State;
use glint_agent_ui::agent::paired;
use glint_settings::settings::{GlintSettings, LOCAL_MACHINE, MachineKind, MachineSettings};
use glint_tasks::Place;
use glint_work_ui::places::{self, Auto, Load, Says};
use glint_work_ui::{RunNote, TaskEntry};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Task};

use super::work_asks::*;
use glint_base::notifications::Notification;
use glint_pickers::machines::copies::Whereabouts;
use glint_pickers::machines::{self, Placed, Refusal, copies};
use glint_project::git::GitOptions;

/// How often the task files there are read while their tasks run.
pub(super) const SYNC_EVERY: Duration = Duration::from_secs(30);

/// How often a machine that did not answer is asked again.
pub(super) const RETRY_EVERY: Duration = Duration::from_secs(60);

/// What the runner knows of the other machines.
#[derive(Default)]
pub(crate) struct Machines {
    /// What each machine answered last, by id.
    reach: HashMap<String, Reach>,
    /// Whether the project has an `origin` both machines reach.
    origin: Origin,
    /// The tasks there, by task folder name, with their mirror folders, as last read.
    pub(super) placed: HashMap<String, (Placed, PathBuf)>,
    /// The records were read once.
    loaded: bool,
    /// The `ssh` program, found off the main thread.
    ssh: Option<PathBuf>,
    /// The sync in progress, and whether another was asked for meanwhile.
    syncing: Option<Task<()>>,
    sync_again: bool,
    /// Syncs every [`SYNC_EVERY`].
    ticker: Option<Task<()>>,
    /// Asks the lost machines again after [`RETRY_EVERY`].
    retry: Option<Task<()>>,
    /// The remote chats seen working: one that stops reads its task file there.
    pub(super) working: HashSet<EntityId>,
    /// Where the runner started each task, so a slot counts on its machine before the read
    /// that shows the task there comes in.
    pub(super) assigned: HashMap<u32, String>,
    /// How busy each machine paired by code said it is last, by id.
    pub(super) loads: HashMap<String, machines::Busy>,
    /// Asks those machines how busy they are every [`LOAD_EVERY`].
    pub(super) load_ticker: Option<Task<()>>,
    /// The readings being asked for now.
    pub(super) asking_loads: Option<Task<()>>,
    /// This machine's sessions on each machine paired by code, as the last sync read them, by
    /// machine id.
    pub(super) sessions: HashMap<String, Vec<glint_link::wire::SessionInfo>>,
    /// The tasks whose turn ended there while this machine was away, until their chat is opened.
    pub(super) away: HashMap<u32, glint_work_ui::Away>,
    /// The session each runner chat runs in there, by the chat's view.
    pub(super) chat_sessions: HashMap<EntityId, ChatSession>,
    /// The sessions this Glint started or took up since it opened: a later chat never takes one of
    /// them up as if it went on while Glint was closed.
    pub(super) started_here: HashSet<String>,
    /// The machine each task is being moved to, kept after a failed move for Retry.
    pub(super) moving: HashMap<u32, String>,
    /// The tasks moved that the tasks were not read again with yet.
    pub(super) settling: HashSet<u32>,
    /// The slots the runner's last pass held on each machine (`local`: this one).
    pub(super) used: HashMap<String, usize>,
    /// What this project's tasks take there is said under this name ([`places::set_task_places`]):
    /// its own count leaves that out.
    ///
    /// [`places::set_task_places`]: glint_agent_ui::agent::places::set_task_places
    pub(super) owner: Option<u64>,
    /// The tasks that held them, each with its machine.
    pub(super) held_by: Vec<(u32, String)>,
    /// How many syncs began.
    syncs: u64,
    /// The tasks with a copy there whose agent ended its turn, with the first sync that began
    /// after it. What the agent did in that turn is not here before that sync worked, so nothing
    /// is concluded from the turn until then.
    awaiting: HashMap<u32, u64>,
    /// When each task was last brought together with its copy there, by folder name.
    exchanged: HashMap<String, SystemTime>,
    /// Why a task could not be brought together with its copy there while its machine answers, by
    /// folder name.
    unread: HashMap<String, String>,
    /// The tasks whose copies there are being removed, or were, with the task done.
    leaving: HashSet<String>,
    /// The moves that failed, until Retry or Keep Here.
    pub(super) moves_failed: HashMap<u32, glint_work_ui::MoveFailed>,
}

/// The session a runner chat runs in on a machine paired by code.
pub(super) struct ChatSession {
    /// The chat: once it is gone, so is its session there.
    pub(super) view: gpui_kit::WeakEntity<AgentView>,
    /// The machine it runs on, to end the session there.
    pub(super) remote: glint_platform::remote::Machine,
    /// That machine's id.
    pub(super) machine_id: String,
    /// The task's number.
    pub(super) number: u32,
    /// The session's id.
    pub(super) session: String,
    /// The link's state folder here, where the helper keeps what it saw of the session.
    pub(super) state: PathBuf,
    /// The machine's name.
    pub(super) machine: String,
    /// The time away the task already said it went on, in seconds since the epoch.
    pub(super) seen_away: Option<u64>,
    /// When Glint was closed while it ran, for a chat taken up again.
    pub(super) taken_up: Option<std::time::SystemTime>,
}

/// How often a machine paired by code is asked how busy it is: as often as its host reports.
pub(super) const LOAD_EVERY: Duration = glint_link::host::LOAD_EVERY;

/// What a machine answered.
enum Reach {
    /// Asking it now.
    Asking(#[allow(dead_code)] Task<()>),
    /// It answers.
    Online,
    /// It did not answer (why is in the log, and on the Machines page's Check).
    Lost,
}

/// What a sync read.
struct Synced {
    ssh: PathBuf,
    placed: Vec<(Placed, PathBuf)>,
    changed: bool,
    /// The machines that did not answer, and why.
    unreachable: Vec<(String, String)>,
    sessions: Vec<(String, Vec<glint_link::wire::SessionInfo>)>,
    brought: HashSet<String>,
    exchanged: HashMap<String, SystemTime>,
    unread: HashMap<String, String>,
    left: Vec<LeftThere>,
}

/// What stayed on a machine after its task left it.
pub(super) struct LeftThere {
    /// The task's folder name.
    task: String,
    machine: String,
    /// Its worktree there.
    folder: String,
    why: String,
}

impl LeftThere {
    fn of(placed: &Placed, settings: &MachineSettings, why: &Refusal) -> Self {
        Self {
            task: placed.task.clone(),
            machine: settings.shown_name().to_owned(),
            folder: placed.worktree.clone(),
            why: why.to_string(),
        }
    }
}

/// One exchange of a task with its copy on another machine, to run off the main thread.
pub(super) struct ExchangeJob {
    project: PathBuf,
    data: PathBuf,
    tasks: PathBuf,
    settings: MachineSettings,
    /// `glint.sshPath`.
    ssh: String,
    git: GitOptions,
    name: String,
}

impl ExchangeJob {
    /// Runs `with` on the task's record as it is now: another exchange may have put the copy there
    /// again since the last sync. `None` once the task left.
    fn with<T>(&self, with: impl FnOnce(&copies::Exchange, &Placed, &Path) -> T) -> Option<T> {
        let (placed, dir) = machines::placed_task(&self.data, &self.project, &self.name)?;
        let ssh = machines::ssh_program(&self.ssh);
        let exchange = copies::Exchange {
            project: &self.project,
            data: &self.data,
            tasks: &self.tasks,
            settings: &self.settings,
            ssh: &ssh,
            git: &self.git,
        };
        Some(with(&exchange, &placed, &dir))
    }

    /// Brings the task and its copy together; `true` when the task changed here.
    pub(super) fn exchange(&self) -> Result<bool, Refusal> {
        self.with(copies::exchange).unwrap_or(Ok(false))
    }

    /// The task leaves its machine: the last exchange, then the worktree and the copy there go
    /// (with `force` whatever they hold). The task is here after it also when something is left
    /// there, which this returns.
    pub(super) fn leave(&self, force: bool) -> Option<LeftThere> {
        self.with(|exchange, placed, dir| {
            copies::leave(exchange, placed, dir, force)
                .err()
                .map(|why| LeftThere::of(placed, &self.settings, &why))
        })?
    }
}

/// Whether the project has an `origin`.
#[derive(Default)]
enum Origin {
    #[default]
    Unknown,
    Asking(#[allow(dead_code)] Task<()>),
    Has,
    None,
}

/// Where the runner starts a task.
pub(super) enum Spot {
    /// Here, in a worktree of this machine.
    Here,
    /// On the machine with this id.
    There(String),
}

/// Where a chat of the task runs: here in `cwd`, or on another machine.
pub(super) enum ChatAt<'a> {
    Here {
        cwd: &'a Path,
        branch: &'a str,
        new: bool,
    },
    There {
        /// The mirror of the project's folder there, the chat's folder here.
        folder: PathBuf,
        /// Boxed: a machine reached by link carries more than one reached over ssh.
        remote: Box<Remote>,
    },
}

/// The machine a task's live copy is on: its id, or [`LOCAL_MACHINE`].
fn machine_of_entry(entry: &TaskEntry) -> &str {
    match &entry.task.live {
        Place::Machine { machine, .. } => machine,
        _ => LOCAL_MACHINE,
    }
}

/// The machine's settings, if `glint.machines` has it.
fn machine_settings<'a>(settings: &'a GlintSettings, id: &str) -> Option<&'a MachineSettings> {
    settings.machines.iter().find(|m| m.id == id)
}

/// Whether Glint is on the machine: this one, or one paired by code.
pub(super) fn has_glint(settings: &GlintSettings, id: &str) -> bool {
    id == LOCAL_MACHINE
        || machine_settings(settings, id).is_some_and(|m| m.kind == MachineKind::Link)
}

/// Each machine's limit: `glint.work.maxAgents` here, `maxAgents` there.
pub(super) fn limit_of(settings: &GlintSettings, id: &str) -> usize {
    if id == LOCAL_MACHINE {
        return settings.work_max_agents.max(1) as usize;
    }
    machine_settings(settings, id).map_or(0, |m| m.max_agents.max(1) as usize)
}

/// The machines of `glint.work.runOn` that exist, in order; `local` when none does.
pub(super) fn run_on(settings: &GlintSettings) -> Vec<String> {
    run_on_of(&settings.work_run_on, settings)
}

/// [`run_on`] as it would be with `listed` for `glint.work.runOn`: one layer's own list.
pub fn run_on_of(listed: &[String], settings: &GlintSettings) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in listed {
        let id = id.trim();
        let known = id == LOCAL_MACHINE || machine_settings(settings, id).is_some();
        if known && !out.iter().any(|o| o == id) {
            out.push(id.to_owned());
        }
    }
    if out.is_empty() {
        out.push(LOCAL_MACHINE.to_owned());
    }
    out
}

/// What Work's own files share of which machine a task runs on.
pub(super) trait WorkMachinesParts: WorkWindow {
    /// The machine the task runs on: where its live copy is, else where the runner started
    /// it.
    fn machine_for(&self, entry: &TaskEntry) -> String {
        match &entry.task.live {
            Place::Machine { machine, .. } => machine.clone(),
            _ => self
                .work()
                .runner
                .machines
                .assigned
                .get(&entry.number())
                .cloned()
                .unwrap_or_else(|| LOCAL_MACHINE.to_owned()),
        }
    }

    /// Remembers where the runner starts the task.
    fn assign_machine(&mut self, number: u32, spot: &Spot) {
        let id = match spot {
            Spot::Here => LOCAL_MACHINE.to_owned(),
            Spot::There(id) => id.clone(),
        };
        self.work_mut().runner.machines.assigned.insert(number, id);
    }

    /// Where the index finds the tasks on other machines: read off the main thread, from
    /// their records under Glint's data folder.
    fn machine_source(settings: &GlintSettings, root: &Path) -> Option<glint_tasks::MachineSource> {
        if settings.machines.is_empty() {
            return None;
        }
        let data = glint_base::persistence::data_dir()?;
        let root = root.to_path_buf();
        let list = settings.machines.clone();
        let ssh = settings.ssh_path.clone();
        Some(glint_tasks::MachineSource(std::sync::Arc::new(move || {
            let ssh = machines::ssh_program(&ssh);
            machines::machine_copies(&data, &root, &list, &ssh)
        })))
    }

    /// The limit of every machine the runner may use now, summed: the queue's limit.
    fn machines_limit(&self, settings: &GlintSettings) -> usize {
        let mut ids = run_on(settings);
        for (placed, _) in self.work().runner.machines.placed.values() {
            if !ids.contains(&placed.machine) {
                ids.push(placed.machine.clone());
            }
        }
        ids.iter()
            .map(|id| limit_of(settings, id))
            .sum::<usize>()
            .max(1)
    }

    /// Whether the machine answered last time it was asked.
    fn machine_online(&self, id: &str) -> bool {
        id == LOCAL_MACHINE
            || matches!(
                self.work().runner.machines.reach.get(id),
                Some(Reach::Online)
            )
    }

    /// Whether the machine did not answer.
    fn machine_lost(&self, id: &str) -> bool {
        matches!(self.work().runner.machines.reach.get(id), Some(Reach::Lost))
    }

    /// Where a task that `plan` started goes: the machine it is on already, else the freest
    /// machine of `runOn` that answers ([`places::auto`]). `None`: it waits, and `runs` says why.
    fn spot_for(
        &mut self,
        entry: &TaskEntry,
        used: &mut HashMap<String, usize>,
        runs: &mut HashMap<u32, RunNote>,
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) -> Option<Spot> {
        let number = entry.number();
        let free = |id: &str, used: &HashMap<String, usize>| {
            used.get(id).copied().unwrap_or(0) < limit_of(settings, id)
        };
        // A task stays on its machine for all its roles: its worktree is there.
        if let Place::Machine { machine, .. } = &entry.task.live {
            // An agent given to it since then may be one that starts only here.
            if let Some(why) = self.starts_only_here(entry, machine, settings) {
                let words = Self::cannot_words(settings, machine, &why, cx);
                runs.insert(number, RunNote::HereOnly(words));
                return None;
            }
            return self.spot_on(entry, &machine.clone(), used, runs, settings, cx);
        }
        // Where its Where says: this machine only, or one machine only, which neither the order nor
        // the load rule changes.
        let choice = entry
            .task
            .file
            .fields
            .machine_choice()
            .resolve(|id| machine_settings(settings, id).is_some());
        // A `task.json` task whose work is in a worktree here stays with it until it is moved.
        let works_here = entry.is_json()
            && entry
                .branch
                .as_ref()
                .is_some_and(|b| b.worktree.is_some() || b.switched.is_some());
        let choice = if works_here {
            glint_tasks::MachineChoice::Local
        } else {
            choice
        };
        match choice {
            glint_tasks::MachineChoice::Local => {
                let id = LOCAL_MACHINE.to_string();
                if free(&id, used) {
                    *used.entry(id).or_default() += 1;
                    return Some(Spot::Here);
                }
                runs.insert(
                    number,
                    RunNote::Queued(glint_tasks::runner::Wait::Limit(limit_of(settings, &id))),
                );
                return None;
            }
            glint_tasks::MachineChoice::Id(id) => {
                if let Some(why) = self.cannot_go(entry, &id, settings) {
                    let words = Self::cannot_words(settings, &id, &why, cx);
                    runs.insert(number, RunNote::HereOnly(words));
                    return None;
                }
                return match self.work().runner.machines.origin {
                    Origin::Has => self.spot_on(entry, &id, used, runs, settings, cx),
                    Origin::None => {
                        runs.insert(
                            number,
                            RunNote::HereOnly(
                                glint_l10n::tr!(
                                    glint_ui::locale(cx),
                                    "The project has no origin remote, so its tasks run only on this machine."
                                )
                                .to_string(),
                            ),
                        );
                        None
                    }
                    _ => {
                        self.ask_origin(settings, cx);
                        runs.insert(
                            number,
                            RunNote::WaitingFor(Self::machine_name(settings, &id)),
                        );
                        None
                    }
                };
            }
            glint_tasks::MachineChoice::Auto => {}
        }
        let order = run_on(settings);
        let has_local = order.iter().any(|id| id == LOCAL_MACHINE);
        let found = places::auto(&order, |id| {
            let cannot = (id != LOCAL_MACHINE)
                .then(|| self.cannot_go(entry, id, settings))
                .flatten();
            self.says(id, used, cannot, settings)
        });
        let waits = match found {
            Auto::Takes(id) => {
                *used.entry(id.clone()).or_default() += 1;
                return Some(if id == LOCAL_MACHINE {
                    Spot::Here
                } else {
                    Spot::There(id)
                });
            }
            Auto::Asks(id) => {
                if matches!(self.work().runner.machines.origin, Origin::Has) {
                    self.ask_machine(&id, settings, cx);
                } else {
                    self.ask_origin(settings, cx);
                }
                runs.insert(
                    number,
                    RunNote::WaitingFor(Self::machine_name(settings, &id)),
                );
                return None;
            }
            Auto::Waits(waits) => waits,
        };
        // Without `origin` the other machines are out, and the task runs here even when `runOn`
        // leaves this machine out.
        if waits.no_origin && !has_local {
            let id = LOCAL_MACHINE.to_string();
            if free(&id, used) {
                *used.entry(id).or_default() += 1;
                return Some(Spot::Here);
            }
        }
        // The card says why it waits here.
        let note = if waits.no_origin {
            RunNote::HereOnly(
                glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "The project has no origin remote, so its tasks run only on this machine."
                )
                .to_string(),
            )
        } else if let Some(machine) = waits.busy {
            RunNote::Busy(Self::machine_name(settings, &machine))
        } else if let Some(machine) = waits.lost.filter(|_| !waits.full) {
            RunNote::WaitingFor(Self::machine_name(settings, &machine))
        } else if let Some((machine, why)) = waits.cannot.filter(|_| !waits.full) {
            // No machine of `runOn` can ever take it.
            RunNote::HereOnly(Self::cannot_words(settings, &machine, &why, cx))
        } else {
            RunNote::Queued(glint_tasks::runner::Wait::Limit(
                self.machines_limit(settings),
            ))
        };
        runs.insert(number, note);
        None
    }

    /// What the machine `id` says to Auto, with `used` slots taken on each machine; `cannot`: why it
    /// can never take the task.
    fn says(
        &self,
        id: &str,
        used: &HashMap<String, usize>,
        cannot: Option<places::CannotTake>,
        settings: &GlintSettings,
    ) -> Says {
        let load = Load {
            busy: used.get(id).copied().unwrap_or(0),
            limit: limit_of(settings, id),
        };
        let full = load.busy >= load.limit;
        if id == LOCAL_MACHINE {
            return if full { Says::Full } else { Says::Room(load) };
        }
        if let Some(why) = cannot {
            return Says::Cannot(why);
        }
        let machines = &self.work().runner.machines;
        match (&machines.origin, machines.reach.get(id)) {
            (Origin::None, _) => Says::NoOrigin,
            (Origin::Has, _) if self.too_busy(id, settings) => Says::Busy,
            (Origin::Has, Some(Reach::Lost)) => Says::Lost,
            // One with no free slot is not waited for, whatever it would answer.
            _ if full => Says::Full,
            (Origin::Has, Some(Reach::Online)) => Says::Room(load),
            _ => Says::Unknown(load),
        }
    }

    /// What each machine of `runOn` says to Auto about a new task, in its order: New Task names
    /// the one it would be.
    fn auto_for_a_new_task(&self, settings: &GlintSettings) -> Vec<(String, Says)> {
        let machines = &self.work().runner.machines;
        let used = &machines.used;
        run_on(settings)
            .into_iter()
            .map(|id| {
                // A new task is a `task.json` one, which needs Glint there.
                let cannot = (!has_glint(settings, &id)).then_some(places::CannotTake::NoGlint);
                let says = match self.says(&id, used, cannot, settings) {
                    // Its host said a moment ago how busy it is, so it answers.
                    Says::Unknown(load)
                        if matches!(machines.origin, Origin::Has)
                            && machines.loads.contains_key(&id) =>
                    {
                        Says::Room(load)
                    }
                    says => says,
                };
                (id, says)
            })
            .collect()
    }

    /// Why nothing starts for a task that is on `machine` already: an agent given to it since then
    /// may be one that Glint starts only here.
    fn starts_only_here(
        &self,
        entry: &TaskEntry,
        machine: &str,
        settings: &GlintSettings,
    ) -> Option<places::CannotTake> {
        if machine == LOCAL_MACHINE {
            return None;
        }
        places::agent_of_here(entry, &Self::roles_config(settings)).map(places::CannotTake::Agent)
    }

    /// "Old laptop: no Glint there: connect it by code".
    fn cannot_words(
        settings: &GlintSettings,
        id: &str,
        why: &places::CannotTake,
        cx: &App,
    ) -> String {
        let name = Self::machine_name(settings, id);
        format!("{name}: {}", why.text(glint_ui::locale(cx)))
    }

    /// Why the machine `id` can never take the task, if it cannot.
    fn cannot_go(
        &self,
        entry: &TaskEntry,
        id: &str,
        settings: &GlintSettings,
    ) -> Option<places::CannotTake> {
        places::cannot_take(
            entry,
            has_glint(settings, id),
            &Self::roles_config(settings),
        )
    }

    /// Whether the machine paired by code said last that it is too busy for a new task of Auto, or
    /// in use.
    fn too_busy(&self, id: &str, settings: &GlintSettings) -> bool {
        self.work()
            .runner
            .machines
            .loads
            .get(id)
            .is_some_and(|busy| busy.too_busy(settings.work_busy_at.clamp(1, 100)))
    }

    /// The task goes only to machine `id`: when it answers and has a free slot; otherwise it waits
    /// for it (the rule for a task already there and for one sent there).
    fn spot_on(
        &mut self,
        entry: &TaskEntry,
        machine: &str,
        used: &mut HashMap<String, usize>,
        runs: &mut HashMap<u32, RunNote>,
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) -> Option<Spot> {
        let number = entry.number();
        let free = |id: &str, used: &HashMap<String, usize>| {
            used.get(id).copied().unwrap_or(0) < limit_of(settings, id)
        };
        {
            let machine = machine.to_string();
            if self.machine_online(&machine) {
                if free(&machine, used) {
                    *used.entry(machine.clone()).or_default() += 1;
                    return Some(Spot::There(machine));
                }
                runs.insert(
                    number,
                    RunNote::Queued(glint_tasks::runner::Wait::Limit(limit_of(
                        settings, &machine,
                    ))),
                );
                return None;
            }
            self.ask_machine(&machine, settings, cx);
            runs.insert(
                number,
                RunNote::WaitingFor(Self::machine_name(settings, &machine)),
            );
            None
        }
    }

    /// Whether a reviewer of the task may start now on the task's machine; counts it.
    fn reviewer_slot(
        &mut self,
        entry: &TaskEntry,
        used: &mut HashMap<String, usize>,
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) -> bool {
        let machine = self.machine_for(entry);
        if self.starts_only_here(entry, &machine, settings).is_some() {
            return false;
        }
        if !self.machine_online(&machine) {
            self.ask_machine(&machine, settings, cx);
            return false;
        }
        let used_here = used.entry(machine.clone()).or_default();
        if *used_here < limit_of(settings, &machine) {
            *used_here += 1;
            return true;
        }
        false
    }

    /// The cards of tasks that are shown as they were last seen on their machine, or for which
    /// nothing starts there, say so.
    fn note_lost_machines(
        &self,
        tasks: &[TaskEntry],
        runs: &mut HashMap<u32, RunNote>,
        settings: &GlintSettings,
        cx: &App,
    ) {
        for entry in tasks {
            let machine = machine_of_entry(entry);
            if machine == LOCAL_MACHINE || entry.stage() == glint_tasks::Stage::Done {
                continue;
            }
            // What waits for the owner is said first, while the machine answers.
            let theirs = matches!(
                runs.get(&entry.number()),
                Some(RunNote::Failed(_) | RunNote::Stopped | RunNote::OutOfRounds(_))
            );
            if theirs && !self.machine_lost(machine) {
                continue;
            }
            let as_of = || {
                let exchanged = &self.work().runner.machines.exchanged;
                exchanged.get(&entry.task.name).copied()
            };
            if self.machine_lost(machine) {
                let machine = Self::machine_name(settings, machine);
                let note = if entry.is_json() {
                    RunNote::NoAnswer {
                        machine,
                        as_of: as_of(),
                    }
                } else {
                    RunNote::WaitingFor(machine)
                };
                runs.insert(entry.number(), note);
            } else if let Some(why) = self.work().runner.machines.unread.get(&entry.task.name) {
                let note = RunNote::NotRead {
                    machine: Self::machine_name(settings, machine),
                    why: why.clone(),
                    as_of: as_of(),
                };
                runs.insert(entry.number(), note);
            } else if let Some(why) = self.starts_only_here(entry, machine, settings) {
                let words = Self::cannot_words(settings, machine, &why, cx);
                runs.insert(entry.number(), RunNote::HereOnly(words));
            }
        }
    }

    /// Asks the machine whether it answers (its system first, when it is not known yet).
    fn ask_machine(&mut self, id: &str, settings: &GlintSettings, cx: &mut Context<Self>) {
        if id == LOCAL_MACHINE
            || matches!(
                self.work().runner.machines.reach.get(id),
                Some(Reach::Asking(_) | Reach::Lost)
            )
        {
            return;
        }
        let Some(machine) = machine_settings(settings, id).cloned() else {
            return;
        };
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let configured = settings.ssh_path.clone();
        let asked = cx.background_spawn(async move {
            let ssh = machines::ssh_program(&configured);
            let answer = machines::reach(&machine, &ssh, &data).and_then(|m| machines::ping(&m));
            (ssh, answer)
        });
        let work_id = self.work().id;
        let id = id.to_owned();
        let key = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let (ssh, answer) = asked.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().runner.machines.ssh = Some(ssh);
                    match answer {
                        Ok(()) => this.machine_answered(&id, cx),
                        Err(why) => this.machine_lost_now(&id, why.to_string(), cx),
                    }
                    this.run_queue(cx);
                })
            })
            .ok();
        });
        self.work_mut()
            .runner
            .machines
            .reach
            .insert(key, Reach::Asking(task));
    }

    /// The machine answers: its lost chats give way to new ones, which go on from the task
    /// file there.
    fn machine_answered(&mut self, id: &str, cx: &mut Context<Self>) {
        self.work_mut()
            .runner
            .machines
            .reach
            .insert(id.to_owned(), Reach::Online);
        let lost_here = |view: &Entity<AgentView>, cx: &App| {
            let view = view.read(cx);
            view.lost_machine() && view.remote().is_some_and(|r| r.id == id)
        };
        let runner = &mut self.work_mut().runner;
        runner
            .chats
            .retain(|_, chat| chat.view.upgrade().is_none_or(|view| !lost_here(&view, cx)));
        runner
            .review_chats
            .retain(|_, chat| chat.view.upgrade().is_none_or(|view| !lost_here(&view, cx)));
        self.sync_machines(cx);
    }

    /// The machine did not answer: it takes nothing until it is asked again, a minute on.
    fn machine_lost_now(&mut self, id: &str, why: String, cx: &mut Context<Self>) {
        log::info!("machines: {id} does not answer: {why}");
        self.work_mut()
            .runner
            .machines
            .reach
            .insert(id.to_owned(), Reach::Lost);
        if self.work().runner.machines.retry.is_some() {
            return;
        }
        let work_id = self.work().id;
        self.work_mut().runner.machines.retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETRY_EVERY).await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| this.retry_machines_now(cx))
            })
            .ok();
        }));
    }

    /// Asks every machine that did not answer again now (what the minute's timer does).
    fn retry_machines_now(&mut self, cx: &mut Context<Self>) {
        self.work_mut().runner.machines.retry = None;
        let settings = self.work_settings(cx);
        let lost: Vec<String> = self
            .work()
            .runner
            .machines
            .reach
            .iter()
            .filter(|(_, reach)| matches!(reach, Reach::Lost))
            .map(|(id, _)| id.clone())
            .collect();
        for id in lost {
            self.work_mut().runner.machines.reach.remove(&id);
            self.ask_machine(&id, &settings.glint, cx);
        }
        self.run_queue(cx);
    }

    /// Asks once whether the project has an `origin`.
    fn ask_origin(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        if !matches!(self.work().runner.machines.origin, Origin::Unknown) {
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let git = self.work_config_with(settings, cx).git;
        let asked = cx.background_spawn(async move { machines::origin_url(&root, &git) });
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let url = asked.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().runner.machines.origin = if url.is_some() {
                        Origin::Has
                    } else {
                        Origin::None
                    };
                    this.run_queue(cx);
                })
            })
            .ok();
        });
        self.work_mut().runner.machines.origin = Origin::Asking(task);
    }

    /// Each pass: the records are read once, the sync's timer runs while tasks are there, a
    /// remote chat that lost its machine marks the machine, and one that finished a turn
    /// reads its task file there.
    fn watch_machines(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        if settings.machines.is_empty() && self.work().runner.machines.placed.is_empty() {
            return;
        }
        // New Task says which machine Auto would take, which this decides.
        self.ask_origin(settings, cx);
        self.watch_loads(settings, cx);
        if !self.work().runner.machines.loaded {
            self.work_mut().runner.machines.loaded = true;
            self.sync_machines_with(settings, cx);
        }
        if self.work().runner.machines.ticker.is_none() {
            let work_id = self.work().id;
            self.work_mut().runner.machines.ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(SYNC_EVERY).await;
                    let going = this
                        .update(cx, |this, cx| {
                            this.with_work(work_id, cx, |this, cx| this.sync_machines(cx))
                        })
                        .ok()
                        .flatten()
                        .is_some();
                    if !going {
                        break;
                    }
                }
            }));
        }
        let views: Vec<Entity<AgentView>> = self.open_role_chats().map(|(_, view)| view).collect();
        let mut turn_ended = false;
        let mut lost: Vec<String> = Vec::new();
        for view in views {
            let (remote, working, is_lost) = {
                let view = view.read(cx);
                (
                    view.remote().map(|r| r.id.clone()),
                    view.messages_wait()
                        || matches!(State::of(view.activity()), State::Working | State::NeedsYou),
                    view.lost_machine(),
                )
            };
            let Some(machine) = remote else {
                continue;
            };
            let id = view.entity_id();
            if is_lost {
                lost.push(machine);
                self.work_mut().runner.machines.working.remove(&id);
            } else if working {
                self.work_mut().runner.machines.working.insert(id);
            } else if self.work_mut().runner.machines.working.remove(&id) {
                turn_ended = true;
                self.await_exchange(id);
                self.turn_ended_there(id, cx);
            }
        }
        for machine in lost {
            if matches!(
                self.work().runner.machines.reach.get(&machine),
                Some(Reach::Online)
            ) {
                let why = format!("The connection to {machine} was lost.");
                self.machine_lost_now(&machine, why, cx);
            }
        }
        if turn_ended {
            self.sync_machines_with(settings, cx);
        }
    }

    /// Reads the task files there into their mirrors (what the 30 s timer and a finished
    /// turn do), then the tasks again when something changed.
    fn sync_machines(&mut self, cx: &mut Context<Self>) {
        self.sync_machines_with(&self.work_settings(cx).glint, cx);
    }

    fn sync_machines_with(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        if self.work().runner.machines.syncing.is_some() {
            self.work_mut().runner.machines.sync_again = true;
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let config = self.work_config_with(settings, cx);
        let (folder, git) = (config.folder, config.git);
        let configured = settings.ssh_path.clone();
        let machines = settings.machines.clone();
        let leaving = self.work().runner.machines.leaving.clone();
        self.work_mut().runner.machines.syncs += 1;
        let this_sync = self.work().runner.machines.syncs;
        let lost: HashSet<String> = self
            .work()
            .runner
            .machines
            .reach
            .iter()
            .filter(|(_, reach)| matches!(reach, Reach::Lost))
            .map(|(id, _)| id.clone())
            .collect();
        let read = cx.background_spawn(async move {
            let ssh = machines::ssh_program(&configured);
            let placed = machines::placed_tasks(&data, &root);
            let mut changed = false;
            // The tasks brought together with their copies there now.
            let mut brought: HashSet<String> = HashSet::new();
            // The tasks whose exchange failed while their machine answers, and why.
            let mut unread: HashMap<String, String> = HashMap::new();
            // What could not be removed there after a task was deleted here.
            let mut left: Vec<LeftThere> = Vec::new();
            let mut unreachable: Vec<(String, String)> = Vec::new();
            for (task, dir) in &placed {
                if lost.contains(&task.machine)
                    || unreachable.iter().any(|(id, _)| *id == task.machine)
                    || leaving.contains(&task.task)
                {
                    continue;
                }
                let Some(settings) = machines.iter().find(|m| m.id == task.machine) else {
                    continue;
                };
                let mut lost_here = false;
                let result = if task.copy.is_some() {
                    let exchange = copies::Exchange {
                        project: &root,
                        data: &data,
                        tasks: &folder,
                        settings,
                        ssh: &ssh,
                        git: &git,
                    };
                    match copies::whereabouts(&exchange, task, dir) {
                        Whereabouts::Here(now, dir) => {
                            let followed = now.task != task.task;
                            copies::exchange(&exchange, &now, &dir).map(|here| here || followed)
                        }
                        // Deleted here: its copy goes too, once its machine answers.
                        Whereabouts::Deleted => {
                            machines::ping(&machines::machine_of(task, settings, &ssh)).map(|()| {
                                if let Err(why) = copies::leave(&exchange, task, dir, false) {
                                    left.push(LeftThere::of(task, settings, &why));
                                }
                                true
                            })
                        }
                        Whereabouts::Unknown => {
                            log::warn!("machines: the folder of {} is not found here", task.task);
                            lost_here = true;
                            Ok(false)
                        }
                    }
                } else {
                    machines::sync(
                        &machines::machine_of(task, settings, &ssh),
                        task,
                        dir,
                        &folder,
                    )
                };
                if result.is_ok() && !lost_here {
                    brought.insert(task.task.clone());
                }
                match result {
                    Ok(true) => changed = true,
                    Ok(false) => {}
                    Err(Refusal::Unreachable(why)) => {
                        unreachable.push((task.machine.clone(), why));
                    }
                    Err(refusal @ Refusal::VersionsDiffer(_)) => {
                        unreachable.push((task.machine.clone(), refusal.to_string()));
                    }
                    Err(why) => {
                        log::warn!("machines: could not read {}: {why}", task.task);
                        if task.copy.is_some() {
                            unread.insert(task.task.clone(), why.to_string());
                        }
                    }
                }
            }
            // This machine's sessions on each machine paired by code.
            let mut sessions = Vec::new();
            for settings in machines.iter().filter(|m| m.kind == MachineKind::Link) {
                if lost.contains(&settings.id)
                    || unreachable.iter().any(|(id, _)| *id == settings.id)
                {
                    continue;
                }
                let listed = machines::reach(settings, &ssh, &data)
                    .and_then(|machine| machines::sessions_there(&machine));
                match listed {
                    Ok(list) => sessions.push((settings.id.clone(), list)),
                    Err(why) => log::info!("machines: sessions on {}: {why}", settings.id),
                }
            }
            // An exchange may have put a copy there again, or a deleted task's record is gone.
            let placed = machines::placed_tasks(&data, &root);
            let exchanged: HashMap<String, SystemTime> = placed
                .iter()
                .filter_map(|(task, dir)| Some((task.task.clone(), copies::last_exchange(dir)?)))
                .collect();
            Synced {
                ssh,
                placed,
                changed,
                unreachable,
                sessions,
                brought,
                exchanged,
                unread,
                left,
            }
        });
        let work_id = self.work().id;
        self.work_mut().runner.machines.syncing = Some(cx.spawn(async move |this, cx| {
            let Synced {
                ssh,
                placed,
                changed,
                unreachable,
                sessions,
                brought,
                exchanged,
                unread,
                left,
            } = read.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Some(watch) = paired::watch(cx) {
                        watch.update(cx, |watch, cx| {
                            for (id, sessions) in &sessions {
                                watch.heard(id, machines::chats::chats_of(sessions), cx);
                            }
                        });
                    }
                    let machines = &mut this.work_mut().runner.machines;
                    machines.syncing = None;
                    machines.sessions.extend(sessions);
                    machines.ssh = Some(ssh);
                    machines.exchanged = exchanged;
                    machines.unread = unread;
                    let had = machines.placed.len();
                    machines.placed = placed
                        .into_iter()
                        .map(|(task, dir)| (task.task.clone(), (task, dir)))
                        .collect();
                    let records_changed = had != machines.placed.len();
                    for (id, why) in unreachable {
                        this.machine_lost_now(&id, why, cx);
                    }
                    for left in left {
                        this.say_left_there(left, cx);
                    }
                    this.brought_together(this_sync, &brought);
                    if changed || records_changed {
                        this.read_work(cx);
                    } else {
                        this.run_queue(cx);
                    }
                    if std::mem::take(&mut this.work_mut().runner.machines.sync_again) {
                        this.sync_machines(cx);
                    }
                })
            })
            .ok();
        }));
    }

    /// Names what stayed on a machine after its task left it, for the person to remove.
    fn say_left_there(&mut self, left: LeftThere, cx: &mut Context<Self>) {
        log::warn!(
            "machines: {} is left on {}: {}",
            left.folder,
            left.machine,
            left.why
        );
        let title = glint_l10n::tr!(
            glint_ui::locale(cx),
            "Task {name} left its folder on {machine}",
            name = left.task,
            machine = left.machine
        );
        self.notify(
            Notification::info(title).message(format!("{}\n{}", left.folder, left.why)),
            cx,
        );
    }

    /// The tasks done and merged while they were on another machine leave it: the worktree and
    /// the copy there go. What is not committed there stays, and is named.
    fn finish_there(
        &mut self,
        tasks: &[TaskEntry],
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) {
        for entry in tasks {
            let name = &entry.task.name;
            let machine = machine_of_entry(entry).to_owned();
            if machine == LOCAL_MACHINE
                || !entry.is_json()
                || entry.stage() != glint_tasks::Stage::Done
                || !entry.task.merged
                || !self.machine_online(&machine)
                || self.work().runner.machines.leaving.contains(name)
            {
                continue;
            }
            let Some(job) = self.exchange_of(name, settings, cx) else {
                continue;
            };
            self.work_mut().runner.machines.leaving.insert(name.clone());
            let left = cx.background_spawn(async move { job.leave(false) });
            let work_id = self.work().id;
            let name = name.clone();
            cx.spawn(async move |this, cx| {
                let left = left.await;
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let machines = &mut this.work_mut().runner.machines;
                        machines.placed.remove(&name);
                        if let Some(left) = left {
                            this.say_left_there(left, cx);
                        }
                        this.read_work(cx);
                    })
                })
                .ok();
            })
            .detach();
        }
    }

    /// The chat `id` ended its turn there: what its agent did is here once a sync that begins
    /// from now on worked.
    fn await_exchange(&mut self, id: EntityId) {
        let number = self
            .open_role_chats()
            .find(|(_, view)| view.entity_id() == id)
            .map(|(number, _)| number);
        let work = self.work_mut();
        let Some(number) = number else {
            return;
        };
        if work.snapshot.task(number).is_some_and(TaskEntry::is_json) {
            let next = work.runner.machines.syncs + 1;
            work.runner.machines.awaiting.insert(number, next);
        }
    }

    /// The sync `sync` brought the tasks `names` together with their copies there: their agents'
    /// ended turns count. So do those of tasks that are there no more.
    fn brought_together(&mut self, sync: u64, names: &HashSet<String>) {
        let work = self.work_mut();
        let machines = &mut work.runner.machines;
        let snapshot = &work.snapshot;
        let placed = &machines.placed;
        machines.awaiting.retain(|number, needs| {
            *needs > sync
                || snapshot.task(*number).is_some_and(|entry| {
                    placed.contains_key(&entry.task.name) && !names.contains(&entry.task.name)
                })
        });
    }

    /// The tasks whose agent did, or may have done, something on another machine that is not here
    /// yet: nothing is concluded from the end of its turn.
    fn unread_turns(&self) -> HashSet<u32> {
        let work = self.work();
        let machines = &work.runner.machines;
        self.open_role_chats()
            .filter(|(number, view)| {
                machines.working.contains(&view.entity_id())
                    && work.snapshot.task(*number).is_some_and(TaskEntry::is_json)
            })
            .map(|(number, _)| number)
            .chain(machines.awaiting.keys().copied())
            .collect()
    }

    /// The open chats of the tasks' roles and fixers, by task.
    fn open_role_chats(&self) -> impl Iterator<Item = (u32, Entity<AgentView>)> {
        let runner = &self.work().runner;
        runner
            .chats
            .iter()
            .chain(&runner.review_chats)
            .filter_map(|(number, chat)| Some((*number, chat.view.upgrade()?)))
            .chain(runner.fixes.chats())
    }

    /// What brings the task `name` together with its copy there, off the main thread; `None` for a
    /// task that has none.
    fn exchange_of(
        &self,
        name: &str,
        settings: &GlintSettings,
        cx: &Context<Self>,
    ) -> Option<ExchangeJob> {
        let (placed, _) = self.work().runner.machines.placed.get(name)?;
        placed.copy.as_ref()?;
        let config = self.work_config_with(settings, cx);
        Some(ExchangeJob {
            project: self.work_root(cx)?,
            data: glint_base::persistence::data_dir()?,
            tasks: config.folder,
            git: config.git,
            settings: machine_settings(settings, &placed.machine)?.clone(),
            ssh: settings.ssh_path.clone(),
            name: name.to_owned(),
        })
    }

    /// Has every message to the agent of `view` wait until the task `name` and its copy there are
    /// brought together, so that the agent reads what the person changed.
    fn exchange_before_messages(
        &mut self,
        view: &Entity<AgentView>,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let work_id = self.work().id;
        let name = name.to_owned();
        let before: glint_agent_ui::agent::BeforeMessage = std::rc::Rc::new(move |cx| {
            let this = this.clone();
            let name = name.clone();
            cx.spawn(async move |cx| {
                let job = this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let settings = this.work_settings(cx);
                        this.exchange_of(&name, &settings.glint, cx)
                    })
                    .flatten()
                });
                let Ok(Some(job)) = job else {
                    return;
                };
                let done = cx.background_spawn(async move { job.exchange() }).await;
                match done {
                    Ok(false) => {}
                    Ok(true) => {
                        this.update(cx, |this, cx| {
                            this.with_work(work_id, cx, |this, cx| this.read_work(cx))
                        })
                        .ok();
                    }
                    // The message still goes: the chat says itself when its machine is lost, and the
                    // task what else is wrong.
                    Err(why) => {
                        log::warn!("machines: before a message to {name}: {why}");
                        if !matches!(why, Refusal::Unreachable(_) | Refusal::VersionsDiffer(_)) {
                            this.update(cx, |this, cx| {
                                this.with_work(work_id, cx, |this, cx| {
                                    let machines = &mut this.work_mut().runner.machines;
                                    machines.unread.insert(name, why.to_string());
                                    this.run_queue(cx);
                                })
                            })
                            .ok();
                        }
                    }
                }
            })
        });
        view.update(cx, |view, _| view.set_before_message(before));
    }

    /// The remote a chat of the task `name` on the machine `id` runs through, and its folder
    /// here; `None` while the task's record is not read yet.
    fn chat_there(&self, name: &str, settings: &GlintSettings) -> Option<(PathBuf, Remote)> {
        let (placed, dir) = self.work().runner.machines.placed.get(name)?;
        Self::remote_of(
            placed,
            dir,
            settings,
            self.work().runner.machines.ssh.as_deref()?,
        )
    }

    /// The remote of a task taken there just now.
    fn remote_of(
        placed: &Placed,
        dir: &Path,
        settings: &GlintSettings,
        ssh: &Path,
    ) -> Option<(PathBuf, Remote)> {
        let machine_settings = machine_settings(settings, &placed.machine)?;
        let machine = machines::machine_of(placed, machine_settings, ssh);
        Some((
            machines::mirror_of(dir),
            Remote {
                machine,
                id: placed.machine.clone(),
                name: machine_settings.shown_name().to_owned(),
                cwd: placed.worktree.clone(),
                folder: machine_settings.folder.clone(),
                claude: machine_settings.claude_path.clone(),
                codex: machine_settings.codex_path.clone(),
                session: None,
                max: 0,
                chat: false,
            },
        ))
    }

    /// Remembers a task just taken there, so its later chats find it.
    fn remember_placed(&mut self, placed: Placed, dir: PathBuf, ssh: PathBuf) {
        let machines = &mut self.work_mut().runner.machines;
        machines.ssh = Some(ssh);
        machines.leaving.remove(&placed.task);
        machines.placed.insert(placed.task.clone(), (placed, dir));
    }

    /// A take there failed because the project has no `origin`, or the machine did not
    /// answer: the task goes back to the queue (else it fails as a local take does).
    fn refused_there(
        &mut self,
        number: u32,
        machine: &str,
        refusal: Refusal,
        cx: &mut Context<Self>,
    ) {
        match refusal {
            Refusal::NoOrigin => {
                self.work_mut().runner.machines.origin = Origin::None;
                self.run_queue(cx);
            }
            // Glint there runs another version: no task goes there until they match, as with a
            // machine that does not answer.
            Refusal::Unreachable(why) => {
                self.machine_lost_now(machine, why, cx);
                self.run_queue(cx);
            }
            refusal @ Refusal::VersionsDiffer(_) => {
                self.machine_lost_now(machine, refusal.to_string(), cx);
                self.run_queue(cx);
            }
            // The settings changed since the queue chose the machine: it chooses again.
            Refusal::NoGlint => self.run_queue(cx),
            Refusal::Failed(why) => {
                let failure = glint_tasks::fix::Failure::new(
                    glint_tasks::fix::Step::Unknown,
                    machine,
                    "",
                    "",
                    &why,
                    None,
                );
                self.take_failed(number, failure, cx);
            }
            Refusal::Step(failure) => self.take_failed(number, *failure, cx),
        }
    }

    /// The name a machine shows ("Home PC"); its id when it has none.
    fn machine_name(settings: &GlintSettings, id: &str) -> String {
        machine_settings(settings, id).map_or_else(|| id.to_owned(), |m| m.shown_name().to_owned())
    }
}

impl<W: WorkWindow> WorkMachinesParts for W {}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::seeds::{self, Rng};

    /// Auto takes the machine with the smallest share of its agents busy, and of equal ones the
    /// first of `runOn`, whatever the loads are. The model sorts the machines with room by their
    /// share as a number.
    #[test]
    fn auto_takes_the_freest() {
        let ids: Vec<String> = ["local", "pc", "server", "laptop"].map(Into::into).to_vec();
        seeds::run(
            "glint-work",
            "auto_takes_the_freest",
            seeds::DEFAULT_ITERATIONS,
            |rng: &mut Rng| {
                let machines: Vec<(String, usize, usize, bool)> = ids
                    .iter()
                    .map(|id| {
                        let limit = 1 + rng.below(6);
                        (id.clone(), rng.below(limit + 1), limit, rng.chance(25))
                    })
                    .collect();
                let found = places::auto(&ids, |id| {
                    let (_, busy, limit, away) =
                        machines.iter().find(|m| m.0 == id).expect("known");
                    let load = Load {
                        busy: *busy,
                        limit: *limit,
                    };
                    match (*away, busy < limit) {
                        (true, _) => Says::Lost,
                        (_, true) => Says::Room(load),
                        (_, false) => Says::Full,
                    }
                });
                let mut model: Vec<(f64, usize)> = Vec::new();
                for (ix, (_, busy, limit, away)) in machines.iter().enumerate() {
                    if !away && busy < limit {
                        let [busy, limit] = [*busy, *limit]
                            .map(|n| f64::from(u32::try_from(n).expect("a small number")));
                        model.push((busy / limit, ix));
                    }
                }
                model.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                match (model.first(), found) {
                    (Some((_, ix)), Auto::Takes(id)) => assert_eq!(id, ids[*ix], "{machines:?}"),
                    (None, Auto::Waits(_)) => {}
                    (model, found) => panic!("{model:?} and {found:?} of {machines:?}"),
                }
            },
        );
    }
}
