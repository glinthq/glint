//! The runner's other machines: where a task goes by `glint.work.runOn` and each machine's limit,
//! whether a machine answers, the sync of the task files there into their mirrors here, and the
//! lost machine's retry. What goes over SSH runs off the main thread ([`glint_pickers::machines`]);
//! this keeps what came back.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_agent::remote::Remote;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::State;
use glint_settings::settings::{GlintSettings, LOCAL_MACHINE, MachineKind, MachineSettings};
use glint_tasks::Place;
use glint_work_ui::{RunNote, TaskEntry};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Task};

use super::work_asks::*;
use glint_pickers::machines::{self, Placed, Refusal};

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
    /// It did not answer (why is in the log, and on the Agent Profiles page's Check).
    Lost,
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

/// Each machine's limit: `glint.work.maxAgents` here, `maxAgents` there.
pub(super) fn limit_of(settings: &GlintSettings, id: &str) -> usize {
    if id == LOCAL_MACHINE {
        return settings.work_max_agents.max(1) as usize;
    }
    machine_settings(settings, id).map_or(0, |m| m.max_agents.max(1) as usize)
}

/// The machines of `glint.work.runOn` that exist, in order; `local` when none does.
pub(super) fn run_on(settings: &GlintSettings) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in &settings.work_run_on {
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

    /// Where a task that `plan` started goes: the machine it is on already, else the first
    /// machine of `runOn` with a free slot that answers. `None`: it waits, and `runs` says
    /// why.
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
        let choice = if entry.is_json() {
            use glint_tasks::MachineChoice;
            if matches!(choice, MachineChoice::Id(_))
                || (choice == MachineChoice::Auto
                    && !run_on(settings).iter().any(|id| id == LOCAL_MACHINE))
            {
                runs.insert(
                    number,
                    RunNote::HereOnly(
                        glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "Tasks in the new format run locally until PC sync is available."
                        )
                        .to_string(),
                    ),
                );
                return None;
            }
            MachineChoice::Local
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
        let mut no_origin = false;
        let mut busy: Option<String> = None;
        let mut lost: Option<String> = None;
        // Whether a machine that could take the task has all the agents it may.
        let mut full = false;
        for id in run_on(settings) {
            if id == LOCAL_MACHINE {
                if free(&id, used) {
                    *used.entry(id).or_default() += 1;
                    return Some(Spot::Here);
                }
                full = true;
                continue;
            }
            match self.work().runner.machines.origin {
                Origin::None => {
                    no_origin = true;
                    continue;
                }
                Origin::Unknown => {
                    self.ask_origin(settings, cx);
                    runs.insert(
                        number,
                        RunNote::WaitingFor(Self::machine_name(settings, &id)),
                    );
                    return None;
                }
                Origin::Asking(_) => {
                    runs.insert(
                        number,
                        RunNote::WaitingFor(Self::machine_name(settings, &id)),
                    );
                    return None;
                }
                Origin::Has => {}
            }
            // Auto passes by a machine that is busy or in use.
            if self.too_busy(&id, settings) {
                busy.get_or_insert_with(|| Self::machine_name(settings, &id));
                continue;
            }
            match self.work().runner.machines.reach.get(&id) {
                Some(Reach::Online) if free(&id, used) => {
                    *used.entry(id.clone()).or_default() += 1;
                    return Some(Spot::There(id));
                }
                Some(Reach::Online) => full = true,
                Some(Reach::Lost) => {
                    lost.get_or_insert_with(|| Self::machine_name(settings, &id));
                }
                Some(Reach::Asking(_)) => {
                    // The first machine in order is waited for before the next is used.
                    runs.insert(
                        number,
                        RunNote::WaitingFor(Self::machine_name(settings, &id)),
                    );
                    return None;
                }
                None => {
                    self.ask_machine(&id, settings, cx);
                    runs.insert(
                        number,
                        RunNote::WaitingFor(Self::machine_name(settings, &id)),
                    );
                    return None;
                }
            }
        }
        // Without `origin` the other machines are out, and the task runs here even when `runOn`
        // leaves this machine out.
        if no_origin && !run_on(settings).iter().any(|id| id == LOCAL_MACHINE) {
            let id = LOCAL_MACHINE.to_string();
            if free(&id, used) {
                *used.entry(id).or_default() += 1;
                return Some(Spot::Here);
            }
        }
        // The card says why it waits here.
        let note = if no_origin {
            RunNote::HereOnly(
                glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "The project has no origin remote, so its tasks run only on this machine."
                )
                .to_string(),
            )
        } else if let Some(machine) = busy {
            RunNote::Busy(machine)
        } else if let Some(machine) = lost.filter(|_| !full) {
            RunNote::WaitingFor(machine)
        } else {
            RunNote::Queued(glint_tasks::runner::Wait::Limit(
                self.machines_limit(settings),
            ))
        };
        runs.insert(number, note);
        None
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

    /// The cards of tasks on a machine that does not answer say so.
    fn note_lost_machines(
        &self,
        tasks: &[TaskEntry],
        runs: &mut HashMap<u32, RunNote>,
        settings: &GlintSettings,
    ) {
        for entry in tasks {
            let machine = machine_of_entry(entry);
            if machine != LOCAL_MACHINE
                && self.machine_lost(machine)
                && entry.stage() != glint_tasks::Stage::Done
            {
                runs.insert(
                    entry.number(),
                    RunNote::WaitingFor(Self::machine_name(settings, machine)),
                );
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
        let views: Vec<Entity<AgentView>> = self
            .work()
            .runner
            .chats
            .values()
            .chain(self.work().runner.review_chats.values())
            .filter_map(|chat| chat.view.upgrade())
            .collect();
        let mut turn_ended = false;
        let mut lost: Vec<String> = Vec::new();
        for view in views {
            let (remote, working, is_lost) = {
                let view = view.read(cx);
                (
                    view.remote().map(|r| r.id.clone()),
                    matches!(State::of(view.activity()), State::Working | State::NeedsYou),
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
        let folder = self.work_config_with(settings, cx).folder;
        let configured = settings.ssh_path.clone();
        let machines = settings.machines.clone();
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
            let mut unreachable: Vec<(String, String)> = Vec::new();
            for (task, dir) in &placed {
                if lost.contains(&task.machine)
                    || unreachable.iter().any(|(id, _)| *id == task.machine)
                {
                    continue;
                }
                let Some(machine) = machines.iter().find(|m| m.id == task.machine) else {
                    continue;
                };
                let machine = machines::machine_of(task, machine, &ssh);
                match machines::sync(&machine, task, dir, &folder) {
                    Ok(true) => changed = true,
                    Ok(false) => {}
                    Err(Refusal::Unreachable(why)) => {
                        unreachable.push((task.machine.clone(), why));
                    }
                    Err(refusal @ Refusal::VersionsDiffer(_)) => {
                        unreachable.push((task.machine.clone(), refusal.to_string()));
                    }
                    Err(why) => log::warn!("machines: could not read {}: {why}", task.task),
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
            (ssh, placed, changed, unreachable, sessions)
        });
        let work_id = self.work().id;
        self.work_mut().runner.machines.syncing = Some(cx.spawn(async move |this, cx| {
            let (ssh, placed, changed, unreachable, sessions) = read.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let machines = &mut this.work_mut().runner.machines;
                    machines.syncing = None;
                    machines.sessions.extend(sessions);
                    machines.ssh = Some(ssh);
                    let had = machines.placed.len();
                    machines.placed = placed
                        .into_iter()
                        .map(|(task, dir)| (task.task.clone(), (task, dir)))
                        .collect();
                    let records_changed = had != machines.placed.len();
                    for (id, why) in unreachable {
                        this.machine_lost_now(&id, why, cx);
                    }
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
            },
        ))
    }

    /// Remembers a task just taken there, so its later chats find it.
    fn remember_placed(&mut self, placed: Placed, dir: PathBuf, ssh: PathBuf) {
        let machines = &mut self.work_mut().runner.machines;
        machines.ssh = Some(ssh);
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
