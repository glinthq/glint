//! A worktree's setup and cleanup commands in the chat.
//!
//! When a chat's worktree is made, the project's setup commands
//! (`glint_settings::settings::worktree_setup`) run in it before the agent starts: the person's
//! first message, and every message sent meanwhile, waits. A step in the thread shows them
//! running, done, failed (Retry, Start Anyway), stopped, or not run in a folder the person has
//! not trusted (Trust Folder, Start Without Setup). Run Worktree Setup runs them again later,
//! its step at the end of the thread. Remove Worktree runs the cleanup commands first, in its
//! card.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use glint_agent::history::SessionSummary;
use glint_agent::worktree_setup::{
    SetupEnd, SetupEvent, SetupJob, SetupLog, SetupRun, SetupStopper,
};
use glint_agent::{EntryId, Level, acp};
use glint_kit::button::Button;
use glint_kit::link::Link;
use glint_kit::trace::{Trace, TraceCollapsibleContent};
use glint_l10n::{Locale, tr, trn};
use glint_platform::Platform;
use glint_settings::settings::worktree_setup::{
    self as sources, Setup, SetupError, SetupFrom, WorktreeCommands,
};
use glint_ui::{IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Task, div, px,
};

use super::worktree::{Note, Waiting, WorktreeInfo};
use super::{AgentEvent, AgentView, Line};

/// How often a running setup's output is taken in.
const POLL: Duration = Duration::from_millis(100);

/// Lines of output an open running step shows.
const RUNNING_LINES: usize = 8;

/// Lines of output a failed (or stopped) step shows.
pub(super) const FAILED_LINES: usize = 20;

/// Where a setup step stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupPhase {
    /// Its commands run; the one at this index now.
    Running(usize),
    /// Every command succeeded.
    Done,
    /// It failed: why ("npm ci exited with code 1", "Could not read …").
    Failed(String),
    /// The person stopped it.
    Stopped,
    /// Not run: the folder is not trusted.
    Untrusted,
}

/// One setup step of the thread.
pub(super) struct SetupStep {
    phase: SetupPhase,
    from: Option<SetupFrom>,
    commands: Vec<String>,
    log: SetupLog,
    started: Instant,
    took: Duration,
    /// The person picked Start Anyway or Start Without Setup: its buttons are gone.
    settled: bool,
    /// Run Worktree Setup's step, after the agent started: only Retry.
    again: bool,
}

/// What the project's setup is, as last read for the chat's worktree (Run Worktree Setup).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Known {
    /// There are commands to run (or a broken source, which Run shows as a failure).
    has_setup: bool,
    trusted: bool,
}

/// The cleanup before Remove Worktree, in the removal card.
pub(super) struct Cleanup {
    pub(super) worktree: WorktreeInfo,
    pub(super) trash: Option<SessionSummary>,
    pub(super) commands: Vec<String>,
    pub(super) log: SetupLog,
    /// `None` while it runs; why it failed or "stopped" once it did not succeed.
    pub(super) failed: Option<String>,
    running: Option<usize>,
    stopper: Option<StopOnDrop>,
    _task: Option<Task<()>>,
}

/// Stops a run when it is dropped: a chat that closes ends its setup.
pub(super) struct StopOnDrop(pub(super) SetupStopper);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Everything a chat knows about its worktree's setup.
#[derive(Default)]
pub(super) struct SetupChat {
    pub(super) steps: HashMap<EntryId, SetupStep>,
    /// The step that runs or waits for the person.
    current: Option<EntryId>,
    /// The messages that wait for the setup, in order.
    waiting: Vec<Waiting>,
    /// Messages wait now.
    holds: bool,
    known: Option<Known>,
    stopper: Option<StopOnDrop>,
    _run_task: Option<Task<()>>,
    _known_task: Option<Task<()>>,
    pub(super) cleanup: Option<Cleanup>,
}

/// A setup step as tests read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupStepText {
    /// The line: "Setting up the worktree", "Set up the worktree", …
    pub title: String,
    /// The faint text after it: the command, "2 commands · 41s", why it failed.
    pub detail: String,
    /// Red.
    pub error: bool,
    /// Open (its body shows).
    pub open: bool,
    /// "From .cursor/worktrees.json" above the output, when open and known.
    pub from: Option<String>,
    /// "… 312 more lines" above the output shown, when some are left out.
    pub more: Option<String>,
    /// The output it shows when open.
    pub lines: Vec<String>,
    /// Its buttons.
    pub buttons: Vec<String>,
}

fn command_label(command: &str) -> String {
    let first = command
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    first.trim().to_owned()
}

/// Why a command ended the setup, as the step says it.
pub(super) fn end_reason(end: &SetupEnd, commands: &[String], locale: Locale) -> Option<String> {
    let name = |index: usize| {
        commands
            .get(index)
            .map(|c| command_label(c))
            .unwrap_or_default()
    };
    match end {
        SetupEnd::Done | SetupEnd::Stopped { .. } => None,
        SetupEnd::Failed {
            index,
            code: Some(code),
        } => Some(tr!(
            locale,
            "{name} exited with code {code}",
            name = name(*index),
            code = code
        )),
        SetupEnd::Failed { index, code: None } => Some(tr!(
            locale,
            "{name} was ended by a signal",
            name = name(*index)
        )),
        SetupEnd::CouldNotStart { index, error } => Some(tr!(
            locale,
            "Could not start {command}: {error}",
            command = name(*index),
            error = error
        )),
    }
}

impl SetupStep {
    fn text(&self, open: Option<bool>, locale: Locale) -> SetupStepText {
        let default_open = !matches!(self.phase, SetupPhase::Done);
        let open = open.unwrap_or(default_open);
        let mut text = SetupStepText {
            open,
            ..SetupStepText::default()
        };
        match &self.phase {
            SetupPhase::Running(index) => {
                text.title = tr!(locale, "Setting up the worktree").to_owned();
                text.detail = self
                    .commands
                    .get(*index)
                    .map(|c| command_label(c))
                    .unwrap_or_default();
            }
            SetupPhase::Done => {
                text.title = tr!(locale, "Set up the worktree").to_owned();
                text.detail = format!(
                    "{} · {}",
                    trn!(locale, self.commands.len(), "{n} command", "{n} commands"),
                    glint_agent::tools::format_duration(self.took)
                );
            }
            SetupPhase::Failed(why) => {
                text.title = tr!(locale, "Worktree setup failed").to_owned();
                text.detail = why.clone();
                text.error = true;
            }
            SetupPhase::Stopped => {
                text.title = tr!(locale, "Worktree setup stopped").to_owned();
            }
            SetupPhase::Untrusted => {
                text.title = tr!(
                    locale,
                    "Worktree setup not run: this folder is not trusted."
                )
                .to_owned();
            }
        }
        if text.open && self.phase != SetupPhase::Untrusted {
            let shown = match self.phase {
                SetupPhase::Running(_) => RUNNING_LINES,
                SetupPhase::Done => usize::MAX,
                _ => FAILED_LINES,
            };
            let (lines, before) = self.log.tail(shown);
            text.lines = lines.into_iter().map(str::to_owned).collect();
            if before > 0 && !matches!(self.phase, SetupPhase::Running(_)) {
                text.more = Some(trn!(locale, before, "… {n} more line", "… {n} more lines"));
            }
            if !matches!(self.phase, SetupPhase::Running(_))
                && let Some(from) = &self.from
            {
                text.from = Some(tr!(locale, "From {source}", source = from.label()));
            }
        }
        if !self.settled {
            match self.phase {
                SetupPhase::Failed(_) | SetupPhase::Stopped if self.again => {
                    text.buttons = vec![tr!(locale, "Retry").to_owned()];
                }
                SetupPhase::Failed(_) | SetupPhase::Stopped => {
                    text.buttons = vec![
                        tr!(locale, "Retry").to_owned(),
                        tr!(locale, "Start Anyway").to_owned(),
                    ];
                }
                SetupPhase::Untrusted => {
                    text.buttons = vec![
                        tr!(locale, "Trust Folder").to_owned(),
                        tr!(locale, "Start Without Setup").to_owned(),
                    ];
                }
                _ => {}
            }
        }
        text
    }
}

/// What a background read of the setup found.
struct Found {
    setup: Result<Option<Setup>, SetupError>,
    trusted: bool,
}

/// The project's repository folder: the project folder without the part of it the chat's
/// folder has inside the worktree (a project opened at `repo/web` works in `<worktree>/web`).
/// The variables Grok Build, Orca, Conductor and T3 Code give their scripts name it.
pub(super) fn repository_of(worktree: &WorktreeInfo) -> std::path::PathBuf {
    let depth = worktree
        .cwd
        .strip_prefix(&worktree.path)
        .map_or(0, |inner| inner.components().count());
    let mut root = worktree.project.clone();
    for _ in 0..depth {
        if !root.pop() {
            return worktree.project.clone();
        }
    }
    root
}

impl AgentView {
    /// Give an agent its task command and folder before the first turn.
    pub fn bind_task(&mut self, dir: &std::path::Path, role: &str) {
        // It works where its task does, wherever the person's own next chat goes.
        self.start_in_project();
        self.session.set_task_env(dir, role);
    }

    /// [`AgentView::bind_task`] for a chat on another machine: `dir` is the task's copy there, as
    /// that machine writes it.
    pub fn bind_task_there(&mut self, dir: &str, role: &str) {
        self.start_in_project();
        self.session.set_task_there(dir, role);
    }

    /// Has each message that starts a turn wait for `before`. A task on another machine is brought
    /// up to date there first. `before` runs while this chat, and maybe its window, are being
    /// changed: what changes them belongs into the task it returns.
    pub fn set_before_message(&mut self, before: super::BeforeMessage) {
        self.before_message = Some(before);
    }

    // ----- reading -----

    /// The setup for the chat's worktree, and whether its folder is trusted. Reads files:
    /// in the background.
    fn find_setup_job(
        &self,
        worktree: &WorktreeInfo,
        locale: Locale,
    ) -> impl FnOnce() -> Found + Send + 'static {
        let key = self.worktree.options.setup.clone();
        let cwd = worktree.cwd.clone();
        let project = worktree.project.clone();
        move || {
            let setup =
                sources::find_setup(key.as_ref(), &cwd, &project, Platform::native(), locale);
            // Trust is asked only when something would run (or fail to be read).
            let trusted = matches!(setup, Ok(None)) || acp::starts_in(&cwd);
            Found { setup, trusted }
        }
    }

    /// Reads, in the background, whether the chat's worktree has setup commands and is
    /// trusted: Run Worktree Setup asks.
    pub(super) fn read_known_setup(&mut self, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        if !worktree.made_by_glint {
            return;
        }
        let job = self.find_setup_job(&worktree, glint_ui::locale(cx));
        let found = cx.background_spawn(async move { job() });
        self.setup._known_task = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.setup.known = Some(Known {
                    has_setup: !matches!(found.setup, Ok(None)),
                    trusted: found.trusted,
                });
                cx.notify();
            })
            .ok();
        }));
    }

    /// Starts this blank chat on a task in the worktree at `folder` on `branch`: the agent works
    /// there and `prompt` goes as the person's first message. In a `new` worktree the setup runs
    /// first, as for any worktree chat, and the message waits for it. A chat that holds something
    /// already is left alone: `false`.
    pub fn start_task(
        &mut self,
        folder: &std::path::Path,
        branch: &str,
        new: bool,
        prompt: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.holds_nothing() || self.has_worktree() {
            return false;
        }
        // A role's profile known to be spent: the chat starts on the next one.
        self.start_off_spent(cx);
        self.enter_worktree(folder, branch, cx);
        if self.worktree_ended().is_some() {
            return false;
        }
        let Some(worktree) = self.chat_worktree().cloned().filter(|_| new) else {
            self.send(prompt, cx);
            return true;
        };
        let shown = self.session.show_message(prompt, &[]);
        // What the person sends meanwhile waits behind the first message.
        self.setup.holds = true;
        let job = self.find_setup_job(&worktree, glint_ui::locale(cx));
        let found = cx.background_spawn(async move { job() });
        let text = prompt.to_owned();
        self.setup._run_task = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.setup.holds = false;
                let mut waiting = vec![Waiting {
                    text,
                    attachments: Vec::new(),
                    shown,
                }];
                waiting.append(&mut this.setup.waiting);
                if let Some(messages) = this.begin_setup(found.setup, found.trusted, waiting, cx) {
                    this.send_after_worktree(messages, cx);
                }
            })
            .ok();
        }));
        self.sync(cx);
        cx.notify();
        true
    }

    // ----- the first setup, when the worktree is made -----

    /// The worktree is made and the setup read: runs it, or shows why not, while `messages`
    /// wait; with nothing to run they go at once. `true`: they wait.
    pub(super) fn begin_setup(
        &mut self,
        setup: Result<Option<Setup>, SetupError>,
        trusted: bool,
        messages: Vec<Waiting>,
        cx: &mut Context<Self>,
    ) -> Option<Vec<Waiting>> {
        if matches!(setup, Ok(None)) {
            self.setup.known = Some(Known {
                has_setup: false,
                trusted,
            });
            return Some(messages);
        }
        self.setup.known = Some(Known {
            has_setup: true,
            trusted,
        });
        self.setup.waiting = messages;
        self.setup.holds = true;
        let note = self.push_setup_note(false);
        self.apply_found(note, Found { setup, trusted }, cx);
        None
    }

    fn push_setup_note(&mut self, again: bool) -> EntryId {
        let note = self
            .session
            .push_note(Level::Info, "Setting up the worktree");
        self.worktree.notes.insert(note, Note::Setup);
        self.setup.steps.insert(
            note,
            SetupStep {
                phase: SetupPhase::Running(0),
                from: None,
                commands: Vec::new(),
                log: SetupLog::default(),
                started: Instant::now(),
                took: Duration::ZERO,
                settled: false,
                again,
            },
        );
        self.setup.current = Some(note);
        note
    }

    /// Runs what was found in the step `note`, or shows why it cannot run.
    fn apply_found(&mut self, note: EntryId, found: Found, cx: &mut Context<Self>) {
        let Some(step) = self.setup.steps.get_mut(&note) else {
            return;
        };
        step.log = SetupLog::default();
        step.settled = false;
        step.started = Instant::now();
        if !found.trusted {
            step.phase = SetupPhase::Untrusted;
            step.from = None;
            self.after_setup_change(note, cx);
            return;
        }
        match found.setup {
            Ok(None) => {
                // Nothing to run any more (the file was taken away): done at once.
                step.phase = SetupPhase::Done;
                step.commands.clear();
                self.setup_ended(note, cx);
            }
            Err(error) => {
                step.from = Some(error.from);
                step.commands.clear();
                step.phase = SetupPhase::Failed(error.message);
                self.after_setup_change(note, cx);
            }
            Ok(Some(setup)) => {
                step.from = Some(setup.from);
                step.commands = setup.commands.clone();
                step.phase = SetupPhase::Running(0);
                self.run_setup(note, setup.commands, cx);
            }
        }
    }

    fn run_setup(&mut self, note: EntryId, commands: Vec<String>, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        let job = SetupJob::new(
            commands,
            worktree.cwd.clone(),
            repository_of(&worktree),
            worktree.path.clone(),
        );
        let run = SetupRun::start(job);
        self.setup.stopper = Some(StopOnDrop(run.stopper()));
        self.after_setup_change(note, cx);
        self.setup._run_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let mut events = Vec::new();
                while let Ok(event) = run.events().try_recv() {
                    events.push(event);
                }
                let mut ended = false;
                let still_here = this
                    .update(cx, |this, cx| {
                        for event in events {
                            ended |= this.setup_event(note, event, cx);
                        }
                    })
                    .is_ok();
                if ended || !still_here {
                    break;
                }
            }
        }));
    }

    /// One event of the running setup of `note`. `true`: it ended.
    fn setup_event(&mut self, note: EntryId, event: SetupEvent, cx: &mut Context<Self>) -> bool {
        let locale = glint_ui::locale(cx);
        let Some(step) = self.setup.steps.get_mut(&note) else {
            return true;
        };
        match event {
            SetupEvent::Started(index) => step.phase = SetupPhase::Running(index),
            SetupEvent::Output(lines) => step.log.extend(lines),
            SetupEvent::Ended(end) => {
                step.took = step.started.elapsed();
                step.phase = match &end {
                    SetupEnd::Done => SetupPhase::Done,
                    SetupEnd::Stopped { .. } => SetupPhase::Stopped,
                    other => SetupPhase::Failed(
                        end_reason(other, &step.commands, locale).unwrap_or_default(),
                    ),
                };
                self.setup.stopper = None;
                if step.phase == SetupPhase::Done {
                    self.setup_ended(note, cx);
                } else {
                    self.after_setup_change(note, cx);
                }
                return true;
            }
        }
        cx.notify();
        false
    }

    /// The step `note` is done: what waited for it goes.
    fn setup_ended(&mut self, note: EntryId, cx: &mut Context<Self>) {
        self.after_setup_change(note, cx);
        if self.setup.current == Some(note) {
            self.setup.current = None;
        }
        self.release_waiting(cx);
    }

    /// The thread's line for `note` says what the step is now.
    fn after_setup_change(&mut self, note: EntryId, cx: &mut Context<Self>) {
        let Some(step) = self.setup.steps.get(&note) else {
            return;
        };
        let text = step.text(Some(false), Locale::En);
        let level = if text.error {
            Level::Error
        } else {
            Level::Info
        };
        self.session.set_note(note, level, text.title);
        self.sync(cx);
        cx.notify();
    }

    /// The waiting messages go to the agent, in order.
    fn release_waiting(&mut self, cx: &mut Context<Self>) {
        self.setup.holds = false;
        let messages = std::mem::take(&mut self.setup.waiting);
        self.send_after_worktree(messages, cx);
    }

    // ----- what the person does -----

    /// Whether a message sent now waits for the setup; then it is shown and kept.
    pub(super) fn wait_for_setup(
        &mut self,
        text: &str,
        attachments: Vec<glint_agent::Attachment>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.setup.holds {
            return false;
        }
        let shown = self.session.show_message(text, &attachments);
        self.setup.waiting.push(Waiting {
            text: text.to_owned(),
            attachments,
            shown,
        });
        self.sync(cx);
        cx.notify();
        true
    }

    /// Whether the worktree's setup runs now.
    pub fn setup_running(&self) -> bool {
        self.setup
            .current
            .and_then(|note| self.setup.steps.get(&note))
            .is_some_and(|step| matches!(step.phase, SetupPhase::Running(_)))
    }

    /// Whether messages wait for the setup (it runs, or waits for the person).
    pub fn setup_holds_messages(&self) -> bool {
        self.setup.holds
    }

    /// Whether a message waits for the setup now, not only would.
    pub(super) fn setup_has_messages(&self) -> bool {
        self.setup.holds && !self.setup.waiting.is_empty()
    }

    /// The messages that wait for the setup, to be put back; later ones wait as before.
    pub(super) fn take_setup_messages(&mut self) -> Vec<Waiting> {
        std::mem::take(&mut self.setup.waiting)
    }

    /// The field's Stop (and Escape) while the setup runs: ends the running command and
    /// what it started.
    pub fn stop_setup(&mut self, cx: &mut Context<Self>) {
        if let Some(stopper) = &self.setup.stopper {
            stopper.0.stop();
        } else if let Some(note) = self.setup.current {
            // Retry is still reading the source: nothing runs yet, so the read is dropped
            // and the step ends as stopped, as a run would.
            if self.setup_running() {
                self.setup._run_task = None;
                self.setup_event(note, SetupEvent::Ended(SetupEnd::Stopped { index: 0 }), cx);
            }
        }
        cx.notify();
    }

    /// Retry: the setup again from its first command, read again from its source.
    pub fn retry_setup(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.setup.current else {
            return;
        };
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        if self.setup_running() {
            return;
        }
        if let Some(step) = self.setup.steps.get_mut(&note) {
            step.phase = SetupPhase::Running(0);
            step.log = SetupLog::default();
        }
        // While it is read again, messages wait as they did.
        if !self.setup.steps.get(&note).is_some_and(|step| step.again) {
            self.setup.holds = true;
        }
        self.after_setup_change(note, cx);
        self.find_and_apply(note, &worktree, cx);
    }

    fn find_and_apply(&mut self, note: EntryId, worktree: &WorktreeInfo, cx: &mut Context<Self>) {
        let job = self.find_setup_job(worktree, glint_ui::locale(cx));
        let found = cx.background_spawn(async move { job() });
        self.setup._run_task = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.setup.known = Some(Known {
                    has_setup: !matches!(found.setup, Ok(None)),
                    trusted: found.trusted,
                });
                this.apply_found(note, found, cx);
            })
            .ok();
        }));
    }

    /// Start Anyway (and Start Without Setup): the agent starts in the worktree as it is, and
    /// the waiting messages go to it.
    pub fn start_without_setup(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.setup.current.take() else {
            return;
        };
        if let Some(step) = self.setup.steps.get_mut(&note) {
            if matches!(step.phase, SetupPhase::Running(_)) {
                self.setup.current = Some(note);
                return;
            }
            step.settled = true;
        }
        self.after_setup_change(note, cx);
        self.release_waiting(cx);
    }

    /// Trust Folder on the step: the host trusts the folder; then the setup runs
    /// ([`Self::setup_trust_changed`]).
    pub fn trust_folder_for_setup(&mut self, cx: &mut Context<Self>) {
        cx.emit(AgentEvent::TrustFolder);
    }

    /// The folders' trust changed: a step that did not run for it runs now, if the folder is
    /// trusted.
    pub(super) fn setup_trust_changed(&mut self, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        if let Some(note) = self.setup.current
            && self
                .setup
                .steps
                .get(&note)
                .is_some_and(|step| step.phase == SetupPhase::Untrusted && !step.settled)
        {
            self.find_and_apply(note, &worktree, cx);
        } else {
            self.read_known_setup(cx);
        }
    }

    // ----- Run Worktree Setup -----

    /// Whether Run Worktree Setup can run now, and so is offered: the chat works in a worktree
    /// that Glint made for a project with setup commands, in a trusted folder, and nothing else
    /// goes on there.
    pub fn can_set_up_again(&self) -> bool {
        let made_here = self.worktree.ended.is_none()
            && self
                .worktree
                .worktree
                .as_ref()
                .is_some_and(|worktree| worktree.made_by_glint);
        let known = self.setup.known.as_ref();
        made_here
            && known.is_some_and(|known| known.has_setup && known.trusted)
            && !(self.setup_running() || self.setup.holds || self.is_working())
            && self.worktree_busy().is_none()
    }

    /// Run Worktree Setup (`glint.agent.runWorktreeSetup`): the setup again in the chat's
    /// worktree, its step at the end of the thread. Messages sent meanwhile wait for it.
    pub fn run_worktree_setup(&mut self, cx: &mut Context<Self>) {
        if !self.can_set_up_again() {
            return;
        }
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        // An earlier step that waited for the person is left as it is.
        if let Some(previous) = self.setup.current.take()
            && let Some(step) = self.setup.steps.get_mut(&previous)
        {
            step.settled = true;
        }
        self.setup.holds = true;
        let note = self.push_setup_note(true);
        self.after_setup_change(note, cx);
        self.find_and_apply(note, &worktree, cx);
    }

    /// The chat's worktree was made again: its setup runs as for a new one, when the project has
    /// one, and messages sent meanwhile wait for it.
    pub(super) fn set_up_again(&mut self, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        self.setup.holds = true;
        let job = self.find_setup_job(&worktree, glint_ui::locale(cx));
        let found = cx.background_spawn(async move { job() });
        self.setup._run_task = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                let has_setup = !matches!(found.setup, Ok(None));
                this.setup.known = Some(Known {
                    has_setup,
                    trusted: found.trusted,
                });
                if !has_setup {
                    this.release_waiting(cx);
                    return;
                }
                // An earlier step that waited for the person is left as it is.
                if let Some(previous) = this.setup.current.take()
                    && let Some(step) = this.setup.steps.get_mut(&previous)
                {
                    step.settled = true;
                }
                let note = this.push_setup_note(true);
                this.apply_found(note, found, cx);
            })
            .ok();
        }));
    }

    /// Shows the running setup as not run in an untrusted folder, as if the folder had been
    /// asked (screenshots: no trust rule is given there, so every folder counts as trusted).
    pub fn show_setup_untrusted(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.setup.current else {
            return;
        };
        self.setup._run_task = None;
        self.setup.stopper = None;
        if let Some(step) = self.setup.steps.get_mut(&note) {
            step.phase = SetupPhase::Untrusted;
            step.log = SetupLog::default();
        }
        self.after_setup_change(note, cx);
    }

    // ----- what tests and the host read -----

    /// The worktree's setup failed and waits for the person.
    pub(super) fn setup_step_failed(&self) -> bool {
        self.setup
            .current
            .and_then(|note| self.setup.steps.get(&note))
            .is_some_and(|step| matches!(step.phase, SetupPhase::Failed(_)) && !step.settled)
    }

    /// The last setup step of the thread, as text.
    pub fn setup_step(&self, cx: &gpui_kit::App) -> Option<SetupStepText> {
        let locale = glint_ui::locale(cx);
        self.session
            .thread()
            .entries()
            .iter()
            .rev()
            .find_map(|entry| {
                let step = self.setup.steps.get(&entry.id)?;
                Some(step.text(self.toggled.get(&entry.id).copied(), locale))
            })
    }

    /// Opens or closes the last setup step, as a click on its line does (tests).
    pub fn toggle_setup_step(&mut self, cx: &mut Context<Self>) {
        let last = self
            .session
            .thread()
            .entries()
            .iter()
            .rev()
            .find(|entry| self.setup.steps.contains_key(&entry.id))
            .map(|entry| entry.id);
        if let Some(note) = last {
            let default_open = self
                .setup
                .steps
                .get(&note)
                .is_some_and(|step| step.phase != SetupPhase::Done);
            self.toggle(note, default_open, cx);
        }
    }

    // ----- drawing -----

    /// The setup step `id` in the thread: a step line as the agent's are, its output under
    /// it, and its buttons.
    pub(super) fn render_setup_step(&mut self, id: EntryId, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let Some(step) = self.setup.steps.get(&id) else {
            return div().into_any_element();
        };
        let toggled = self.toggled.get(&id).copied();
        let text = step.text(toggled, locale);
        let running = matches!(step.phase, SetupPhase::Running(_));
        let expandable = step.phase != SetupPhase::Untrusted;
        let default_open = step.phase != SetupPhase::Done;
        let from_path = step
            .from
            .as_ref()
            .and_then(|from| from.path().map(PathBuf::from));
        let untrusted = step.phase == SetupPhase::Untrusted;
        let line = self.trace_line(
            id,
            if untrusted {
                IconName::Lock
            } else {
                IconName::Terminal
            },
            text.title.clone(),
            (!text.detail.is_empty()).then(|| text.detail.clone()),
            Line {
                running,
                error: text.error,
                expandable,
                open: text.open && expandable,
                default_open,
                steps: false,
                keep_detail: false,
            },
            cx,
        );
        let mut body = div().w_full().flex().flex_col().child(line);
        if text.open && expandable && (!text.lines.is_empty() || text.from.is_some()) {
            let mut detail = Trace::new();
            if let Some(from) = text.from.clone() {
                // A click on the file's name opens it.
                let from = SharedString::from(from);
                detail = detail.child(match from_path {
                    Some(path) => {
                        let chat = cx.entity().downgrade();
                        div()
                            .text_size(t.font.ui_size_sm)
                            .child(
                                Link::new(("agent-setup-from", id.0))
                                    .inline(true)
                                    .child(from)
                                    .on_click(move |_, _, cx| {
                                        chat.update(cx, |_, cx| {
                                            cx.emit(AgentEvent::OpenFile {
                                                path: path.clone(),
                                                line: None,
                                            })
                                        })
                                        .ok();
                                    }),
                            )
                            .into_any_element()
                    }
                    None => div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(from)
                        .into_any_element(),
                });
            }
            if !text.lines.is_empty() {
                let mut block = div().w_full().min_w_0();
                if let Some(more) = text.more.clone() {
                    block = block.child(
                        div()
                            .text_color(t.text.faint)
                            .child(SharedString::from(more)),
                    );
                }
                for line in &text.lines {
                    block =
                        block.child(div().min_h(px(16.)).child(SharedString::from(line.clone())));
                }
                let all = text.lines.join("\n");
                detail = detail.child(super::code_frame(
                    ("agent-setup-lines", id.0),
                    block,
                    all,
                    glint_l10n::tr!(glint_ui::locale(cx), "Copy"),
                    cx,
                ));
            }
            body = body.child(TraceCollapsibleContent::new().child(detail));
        }
        if !text.buttons.is_empty() {
            let mut row = div().mt(px(7.)).ml(px(21.)).flex().gap(px(7.));
            for (index, label) in text.buttons.iter().enumerate() {
                let action = match (&step.phase, index) {
                    (SetupPhase::Untrusted, 0) => SetupButton::Trust,
                    (SetupPhase::Untrusted, _) => SetupButton::StartAnyway,
                    (_, 0) => SetupButton::Retry,
                    _ => SetupButton::StartAnyway,
                };
                let button =
                    Button::new(SharedString::from(format!("agent-setup-{}-{index}", id.0)))
                        .outline()
                        .label(SharedString::from(label.clone()))
                        .small()
                        .when(index == 0, |button| button.primary())
                        .when(index > 0, |button| button.outline())
                        .on_click(cx.listener(move |this, _, _, cx| match action {
                            SetupButton::Retry => this.retry_setup(cx),
                            SetupButton::StartAnyway => this.start_without_setup(cx),
                            SetupButton::Trust => this.trust_folder_for_setup(cx),
                        }));
                row = row.child(button);
            }
            body = body.child(row);
        }
        body.into_any_element()
    }

    // ----- cleanup before Remove Worktree -----

    /// Before `worktree` is removed (the person agreed): its cleanup runs first, when the
    /// project has one and the folder is trusted. `false`: nothing to run, remove now.
    pub(super) fn begin_cleanup(
        &mut self,
        worktree: WorktreeInfo,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        let key: Option<WorktreeCommands> = self.worktree.options.cleanup.clone();
        let project = worktree.project.clone();
        let folder = worktree.cwd.clone();
        let locale = glint_ui::locale(cx);
        let found = cx.background_spawn(async move {
            let cleanup = sources::find_cleanup(key.as_ref(), &project, Platform::native(), locale);
            let trusted = matches!(cleanup, Ok(None)) || acp::starts_in(&folder);
            (cleanup, trusted)
        });
        let task = cx.spawn(async move |this, cx| {
            let (cleanup, trusted) = found.await;
            this.update(cx, |this, cx| match cleanup {
                // An untrusted folder runs nothing, and the removal goes on.
                Ok(None) => this.remove_after_cleanup(worktree, trash, cx),
                _ if !trusted => this.remove_after_cleanup(worktree, trash, cx),
                Ok(Some(setup)) => this.run_cleanup(worktree, trash, setup.commands, cx),
                Err(error) => {
                    this.setup.cleanup = Some(Cleanup {
                        worktree,
                        trash,
                        commands: Vec::new(),
                        log: SetupLog::default(),
                        failed: Some(error.message),
                        running: None,
                        stopper: None,
                        _task: None,
                    });
                    cx.notify();
                }
            })
            .ok();
        });
        task.detach();
    }

    fn run_cleanup(
        &mut self,
        worktree: WorktreeInfo,
        trash: Option<SessionSummary>,
        commands: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let job = SetupJob::new(
            commands.clone(),
            worktree.path.clone(),
            repository_of(&worktree),
            worktree.path.clone(),
        );
        let run = SetupRun::start(job);
        let stopper = StopOnDrop(run.stopper());
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let mut events = Vec::new();
                while let Ok(event) = run.events().try_recv() {
                    events.push(event);
                }
                let mut ended = false;
                let still_here = this
                    .update(cx, |this, cx| {
                        for event in events {
                            ended |= this.cleanup_event(event, cx);
                        }
                    })
                    .is_ok();
                if ended || !still_here {
                    break;
                }
            }
        });
        self.setup.cleanup = Some(Cleanup {
            worktree,
            trash,
            commands,
            log: SetupLog::default(),
            failed: None,
            running: Some(0),
            stopper: Some(stopper),
            _task: Some(task),
        });
        cx.notify();
    }

    fn cleanup_event(&mut self, event: SetupEvent, cx: &mut Context<Self>) -> bool {
        let locale = glint_ui::locale(cx);
        let Some(cleanup) = self.setup.cleanup.as_mut() else {
            return true;
        };
        match event {
            SetupEvent::Started(index) => cleanup.running = Some(index),
            SetupEvent::Output(lines) => cleanup.log.extend(lines),
            SetupEvent::Ended(end) => {
                cleanup.running = None;
                cleanup.stopper = None;
                match end {
                    SetupEnd::Done => {
                        if let Some(cleanup) = self.setup.cleanup.take() {
                            self.remove_after_cleanup(cleanup.worktree, cleanup.trash, cx);
                        }
                    }
                    SetupEnd::Stopped { index } => {
                        let command = cleanup
                            .commands
                            .get(index)
                            .map(|c| command_label(c))
                            .unwrap_or_default();
                        cleanup.failed =
                            Some(tr!(locale, "{command} was stopped", command = command));
                    }
                    other => {
                        cleanup.failed = end_reason(&other, &cleanup.commands, locale);
                    }
                }
                cx.notify();
                return true;
            }
        }
        cx.notify();
        false
    }

    /// The cleanup card's Stop.
    pub fn stop_cleanup(&mut self, cx: &mut Context<Self>) {
        if let Some(stopper) = self.setup.cleanup.as_ref().and_then(|c| c.stopper.as_ref()) {
            stopper.0.stop();
        }
        cx.notify();
    }

    /// Remove Anyway: the worktree goes though its cleanup failed.
    pub fn remove_anyway(&mut self, cx: &mut Context<Self>) {
        let Some(cleanup) = self.setup.cleanup.take() else {
            return;
        };
        if cleanup.running.is_some() {
            self.setup.cleanup = Some(cleanup);
            return;
        }
        self.remove_after_cleanup(cleanup.worktree, cleanup.trash, cx);
    }

    /// Keep Worktree: nothing is removed.
    pub fn keep_worktree(&mut self, cx: &mut Context<Self>) {
        if self
            .setup
            .cleanup
            .as_ref()
            .is_some_and(|cleanup| cleanup.running.is_none())
        {
            self.setup.cleanup = None;
            cx.notify();
        }
    }

    /// Whether a cleanup runs or waits for the person (Remove and Merge wait for it).
    pub(super) fn cleanup_pending(&self) -> bool {
        self.setup.cleanup.is_some()
    }

    /// The cleanup card, as text.
    pub(super) fn cleanup_card_text(&self, locale: Locale) -> Option<super::WorktreeCardText> {
        let cleanup = self.setup.cleanup.as_ref()?;
        let mut card = super::WorktreeCardText::default();
        match (&cleanup.failed, cleanup.running) {
            (None, Some(index)) => {
                card.title = tr!(locale, "Cleaning up the worktree").to_owned();
                card.lines.push(
                    cleanup
                        .commands
                        .get(index)
                        .map(|c| command_label(c))
                        .unwrap_or_default(),
                );
                card.lines.extend(
                    cleanup
                        .log
                        .tail(RUNNING_LINES)
                        .0
                        .into_iter()
                        .map(str::to_owned),
                );
                card.buttons = vec![tr!(locale, "Stop").to_owned()];
            }
            (Some(why), _) => {
                card.title = tr!(locale, "Cleanup failed: {reason}", reason = why);
                let (lines, before) = cleanup.log.tail(FAILED_LINES);
                if before > 0 {
                    card.lines
                        .push(trn!(locale, before, "… {n} more line", "… {n} more lines"));
                }
                card.lines.extend(lines.into_iter().map(str::to_owned));
                card.buttons = vec![
                    tr!(locale, "Remove Anyway").to_owned(),
                    tr!(locale, "Keep Worktree").to_owned(),
                ];
            }
            (None, None) => card.title = tr!(locale, "Cleaning up the worktree").to_owned(),
        }
        Some(card)
    }

    /// The cleanup card above the field.
    pub(super) fn render_cleanup_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let text = self.cleanup_card_text(locale)?;
        let failed = self
            .setup
            .cleanup
            .as_ref()
            .is_some_and(|cleanup| cleanup.failed.is_some());
        let running = !failed;
        // The removal card's shell, its tint the removal's.
        let tint = if failed { t.status.error } else { t.text.muted };
        let mut card = glint_ui::Card::new("agent-cleanup-card")
            .debug_selector(|| "agent-worktree-card".into())
            .tinted(tint)
            .title(
                icon(
                    if failed {
                        IconName::TriangleAlert
                    } else {
                        IconName::Terminal
                    },
                    px(14.),
                    tint,
                ),
                if running {
                    glint_kit::shimmer::ShimmerText::new(text.title.clone())
                        .text_color(t.text.primary)
                        .into_any_element()
                } else {
                    SharedString::from(text.title.clone()).into_any_element()
                },
            );
        if !text.lines.is_empty() {
            let mut block = div()
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .rounded(t.radius.md)
                .bg(t.surface.editor)
                .border_1()
                .border_color(t.border.subtle)
                .font_family(t.font.code_family.clone())
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.secondary);
            for line in &text.lines {
                block = block.child(div().min_h(px(16.)).child(SharedString::from(line.clone())));
            }
            card = card.child(block);
        }
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.));
        if running {
            row = row.child(
                Button::new("agent-cleanup-stop")
                    .outline()
                    .label(SharedString::from(
                        text.buttons.first().cloned().unwrap_or_default(),
                    ))
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.stop_cleanup(cx))),
            );
        } else {
            row = row
                .child(
                    Button::new("agent-cleanup-remove")
                        .label(SharedString::from(
                            text.buttons.first().cloned().unwrap_or_default(),
                        ))
                        .small()
                        .danger()
                        .on_click(cx.listener(|this, _, _, cx| this.remove_anyway(cx))),
                )
                .child(
                    Button::new("agent-cleanup-keep")
                        .label(SharedString::from(
                            text.buttons.get(1).cloned().unwrap_or_default(),
                        ))
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| this.keep_worktree(cx))),
                );
        }
        Some(card.child(row).into_any_element())
    }
}

#[derive(Clone, Copy)]
enum SetupButton {
    Retry,
    StartAnyway,
    Trust,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(project: &str, path: &str, cwd: &str) -> WorktreeInfo {
        WorktreeInfo {
            project: PathBuf::from(project),
            path: PathBuf::from(path),
            cwd: PathBuf::from(cwd),
            branch: "glint/fix".to_owned(),
            base: glint_project::git::merge::MergeBase {
                branch: Some("main".to_owned()),
                commit: "d7f0879".to_owned(),
            },
            made_by_glint: true,
        }
    }

    /// The variables name the repository folder, also for a project in a subfolder of it.
    #[test]
    fn the_repository_folder_of_a_project() {
        let root = std::env::temp_dir().join("repo");
        let tree = std::env::temp_dir().join("worktrees").join("fix");
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert_eq!(
            repository_of(&info(&text(&root), &text(&tree), &text(&tree))),
            root
        );
        assert_eq!(
            repository_of(&info(
                &text(&root.join("web")),
                &text(&tree),
                &text(&tree.join("web"))
            )),
            root
        );
    }
}
