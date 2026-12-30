//! The schedule part of the runner: templates make runs when they are due.
//!
//! - **The pass.** After every read of the tasks, every runner pass and once a minute,
//!   each template that is not paused and whose next due time passed gets a run, unless a
//!   run of it is still open. The last due time is the template's last `## Runs` line or the
//!   time this machine keeps (`<data>/work/schedules.json`), whichever is later; a template
//!   seen for the first time is due at its next time from now. Several due times passed
//!   (Glint closed, the computer asleep) make one run, "caught up".
//! - **The gate.** A template's `gate:` runs in the main checkout before each run: exit 0
//!   makes the run with what it printed, exit 1 makes nothing, anything else pauses the
//!   template, says why on its card and notifies.
//! - **The run** is a task with `from:`, `stage: in-progress` and `autostart: true` in the main
//!   checkout; the runner takes it like any task.
//! - **An empty run.** A run that reaches review changing nothing outside its own folder is
//!   closed instead: its worktree and branch go, and the template's line says so.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_tasks::format::FieldValue;
use glint_tasks::runs::{self, GateEnd, Made};
use glint_tasks::schedule::{self, Due, Every, FixedZone, LocalZone, Zone};
use glint_tasks::{Change, Index, Stage};
use glint_work_ui::{Check, ScheduleNote, ScheduleState, TaskEntry, schedule::When};
use gpui_kit::{AppContext as _, Context, Task};
use serde::{Deserialize, Serialize};

use super::work_asks::*;
use glint_base::notifications::Notification;

/// How often the schedules are looked at while nothing else happens.
const TICK: Duration = Duration::from_secs(60);

/// The schedules of one folder's templates.
#[derive(Default)]
pub(crate) struct Schedules {
    /// Templates whose gate or run is being made.
    busy: HashMap<u32, Task<()>>,
    /// Empty runs being closed.
    closing: HashMap<u32, Task<()>>,
    /// Runs that looked empty, but a second look before closing found changes (or could not
    /// tell): they go to review like any task.
    kept_open: HashSet<u32>,
    /// What this machine keeps of each template, loaded once.
    kept: Option<KeptFile>,
    /// The clock a test set; `None` is the computer's, in its own time zone.
    clock: Option<i64>,
    /// Looks once a minute.
    ticker: Option<Task<()>>,
}

/// What this machine keeps of a template (`schedules.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Kept {
    /// The last due time it handled or the time it was first seen or resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<i64>,
    /// What the last check said, when it made no run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<KeptCheck>,
    /// Why the gate failed: the template stays paused until it is resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct KeptCheck {
    /// `09:00`.
    clock: String,
    /// The open run that kept a new one from being made; `None`: the gate said nothing to
    /// do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    open_run: Option<u32>,
}

/// Every project's templates on this machine, by `<project folder>#<number>`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct KeptFile {
    #[serde(default)]
    templates: HashMap<String, Kept>,
}

fn kept_path() -> Option<PathBuf> {
    glint_settings::paths::data_dir().map(|data| data.join("work").join("schedules.json"))
}

fn kept_key(root: &Path, number: u32) -> String {
    format!("{}#{}", root.display(), glint_tasks::format_number(number))
}

/// Why a run is made now.
#[derive(Clone, Copy, Debug)]
pub(super) enum Trigger {
    /// Its due times passed.
    Due(Due),
    /// Run Now.
    ByHand,
}

/// How making a run ended.
pub(super) enum Outcome {
    Made,
    NothingToDo,
    Failed(String),
    Error(String),
}

/// The clock every window's schedules start with (tests): set before a window opens, so
/// its first look at the templates is already on the test's clock.
struct StartClock(i64);

impl gpui_kit::Global for StartClock {}

/// Sets the clock new windows' schedules start with (tests): seconds since 1970, in UTC.
pub fn set_start_clock(now: i64, cx: &mut gpui_kit::App) {
    cx.set_global(StartClock(now));
}

impl Schedules {
    /// Whether an empty run is being closed (tests).
    pub(super) fn closing(&self) -> bool {
        !self.closing.is_empty()
    }
}

/// What the window asks of Work about the templates' schedules.
pub trait WorkSchedules: WorkWindow {
    /// Sets the schedules' clock (tests): seconds since 1970, read in UTC. The schedules
    /// are looked at again at once.
    fn set_schedule_clock(&mut self, now: i64, cx: &mut Context<Self>) {
        self.work_mut().schedules.clock = Some(now);
        self.schedule_pass(cx);
    }

    /// Whether a template's gate or run is being made, or an empty run closed (tests).
    fn schedules_busy(&self) -> bool {
        !self.work().schedules.busy.is_empty() || self.work().schedules.closing()
    }
}

impl<W: WorkWindow> WorkSchedules for W {}

/// What Work's own files share of the templates' schedules.
pub(super) trait WorkSchedulesParts: WorkWindow {
    fn schedule_now(&mut self, cx: &gpui_kit::App) -> i64 {
        if self.work().schedules.clock.is_none() {
            self.work_mut().schedules.clock = cx.try_global::<StartClock>().map(|c| c.0);
        }
        self.work().schedules.clock.unwrap_or_else(schedule::now)
    }

    fn schedule_zone(&self) -> Box<dyn Zone> {
        if self.work().schedules.clock.is_some() {
            Box::new(FixedZone(0))
        } else {
            Box::new(LocalZone)
        }
    }

    fn kept_of(&mut self, root: &Path, number: u32) -> Kept {
        self.kept()
            .templates
            .get(&kept_key(root, number))
            .cloned()
            .unwrap_or_default()
    }

    /// Looks at every template: makes the runs that are due and says where each schedule
    /// stands.
    fn schedule_pass(&mut self, cx: &mut Context<Self>) {
        if !self.work().read_once {
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        self.start_schedule_ticker(cx);
        let acting = !self.work().runner.is_paused() && self.claims_runner(&root, cx);
        let on = self.work_settings(cx).glint.work_schedules;
        let now = self.schedule_now(cx);
        let zone = self.schedule_zone();
        let templates: Vec<TaskEntry> = self
            .work()
            .snapshot
            .tasks
            .iter()
            .filter(|t| t.is_template() && t.writable())
            .cloned()
            .collect();
        let mut notes: HashMap<u32, ScheduleNote> = HashMap::new();
        let mut due: Vec<(u32, Due)> = Vec::new();
        for entry in &templates {
            let number = entry.number();
            let fields = &entry.task.file.fields;
            let kept = self.kept_of(&root, number);
            let check = kept.check.as_ref().map(|c| match c.open_run {
                Some(run) => Check::Skipped(c.clock.clone(), run),
                None => Check::NothingToDo(c.clock.clone()),
            });
            let note = |state| ScheduleNote {
                state,
                check: check.clone(),
            };
            let every = match Every::parse(fields.every.as_deref().unwrap_or_default()) {
                Ok(every) => every,
                Err(err) => {
                    notes.insert(number, note(ScheduleState::Unreadable(err)));
                    continue;
                }
            };
            if fields.paused {
                let state = match kept.error {
                    Some(why) => ScheduleState::Failed(why),
                    None => ScheduleState::Paused,
                };
                notes.insert(number, note(state));
                continue;
            }
            if !on {
                notes.insert(number, note(ScheduleState::Off));
                continue;
            }
            let lines = runs::runs_lines(&entry.task.file);
            let next = match runs::last_due(&lines, kept.last, zone.as_ref()) {
                // First seen: due at its next time from now, not at once.
                None => {
                    if acting {
                        self.set_kept(&root, number, |kept| kept.last = Some(now));
                    }
                    every.next_after(now, zone.as_ref())
                }
                Some(last) => match every.due(last, now, zone.as_ref()) {
                    Some(passed) => {
                        if acting && !self.work().schedules.busy.contains_key(&number) {
                            due.push((number, passed));
                        }
                        every.next_after(passed.at, zone.as_ref())
                    }
                    None => every.next_after(last, zone.as_ref()),
                },
            };
            notes.insert(
                number,
                note(ScheduleState::Next(When::of(next, now, zone.as_ref()))),
            );
        }
        if self.work().snapshot.schedules != notes {
            self.work_mut().snapshot.schedules = notes;
            let settings = &self.work_settings(cx).glint;
            self.push_work_snapshot(settings, cx);
            self.sync_task_with(settings, cx);
        }
        let mut noted = false;
        for (number, passed) in due {
            noted |= self.make_run(number, Trigger::Due(passed), cx);
        }
        // An open run moved its template's due time on: show the skipped check. The due time
        // moved, so this second look makes no run.
        if noted {
            self.schedule_pass(cx);
        }
    }

    fn start_schedule_ticker(&mut self, cx: &mut Context<Self>) {
        if self.work().schedules.ticker.is_some() {
            return;
        }
        let work_id = self.work().id;
        self.work_mut().schedules.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let alive = this
                    .update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| this.schedule_pass(cx));
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    /// Run Now on the template `number`: the open-run check and the gate included.
    fn run_template_now(&mut self, number: u32, cx: &mut Context<Self>) {
        // A failed step that runs again is a new round of its fixer.
        self.work_mut().runner.fixes.ran_again(number);
        let Some(entry) = self.work().snapshot.task(number) else {
            return;
        };
        if !entry.is_template() {
            self.notify(
                Notification::info(format!(
                    "Task {} is not a template: it has no `every:`.",
                    glint_tasks::format_number(number)
                )),
                cx,
            );
            return;
        }
        if self.make_run(number, Trigger::ByHand, cx) {
            self.schedule_pass(cx);
        }
    }

    /// Run Now, Pause, Resume and Make Recurring… from the palette: on the task shown in the
    /// panel, or on one picked.
    fn schedule_command(
        &mut self,
        id: &str,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        let id: &'static str = match id {
            "glint.work.runNow" => "glint.work.runNow",
            "glint.work.pauseSchedule" => "glint.work.pauseSchedule",
            "glint.work.resumeSchedule" => "glint.work.resumeSchedule",
            _ => "glint.work.makeRecurring",
        };
        let shown = self
            .task_in_front(cx)
            .or(self.work().picked.map(|(n, _)| n));
        let fits = |entry: &TaskEntry| (id == "glint.work.makeRecurring") != entry.is_template();
        match shown.filter(|n| self.work().snapshot.task(*n).is_some_and(fits)) {
            Some(number) => self.schedule_command_on(id, number, window, cx),
            None => self.open_work_picker(super::work_picker::Pick::ForCommand(id), window, cx),
        }
    }

    /// A schedule command on the task `number`.
    fn schedule_command_on(
        &mut self,
        id: &str,
        number: u32,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            "glint.work.runNow" => self.run_template_now(number, cx),
            "glint.work.pauseSchedule" => self.pause_schedule(number, true, cx),
            "glint.work.resumeSchedule" => self.pause_schedule(number, false, cx),
            _ => {
                self.work_mut().picked = Some((number, self.front_item_id(cx)));
                self.focus_tool(glint_base::tools::ToolId::Task, window, cx);
                self.sync_task(cx);
                for item in self.items_of::<glint_tabs::items::work::TaskItem>(cx) {
                    let panel = item.read(cx).panel().clone();
                    panel.update(cx, |panel, cx| panel.make_recurring(window, cx));
                }
            }
        }
    }

    /// Pause (`true`) or Resume the template `number`. A resumed template is next due at
    /// its next time from now, and its error is forgotten.
    fn pause_schedule(&mut self, number: u32, pause: bool, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        if pause {
            self.write_task_changes(
                number,
                vec![Change::Field("paused".into(), FieldValue::Bool(true))],
                cx,
            );
        } else {
            let now = self.schedule_now(cx);
            self.set_kept(&root, number, |kept| {
                kept.last = Some(now);
                kept.error = None;
                kept.check = None;
            });
            self.write_task_changes(number, vec![Change::Remove("paused".into())], cx);
        }
    }

    /// Writes a template's `every:` (or takes it out). A task that becomes a template is
    /// due at its next time from now.
    fn set_every(&mut self, number: u32, every: Option<String>, cx: &mut Context<Self>) {
        let change = match every {
            Some(every) => {
                let was = self
                    .work()
                    .snapshot
                    .task(number)
                    .is_some_and(TaskEntry::is_template);
                if !was && let Some(root) = self.work_root(cx) {
                    let now = self.schedule_now(cx);
                    self.set_kept(&root, number, |kept| kept.last = Some(now));
                }
                Change::Field("every".into(), FieldValue::Text(every))
            }
            None => Change::Remove("every".into()),
        };
        self.write_task_changes(number, vec![change], cx);
    }

    /// Writes a template's `gate:` (or takes it out).
    fn set_gate(&mut self, number: u32, gate: Option<String>, cx: &mut Context<Self>) {
        let change = match gate {
            Some(gate) => Change::Field("gate".into(), FieldValue::Text(gate)),
            None => Change::Remove("gate".into()),
        };
        self.write_task_changes(number, vec![change], cx);
    }

    /// Steps 1–4 of "When a run is made": an open run waits, the gate, the run, its line.
    /// Returns whether it only noted an open run, so the caller looks at the schedules again
    /// to show it.
    fn make_run(&mut self, number: u32, trigger: Trigger, cx: &mut Context<Self>) -> bool {
        if self.work().schedules.busy.contains_key(&number) {
            return false;
        }
        let Some(root) = self.work_root(cx) else {
            return false;
        };
        let Some(entry) = self.work().snapshot.task(number).cloned() else {
            return false;
        };
        let now = self.schedule_now(cx);
        let zone = self.schedule_zone();
        let at = match trigger {
            Trigger::Due(due) => due.at,
            Trigger::ByHand => now,
        };
        let clock = schedule::format_clock(at, zone.as_ref());
        // 1. An open run waits; the next due time moves on.
        let open = self.work().snapshot.tasks.iter().find(|t| {
            t.task.file.fields.from == Some(number) && t.stage() != Stage::Done && !t.task.merged
        });
        if let Some(open) = open {
            let run = open.number();
            self.set_kept(&root, number, |kept| {
                kept.check = Some(KeptCheck {
                    clock: clock.clone(),
                    open_run: Some(run),
                });
                if matches!(trigger, Trigger::Due(_)) {
                    kept.last = Some(at);
                }
            });
            if matches!(trigger, Trigger::ByHand) {
                self.notify(
                    Notification::info(format!(
                        "Run {} of this template is still open.",
                        glint_tasks::format_number(run)
                    )),
                    cx,
                );
            }
            return true;
        }
        let Some(file) = entry.task_file() else {
            return false;
        };
        let config = self.work_config(cx);
        let gate = entry.task.file.fields.gate.clone();
        let timeout = Duration::from_secs(u64::from(
            self.work_settings(cx).glint.work_gate_timeout.clamp(5, 600),
        ));
        let env = self
            .work_settings(cx)
            .terminal
            .env(glint_platform::Platform::native())
            .clone();
        let name = entry.task.name;
        let date = schedule::format_date(at, zone.as_ref());
        let when = schedule::format_local(at, zone.as_ref());
        let made = match trigger {
            Trigger::ByHand => Made::ByHand,
            Trigger::Due(due) if due.count > 1 => Made::CaughtUp(due.count),
            Trigger::Due(_) => Made::OnTime,
        };
        let project = root.clone();
        let work = cx.background_spawn(async move {
            // The gate is the person's tool: it gets the login shell's PATH, as their
            // terminal does, unless the terminal's settings give one.
            let mut env = env;
            env.entry("PATH".to_owned())
                .or_insert_with(|| Some(glint_lint::login_path().to_string_lossy().into_owned()));
            let text = match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(err) => return Outcome::Error(err.to_string()),
            };
            let output = match gate.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
                None => String::new(),
                Some(gate) => match runs::run_gate(gate, &project, number, &env, timeout) {
                    GateEnd::Run(output) => output,
                    GateEnd::NothingToDo => return Outcome::NothingToDo,
                    GateEnd::Failed(why) => {
                        let paused = Index::load(&project, config.clone()).and_then(|mut index| {
                            index.write(
                                number,
                                &Change::Field("paused".into(), FieldValue::Bool(true)),
                            )
                        });
                        if let Err(err) = paused {
                            log::warn!("could not pause template {number}: {err}");
                        }
                        return Outcome::Failed(why);
                    }
                },
            };
            let made_run = runs::write_run(
                &project,
                &config,
                (number, &name),
                &text,
                Some(&output),
                &date,
            )
            .and_then(|(run, _)| {
                let mut index = Index::load(&project, config.clone())?;
                index.write(number, &Change::RunLine(runs::run_line(&when, run, made)))
            });
            match made_run {
                Ok(()) => Outcome::Made,
                Err(err) => Outcome::Error(err.to_string()),
            }
        });
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let outcome = work.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().schedules.busy.remove(&number);
                    this.run_made(&root, number, trigger, at, clock, outcome, cx);
                })
            })
            .ok();
        });
        self.work_mut().schedules.busy.insert(number, task);
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn run_made(
        &mut self,
        root: &Path,
        number: u32,
        trigger: Trigger,
        at: i64,
        clock: String,
        outcome: Outcome,
        cx: &mut Context<Self>,
    ) {
        let due = matches!(trigger, Trigger::Due(_));
        if matches!(outcome, Outcome::Made | Outcome::NothingToDo) {
            self.step_worked(number);
        }
        match outcome {
            Outcome::Made => self.set_kept(root, number, |kept| {
                kept.check = None;
                if due {
                    kept.last = Some(at);
                }
            }),
            Outcome::NothingToDo => self.set_kept(root, number, |kept| {
                kept.check = Some(KeptCheck {
                    clock,
                    open_run: None,
                });
                if due {
                    kept.last = Some(at);
                }
            }),
            Outcome::Failed(why) => {
                // Its schedule is paused: one fixer until the person resumes it.
                let gate = self
                    .work()
                    .snapshot
                    .task(number)
                    .and_then(|t| t.task.file.fields.gate.clone())
                    .unwrap_or_default();
                let failure = glint_tasks::fix::Failure::new(
                    glint_tasks::fix::Step::Gate,
                    glint_settings::settings::LOCAL_MACHINE,
                    root.display().to_string(),
                    gate,
                    &why,
                    None,
                );
                self.fix_failure(number, failure, cx);
                self.set_kept(root, number, |kept| {
                    kept.error = Some(why.clone());
                    if due {
                        kept.last = Some(at);
                    }
                });
                self.notify_schedule_failed(number, why, cx);
            }
            // A run that could not be made pauses its template like a failed gate, so the
            // same failure is not tried again every minute.
            Outcome::Error(why) => {
                let why = format!("could not make the run: {why}");
                self.set_kept(root, number, |kept| {
                    kept.error = Some(why.clone());
                    if due {
                        kept.last = Some(at);
                    }
                });
                self.write_task_changes(
                    number,
                    vec![Change::Field("paused".into(), FieldValue::Bool(true))],
                    cx,
                );
                self.notify_schedule_failed(number, why, cx);
            }
        }
        self.read_work(cx);
    }

    fn notify_schedule_failed(&mut self, number: u32, why: String, cx: &mut Context<Self>) {
        let Some(entry) = self.work().snapshot.task(number) else {
            return;
        };
        let title = format!(
            "{} {}",
            glint_tasks::format_number(number),
            entry.task.title
        );
        self.post_task_news(number, &title, TaskNews::ScheduleFailed(why), cx);
    }

    /// The runs in review that wait before their review: their changes are not read yet, or they
    /// changed nothing outside their own folder and are being closed. Starts closing the empty
    /// ones.
    fn hold_empty_runs(&mut self, tasks: &[TaskEntry], cx: &mut Context<Self>) -> HashSet<u32> {
        let mut held = HashSet::new();
        let folder = self.work().snapshot.folder.clone();
        for entry in tasks {
            let fields = &entry.task.file.fields;
            let (Some(template), Stage::Review) = (fields.from, entry.stage()) else {
                continue;
            };
            if entry.task.merged || !entry.writable() {
                continue;
            }
            let number = entry.number();
            if self.work().schedules.kept_open.contains(&number) {
                continue;
            }
            if self.work().schedules.closing.contains_key(&number) {
                held.insert(number);
                continue;
            }
            let Some(branch) = &entry.branch else {
                // Its branch is not read yet.
                held.insert(number);
                continue;
            };
            if branch.base.is_none() {
                continue;
            }
            let own = folder.join(&entry.task.name);
            let changed = branch.files.iter().any(|file| !in_folder(&file.path, &own));
            if changed {
                continue;
            }
            held.insert(number);
            if !self.work().runner.is_paused() {
                self.close_empty_run(entry, template, cx);
            }
        }
        held
    }

    fn close_empty_run(&mut self, entry: &TaskEntry, template: u32, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let number = entry.number();
        let config = self.work_config(cx);
        let worktree = entry.branch.as_ref().and_then(|b| b.worktree.clone());
        let branch = entry.branch.as_ref().map(|b| b.name.clone());
        let base = entry.branch.as_ref().and_then(|b| b.base.clone());
        let own = self.work().snapshot.folder.join(&entry.task.name);
        let run_dir = entry.folder.clone();
        let json = entry.is_json();
        let decision = entry.task.file.decisions.last().cloned();
        let template_file = self
            .work()
            .snapshot
            .task(template)
            .map(|t| t.task.file.clone());
        // The runner's chats of the run end with it.
        self.work_mut().runner.forget_task(number);
        let git = config.git.clone();
        let work = cx.background_spawn(async move {
            let repo = glint_project::git::Repository::discover_with(&root, git)
                .map_err(|e| Closing::Failed(e.to_string()))?
                .ok_or_else(|| Closing::Failed("not a git repository".to_owned()))?;
            // A second look right before anything is removed: what the branch commits, and
            // what its worktree holds uncommitted. A change outside the run's folder, or a look
            // that fails, keeps the run for review.
            if let (Some(branch), Some(base)) = (&branch, &base) {
                let names = repo
                    .run(["diff", "--name-only", &format!("{base}...{branch}")])
                    .map_err(|_| Closing::Keep)?;
                if String::from_utf8_lossy(&names)
                    .lines()
                    .any(|path| !path.is_empty() && !in_folder(Path::new(path), &own))
                {
                    return Err(Closing::Keep);
                }
            } else {
                return Err(Closing::Keep);
            }
            if let Some(worktree) = &worktree {
                let status = repo
                    .run([
                        std::ffi::OsStr::new("-C"),
                        worktree.as_os_str(),
                        std::ffi::OsStr::new("status"),
                        std::ffi::OsStr::new("--porcelain"),
                        std::ffi::OsStr::new("--untracked-files=all"),
                    ])
                    .map_err(|_| Closing::Keep)?;
                if String::from_utf8_lossy(&status).lines().any(|line| {
                    let path = line.get(3..).unwrap_or_default();
                    let path = path.rsplit(" -> ").next().unwrap_or(path).trim_matches('"');
                    !path.is_empty() && !in_folder(Path::new(path), &own)
                }) {
                    return Err(Closing::Keep);
                }
                // Forced because the run's own task.md is always changed; the look above made
                // sure nothing else is, and its last decision goes into the template's line.
                repo.run(["worktree", "remove", "--force", &worktree.to_string_lossy()])
                    .map_err(|e| Closing::Failed(e.to_string()))?;
            }
            if let Some(branch) = &branch {
                repo.run(["branch", "-D", branch])
                    .map_err(|e| Closing::Failed(e.to_string()))?;
            }
            if let Some(file) = template_file
                && let Some(line) = runs::runs_lines(&file)
                    .into_iter()
                    .rev()
                    .find(|line| line.run == Some(number))
            {
                let text = runs::nothing_changed_line(&line, decision.as_deref());
                let mut index =
                    Index::load(&root, config).map_err(|e| Closing::Failed(e.to_string()))?;
                index
                    .write(template, &Change::SetRunLine(number, text))
                    .map_err(|e| Closing::Failed(e.to_string()))?;
            }
            // The run stays available for history and reserves its number.
            if let Some(dir) = run_dir {
                if json {
                    glint_tasks::json::update(&dir, |v| {
                        v["run"]["empty"] = serde_json::json!(true);
                        Ok(())
                    })
                    .map_err(|e| Closing::Failed(e.to_string()))?;
                } else if dir.join("task.md").is_file() && !dir.join("task.md.old").exists() {
                    std::fs::rename(dir.join("task.md"), dir.join("task.md.old"))
                        .map_err(|e| Closing::Failed(e.to_string()))?;
                }
            }
            Ok::<(), Closing>(())
        });
        let work_id = self.work().id;
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().schedules.closing.remove(&number);
                    // A run that could not be closed goes to review instead of being tried
                    // again on every pass.
                    if result.is_err() {
                        this.work_mut().schedules.kept_open.insert(number);
                    }
                    if let Err(Closing::Failed(why)) = result {
                        this.notify(
                            Notification::error(format!(
                                "Could not close run {}",
                                glint_tasks::format_number(number)
                            ))
                            .message(why),
                            cx,
                        );
                    }
                    this.read_work(cx);
                })
            })
            .ok();
        });
        self.work_mut().schedules.closing.insert(number, task);
    }

    fn kept(&mut self) -> &mut KeptFile {
        self.work_mut().schedules.kept.get_or_insert_with(|| {
            kept_path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default()
        })
    }

    fn set_kept(&mut self, root: &Path, number: u32, change: impl FnOnce(&mut Kept)) {
        let key = kept_key(root, number);
        let file = self.kept();
        let kept = file.templates.entry(key.clone()).or_default();
        let before = kept.clone();
        change(kept);
        if *kept == before {
            return;
        }
        let kept = kept.clone();
        let Some(path) = kept_path() else {
            return;
        };
        // Another window (or another Glint) keeps its own projects in the same file: read
        // it afresh and change only this template's entry, so theirs are not written over.
        let mut fresh: KeptFile = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        fresh.templates.insert(key, kept);
        *file = fresh.clone();
        let file = fresh;
        {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| {
                    std::fs::write(
                        &path,
                        serde_json::to_string_pretty(&file).unwrap_or_default(),
                    )
                });
            if let Err(err) = written {
                log::warn!("could not keep the schedules in {}: {err}", path.display());
            }
        }
    }
}

impl<W: WorkWindow> WorkSchedulesParts for W {}

/// Why an empty run was not closed.
enum Closing {
    /// A second look found changes, or could not look: the run goes to review.
    Keep,
    /// Removing it failed.
    Failed(String),
}

/// Whether `path` (relative to the repository) is inside the task folder `folder` (relative
/// to the project): its parts end the path's leading parts, so a project in a subfolder of
/// its repository counts too.
fn in_folder(path: &Path, folder: &Path) -> bool {
    let parts: Vec<_> = path.components().collect();
    let wanted: Vec<_> = folder.components().collect();
    if wanted.is_empty() {
        return false;
    }
    (0..parts.len()).any(|start| parts[start..].starts_with(&wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_in_the_task_folder() {
        let folder = Path::new("tasks").join("112-deps");
        assert!(in_folder(
            &Path::new("tasks").join("112-deps").join("task.md"),
            &folder
        ));
        assert!(in_folder(
            &Path::new("app")
                .join("tasks")
                .join("112-deps")
                .join("notes.md"),
            &folder
        ));
        assert!(!in_folder(Path::new("Cargo.lock"), &folder));
        assert!(!in_folder(
            &Path::new("tasks").join("112-deps-2").join("task.md"),
            &folder
        ));
    }
}
