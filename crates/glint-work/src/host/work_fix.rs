//! The fixer: when a step Glint runs for a task fails, a chat on the same machine fixes what is
//! wrong there and asks Glint to run the step again.
//!
//! - **The failure.** Each step that fails says which step it was, on which machine, in which
//!   folder, the command and what it said ([`Failure`]). [`WorkFixesParts::take_failed`] keeps it in
//!   the task's `run.failed` and, with `glint.work.fixer: auto`, opens the fixer at once;
//!   with `ask`, Fix… on the task opens it; with `off`, the task only says why.
//! - **The fixer** is an ordinary chat of the task (role `fixer` in its `chats`), on the
//!   failure's machine, in its folder, with the `fixer` role's agent (the builder's when the
//!   task names none). It always asks before it acts: it may touch keys and accounts.
//! - **Retry.** The fixer runs `Glint task retry`, which sets `run.retry`; the next read of the
//!   task runs the step again here ([`WorkFixesParts::retry_step`]): the task taken again, the move,
//!   the merge or the schedule's run. A step that fails again goes to the same chat, up to
//!   `glint.work.fixerRounds` retries; then, or when the fixer stops without a retry, the
//!   task waits for the person: "Couldn't fix".
//! - **What it never does**: move the task's stage. The fixer's rules say so, and nothing
//!   here writes one.

use std::collections::HashMap;
use std::path::PathBuf;

use glint_agent::Agent;
use glint_agent_ui::agent::{AgentView, Place};
use glint_settings::settings::{LOCAL_MACHINE, WorkFixer};
use glint_tasks::fix::{self, Failure, Mode, Step};
use glint_tasks::{Change, Role};
use glint_tools::agents::Pick;
use glint_work_ui::{FixNote, RunNote};
use gpui_kit::{AppContext as _, Context, Entity, EntityId, Task, WeakEntity, Window};

use super::work_asks::*;
use super::work_runner::ChatLog;
use glint_tabs::items::tools::AgentItem;

/// The failures of this folder's tasks and their fixers.
#[derive(Default)]
pub(crate) struct Fixes {
    by_task: HashMap<u32, Fix>,
}

/// One task's failed step and its fixer.
pub(super) struct Fix {
    /// What failed; `rounds` counts the retries the fixer asked for.
    pub(super) failure: Failure,
    /// The fixer's chat, once open.
    chat: Option<WeakEntity<AgentView>>,
    /// Keeps the fixer working when its tab is closed, as a runner chat is kept.
    hold: Option<Entity<AgentView>>,
    /// Its entry in the task's `chats`.
    log: Option<ChatLog>,
    /// The session already written to its entry.
    linked: Option<super::work_runner::Linked>,
    /// Its chat is being opened (on another machine, the machine is reached first).
    opening: Option<Task<()>>,
    /// How many turns the fixer had ended when it was last given something to do: one more
    /// ended without a retry means it stopped.
    turns_seen: usize,
    /// A retry was asked for and its `run.retry` is not read back yet: the same request is
    /// not run twice.
    retrying: bool,
    /// The step runs again (a retry, the person's Start, Merge or Retry Move): the card shows
    /// what runs, and a new failure of it is the fixer's next round.
    ran_again: bool,
    /// The fixer stopped without a retry, used its rounds, or could not be opened.
    gave_up: bool,
}

impl Fix {
    fn new(failure: Failure) -> Fix {
        Fix {
            failure,
            chat: None,
            hold: None,
            log: None,
            linked: None,
            opening: None,
            turns_seen: 0,
            retrying: false,
            ran_again: false,
            gave_up: false,
        }
    }

    fn live_chat(&self) -> Option<Entity<AgentView>> {
        self.chat.as_ref().and_then(WeakEntity::upgrade)
    }
}

impl Fixes {
    /// Whether `id` is a fixer's chat (it is no chat of a worktree's own).
    pub(super) fn has_chat(&self, id: EntityId) -> bool {
        self.by_task
            .values()
            .any(|fix| fix.chat.as_ref().is_some_and(|chat| chat.entity_id() == id))
    }

    /// Task `number`'s failed step runs again: what the person or the fixer started counts
    /// as a round, and the card shows what runs rather than the old failure.
    pub(super) fn ran_again(&mut self, number: u32) {
        if let Some(fix) = self.by_task.get_mut(&number)
            && !fix.ran_again
        {
            fix.ran_again = true;
            fix.gave_up = false;
            fix.failure.rounds += 1;
        }
    }

    /// The open fixer chats, by task.
    pub(super) fn chats(&self) -> impl Iterator<Item = (u32, Entity<AgentView>)> {
        self.by_task
            .iter()
            .filter_map(|(number, fix)| Some((*number, fix.live_chat()?)))
    }

    /// Forgets task `number`'s failure: its step went through, or the task went away.
    pub(super) fn forget(&mut self, number: u32) {
        self.by_task.remove(&number);
    }
}

/// How many turns of `view` ended.
fn turns_ended(view: &AgentView) -> usize {
    view.session()
        .thread()
        .entries()
        .iter()
        // A turn that ended, or a process that died with an error (a CLI that would not
        // start never ends a turn).
        .filter(|e| {
            matches!(
                e.kind,
                glint_agent::thread::EntryKind::TurnEnd(_)
                    | glint_agent::thread::EntryKind::Notice {
                        level: glint_agent::thread::Level::Error,
                        ..
                    }
            )
        })
        .count()
}

/// What the window asks of Work about a failed step, its fixer and its retry.
pub trait WorkFixes: WorkWindow {
    /// Task `number`'s fixer chat, while it is open (tests and the Chats tool).
    fn fixer_chat(&self, number: u32) -> Option<Entity<AgentView>> {
        self.work()
            .runner
            .fixes
            .by_task
            .get(&number)
            .and_then(Fix::live_chat)
    }
}

impl<W: WorkWindow> WorkFixes for W {}

/// What Work's own files share of a failed step, its fixer and its retry.
pub(super) trait WorkFixesParts: WorkWindow {
    fn fixer_mode(&self, cx: &gpui_kit::App) -> Mode {
        match self.work_settings(cx).glint.work_fixer {
            WorkFixer::Auto => Mode::Auto,
            WorkFixer::Ask => Mode::Ask,
            WorkFixer::Off => Mode::Off,
        }
    }

    fn fixer_rounds(&self, cx: &gpui_kit::App) -> u32 {
        self.work_settings(cx).glint.work_fixer_rounds.clamp(1, 5)
    }

    /// A step of task `number` failed: it stays where it is, its card says why, its Autostart goes
    /// off, and its fixer opens or is told.
    fn take_failed(&mut self, number: u32, failure: Failure, cx: &mut Context<Self>) {
        let failure = self.fix_failure(number, failure, cx);
        let shown = glint_work_ui::fix_summary(&failure, glint_ui::locale(cx));
        self.work_mut().runner.failed.insert(number, shown);
        self.write_task_changes(number, vec![Change::StepFailed(Box::new(failure))], cx);
        self.run_queue(cx);
    }

    /// `failure` with its machine's name as the person reads it.
    fn named_failure(&self, failure: Failure, cx: &gpui_kit::App) -> Failure {
        if !failure.machine_name.is_empty() {
            return failure;
        }
        // This machine keeps no name: each window says it in its own language and platform.
        if failure.machine == LOCAL_MACHINE || failure.machine.is_empty() {
            return failure;
        }
        let name = self
            .work_settings(cx)
            .glint
            .machines
            .iter()
            .find(|m| m.id == failure.machine)
            .map(|m| m.shown_name().to_owned());
        match name {
            Some(name) => failure.named(name),
            None => failure,
        }
    }

    /// Keeps `failure` and opens or tells its fixer; the failure as kept, with its round.
    fn fix_failure(&mut self, number: u32, failure: Failure, cx: &mut Context<Self>) -> Failure {
        let mut failure = self.named_failure(failure, cx);
        let mode = self.fixer_mode(cx);
        let rounds = self.fixer_rounds(cx);
        let previous = self.work_mut().runner.fixes.by_task.remove(&number);
        // The same step failing again while its fixer's chat is open is that fixer's next
        // round, in the same chat.
        let chat = previous
            .filter(|p| p.failure.step == failure.step && p.live_chat().is_some())
            .map(|mut p| {
                failure.rounds = p.failure.rounds;
                p.failure = failure.clone();
                p.ran_again = false;
                p
            });
        // A step that is not part of taking the task (push, merge, move, gate) is written
        // here; a failed take writes its record with Autostart off in `take_failed`.
        if !failure.step.is_taking() {
            let change = Change::StepFailed(Box::new(failure.clone()));
            self.write_task_changes(number, vec![change], cx);
        }
        let mut fix = chat.unwrap_or_else(|| Fix::new(failure.clone()));
        if mode == Mode::Auto {
            match fix.live_chat() {
                Some(_) if failure.rounds >= rounds => fix.gave_up = true,
                Some(view) => {
                    let text = fix::again(&failure, failure.rounds, rounds);
                    fix.turns_seen = turns_ended(view.read(cx));
                    view.update(cx, |view, cx| view.send(&text, cx));
                }
                None => {
                    self.work_mut().runner.fixes.by_task.insert(number, fix);
                    self.open_fixer_chat(number, cx);
                    return failure;
                }
            }
        }
        self.work_mut().runner.fixes.by_task.insert(number, fix);
        failure
    }

    /// Fix… on a failed task: opens its fixer. A task whose failure is only in its file (Glint
    /// started again since) gets one too.
    fn fix_task(&mut self, number: u32, cx: &mut Context<Self>) {
        if !self.work().runner.fixes.by_task.contains_key(&number) {
            let Some(failure) = self.failure_in_file(number) else {
                return;
            };
            self.work_mut()
                .runner
                .fixes
                .by_task
                .insert(number, Fix::new(failure));
        }
        let Some(fix) = self.work_mut().runner.fixes.by_task.get_mut(&number) else {
            return;
        };
        if fix.live_chat().is_some() || fix.opening.is_some() {
            return;
        }
        fix.gave_up = false;
        self.open_fixer_chat(number, cx);
    }

    /// Brings task `number`'s fixer chat to the front.
    fn open_fixer(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self
            .work()
            .runner
            .fixes
            .by_task
            .get(&number)
            .and_then(Fix::live_chat)
        else {
            return;
        };
        self.show_chat_in_window(&view, window, cx);
    }

    /// The failure written in task `number`'s `task.json`.
    fn failure_in_file(&self, number: u32) -> Option<Failure> {
        let doc = self
            .work()
            .snapshot
            .task(number)?
            .task
            .file
            .document
            .as_ref()?;
        Failure::from_value(&doc["run"]["failed"])
    }

    /// The step of task `number` went through: its failure and fixer are done with. The
    /// fixer's chat stays open as any chat does.
    fn step_worked(&mut self, number: u32) {
        if let Some(mut fix) = self.work_mut().runner.fixes.by_task.remove(&number) {
            fix.hold = None;
        }
    }

    /// Runs task `number`'s failed step again, as its fixer asked.
    fn retry_step(&mut self, number: u32, cx: &mut Context<Self>) {
        let step = match self.work_mut().runner.fixes.by_task.get_mut(&number) {
            Some(fix) => {
                if fix.retrying {
                    return;
                }
                fix.retrying = true;
                fix.failure.step
            }
            None => {
                let Some(failure) = self.failure_in_file(number) else {
                    return;
                };
                let step = failure.step;
                let mut fix = Fix::new(failure);
                fix.retrying = true;
                self.work_mut().runner.fixes.by_task.insert(number, fix);
                step
            }
        };
        self.work_mut().runner.fixes.ran_again(number);
        match step {
            // Start Task clears the failure and the retry with Autostart.
            step if step.is_taking() => self.start_task(number, cx),
            Step::Move => {
                self.write_task_changes(number, vec![Change::Retried], cx);
                self.retry_move(number, cx);
            }
            Step::Merge | Step::Push => {
                self.write_task_changes(number, vec![Change::Retried], cx);
                self.work_mut().runner.failed.remove(&number);
                self.merge_task(number, cx);
            }
            _ => {
                self.write_task_changes(number, vec![Change::Retried], cx);
                self.run_template_now(number, cx);
            }
        }
    }

    /// One pass over the fixes: retries the fixers asked for, notices a fixer that stopped,
    /// links its session, and says on each task where its fixer stands.
    fn fix_notes(
        &mut self,
        retries: &[u32],
        runs: &mut HashMap<u32, RunNote>,
        fixes: &mut HashMap<u32, FixNote>,
        cx: &mut Context<Self>,
    ) {
        for number in retries {
            self.retry_step(*number, cx);
        }
        let mode = self.fixer_mode(cx);
        let locale = glint_ui::locale(cx);
        let mut ended = Vec::new();
        let unread = self.unread_turns();
        for (number, fix) in &mut self.work_mut().runner.fixes.by_task {
            // `run.retry` read back without the flag: the request was taken.
            if fix.retrying && !retries.contains(number) {
                fix.retrying = false;
            }
            let live = fix.live_chat();
            let mut asks = None;
            if let Some(view) = &live {
                let (agent, session, profile, running, ended_turns, state) = {
                    let view = view.read(cx);
                    let snap = glint_agent_ui::agent::chats_list::Snapshot::of(view, cx);
                    (
                        snap.agent.as_str().to_string(),
                        snap.session,
                        view.profile().map(|p| p.id.clone()),
                        view.session()
                            .thread()
                            .is_working(std::time::Instant::now()),
                        turns_ended(view),
                        glint_agent_ui::agent::chats_list::State::of(view.activity()),
                    )
                };
                if let (Some(log), Some(session)) = (&mut fix.log, session)
                    && let now = Some((session.clone(), profile.clone()))
                    && fix.linked != now
                {
                    log.session(agent.clone(), session, profile, cx);
                    fix.linked = now;
                }
                if state == glint_agent_ui::agent::chats_list::State::NeedsYou {
                    asks = Agent::from_name(&agent)
                        .map(|a| a.label().to_owned())
                        .or(Some(agent));
                } else if !fix.gave_up
                    && !fix.ran_again
                    && !running
                    && ended_turns > fix.turns_seen
                    && !unread.contains(number)
                {
                    fix.gave_up = true;
                    ended.push(*number);
                }
            }
            // The step runs again: its card says what runs, not the old failure.
            if fix.ran_again && asks.is_none() {
                continue;
            }
            // The card says what failed in every mode; the fixer's state stands beside it.
            runs.insert(
                *number,
                RunNote::Failed(glint_work_ui::fix_summary(&fix.failure, locale)),
            );
            let failure = Box::new(fix.failure.clone());
            let note = if let Some(agent) = asks {
                Some(FixNote::Asks(failure, agent))
            } else if fix.gave_up {
                Some(FixNote::CouldntFix(failure))
            } else if live.is_some() || fix.opening.is_some() {
                Some(FixNote::Fixing(failure))
            } else if mode == Mode::Off {
                None
            } else {
                Some(FixNote::Offered(failure))
            };
            if let Some(note) = note {
                fixes.insert(*number, note);
            }
        }
        // A failure written before this Glint started has no fixer yet: Fix… opens one.
        for entry in &self.work().snapshot.tasks {
            let number = entry.number();
            if mode == Mode::Off
                || self.work().runner.fixes.by_task.contains_key(&number)
                || entry.stage() == glint_tasks::Stage::Done
                || entry.task.file.fields.autostart
            {
                continue;
            }
            if let Some(failure) = entry
                .task
                .file
                .document
                .as_ref()
                .and_then(|doc| Failure::from_value(&doc["run"]["failed"]))
                .filter(|f| f.step != Step::Unknown || !f.output.is_empty())
            {
                runs.entry(number).or_insert_with(|| {
                    RunNote::Failed(glint_work_ui::fix_summary(&failure, locale))
                });
                fixes.insert(number, FixNote::Offered(Box::new(failure)));
            }
        }
        for number in ended {
            if let Some(fix) = self.work_mut().runner.fixes.by_task.get_mut(&number) {
                fix.hold = None;
            }
        }
    }

    /// Opens task `number`'s fixer chat on the failure's machine, in its folder.
    fn open_fixer_chat(&mut self, number: u32, cx: &mut Context<Self>) {
        let Some(fix) = self.work().runner.fixes.by_task.get(&number) else {
            return;
        };
        let failure = fix.failure.clone();
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return;
        };
        let settings = self.work_settings(cx);
        let glint = &settings.glint;
        // The fixer role's agent, else the builder's; for an agent that would not start,
        // another one.
        let named = entry
            .task
            .file
            .document
            .as_ref()
            .and_then(|doc| doc["roles"]["fixer"].as_str())
            .map(str::to_owned);
        let mut pick = match named {
            Some(id) => super::work_runner::pick_or_default(&id, glint, cx),
            None => super::work_runner::role_agent(&entry, Role::Build, glint, cx),
        };
        let here = failure.machine == LOCAL_MACHINE || failure.machine.is_empty();
        // The agent that would not start cannot fix that: the other one of the two does.
        if failure.step == Step::AgentStart {
            pick = Pick::agent(if pick.agent == Agent::Claude {
                Agent::Codex
            } else {
                Agent::Claude
            });
        }
        // On another machine the fixer can ask for a retry only in the task's copy there.
        let copy = self
            .work()
            .runner
            .machines
            .placed
            .get(&entry.task.name)
            .filter(|(placed, _)| placed.machine == failure.machine && entry.is_json())
            .and_then(|(placed, _)| placed.in_copy(""));
        let can_retry = entry.is_json() && (here || copy.is_some());
        let lessons = glint.work_lessons.clone();
        let title = entry.task.title.clone();
        let dir = entry.folder.clone().filter(|_| entry.is_json());
        let Some(handle) = self.work().window else {
            return;
        };
        let work_id = self.work().id;
        if here {
            let folder = fix::nearest_folder(std::path::Path::new(&failure.folder))
                .map(PathBuf::from)
                .or_else(|| self.work_root(cx));
            let system = format!(
                "{}, {}",
                platform_label(glint_platform::Platform::native()),
                glint_platform::Platform::native().command_shell().program
            );
            let prompt = super::work_runner::task_prompt(
                fix::prompt(&fix::Brief {
                    failure: &failure,
                    system: &system,
                    number,
                    title: &title,
                    lessons: &lessons,
                    can_retry,
                }),
                pick.agent,
                glint_platform::Platform::native(),
            );
            let task = cx.spawn(async move |this, cx| {
                cx.update_window(handle, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| {
                            let place = FixerPlace::Here(folder);
                            this.start_fixer(number, place, pick, &prompt, dir, window, cx);
                        })
                    })
                    .ok();
                })
                .ok();
            });
            self.set_opening(number, task);
            return;
        }
        // Another machine: it is reached first, off the main thread.
        let Some(machine_settings) = glint
            .machines
            .iter()
            .find(|m| m.id == failure.machine)
            .cloned()
        else {
            if let Some(fix) = self.work_mut().runner.fixes.by_task.get_mut(&number) {
                fix.gave_up = true;
            }
            return;
        };
        let Some(data) = glint_base::persistence::data_dir() else {
            return;
        };
        let configured_ssh = glint.ssh_path.clone();
        // The failure is in the task before its copy goes to the fixer, who asks for a retry of it.
        let record = dir.clone().filter(|_| copy.is_some());
        let failed = failure.to_value();
        let reached = cx.background_spawn(async move {
            if let Some(dir) = record
                && let Err(error) = glint_tasks::json::update(&dir, |document| {
                    if document["run"]["failed"].is_null() {
                        document["run"]["failed"] = failed;
                    }
                    Ok(())
                })
            {
                log::warn!("work: could not write what failed: {error}");
            }
            let ssh = glint_pickers::machines::ssh_program(&configured_ssh);
            glint_pickers::machines::reach(&machine_settings, &ssh, &data)
                .map(|machine| (machine, machine_settings))
        });
        let local_folder = dir.clone().or_else(|| self.work_root(cx));
        let task = cx.spawn(async move |this, cx| {
            let reached = reached.await;
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        let Ok((machine, settings)) = reached else {
                            if let Some(fix) = this.work_mut().runner.fixes.by_task.get_mut(&number)
                            {
                                fix.opening = None;
                                fix.gave_up = true;
                            }
                            this.run_queue(cx);
                            return;
                        };
                        let system = format!(
                            "{}, {}",
                            platform_label(machine.platform),
                            machine.shell.as_str()
                        );
                        let prompt = super::work_runner::task_prompt(
                            fix::prompt(&fix::Brief {
                                failure: &failure,
                                system: &system,
                                number,
                                title: &title,
                                lessons: &lessons,
                                can_retry,
                            }),
                            pick.agent,
                            machine.platform,
                        );
                        let remote = glint_agent::remote::Remote {
                            machine,
                            id: settings.id.clone(),
                            name: settings.shown_name().to_owned(),
                            // A step that names no folder there (a move, a merge) runs its
                            // fixer in the machine's projects folder.
                            cwd: if failure.folder.is_empty() {
                                settings.folder.clone()
                            } else {
                                failure.folder.clone()
                            },
                            folder: settings.folder.clone(),
                            claude: settings.claude_path.clone(),
                            codex: settings.codex_path.clone(),
                            session: None,
                            max: 0,
                            chat: false,
                        };
                        let place = FixerPlace::There(local_folder, Box::new(remote), copy);
                        this.start_fixer(number, place, pick, &prompt, dir, window, cx);
                    })
                })
                .ok();
            })
            .ok();
        });
        self.set_opening(number, task);
    }

    fn set_opening(&mut self, number: u32, task: Task<()>) {
        if let Some(fix) = self.work_mut().runner.fixes.by_task.get_mut(&number) {
            fix.opening = Some(task);
        }
    }

    /// Opens the fixer's chat in the chats' dock, linked to the task as its `fixer`, and sends
    /// it `prompt`.
    #[allow(clippy::too_many_arguments)]
    fn start_fixer(
        &mut self,
        number: u32,
        place: FixerPlace,
        pick: Pick,
        prompt: &str,
        dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fix) = self.work_mut().runner.fixes.by_task.get_mut(&number) else {
            return;
        };
        fix.opening = None;
        let folder = match &place {
            FixerPlace::Here(folder) | FixerPlace::There(folder, ..) => folder.clone(),
        };
        let ctx = self.tool_context_for(folder.as_deref(), cx);
        let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
        let view = item.read(cx).tool().clone();
        let agent = pick.agent;
        let profile = pick.profile.as_ref().map(|p| p.id.clone());
        view.update(cx, |view, cx| {
            view.set_pick(pick, window, cx);
            view.ask_before_acting(cx);
        });
        let (cwd, machine) = match &place {
            FixerPlace::Here(folder) => (
                folder
                    .as_ref()
                    .map(|f| f.display().to_string())
                    .unwrap_or_default(),
                LOCAL_MACHINE.to_owned(),
            ),
            FixerPlace::There(_, remote, _) => (remote.cwd.clone(), remote.name.clone()),
        };
        let log = dir.map(|dir| {
            if matches!(place, FixerPlace::Here(_)) {
                view.update(cx, |view, _| view.bind_task(&dir, "fixer"));
            }
            let meta = serde_json::json!({"agent":agent.as_str(),"profile":profile,"role":"fixer","machine":machine,"folder":cwd,"title":prompt.lines().next()});
            ChatLog::start(dir, meta, None, cx)
        });
        let name = self
            .work()
            .snapshot
            .task(number)
            .map(|entry| entry.task.name.clone());
        if let (FixerPlace::There(_, _, Some(copy)), Some(name)) = (&place, name) {
            view.update(cx, |view, _| view.bind_task_there(copy, "fixer"));
            self.exchange_before_messages(&view, &name, cx);
        }
        self.dock_chat(item, window, cx);
        let started = match place {
            FixerPlace::Here(_) => {
                view.update(cx, |view, cx| {
                    // The step failed here, wherever the person's own next chat goes.
                    view.start_in(Place::Local, cx);
                    view.send(prompt, cx);
                });
                true
            }
            FixerPlace::There(folder, remote, _) => {
                let folder = folder.unwrap_or_default();
                // As at a task chat's start: its turn can end before the runner looks.
                self.work_mut()
                    .runner
                    .machines
                    .working
                    .insert(view.entity_id());
                view.update(cx, |view, cx| {
                    view.start_remote_task(&folder, *remote, prompt, cx)
                })
            }
        };
        let Some(fix) = self.work_mut().runner.fixes.by_task.get_mut(&number) else {
            return;
        };
        if started {
            fix.chat = Some(view.downgrade());
            fix.hold = Some(view);
            fix.log = log;
            fix.turns_seen = 0;
        } else {
            fix.gave_up = true;
        }
        self.schedule_save(cx);
        self.run_queue(cx);
    }
}

impl<W: WorkWindow> WorkFixesParts for W {}

/// Where a fixer runs.
pub(super) enum FixerPlace {
    /// Here, in this folder.
    Here(Option<PathBuf>),
    /// On another machine: the chat's folder here, the machine with its folder there, and the
    /// folder of the task's copy there, when it has one.
    There(
        Option<PathBuf>,
        Box<glint_agent::remote::Remote>,
        Option<String>,
    ),
}

/// A platform as the fixer is told it.
fn platform_label(platform: glint_platform::Platform) -> &'static str {
    match platform {
        glint_platform::Platform::Mac => "macOS",
        glint_platform::Platform::Windows => "Windows",
        glint_platform::Platform::Linux => "Linux",
    }
}
