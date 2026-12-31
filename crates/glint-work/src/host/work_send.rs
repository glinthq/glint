//! Sending a task to a paired PC, in the runner: the task's Where, how busy each machine paired by
//! code is, the sessions there that go on while this machine is away and are taken up again, a task
//! moved between machines, and the counts per machine.
//!
//! What goes over a link runs off the main thread ([`glint_pickers::machines`]); this keeps what
//! came back, as [`super::work_machines`] does for a machine over SSH.

use std::collections::HashMap;
use std::time::SystemTime;

use glint_agent::remote::Remote;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::State;
use glint_agent_ui::agent::places;
use glint_platform::Platform;
use glint_platform::remote::Carrier;
use glint_settings::settings::{GlintSettings, LOCAL_MACHINE, MachineKind};
use glint_tasks::format::FieldValue;
use glint_tasks::{Change, Place, Stage};
use glint_work_ui::picks::MachinePick;
use glint_work_ui::places::CannotTake;
use glint_work_ui::{Away, MachineCount, MoveFailed};
use gpui_kit::{AppContext as _, Context, Entity, EntityId, Task};

use super::work_asks::*;
use super::work_machines::{LOAD_EVERY, has_glint, limit_of, run_on};
use glint_base::notifications::Notification;
use glint_pickers::machines;

/// The name of this machine as Where shows it: "This Mac", "This PC", "This computer".
pub fn this_machine_name(platform: Platform, locale: glint_l10n::Locale) -> String {
    match platform {
        Platform::Mac => glint_l10n::tr!(locale, "This Mac").to_string(),
        Platform::Windows => glint_l10n::tr!(locale, "This PC").to_string(),
        Platform::Linux => glint_l10n::tr!(locale, "This computer").to_string(),
    }
}

/// One choice of Where, Run On… or Move to….
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineChoiceRow {
    /// What the `machine` field gets: `auto`, `local` or a machine's id.
    pub value: String,
    /// Its label ("Auto", "This Mac", "Home PC").
    pub label: String,
    /// Its state ("2/4", "in use", "does not answer"), or why it cannot take the task.
    pub detail: String,
    /// Why it cannot take the task: the row is dimmed and picks nothing.
    pub cannot: Option<CannotTake>,
}

impl MachineChoiceRow {
    /// The choice as a row of New Task's Where.
    pub(super) fn pick(self, locale: glint_l10n::Locale) -> MachinePick {
        match self.cannot {
            Some(why) => MachinePick::new(self.value, self.label, "").refused(&why, locale),
            // What Auto means now is said by the form, which knows the agents chosen.
            None if self.value == "auto" => MachinePick::new(self.value, self.label, ""),
            None => MachinePick::new(self.value, self.label, &self.detail),
        }
    }
}

/// How long a machine must have been gone, in seconds, for a turn that ended meanwhile to say it
/// went on while you were away.
const AWAY_AT_LEAST: u64 = 60;

/// How soon after the machine came back, in seconds, the turn must have ended (its end was in
/// what was replayed) for it to say so.
const AWAY_ENDED_WITHIN: u64 = 60;

/// What the window asks of Work about tasks sent to a paired machine and back.
pub trait WorkSending: WorkWindow {
    /// The status bar's Work item with another machine set up and an agent working on any: "This
    /// Mac 2/3 · Home PC 3/4 · in use", else `None`.
    fn machines_status(&self, cx: &gpui_kit::App) -> Option<String> {
        let counts = &self.work().snapshot.machines;
        let any = counts.iter().any(|count| count.running > 0 || count.in_use);
        any.then(|| glint_work_ui::machine_counts(counts, glint_ui::locale(cx)))
    }

    /// This machine and every other one of the settings, with how many of the tasks' agents run on
    /// each, how many may, and whether its host says it is in use (the Machines page).
    fn machines_now(&self, cx: &gpui_kit::App) -> Vec<MachineCount> {
        self.count_machines(&self.work_settings(cx).glint, cx)
    }

    /// The machines that Auto may start tasks on: those of `glint.work.runOn` that exist, in its
    /// order; this one when none does.
    fn auto_machines(&self, cx: &gpui_kit::App) -> Vec<String> {
        run_on(&self.work_settings(cx).glint)
    }

    /// The agents that the project's roles run with: a task that names none gets them. The reviewer's
    /// counts while there is one.
    fn task_agents(&self, cx: &gpui_kit::App) -> Vec<glint_agent::Agent> {
        let settings = &self.work_settings(cx).glint;
        let defaults = super::work::role_defaults(settings);
        let roles = glint_tasks::Role::ALL.into_iter();
        roles
            .filter(|role| *role != glint_tasks::Role::Review || settings.work_reviewer)
            .map(|role| super::work_runner::pick_or_default(defaults.of(role), settings, cx).agent)
            .collect()
    }

    /// The tasks whose agent works on the machine `id` now, by their titles.
    fn tasks_working_on(&self, id: &str) -> Vec<String> {
        let work = self.work();
        let held = work.runner.machines.held_by.iter();
        held.filter(|(_, machine)| machine == id)
            .filter_map(|(number, _)| work.snapshot.task(*number))
            .map(|entry| entry.task.title.clone())
            .collect()
    }

    /// Sets how busy machine `id` says it is, as its host would (tests and glint-shot's
    /// scenes; a machine paired by code is asked again every [`LOAD_EVERY`]).
    fn set_machine_load(
        &mut self,
        id: &str,
        cpu: u8,
        memory: u8,
        in_use: bool,
        cx: &mut Context<Self>,
    ) {
        self.work_mut().runner.machines.loads.insert(
            id.to_string(),
            machines::Busy {
                cpu,
                memory,
                in_use,
            },
        );
        self.run_queue(cx);
    }

    /// Shows the Work views as they are with tasks on other machines (glint-shot's scenes of
    /// sending tasks to a PC): `on` puts each task on a machine, the rest is what the runner would
    /// say. The runner is held, as in [`Self::show_runner_state`].
    fn show_places(
        &mut self,
        on: &[(u32, &str)],
        machines: Vec<MachineCount>,
        away: std::collections::HashMap<u32, Away>,
        moves: std::collections::HashMap<u32, MoveFailed>,
        stay: std::collections::HashMap<u32, String>,
        cx: &mut Context<Self>,
    ) {
        self.pause_runner();
        // The machines' names come from the settings, which the paused runner no longer
        // reads: without this the cards said "on pc" for "on Home PC".
        let roles_config = Self::roles_config(&self.work_settings(cx).glint);
        let snapshot = &mut self.work_mut().snapshot;
        snapshot.roles_config = roles_config;
        for (number, machine) in on {
            if let Some(entry) = snapshot.tasks.iter_mut().find(|t| t.number() == *number) {
                let branch = entry
                    .task
                    .file
                    .fields
                    .branch
                    .clone()
                    .unwrap_or_else(|| format!("glint/{}", entry.task.name));
                entry.task.live = Place::Machine {
                    machine: (*machine).to_string(),
                    branch,
                };
            }
        }
        snapshot.machines = machines;
        snapshot.away = away;
        snapshot.moves = moves;
        snapshot.stay = stay;
        let settings = &self.work_settings(cx).glint;
        self.push_work_snapshot(settings, cx);
        self.sync_task_with(settings, cx);
        cx.notify();
    }

    /// The history a moved task carries into its next chat, until one takes it (tests).
    fn carried_history(&self, number: u32) -> Option<&str> {
        self.work().runner.carried.get(&number).map(String::as_str)
    }

    /// Whether a move of the task runs now (tests).
    fn task_moving(&self, number: u32) -> bool {
        self.work().runner.machines.moving.contains_key(&number)
            && self.work().runner.taking.contains_key(&number)
    }

    /// Why the task cannot move now, if it cannot: a chat of it is in a turn, or its pull request
    /// is open.
    fn move_refused(&self, number: u32, cx: &Context<Self>) -> Option<String> {
        let locale = glint_ui::locale(cx);
        let entry = self.work().snapshot.task(number)?;
        let busy = self
            .work()
            .runner
            .chats
            .get(&number)
            .into_iter()
            .chain(self.work().runner.review_chats.get(&number))
            .filter_map(|chat| chat.view.upgrade())
            .any(|view| {
                matches!(
                    State::of(view.read(cx).activity()),
                    State::Working | State::NeedsYou
                )
            });
        if busy || self.work().runner.taking.contains_key(&number) {
            return Some(
                glint_l10n::tr!(
                    locale,
                    "Its agent is in a turn. Move it once the turn ends."
                )
                .to_string(),
            );
        }
        let pull = self
            .work()
            .snapshot
            .reviews
            .get(&number)
            .is_some_and(|review| review.pull_request.is_some());
        if pull {
            return Some(
                glint_l10n::tr!(locale, "Its pull request is open, so it stays where it is.")
                    .to_string(),
            );
        }
        if entry.stage() == Stage::Done {
            return Some(glint_l10n::tr!(locale, "It is done.").to_string());
        }
        None
    }
}

impl<W: WorkWindow> WorkSending for W {}

/// What Work's own files share of tasks sent to a paired machine and back.
pub(super) trait WorkSendingParts: WorkWindow {
    /// The choices of Where for the task `number`, or for a new one (`moving`: Move to…, which has no Auto and leaves
    /// out where it is now).
    fn machine_choices(
        &self,
        number: Option<u32>,
        moving: bool,
        cx: &Context<Self>,
    ) -> Vec<MachineChoiceRow> {
        let settings = self.work_settings(cx);
        let settings = &settings.glint;
        let locale = glint_ui::locale(cx);
        let entry = number.and_then(|number| self.work().snapshot.task(number));
        let here = entry.map(|entry| self.machine_for(entry));
        let counts = self.machine_counts(settings, cx);
        let count_of = |id: &str| counts.iter().find(|count| count.id == id);
        let mut rows = Vec::new();
        if !moving {
            rows.push(MachineChoiceRow {
                value: "auto".into(),
                label: glint_l10n::tr!(locale, "Auto").to_string(),
                detail: glint_l10n::tr!(locale, "where there is room").to_string(),
                cannot: None,
            });
        }
        let mut ids = vec![LOCAL_MACHINE.to_string()];
        ids.extend(settings.machines.iter().map(|m| m.id.clone()));
        for id in ids {
            if moving && here.as_deref() == Some(id.as_str()) {
                continue;
            }
            let label = if id == LOCAL_MACHINE {
                this_machine_name(Platform::native(), locale)
            } else {
                Self::machine_name(settings, &id)
            };
            let cannot = match entry {
                Some(entry) if id != LOCAL_MACHINE => self.cannot_go(entry, &id, settings),
                // A new task is a `task.json` one.
                None if !has_glint(settings, &id) => Some(CannotTake::NoGlint),
                _ => None,
            };
            let detail = if let Some(why) = &cannot {
                why.text(locale)
            } else if id != LOCAL_MACHINE && self.machine_lost(&id) {
                glint_l10n::tr!(locale, "does not answer").to_string()
            } else {
                match count_of(&id) {
                    Some(count) => count.state(locale),
                    None => format!("0/{}", limit_of(settings, &id)),
                }
            };
            rows.push(MachineChoiceRow {
                value: if id == LOCAL_MACHINE {
                    "local".into()
                } else {
                    id
                },
                label,
                detail,
                cannot,
            });
        }
        rows
    }

    /// Where, Run On…: writes the task's `machine` field. Once its first chat started it is on a
    /// machine, and the choice moves it instead.
    fn set_task_machine(&mut self, number: u32, value: String, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number) else {
            return;
        };
        if self.task_started(number) {
            let to = if value == "auto" {
                return;
            } else if value == "local" {
                LOCAL_MACHINE.to_string()
            } else {
                value
            };
            if to != self.machine_for(entry) {
                self.move_task(number, to, cx);
            }
            return;
        }
        let change = if value == "auto" {
            Change::Remove("machine".into())
        } else {
            Change::Field("machine".into(), FieldValue::Text(value))
        };
        self.write_task_changes(number, vec![change], cx);
    }

    /// Whether the task's first chat started: it is on a machine from then on.
    fn task_started(&self, number: u32) -> bool {
        let Some(entry) = self.work().snapshot.task(number) else {
            return false;
        };
        matches!(entry.task.live, Place::Machine { .. })
            || entry.task.file.fields.branch.is_some()
            || self.work().runner.chats.contains_key(&number)
    }

    /// Each machine's slots: this one's and every machine set up, with how many of the tasks'
    /// agents run there and whether its host says it is in use. Empty with no other machine.
    fn machine_counts(&self, settings: &GlintSettings, cx: &Context<Self>) -> Vec<MachineCount> {
        if settings.machines.is_empty() {
            return Vec::new();
        }
        self.count_machines(settings, cx)
    }

    /// [`Self::machine_counts`], with no other machine too.
    fn count_machines(&self, settings: &GlintSettings, cx: &gpui_kit::App) -> Vec<MachineCount> {
        // The slots the runner's last pass counted on this machine; on another, those its tasks
        // hold, with the chats there now.
        let used = &self.work().runner.machines.used;
        let own = self.task_places();
        let me = self.work().runner.machines.owner;
        let running = |id: &str| match id {
            LOCAL_MACHINE => used.get(id).copied().unwrap_or(0),
            _ => own.get(id).copied().unwrap_or(0) + places::taken_on(id, me, cx),
        };
        let mut ids = vec![LOCAL_MACHINE.to_string()];
        for id in run_on(settings) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for machine in &settings.machines {
            if !ids.contains(&machine.id) {
                ids.push(machine.id.clone());
            }
        }
        ids.into_iter()
            .map(|id| MachineCount {
                name: if id == LOCAL_MACHINE {
                    this_machine_name(Platform::native(), glint_ui::locale(cx))
                } else {
                    Self::machine_name(settings, &id)
                },
                running: running(&id),
                limit: limit_of(settings, &id),
                in_use: self
                    .work()
                    .runner
                    .machines
                    .loads
                    .get(&id)
                    .is_some_and(|busy| busy.in_use),
                has_glint: has_glint(settings, &id),
                id,
            })
            .collect()
    }

    /// How many slots the project's tasks hold on each other machine, as the last pass counted.
    fn task_places(&self) -> HashMap<String, usize> {
        let mut places = HashMap::new();
        for (_, machine) in &self.work().runner.machines.held_by {
            if machine != LOCAL_MACHINE {
                *places.entry(machine.clone()).or_default() += 1;
            }
        }
        places
    }

    /// Says to the chats and to the other windows what this project's tasks take there.
    fn say_places(&mut self, cx: &mut Context<Self>) {
        let owner = cx.entity_id().as_u64();
        self.work_mut().runner.machines.owner = Some(owner);
        places::set_task_places(owner, self.task_places(), cx);
    }

    /// Asks each machine paired by code how busy it is, now and every [`LOAD_EVERY`] while any is
    /// set up.
    fn watch_loads(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        let linked = settings
            .machines
            .iter()
            .any(|machine| machine.kind == MachineKind::Link);
        if !linked {
            self.work_mut().runner.machines.load_ticker = None;
            return;
        }
        if self.work().runner.machines.load_ticker.is_some() {
            return;
        }
        let work_id = self.work().id;
        self.ask_loads(settings, cx);
        self.work_mut().runner.machines.load_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOAD_EVERY).await;
                let going = this
                    .update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| {
                            let settings = this.work_settings(cx);
                            this.ask_loads(&settings.glint, cx);
                        })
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

    fn ask_loads(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        if self.work().runner.machines.asking_loads.is_some() {
            return;
        }
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let linked: Vec<_> = settings
            .machines
            .iter()
            .filter(|machine| machine.kind == MachineKind::Link)
            .cloned()
            .collect();
        let configured = settings.ssh_path.clone();
        let asked = cx.background_spawn(async move {
            let ssh = machines::ssh_program(&configured);
            linked
                .iter()
                .map(|settings| {
                    let busy = machines::reach(settings, &ssh, &data)
                        .ok()
                        .and_then(|machine| machines::load_there(&machine));
                    (settings.id.clone(), busy)
                })
                .collect::<Vec<_>>()
        });
        let work_id = self.work().id;
        self.work_mut().runner.machines.asking_loads = Some(cx.spawn(async move |this, cx| {
            let loads = asked.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let machines = &mut this.work_mut().runner.machines;
                    machines.asking_loads = None;
                    let mut changed = false;
                    for (id, busy) in loads {
                        let before = match busy {
                            Some(busy) => machines.loads.insert(id, busy),
                            None => machines.loads.remove(&id),
                        };
                        changed |= before != busy;
                    }
                    if changed {
                        this.run_queue(cx);
                    }
                })
            })
            .ok();
        }));
    }

    /// The session a task's chat of the task's stage runs in on a machine paired by code, set on
    /// `remote`: the one it ran in when the machine still has it and Glint was closed since it
    /// started (`true`: take it up rather than start the agent), else a new one. A session this
    /// Glint started (an earlier reviewer's round, a chat started again) is never taken up: it is
    /// ended, and the new chat gets its own. Only Claude's chats can be taken up. Over SSH nothing
    /// changes.
    fn session_for(
        &mut self,
        number: u32,
        remote: &mut Remote,
        agent: glint_agent::Agent,
        settings: &GlintSettings,
        cx: &mut Context<Self>,
    ) -> bool {
        let Carrier::Link { .. } = &remote.machine.carrier else {
            return false;
        };
        let Some(entry) = self.work().snapshot.task(number) else {
            return false;
        };
        let stage = entry.stage().as_str();
        let Some((placed, dir)) = self.work().runner.machines.placed.get(&entry.task.name) else {
            return false;
        };
        let (task, dir) = (placed.task.clone(), dir.clone());
        let machines = &mut self.work_mut().runner.machines;
        let there = machines
            .sessions
            .get(&remote.id)
            .cloned()
            .unwrap_or_default();
        // The runner keeps the slots (`maxAgents` agents in a turn); the host's limit only
        // backs it up. An agent stays alive between turns, and an earlier chat's session may
        // still be ending, so the host is told to allow the sessions it has on top of the
        // runner's slots.
        let mine = machines
            .chat_sessions
            .values()
            .filter(|chat| chat.machine_id == remote.id)
            .count();
        let live = there
            .iter()
            .filter(|s| s.exited.is_none())
            .count()
            .max(mine);
        let max = limit_of(settings, &remote.id) + live;
        remote.max = u32::try_from(max).unwrap_or(u32::MAX);
        if let Some(id) = machines::session_of(&dir, stage)
            && there.iter().any(|session| session.id == id)
        {
            if agent == glint_agent::Agent::Claude && !machines.started_here.contains(&id) {
                machines.started_here.insert(id.clone());
                remote.session = Some(id);
                return true;
            }
            // Not one to take up: it would only hold a slot there.
            let machine = remote.machine.clone();
            cx.background_spawn(async move {
                if let Err(error) = machine.end_session(&id) {
                    log::warn!("work: could not end session {id}: {error}");
                }
            })
            .detach();
        }
        let id = machines::new_session_id(&task, stage);
        machines::remember_session(&dir, stage, Some(&id));
        machines.started_here.insert(id.clone());
        remote.session = Some(id);
        false
    }

    /// Ends the sessions there of the runner chats that are gone: a closed chat ends its agent
    /// there, as it does on this machine.
    fn end_gone_sessions(&mut self, cx: &mut Context<Self>) {
        let gone: Vec<EntityId> = self
            .work()
            .runner
            .machines
            .chat_sessions
            .iter()
            .filter(|(_, chat)| chat.view.upgrade().is_none())
            .map(|(id, _)| *id)
            .collect();
        for view in gone {
            let Some(chat) = self.work_mut().runner.machines.chat_sessions.remove(&view) else {
                continue;
            };
            cx.background_spawn(async move {
                if let Err(error) = chat.remote.end_session(&chat.session) {
                    log::warn!("work: could not end session {}: {error}", chat.session);
                }
            })
            .detach();
        }
    }

    /// Remembers which task's session a runner chat runs in, so that a turn of it that ends after
    /// this machine was away says so. `taken_up`: Glint was closed while it ran.
    fn track_session(
        &mut self,
        view: &Entity<AgentView>,
        number: u32,
        remote: &Remote,
        taken_up: bool,
    ) {
        let (Some(session), Carrier::Link { state, .. }) =
            (&remote.session, &remote.machine.carrier)
        else {
            return;
        };
        let since = taken_up.then(|| {
            glint_link::cli::read_session(state, session)
                .and_then(|kept| kept.away_since)
                .map_or_else(SystemTime::now, |secs| {
                    SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)
                })
        });
        self.work_mut().runner.machines.chat_sessions.insert(
            view.entity_id(),
            super::work_machines::ChatSession {
                view: view.downgrade(),
                remote: remote.machine.clone(),
                machine_id: remote.id.clone(),
                number,
                session: session.clone(),
                state: state.clone(),
                machine: remote.name.clone(),
                seen_away: None,
                taken_up: since,
            },
        );
    }

    /// A runner chat's turn ended: when its machine was away meanwhile (the link helper kept when
    /// it lost and found it again) or Glint was closed, the task says "went on while you were away"
    /// until its chat is opened.
    fn turn_ended_there(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let Some(chat) = self.work_mut().runner.machines.chat_sessions.get_mut(&view) else {
            return;
        };
        let kept = glint_link::cli::read_session(&chat.state, &chat.session);
        if let Some(state) = &kept {
            let (directory, session, through) =
                (chat.state.clone(), chat.session.clone(), state.from);
            cx.background_spawn(async move {
                if let Err(error) = glint_link::cli::confirm_output(&directory, &session, through) {
                    log::warn!("work: could not confirm session output: {error}");
                }
            })
            .detach();
        }
        // Away means the machine was gone a while and the turn ended while it was: a blip of
        // the network, or a turn that ended long after the link came back, is not "while you
        // were away".
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let away = kept
            .as_ref()
            .and_then(|kept| kept.away_since.zip(kept.back_at))
            .filter(|(since, back)| {
                chat.seen_away != Some(*since)
                    && back.saturating_sub(*since) >= AWAY_AT_LEAST
                    && now.saturating_sub(*back) <= AWAY_ENDED_WITHIN
            });
        let since = match (away, chat.taken_up.take()) {
            (Some((since, _)), _) => {
                chat.seen_away = Some(since);
                Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(since))
            }
            (None, Some(since)) => Some(since),
            (None, None) => None,
        };
        if let Some(since) = since {
            let (number, machine) = (chat.number, chat.machine.clone());
            self.work_mut()
                .runner
                .machines
                .away
                .insert(number, Away { machine, since });
        }
    }

    /// The task's chat was opened: it no longer says it went on while you were away.
    fn away_seen(&mut self, number: u32, cx: &mut Context<Self>) {
        if self
            .work_mut()
            .runner
            .machines
            .away
            .remove(&number)
            .is_some()
        {
            self.run_queue(cx);
        }
    }

    /// Move to…: the task's branch, its chats and its worktree go to machine `to` (`local`: this
    /// one) between turns. A step that fails stops the move and says which.
    fn move_task(&mut self, number: u32, to: String, cx: &mut Context<Self>) {
        if let Some(why) = self.move_refused(number, cx) {
            self.notify(Notification::info(why), cx);
            return;
        }
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        let from = self.machine_for(&entry);
        if from == to {
            return;
        }
        let project_settings = self.work_settings(cx);
        let settings = &project_settings.glint;
        if to != LOCAL_MACHINE
            && let Some(why) = self.cannot_go(&entry, &to, settings)
        {
            let name = Self::machine_name(settings, &to);
            let words = format!("{name}: {}", why.text(glint_ui::locale(cx)));
            self.notify(Notification::info(words), cx);
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let locale = glint_ui::locale(cx);
        let to_name = if to == LOCAL_MACHINE {
            this_machine_name(Platform::native(), locale)
        } else {
            Self::machine_name(settings, &to)
        };
        let config = self.work_config_with(settings, cx);
        let (options, _) = glint_tabs::items::tools::worktree_options(
            self.project().as_ref(),
            &project_settings,
            cx,
        );
        // What each chat of the task carries to the new machine (the handoff).
        let history = self.task_history(number, cx);
        let job = machines::Move {
            project: root,
            data,
            number,
            name: entry.task.name.clone(),
            stage: entry.stage(),
            branch: entry
                .task
                .file
                .fields
                .branch
                .clone()
                .or_else(|| entry.branch.as_ref().map(|branch| branch.name.clone())),
            here: match &entry.task.live {
                Place::Worktree { path, .. } => Some(path.clone()),
                Place::Main => entry.branch.as_ref().and_then(|b| b.worktree.clone()),
                _ => None,
            },
            from: settings.machines.iter().find(|m| m.id == from).cloned(),
            from_placed: self
                .work()
                .runner
                .machines
                .placed
                .get(&entry.task.name)
                .cloned(),
            to: settings.machines.iter().find(|m| m.id == to).cloned(),
            to_name: to_name.clone(),
            config,
            ssh_path: settings.ssh_path.clone(),
            worktree: options.settings.clone(),
            git: options.git,
            setup: settings.agent_worktree_setup.clone(),
            locale,
        };
        self.work_mut().runner.machines.moves_failed.remove(&number);
        // The code branch no longer carries an unconverted task's Markdown.
        // Transfer its files separately so the legacy PC runner can still read them.
        let legacy = matches!(entry.task.live, Place::Main) && !entry.is_json() && job.to.is_some();
        let moved = cx.background_spawn(async move {
            let failure = |why: String| {
                (
                    glint_l10n::tr!(
                        job.locale,
                        "Make the worktree on {machine}",
                        machine = job.to_name.clone()
                    ),
                    why,
                )
            };
            let files = if legacy && let Some(branch) = job.branch.as_deref() {
                glint_tasks::files_to_take(&job.project, job.number, branch, job.stage, &job.config)
                    .map_err(|e| failure(e.to_string()))?
                    .1
            } else {
                Vec::new()
            };
            let result = machines::move_task(&job)?;
            if !files.is_empty()
                && let (Some((placed, dir, ssh)), Some(settings)) = (&result, &job.to)
            {
                let machine = machines::machine_of(placed, settings, ssh);
                for (path, bytes) in files {
                    machine
                        .write_file(&machine.join(&placed.worktree, &[&path]), &bytes)
                        .map_err(|e| failure(e.to_string()))?;
                }
                machines::sync(&machine, placed, dir, &job.config.folder)
                    .map_err(|e| failure(e.to_string()))?;
            }
            Ok(result)
        });
        let work_id = self.work().id;
        let going = to.clone();
        let task_name = entry.task.name;
        let task = cx.spawn(async move |this, cx| {
            let moved = moved.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().runner.taking.remove(&number);
                    match moved {
                        Ok(placed) => {
                            this.step_worked(number);
                            this.work_mut().runner.machines.moving.remove(&number);
                            this.work_mut().runner.chats.remove(&number);
                            this.work_mut().runner.review_chats.remove(&number);
                            this.work_mut().runner.machines.assigned.remove(&number);
                            // Its record on the machine it left is gone with its worktree.
                            this.work_mut().runner.machines.placed.remove(&task_name);
                            if let Some((placed, dir, ssh)) = placed {
                                this.remember_placed(placed, dir, ssh);
                            }
                            if let Some(history) = history {
                                this.work_mut().runner.carried.insert(number, history);
                            }
                            let value = if to == LOCAL_MACHINE {
                                "local".to_string()
                            } else {
                                to.clone()
                            };
                            // Until the tasks are read again with it where it went, the
                            // runner would take it where it was: it waits, as one being moved.
                            this.work_mut()
                                .runner
                                .machines
                                .moving
                                .insert(number, to.clone());
                            this.work_mut().runner.machines.settling.insert(number);
                            this.work_mut()
                                .runner
                                .taking
                                .insert(number, Task::ready(()));
                            this.write_task_changes(
                                number,
                                vec![Change::Field("machine".into(), FieldValue::Text(value))],
                                cx,
                            );
                            this.sync_machines(cx);
                        }
                        Err((step, why)) => {
                            // The fixer runs where the task was going.
                            let failure = glint_tasks::fix::Failure::new(
                                glint_tasks::fix::Step::Move,
                                to.clone(),
                                "",
                                step.clone(),
                                &why,
                                None,
                            );
                            this.fix_failure(number, failure, cx);
                            this.work_mut().runner.machines.moves_failed.insert(
                                number,
                                MoveFailed {
                                    to: to_name.clone(),
                                    step,
                                    why,
                                },
                            );
                            this.run_queue(cx);
                        }
                    }
                })
            })
            .ok();
        });
        // A task being moved holds its slot and takes nothing else meanwhile.
        self.work_mut().runner.taking.insert(number, task);
        self.work_mut().runner.machines.moving.insert(number, going);
        self.run_queue(cx);
    }

    /// A moved task the tasks were read again with where it went is the runner's again.
    fn settle_moves(&mut self) {
        let work = self.work_mut();
        let machines = &mut work.runner.machines;
        let snapshot = &work.snapshot;
        let settled: Vec<u32> = machines
            .settling
            .iter()
            .copied()
            .filter(|number| {
                let to = machines.moving.get(number).map(String::as_str);
                snapshot
                    .task(*number)
                    .is_none_or(|entry| match (&entry.task.live, to) {
                        (_, None) => true,
                        (Place::Machine { machine, .. }, Some(to)) => machine == to,
                        (Place::Worktree { .. }, Some(LOCAL_MACHINE)) => true,
                        // A `task.json` task keeps its folder in the project.
                        (Place::Main, Some(LOCAL_MACHINE)) => entry.is_json(),
                        _ => false,
                    })
            })
            .collect();
        for number in settled {
            machines.settling.remove(&number);
            machines.moving.remove(&number);
            work.runner.taking.remove(&number);
        }
    }

    /// Retry on a failed move's card.
    fn retry_move(&mut self, number: u32, cx: &mut Context<Self>) {
        // A failed step that runs again is a new round of its fixer.
        self.work_mut().runner.fixes.ran_again(number);
        if let Some(to) = self.work().runner.machines.moving.get(&number).cloned() {
            self.move_task(number, to, cx);
        }
    }

    /// Keep Here on a failed move's card: the task stays, the card goes.
    fn keep_here(&mut self, number: u32, cx: &mut Context<Self>) {
        self.work_mut().runner.machines.moves_failed.remove(&number);
        self.work_mut().runner.machines.moving.remove(&number);
        self.run_queue(cx);
    }

    /// The history of the task's runner chats, as the handoff to another agent carries it: the
    /// builder's (or planner's), then the reviewer's.
    fn task_history(&self, number: u32, cx: &Context<Self>) -> Option<String> {
        let parts: Vec<String> = self
            .work()
            .runner
            .chats
            .get(&number)
            .into_iter()
            .chain(self.work().runner.review_chats.get(&number))
            .filter_map(|chat| chat.view.upgrade())
            .filter_map(|view| view.read(cx).handoff_history(cx))
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}

impl<W: WorkWindow> WorkSendingParts for W {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_by_system() {
        let en = glint_l10n::Locale::En;
        assert_eq!(this_machine_name(Platform::Mac, en), "This Mac");
        assert_eq!(this_machine_name(Platform::Windows, en), "This PC");
        assert_eq!(this_machine_name(Platform::Linux, en), "This computer");
    }
}
