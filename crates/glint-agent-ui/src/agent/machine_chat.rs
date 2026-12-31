//! An ordinary chat on a machine paired by code ([`super::paired`]). A blank chat picks the machine
//! in the menu that says where it works, beside Local and Worktree. Its first message makes a
//! worktree there on a branch of its own, from the project's branch as `origin` has it, and the
//! agent runs in it from then on, whether Glint is open here or not.
//!
//! Nothing goes to another place by itself: a machine that cannot take the chat keeps it blank, and
//! the line under the field says why.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use glint_agent::remote_chat::{Record, There};
use glint_agent::{Attachment, EntryId, Level, Signal};
use glint_l10n::{Locale, tr};
use glint_platform::Platform;
use glint_platform::num::saturate;
use glint_project::git::remote_work::Work;
use glint_project::git::worktree::short_id;
use glint_settings::settings::{MachineKind, MachineSettings};
use gpui_kit::{App, AppContext as _, Context, Subscription, Task};

use super::paired::{
    self, CannotGo, Machines, MadeThere, Making, Origin, Refused, Standing, TakeThere, machines_of,
};
use super::places::Taken;
use super::worktree::{MenuRow, Note, Pending, Place, Waiting};
use super::{AgentEvent, AgentView};

/// How often a machine is asked how it is while a chat is about to go there.
const ASK_EVERY: Duration = Duration::from_secs(15);

/// What a chat knows about working on another machine.
#[derive(Default)]
pub(super) struct MachineChat {
    /// The machine this blank chat picked, by id, while its place is [`Place::Machine`].
    picked: Option<String>,
    /// Where a chat there would start.
    pub(super) origin: Origin,
    /// The note of a start that failed, until the next one.
    failed: Option<EntryId>,
    /// What is known of the machines changed: the chat shows it.
    _watched: Option<Subscription>,
    /// Asks the machine of a blank chat now and then.
    asking: Option<Task<()>>,
    /// Shows how far the start is.
    _progress: Option<Task<()>>,
    /// What the chat did there, as it was read last ([`super::machine_work`]).
    pub(super) work: Option<Work>,
    /// The work is being read.
    pub(super) reading: bool,
    /// Compares it with this computer's git again.
    pub(super) _read_here: Option<Task<()>>,
    /// It is to be read again, once the read before it ended or the machine answers.
    pub(super) read_again: bool,
    /// The chat is being read back from its record ([`super::machine_kept`]).
    pub(super) opening: bool,
    /// The chat's machine did not answer when the chat was synced last.
    pub(super) away: bool,
    /// Gives the chat's place there back after a while with nothing to do.
    pub(super) resting: Option<Task<()>>,
    /// What is attached and is not in the project there ([`super::machine_files`]).
    pub(super) missing: Vec<PathBuf>,
    /// Looks for it.
    pub(super) _looking: Option<Task<()>>,
    /// Resolve in Chat, until the machine has what the agent there merges.
    pub(super) _resolve: Option<Task<()>>,
}

/// The faint line under a blank chat's field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhereLine {
    /// What it says.
    pub text: String,
    /// It says why the message, or the chat, cannot go to the machine it is for.
    pub refused: bool,
    /// It offers this computer instead.
    pub goes_here: bool,
}

/// What a start there still waits for.
fn step_text(step: &Making, name: &str) -> String {
    match step {
        Making::Project => format!("Getting the project on {name}…"),
        Making::Worktree => format!("Creating the worktree on {name}…"),
        Making::Setup(command) => format!("Running {command} on {name}…"),
    }
}

impl AgentView {
    // ----- picking -----

    /// The machines of `glint.machines`.
    fn machines(&self) -> &[MachineSettings] {
        &self.worktree.options.machines
    }

    /// The machine this blank chat goes to with its first message: the one picked here, or else the
    /// one kept from the last chat. One that is no machine of Glint's any more is none.
    fn wanted_machine(&self) -> Option<&MachineSettings> {
        // A chat with no folder has no project to take there, and one carried over from another
        // chat goes on where that one worked.
        if self.root.is_none() || self.handoff.from.is_some() {
            return None;
        }
        let id = match self.worktree.picked {
            Some(Place::Machine) => self.machine.picked.as_deref()?,
            Some(_) => return None,
            None => self.worktree.options.machine.as_str(),
        };
        self.machines().iter().find(|machine| machine.id == id)
    }

    /// Whether this blank chat's first message goes to another machine.
    pub(super) fn goes_there(&self) -> bool {
        self.holds_nothing()
            && !self.has_worktree()
            && !self.is_main_chat()
            && self.session.remote().is_none()
            && self.wanted_machine().is_some()
    }

    /// Whether the chat works on another machine as an ordinary chat, not a task's.
    pub(super) fn works_there(&self) -> bool {
        self.session.there().is_some()
    }

    /// Whether the chat's agent runs, or is to run, on another machine: what this computer lacks
    /// for it is nothing to the chat.
    pub fn runs_elsewhere(&self) -> bool {
        self.session.remote().is_some()
            || self.works_there()
            || self.starts_there()
            || self.goes_there()
    }

    /// Whether the chat is blank and goes to another machine with its first message.
    pub fn is_to_go_elsewhere(&self) -> bool {
        self.goes_there()
    }

    /// The chat's worktree on another machine is being made.
    pub(super) fn starts_there(&self) -> bool {
        self.worktree
            .pending
            .as_ref()
            .is_some_and(|pending| pending.there.is_some())
    }

    /// Why the chat cannot go to `machine`, as far as Glint knows now.
    fn cannot_go(&self, machine: &MachineSettings, cx: &App) -> Option<CannotGo> {
        let agent = self.session.agent();
        if agent.speaks_acp() {
            return Some(CannotGo::Agent(agent.product()));
        }
        if machine.kind != MachineKind::Link {
            return Some(CannotGo::NoGlint);
        }
        let origin = match self.root {
            Some(_) => self.machine.origin.refuses(),
            None => Some(CannotGo::NoAddress),
        };
        if origin.is_some() {
            return origin;
        }
        let Some(watch) = paired::watch(cx) else {
            return Some(CannotGo::Refused(Refused::Away));
        };
        match watch.read(cx).standing(&machine.id)? {
            Standing::Refused(refused) => Some(CannotGo::Refused(refused.clone())),
            Standing::Answers { chats } => {
                full(Taken::on(&machine.id, None, cx).with(chats), machine)
            }
        }
    }

    /// The rows of the group Other machines, in the menu that says where the chat works. A started
    /// chat has one, of the machine it works on.
    pub fn machine_rows(&self, cx: &App) -> Vec<MenuRow> {
        let (locale, platform) = (glint_ui::locale(cx), glint_theme::platform(cx));
        if let Some(there) = self.session.there() {
            return vec![MenuRow {
                label: self.machine_name().unwrap_or_default().to_owned(),
                description: tr!(
                    locale,
                    "Works on {branch} in {folder}.",
                    branch = there.branch,
                    folder = there.worktree
                ),
                ticked: true,
                dimmed: None,
                destructive: false,
            }];
        }
        if !self.holds_nothing() || self.has_worktree() || self.session.remote().is_some() {
            return Vec::new();
        }
        let wanted = match self.place() {
            Place::Machine => self.wanted_machine().map(|machine| machine.id.as_str()),
            _ => None,
        };
        let row = |machine: &MachineSettings| {
            let name = machine.shown_name();
            let why = self.cannot_go(machine, cx);
            let dimmed = why.map(|why| why.row(name, locale, platform));
            MenuRow {
                label: name.to_owned(),
                description: dimmed
                    .clone()
                    .unwrap_or_else(|| goes_on(locale, platform).to_owned()),
                ticked: wanted == Some(machine.id.as_str()),
                dimmed,
                destructive: false,
            }
        };
        self.machines().iter().map(row).collect()
    }

    /// The person picked the machine `id`: the chat starts there, and the choice is kept for the
    /// next chat (`glint.agent.machine`, written by the host).
    pub fn pick_machine(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.holds_nothing() || self.has_worktree() {
            return;
        }
        let Some(machine) = self.machines().iter().find(|machine| machine.id == id) else {
            return;
        };
        if self.cannot_go(machine, cx).is_some() {
            return;
        }
        self.worktree.picked = Some(Place::Machine);
        self.machine.picked = Some(id.to_owned());
        id.clone_into(&mut self.worktree.options.machine);
        self.unpick_runs();
        self.watch_machines(cx);
        self.look_for_attached(cx);
        cx.emit(AgentEvent::MachinePicked { id: id.to_owned() });
        cx.notify();
    }

    /// "Agent: New Chat on Another Machine" names none: this blank chat goes to the one kept from
    /// the last chat, or else to the first that can take it. The kept choice stays as it is.
    pub(super) fn pick_some_machine(&mut self, cx: &App) {
        self.worktree.picked = None;
        if self.wanted_machine().is_some() {
            return;
        }
        let machines = self.machines();
        let takes = |machine: &&MachineSettings| self.cannot_go(machine, cx).is_none();
        let one = machines.iter().find(takes).or(machines.first());
        if let Some(id) = one.map(|machine| machine.id.clone()) {
            self.worktree.picked = Some(Place::Machine);
            self.machine.picked = Some(id);
        }
    }

    /// Use This Mac, under the field of a chat whose machine cannot take it: this chat starts here,
    /// in the project or in a worktree as the last chat here did. The next one goes to the
    /// machine again: only picking another place ends that.
    pub fn use_this_computer(&mut self, cx: &mut Context<Self>) {
        if !self.goes_there() {
            return;
        }
        self.worktree.picked = Some(self.worktree.kept);
        self.look_for_attached(cx);
        cx.notify();
    }

    /// Asks the machines how they are.
    pub(super) fn ask_machines(&mut self, cx: &mut Context<Self>) {
        let Some(watch) = paired::watch(cx) else {
            return;
        };
        if self.machine._watched.is_none() {
            self.machine._watched = Some(cx.observe(&watch, |_, _, cx| cx.notify()));
        }
        let machines = self.machines().to_vec();
        watch.update(cx, |watch, cx| watch.ask(&machines, cx));
    }

    /// While this blank chat is to go to a machine, asks that one now and then: the line under the
    /// field says when it cannot take the chat, and when it can again.
    pub(super) fn watch_machines(&mut self, cx: &mut Context<Self>) {
        if !self.goes_there() {
            self.machine.asking = None;
            return;
        }
        self.ask_machines(cx);
        if self.machine.asking.is_some() {
            return;
        }
        self.machine.asking = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(ASK_EVERY).await;
                let goes_on = this.update(cx, |this, cx| {
                    if !this.goes_there() {
                        this.machine.asking = None;
                        return false;
                    }
                    // Nobody looks at a line in a window behind other programs'.
                    if cx.active_window().is_some() {
                        this.ask_machines(cx);
                    }
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    /// Under the field of a blank chat that goes to a machine: where it starts and what stays here,
    /// or why it cannot go.
    pub(super) fn machine_line(&self, cx: &App) -> Option<WhereLine> {
        if !self.goes_there() {
            return None;
        }
        let (locale, platform) = (glint_ui::locale(cx), glint_theme::platform(cx));
        let machine = self.wanted_machine()?;
        if let Some(why) = self.cannot_go(machine, cx) {
            return Some(WhereLine {
                text: why.line(machine.shown_name(), locale, platform),
                refused: true,
                goes_here: true,
            });
        }
        let text = self.machine.origin.text(locale, platform)?;
        Some(WhereLine {
            text,
            refused: false,
            goes_here: false,
        })
    }

    /// Whether the machine the chat works on, or is to go to, cannot be used now: its name under
    /// the field is amber.
    pub(super) fn machine_refuses(&self, cx: &App) -> bool {
        self.session.machine_away().is_some()
            || (self.goes_there()
                && self
                    .wanted_machine()
                    .is_some_and(|machine| self.cannot_go(machine, cx).is_some()))
    }

    /// The id of the machine the chat goes to, before it is there.
    pub(super) fn wanted_id(&self) -> Option<&str> {
        self.wanted_machine().map(|machine| machine.id.as_str())
    }

    /// The name of the machine the chat goes to, before it is there.
    pub(super) fn wanted_name(&self) -> Option<&str> {
        let starts = self.worktree.pending.as_ref();
        starts
            .and_then(|pending| pending.there.as_deref())
            .or_else(|| self.wanted_machine().map(MachineSettings::shown_name))
    }

    // ----- starting -----

    /// Whether the field keeps its message: it is for a machine that cannot take this chat, whatever
    /// that machine says. The line under the field says why.
    pub(super) fn kept_from_machine(&self, cx: &App) -> bool {
        self.goes_there()
            && self
                .wanted_machine()
                .and_then(|machine| self.cannot_go(machine, cx))
                .is_some_and(|why| why.stays())
    }

    /// Sends the first message of a chat on another machine: its worktree is made there, and the
    /// agent starts in it. The message waits in the chat meanwhile, as do those sent after it.
    pub(super) fn start_there(
        &mut self,
        text: &str,
        attachments: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) {
        let Some(machine) = self.wanted_machine().cloned() else {
            return;
        };
        if self.kept_from_machine(cx) {
            self.attachments.extend(attachments);
            self.back_to_field(text, cx);
            cx.notify();
            return;
        }
        if let Some(failed) = self.machine.failed.take() {
            self.session.remove_entry(failed);
            self.worktree.notes.remove(&failed);
        }
        // The next chat may be sent elsewhere meanwhile: this one is bound to go here.
        self.worktree.picked = Some(Place::Machine);
        self.machine.picked = Some(machine.id.clone());
        let name = machine.shown_name().to_owned();
        let shown = self.session.show_message(text, &attachments);
        let note = self
            .session
            .push_note(Level::Info, format!("Connecting to {name}…"));
        self.worktree.notes.insert(note, Note::Creating);
        self.worktree.pending = Some(Pending {
            messages: vec![Waiting {
                text: text.to_owned(),
                attachments,
                shown,
            }],
            note,
            there: Some(name),
        });
        let take = TakeThere {
            folder: self.project_root(),
            message: text.to_owned(),
            from: String::new(),
            branch_prefix: self.worktree.options.settings.branch_prefix.clone(),
            git: self.worktree.options.git.clone(),
            setup: self.worktree.options.setup.clone(),
            // What the thread says is in English.
            locale: Locale::En,
            machine,
        };
        self.make_there(take, note, cx);
        self.sync(cx);
        cx.notify();
    }

    /// Makes the worktree there, and says in the note how far that is.
    fn make_there(&mut self, take: TakeThere, note: EntryId, cx: &mut Context<Self>) {
        let app = machines_of(cx);
        let machine = take.machine.clone();
        let taken = Taken::on(&machine.id, None, cx);
        let step: Arc<Mutex<Option<Making>>> = Arc::default();
        let changed = Signal::new();
        let made = cx.background_spawn({
            let (app, step, changed) = (app.clone(), step.clone(), changed.clone());
            async move {
                let app = app.ok_or(CannotGo::Refused(Refused::Away))?;
                make(&*app, take, &taken, &|making| {
                    *step.lock().unwrap_or_else(PoisonError::into_inner) = Some(making);
                    changed.notify();
                })
            }
        });
        let name = machine.shown_name().to_owned();
        self.machine._progress = Some(cx.spawn(async move |this, cx| {
            loop {
                changed.wait().await;
                let step = step.lock().unwrap_or_else(PoisonError::into_inner).take();
                let Some(step) = step else {
                    continue;
                };
                let shown = this.update(cx, |this, cx| {
                    let text = step_text(&step, &name);
                    this.session.set_note(note, Level::Info, text);
                    this.sync(cx);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        }));
        // Not the chat's own task: a worktree made for a chat that is gone meanwhile is removed.
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let there = made.as_ref().ok().map(|(made, _)| made.there.clone());
            let taken = this.update(cx, |this, cx| this.made_there(made, &machine, note, cx));
            if !taken.unwrap_or(false)
                && let (Some(there), Some(app)) = (there, app)
            {
                cx.background_spawn(async move { app.drop_worktree(&machine, &there) })
                    .await;
            }
        })
        .detach();
    }

    /// The worktree there is made, or was not. `false`: nothing waits for it any more.
    fn made_there(
        &mut self,
        made: Result<(MadeThere, PathBuf), CannotGo>,
        machine: &MachineSettings,
        note: EntryId,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self
            .worktree
            .pending
            .take_if(|pending| pending.note == note)
        else {
            return false;
        };
        self.machine._progress = None;
        if let Some(watch) = paired::watch(cx) {
            // One more runs there, or it is not as it said.
            watch.update(cx, |watch, _| watch.changed(&machine.id));
        }
        let name = machine.shown_name();
        let taken = match made {
            Ok((made, records)) => {
                self.session
                    .work_there(made.remote, made.there.clone(), Record::new(&records));
                self.session
                    .set_note(note, Level::Info, created_text(&made.there));
                self.worktree.notes.insert(note, Note::CreatedThere);
                if made.setup_left_out {
                    self.session.push_note(
                        Level::Info,
                        format!("The worktree's setup did not run on {name}: this project is not trusted."),
                    );
                }
                self.send_after_worktree(pending.messages, cx);
                cx.emit(AgentEvent::TitleChanged);
                true
            }
            Err(why) => {
                // The chat stays blank with the machine picked: it must not go anywhere else by
                // itself.
                self.waiting_to_field(pending.messages, cx);
                let text = match &why {
                    CannotGo::Refused(Refused::Step(why)) => {
                        format!("Could not start on {name}: {why}")
                    }
                    why => why.line(name, Locale::En, glint_theme::platform(cx)),
                };
                self.session.set_note(note, Level::Error, text);
                self.worktree.notes.insert(note, Note::Failed);
                self.machine.failed = Some(note);
                self.read_start_point(cx);
                self.watch_machines(cx);
                false
            }
        };
        self.sync(cx);
        cx.notify();
        taken
    }

    /// Stop, while the worktree there is made: nothing goes there. The messages are back in the
    /// field, and the chat picks its place again. `false`: none is made.
    pub(super) fn stop_start_there(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(pending) = self
            .worktree
            .pending
            .take_if(|pending| pending.there.is_some())
        else {
            return false;
        };
        self.machine._progress = None;
        self.session.remove_entry(pending.note);
        self.worktree.notes.remove(&pending.note);
        self.waiting_to_field(pending.messages, cx);
        self.sync(cx);
        cx.notify();
        true
    }

    /// Whether the note `entry` is of a start that failed and can be tried again: its message is in
    /// the field.
    pub(super) fn can_retry_start(&self, entry: EntryId) -> bool {
        self.machine.failed == Some(entry)
            && self.goes_there()
            && !(self.draft.trim().is_empty() && self.attachments.is_empty())
    }
}

/// The reason, when as many agents run on `machine` as may.
fn full(running: usize, machine: &MachineSettings) -> Option<CannotGo> {
    let limit = saturate(machine.max_agents.max(1));
    (running >= limit).then_some(CannotGo::Full { running, limit })
}

/// Makes the worktree there, unless the machine is full, and says where the chat's record goes.
/// Blocking.
fn make(
    app: &dyn Machines,
    take: TakeThere,
    taken: &Taken,
    say: &dyn Fn(Making),
) -> Result<(MadeThere, PathBuf), CannotGo> {
    // The project may have changed since the line under the field was read.
    let from = match Origin::read(&take.folder, &take.git) {
        Origin::Ready { branch, .. } => branch,
        other => return Err(other.refuses().unwrap_or(CannotGo::NoBranch)),
    };
    let no_folder = || Refused::Step("Glint has no folder for its data.".into());
    let records = app
        .records()
        .ok_or_else(no_folder)
        .map_err(CannotGo::Refused)?;
    let chats = (app.chats_there(&take.machine)).map_err(CannotGo::Refused)?;
    if let Some(full) = full(taken.with(&chats), &take.machine) {
        return Err(full);
    }
    let take = TakeThere { from, ..take };
    let made = app.take(&take, say).map_err(CannotGo::Refused)?;
    Ok((made, records))
}

/// "Created glint/fix-the-caret-blink on Home PC from main at 4496b66".
fn created_text(there: &There) -> String {
    let There {
        branch,
        name,
        base,
        start,
        ..
    } = there;
    let start = short_id(start);
    format!("Created {branch} on {name} from {base} at {start}")
}

/// What a machine's row says of it.
fn goes_on(locale: Locale, platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => tr!(
            locale,
            "On its own branch, there. Works while this Mac sleeps."
        ),
        Platform::Windows => tr!(
            locale,
            "On its own branch, there. Works while this PC sleeps."
        ),
        Platform::Linux => tr!(
            locale,
            "On its own branch, there. Works while this computer sleeps."
        ),
    }
}

/// The button that starts the chat here instead.
pub(super) fn use_here(locale: Locale, platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => tr!(locale, "Use This Mac"),
        Platform::Windows => tr!(locale, "Use This PC"),
        Platform::Linux => tr!(locale, "Use This Computer"),
    }
}
