//! New Task: a dialog over the window, built from the kit `Dialog`'s parts, that makes a task from
//! the owner's own words.
//!
//! It has three steps ([`Step`]):
//! - **Text**: one field, "Describe the problem — paste links, drop files". Enter sends it.
//!   Files dropped on the dialog and pictures or files pasted into a field show as chips
//!   under it (the chat's, [`glint_tools::attach`]); the agent gets their names, Create copies them
//!   next to `task.md` and links them.
//! - **Assembling**: the plan role's agent turns the text into the task
//!   ([`super::assemble`]); the text stays editable, Esc stops it.
//! - **Form**: the fields filled in (title, description with its `Context:` list, stage, the three
//!   roles, Autostart), and a field "Add or change by text" that asks the agent again. Create
//!   writes the task; nothing is written before.
//!
//! A link to an issue of the connected YouTrack server in the text is read first (`ReadIssue`):
//! alone, it fills the form with no agent; inside a text, the agent gets the issue's title and
//! description with it.
//!
//! The dialog only gathers the fields and says what the person asked for
//! ([`NewTaskEvent`]); the host runs the agent (`Assemble`, answered with
//! [`NewTaskDialog::assembled`]) and writes the folder off the main thread
//! (`disk::make_task_with`), then closes the dialog or hands it the error to show.

use glint_agent::Attachment;
use glint_agent::one_shot::Outcome;
use glint_kit::Icon;
use glint_kit::attachment::AttachmentGroup;
use glint_kit::button::Button;
use glint_kit::input::Input;
use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_kit::switch::Switch;
use glint_kit::textarea::Textarea;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{Locale, tr};
use glint_tasks::roles::{Role, RoleDefaults};
use glint_tasks::{Config, Stage};
use glint_ui::{DialogCard, IconName};
use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};

use super::assemble::{self, Fallback, Field, Form, IssueText, START_STAGES};
use super::disk::{NewTask, new_task_path};
use super::picks::{MachinePick, agent_select, machine_select};
use super::places::{Auto, Says};
use super::{RolesConfig, places, role_index, stage_name};

/// Key context of the dialog.
pub const KEY_CONTEXT: &str = "NewTask";

/// The dialog's width.
pub const WIDTH: f32 = 600.;

gpui_kit::actions!(
    glint_new_task,
    [
        /// Create the task (⌘↵, Ctrl+Enter on Windows and Linux).
        Create,
        /// Close the dialog, or stop the agent that assembles the task (Esc).
        Cancel,
    ]
);

/// The dialog's keys: ⌘↵ on macOS and Ctrl+Enter elsewhere create, Esc cancels.
pub fn key_bindings(platform: glint_theme::Platform) -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new(create_key(platform), Create, ctx),
        KeyBinding::new("escape", Cancel, ctx),
    ]
}

/// The key that creates the task on `platform`.
pub fn create_key(platform: glint_theme::Platform) -> &'static str {
    if platform.is_mac() {
        "cmd-enter"
    } else {
        "ctrl-enter"
    }
}

/// What the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewTaskEvent {
    /// Ask the plan role's agent this prompt, once; answer with
    /// [`NewTaskDialog::assembled`].
    Assemble(String),
    /// Read this issue from YouTrack; answer with [`NewTaskDialog::issue_read`].
    ReadIssue(String),
    /// Pick issues in YouTrack instead.
    TakeFromYouTrack,
    /// Stop the agent that assembles the task.
    StopAssembling,
    /// Make the task with these fields.
    Create(NewTask),
    /// Close the dialog without making anything.
    Cancel,
}

/// Where the dialog is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The owner writes the problem.
    Text,
    /// The agent assembles the task.
    Assembling,
    /// The fields, filled in, wait for Create.
    Form,
}

/// What the dialog opens with.
#[derive(Clone, Debug)]
pub struct NewTaskOptions {
    /// The stage chosen: the column's, else the last one used, else Inbox.
    pub stage: Stage,
    /// The stage came from a column's "+": the agent's answer does not change it unless
    /// the text names a stage.
    pub stage_chosen: bool,
    /// The project's agents, (id, name), the default one first.
    pub agents: Vec<(String, String)>,
    /// The project's agent for each role, which a picker left alone keeps.
    pub roles: RoleDefaults,
    /// `glint.work.autostart`.
    pub autostart: bool,
    /// The task folder and numbering, for the path the task will get.
    pub config: Config,
    /// The product name of the agent that assembles the task (the plan role's).
    pub assembler: String,
    /// Where a task can run: `auto`, `local`, each machine's id. Empty with no other machine set
    /// up: the form has no Where.
    pub machines: Vec<MachinePick>,
    /// What each machine of `glint.work.runOn` says to Auto now, in its order, by its value in
    /// `machines`: Auto names the one it would take.
    pub auto: Vec<(String, Says)>,
    /// The project's agents and reviewer: an agent that starts only here keeps the task here.
    pub roles_config: RolesConfig,
}

/// What is being assembled now.
#[derive(Clone, Debug)]
struct Pending {
    /// The text the form is made from when the agent fails.
    text: String,
    /// A change by text: the line, and the form it changes.
    change: Option<(String, Form)>,
}

/// The New Task dialog. See the [module docs](self).
pub struct NewTaskDialog {
    focus_handle: FocusHandle,
    step: Step,
    /// The text step's field.
    text: Entity<TextareaState>,
    title: Entity<InputState>,
    description: Entity<TextareaState>,
    /// "Add or change by text".
    change: Entity<InputState>,
    stage: Stage,
    agents: Vec<(String, String)>,
    /// Each role's agent, by id; `None`: the project's choice (no key is written).
    roles: [Option<String>; 3],
    defaults: RoleDefaults,
    autostart: bool,
    config: Config,
    assembler: String,
    /// What is being assembled.
    pending: Option<Pending>,
    /// The fields the owner changed by hand since they were filled.
    edited: Vec<Field>,
    /// The values are being set by the dialog: no field counts as edited by hand.
    filling: bool,
    /// Why the form was filled from the text, in one red line.
    note: Option<String>,
    /// The YouTrack server whose links are read; `None` when not connected.
    youtrack: Option<glint_youtrack::Address>,
    /// The issue being read, and whether its link is the whole text.
    reading: Option<(String, bool)>,
    /// The issue the text links to, once read.
    issue: Option<IssueText>,
    /// What to say of the issue in the form's note.
    issue_note: Option<String>,
    /// The number the task will get, once read.
    next: Option<u32>,
    /// Why the last Create failed.
    error: Option<String>,
    /// A Create is being written.
    busy: bool,
    /// Files and pictures dropped or pasted: chips under the field, saved with the task.
    attachments: Vec<Attachment>,
    /// Where a task can run.
    machines: Vec<MachinePick>,
    /// What each machine Auto may take says to it.
    auto: Vec<(String, Says)>,
    roles_config: RolesConfig,
    /// Where this one runs: `local` or a machine's id; `None`: Auto.
    machine: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// Why an issue linked in New Task could not be read, as the form says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueNotRead(pub String);

impl EventEmitter<NewTaskEvent> for NewTaskDialog {}

impl Focusable for NewTaskDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl NewTaskDialog {
    /// A dialog at its text step; [`focus_first`](Self::focus_first) gives its field the
    /// keyboard.
    pub fn new(options: NewTaskOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let locale = glint_ui::locale(cx);
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr!(
                    locale,
                    "Describe the problem — paste links, drop files"
                ))
                .auto_grow(4, 12)
                .submit_on_enter(true)
        });
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(tr!(locale, "Title")));
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr!(locale, "Description (Markdown)"))
                .auto_grow(6, 12)
        });
        let change = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!(locale, "Add or change by text"))
        });
        // ⌘↵ in a field is the field's own submit (it emits a secondary Enter): it creates.
        let on_field =
            |this: &mut Self, field: Field, event: &InputEvent, cx: &mut Context<Self>| match event
            {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.create(cx),
                InputEvent::Change => {
                    this.error = None;
                    if !this.filling && !this.edited.contains(&field) {
                        this.edited.push(field);
                    }
                    cx.notify();
                }
                _ => {}
            };
        let subscriptions = vec![
            cx.subscribe(&title, move |this, _, event: &InputEvent, cx| {
                on_field(this, Field::Title, event, cx)
            }),
            cx.subscribe(&description, move |this, _, event: &InputEvent, cx| {
                on_field(this, Field::Description, event, cx)
            }),
            cx.subscribe(&text, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.send_text(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe(&change, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.create(cx),
                InputEvent::PressEnter { .. } => this.send_change(cx),
                _ => {}
            }),
        ];
        Self {
            focus_handle: cx.focus_handle(),
            step: Step::Text,
            text,
            title,
            description,
            change,
            stage: options.stage,
            agents: options.agents,
            roles: [None, None, None],
            defaults: options.roles,
            autostart: options.autostart,
            config: options.config,
            assembler: options.assembler,
            pending: None,
            edited: if options.stage_chosen {
                vec![Field::Stage]
            } else {
                Vec::new()
            },
            filling: false,
            note: None,
            youtrack: None,
            reading: None,
            issue: None,
            issue_note: None,
            next: None,
            error: None,
            busy: false,
            attachments: Vec::new(),
            machines: options.machines,
            auto: options.auto,
            roles_config: options.roles_config,
            machine: None,
            _subscriptions: subscriptions,
        }
    }

    /// Where the dialog is.
    pub fn step(&self) -> Step {
        self.step
    }

    /// Gives the keyboard to the field of the step it is at: the text, or the title.
    pub fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Text | Step::Assembling => {
                self.text.update(cx, |text, cx| text.focus(window, cx));
            }
            Step::Form => self.focus_title(window, cx),
        }
    }

    /// Gives the title field the keyboard.
    pub fn focus_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.title.update(cx, |title, cx| title.focus(window, cx));
    }

    /// Types `text` into the text step's field (tests).
    pub fn set_problem(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.text
            .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        cx.notify();
    }

    /// Attaches files and pictures (dropped on the dialog, or pasted), each once: they show
    /// as chips under the field, the agent that assembles the task gets their names, and
    /// Create saves them next to `task.md`.
    pub fn attach_paths(
        &mut self,
        paths: impl IntoIterator<Item = std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            if !self.attachments.iter().any(|a| a.path == path) {
                self.attachments.push(Attachment::from_path(&path));
            }
        }
        cx.notify();
    }

    /// Attaches what a paste holds when that is files or a picture; text is left to the
    /// field. Returns whether it took anything.
    pub fn attach_clipboard(
        &mut self,
        item: &gpui_kit::ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        let paths = glint_tools::attach::clipboard_paths(item);
        if paths.is_empty() {
            return false;
        }
        self.attach_paths(paths, cx);
        true
    }

    /// Takes an attachment off (its chip's ×).
    pub fn remove_attachment(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.attachments.retain(|a| a.path != path);
        cx.notify();
    }

    /// What goes with the task.
    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    /// What the text step's field holds.
    pub fn problem(&self, cx: &App) -> String {
        self.text.read(cx).value().to_string()
    }

    /// Types `title` and `description` into the form, which it opens (tests, and Make Task
    /// from a selection later).
    pub fn set_text(
        &mut self,
        title: &str,
        description: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step = Step::Form;
        self.pending = None;
        self.title.update(cx, |input, cx| {
            input.set_value(title.to_owned(), window, cx)
        });
        self.description.update(cx, |input, cx| {
            input.set_value(description.to_owned(), window, cx)
        });
        self.focus_title(window, cx);
        cx.notify();
    }

    /// Sends the text step's text to the agent (Enter). Empty text sends nothing.
    pub fn send_text(&mut self, cx: &mut Context<Self>) {
        if self.step == Step::Form {
            return;
        }
        let text = self.problem(cx).trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.forget_issue();
        let link = self
            .youtrack
            .as_ref()
            .and_then(|server| server.issues_in(&text).into_iter().next());
        if let Some((link, id)) = link {
            self.step = Step::Assembling;
            self.note = None;
            self.reading = Some((id.clone(), text == link));
            self.pending = Some(Pending { text, change: None });
            cx.emit(NewTaskEvent::ReadIssue(id));
            cx.notify();
            return;
        }
        self.assemble_text(&text, cx);
    }

    /// The YouTrack server whose issue links are read before the task is assembled.
    pub fn set_youtrack(&mut self, server: Option<glint_youtrack::Address>) {
        self.youtrack = server;
    }

    /// The issue the task is made from, once read.
    pub fn issue(&self) -> Option<&IssueText> {
        self.issue.as_ref()
    }

    fn forget_issue(&mut self) {
        self.reading = None;
        self.issue = None;
        self.issue_note = None;
    }

    /// The answer to [`NewTaskEvent::ReadIssue`]: the issue with what the person should know of
    /// it, or why it could not be read. A text that is only the link fills the form at once;
    /// otherwise the agent gets the issue with the text. Without the issue the agent gets the
    /// text alone, and the form says why.
    pub fn issue_read(
        &mut self,
        read: Result<(IssueText, Option<String>), IssueNotRead>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some((_, alone)), Step::Assembling) = (self.reading.take(), self.step) else {
            return;
        };
        let Some(text) = self.pending.as_ref().map(|pending| pending.text.clone()) else {
            return;
        };
        match read {
            Ok((issue, note)) if alone => {
                self.pending = None;
                let form = issue.form(self.stage);
                self.issue = Some(issue);
                self.note = note;
                self.fill(form, window, cx);
                self.step = Step::Form;
                self.focus_title(window, cx);
                cx.notify();
            }
            Ok((issue, note)) => {
                let asked = issue.under(&text);
                self.issue = Some(issue);
                self.issue_note = note;
                self.assemble_text(&asked, cx);
                // When the agent fails, the form is made from the owner's own words.
                if let Some(pending) = &mut self.pending {
                    pending.text = text;
                }
            }
            Err(IssueNotRead(why)) => {
                self.issue_note = Some(why);
                self.assemble_text(&text, cx);
            }
        }
    }

    /// Asks the agent to assemble the task from `text` (the text step's, or a chat's for
    /// Make Task from Chat).
    pub fn assemble_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.step = Step::Assembling;
        self.note = None;
        self.pending = Some(Pending {
            text: text.to_owned(),
            change: None,
        });
        let files: Vec<String> = self.attachments.iter().map(Attachment::name).collect();
        let machines: Vec<(String, String)> = self
            .machines
            .iter()
            .filter(|pick| pick.value != "auto" && !pick.cannot)
            .map(|pick| (pick.value.clone(), pick.name.clone()))
            .collect();
        cx.emit(NewTaskEvent::Assemble(assemble::prompt_for(
            text, &files, &machines,
        )));
        cx.notify();
    }

    /// Fills the form from the text step's text without an agent ("Fill In Myself").
    pub fn fill_in_myself(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step == Step::Assembling {
            cx.emit(NewTaskEvent::StopAssembling);
        }
        self.forget_issue();
        let text = self.problem(cx);
        self.pending = None;
        let form = assemble::from_text(&text);
        self.fill(form, window, cx);
        self.step = Step::Form;
        self.focus_title(window, cx);
        cx.notify();
    }

    /// The form as its fields stand now.
    pub fn form(&self, cx: &App) -> Form {
        let (description, context) = assemble::split_context(&self.description.read(cx).value());
        Form {
            title: self.title.read(cx).value().trim().to_owned(),
            description,
            context,
            stage: self.stage,
            machine: self.machine.clone(),
        }
    }

    /// Asks the agent to change the form as the "Add or change by text" line says.
    pub fn send_change(&mut self, cx: &mut Context<Self>) {
        if self.step != Step::Form {
            return;
        }
        let line = self.change.read(cx).value().trim().to_owned();
        if line.is_empty() {
            return;
        }
        let form = self.form(cx);
        let text = self.description.read(cx).value().to_string();
        self.step = Step::Assembling;
        self.note = None;
        cx.emit(NewTaskEvent::Assemble(assemble::change_prompt(
            &form, &line,
        )));
        self.pending = Some(Pending {
            text,
            change: Some((line, form)),
        });
        cx.notify();
    }

    /// The agent's answer: the form is filled from it, or from the text with one red line
    /// that says why. An answer that comes after Esc is dropped.
    pub fn assembled(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.step != Step::Assembling {
            return;
        }
        let locale = glint_ui::locale(cx);
        match pending.change {
            None => {
                let (mut form, fallback) = assemble::read_answer(&outcome, &pending.text);
                if self.edited.contains(&Field::Stage)
                    && !assemble::names(&pending.text, Field::Stage)
                {
                    form.stage = self.stage;
                }
                if let Some(issue) = &self.issue {
                    if fallback.is_some() {
                        form.title.clone_from(&issue.title);
                        if !issue.description.trim().is_empty() {
                            form.description =
                                format!("{}\n\n{}", form.description, issue.description.trim())
                                    .trim()
                                    .to_owned();
                        }
                    }
                    issue.add_context(&mut form);
                }
                let notes: Vec<String> = self
                    .issue_note
                    .take()
                    .into_iter()
                    .chain(fallback.map(|why| match &self.issue {
                        Some(_) => why.text_of_issue(&self.assembler, locale),
                        None => why.text(&self.assembler, locale),
                    }))
                    .collect();
                self.note = (!notes.is_empty()).then(|| notes.join(" "));
                self.fill(form, window, cx);
            }
            Some((line, current)) => {
                let (new, fallback) = assemble::read_answer(&outcome, &pending.text);
                match fallback {
                    // The form stays as it was: the change could not be made.
                    Some(why @ (Fallback::Failed(_) | Fallback::NotJson)) => {
                        self.note = Some(why.unchanged(&self.assembler, locale));
                    }
                    fallback => {
                        let mut new = new;
                        if fallback == Some(Fallback::LinkTitle) {
                            new.title = current.title.clone();
                        }
                        let edited = self.edited.clone();
                        let mut form = assemble::refill(&current, &edited, new, &line);
                        // The agent may drop what it did not write.
                        if let Some(issue) = &self.issue {
                            issue.add_context(&mut form);
                        }
                        // What the line changed is the agent's now, not a hand edit.
                        self.edited.retain(|field| !assemble::names(&line, *field));
                        self.note = None;
                        self.fill(form, window, cx);
                        self.change
                            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
                    }
                }
            }
        }
        self.step = Step::Form;
        self.focus_title(window, cx);
        cx.notify();
    }

    /// Esc while the agent assembles: it stops, and the dialog goes back to where it was.
    pub fn stop_assembling(&mut self, cx: &mut Context<Self>) {
        if self.step != Step::Assembling {
            return;
        }
        let was_change = self
            .pending
            .take()
            .is_some_and(|pending| pending.change.is_some());
        self.step = if was_change {
            Step::Form
        } else {
            self.forget_issue();
            Step::Text
        };
        cx.emit(NewTaskEvent::StopAssembling);
        cx.notify();
    }

    fn fill(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.filling = true;
        let description = form.description_with_context();
        self.title.update(cx, |input, cx| {
            input.set_value(form.title.clone(), window, cx)
        });
        self.description
            .update(cx, |input, cx| input.set_value(description, window, cx));
        self.stage = form.stage;
        // The agent's machine, by id or by name; one not set up here is left out.
        if let Some(named) = form.machine.as_deref() {
            let named = named.trim();
            let found = self.machines.iter().find(|pick| {
                !pick.cannot
                    && (pick.value.eq_ignore_ascii_case(named)
                        || pick.name.eq_ignore_ascii_case(named))
            });
            if let Some(pick) = found {
                self.machine = (pick.value != "auto").then(|| pick.value.clone());
            }
        }
        self.filling = false;
    }

    /// Where the task runs: `local` or a machine's id; `None`: Auto.
    pub fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }

    /// Chooses where the task runs; `auto` or `None` is Auto.
    pub fn set_machine(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        self.machine = machine.filter(|value| value != "auto");
        cx.notify();
    }

    /// The red line under the form: why it was filled from the text.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The number the task will get, read by the host.
    pub fn set_next(&mut self, next: u32, cx: &mut Context<Self>) {
        self.next = Some(next);
        cx.notify();
    }

    /// A Create that failed: the dialog stays, with why under the fields.
    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        self.busy = false;
        cx.notify();
    }

    /// Why the last Create failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The stage chosen.
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// Chooses the stage (a hand edit).
    pub fn set_stage(&mut self, stage: Stage, cx: &mut Context<Self>) {
        self.stage = stage;
        if !self.edited.contains(&Field::Stage) {
            self.edited.push(Field::Stage);
        }
        cx.notify();
    }

    /// The agent `role` gets, by id: the one picked, else the project's.
    pub fn role_agent(&self, role: Role) -> String {
        self.roles[role_index(role)]
            .clone()
            .unwrap_or_else(|| self.defaults.of(role).to_owned())
    }

    /// Picks `role`'s agent; `None` is the project's choice, which writes no key.
    pub fn set_role(&mut self, role: Role, agent: Option<String>, cx: &mut Context<Self>) {
        self.roles[role_index(role)] = agent;
        cx.notify();
    }

    /// Whether Autostart is on.
    pub fn autostart(&self) -> bool {
        self.autostart
    }

    /// Turns Autostart on or off.
    pub fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        self.autostart = on;
        cx.notify();
    }

    /// The path the task will get, from the project: `tasks/067-the-board/task.md`.
    pub fn path(&self, cx: &App) -> String {
        new_task_path(&self.config, self.next, &self.title.read(cx).value())
    }

    /// Whether Create can be pressed: the form is shown, a title is typed and no Create is
    /// being written.
    pub fn can_create(&self, cx: &App) -> bool {
        self.step == Step::Form && !self.busy && !self.title.read(cx).value().trim().is_empty()
    }

    /// The fields as they stand.
    pub fn fields(&self, cx: &App) -> NewTask {
        let [planner, builder, reviewer] = self.roles.clone();
        NewTask {
            title: self.title.read(cx).value().trim().to_owned(),
            description: self.description.read(cx).value().to_string(),
            stage: self.stage,
            planner,
            builder,
            reviewer,
            autostart: self.autostart,
            attachments: self.attachments.iter().map(|a| a.path.clone()).collect(),
            machine: self.machine.clone(),
        }
    }

    /// Asks the host to make the task, when a title is typed.
    pub fn create(&mut self, cx: &mut Context<Self>) {
        if !self.can_create(cx) {
            return;
        }
        self.busy = true;
        self.error = None;
        let fields = self.fields(cx);
        cx.emit(NewTaskEvent::Create(fields));
        cx.notify();
    }

    /// Esc: stops the agent while it assembles, else closes the dialog.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.step == Step::Assembling {
            self.stop_assembling(cx);
            return;
        }
        cx.emit(NewTaskEvent::Cancel);
    }

    /// What the Autostart switch says, by the stage chosen.
    pub fn autostart_label(&self, locale: glint_l10n::Locale) -> &'static str {
        if self.stage == Stage::Inbox {
            tr!(
                locale,
                "The agent starts by itself once the task leaves the inbox"
            )
        } else {
            tr!(
                locale,
                "The agent starts by itself once you approve the plan"
            )
        }
    }

    fn agent_name(&self, id: &str) -> String {
        self.agents
            .iter()
            .find(|(a, _)| a == id)
            .map_or_else(|| id.to_owned(), |(_, name)| name.clone())
    }
}

/// A role's icon: flask, hammer, shield.
pub fn role_icon(role: Role) -> IconName {
    match role {
        Role::Plan => IconName::FlaskConical,
        Role::Build => IconName::Hammer,
        Role::Review => IconName::ShieldCheck,
    }
}

/// A role's name in `locale`.
pub fn role_name(role: Role, locale: glint_l10n::Locale) -> &'static str {
    match role {
        Role::Plan => tr!(locale, "Plan", in "role"),
        Role::Build => tr!(locale, "Build", in "role"),
        Role::Review => tr!(locale, "Review", in "role"),
    }
}

impl NewTaskDialog {
    fn render_text_step(&self, card: DialogCard, cx: &mut Context<Self>) -> DialogCard {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let assembling = self.step == Step::Assembling;
        let has_text = !self.problem(cx).trim().is_empty();
        let status = if assembling {
            div()
                .debug_selector(|| "new-task-assembling".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(t.text.secondary)
                .child(glint_ui::spinner(px(13.), t.text.faint, cx))
                // The words wrap within the dialog: in a narrow window (or in Russian) the
                // Esc hint went under its edge.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(6.))
                        .child(div().min_w_0().child(match &self.reading {
                            Some((id, _)) => {
                                tr!(locale, "Reading {id} from YouTrack", id = id.clone())
                            }
                            None => tr!(
                                locale,
                                "Assembling the task · {agent}",
                                agent = self.assembler.clone()
                            ),
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .debug_selector(|| "new-task-esc-hint".into())
                                .text_color(t.text.faint)
                                .child(tr!(locale, "Esc stops it").to_string()),
                        ),
                )
        } else {
            div().text_color(t.text.faint).child(
                tr!(
                    locale,
                    "An agent fills in the task; you check it and press Create."
                )
                .to_string(),
            )
        };
        let by_hand = Button::new("new-task-by-hand")
            .ghost()
            .label(tr!(locale, "Fill In Myself"))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.fill_in_myself(window, cx)),
            );
        let from_youtrack = Button::new("new-task-from-youtrack")
            .ghost()
            .label(tr!(locale, "From YouTrack…"))
            .disabled(assembling)
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                cx.emit(NewTaskEvent::TakeFromYouTrack);
            }));
        let cancel = Button::new("new-task-cancel")
            .outline()
            .label(tr!(locale, "Cancel"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.stop_assembling(cx);
                cx.emit(NewTaskEvent::Cancel);
            }));
        let send = Button::new("new-task-send")
            .primary()
            .label(tr!(locale, "Continue"))
            .disabled(assembling || !has_text)
            .tip(|_, cx| glint_ui::tooltip(glint_ui::key_text("enter", cx)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send_text(cx)));
        card.child(Textarea::new(&self.text).on_paste(self.paste(cx)))
            .children(self.render_attachments(cx))
            .child(status)
            .on_close(cx.listener(|this, _, _, cx| {
                this.stop_assembling(cx);
                cx.emit(NewTaskEvent::Cancel);
            }))
            .footer_start(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(by_hand)
                    .child(from_youtrack),
            )
            .button(cancel)
            .button(send)
    }

    /// The fields' paste: files or a picture become attachments, text goes in the field.
    fn paste(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui_kit::ClipboardItem, &mut Window, &mut App) -> bool + 'static {
        let this = cx.entity().downgrade();
        move |item, _, cx| {
            this.update(cx, |this, cx| this.attach_clipboard(item, cx))
                .unwrap_or(false)
        }
    }

    /// The attachments' chips, as the chat shows them over its field; × takes one off.
    fn render_attachments(&self, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        if self.attachments.is_empty() {
            return None;
        }
        let chips: Vec<_> = self
            .attachments
            .iter()
            .map(|attachment| {
                let this = cx.entity().downgrade();
                let path = attachment.path.clone();
                let on_remove = Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.remove_attachment(&path, cx))
                        .ok();
                }) as glint_tools::attach::OnPress;
                glint_tools::attach::chip(
                    format!("new-task-attachment-{}", attachment.path.display()).into(),
                    attachment,
                    Some(on_remove),
                    None,
                    cx,
                )
            })
            .collect();
        Some(
            div()
                .debug_selector(|| "new-task-attachments".into())
                .child(
                    AttachmentGroup::new("new-task-attachments")
                        .ground(glint_theme::theme(cx).surface.elevated)
                        .follows(chips.len())
                        .children(chips),
                ),
        )
    }

    fn render_role_picker(&self, role: Role, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let locale = glint_ui::locale(cx);
        let picked = self.roles[role_index(role)].clone();
        let name = self.agent_name(&self.role_agent(role));
        let project = self.agent_name(self.defaults.of(role));
        let shown = format!("{}: {name}", role_name(role, locale));
        let id = match role {
            Role::Plan => "new-task-role-plan",
            Role::Build => "new-task-role-build",
            Role::Review => "new-task-role-review",
        };
        let this = cx.entity().downgrade();
        agent_select(
            id,
            &project,
            self.agents.clone(),
            picked.as_deref(),
            locale,
            move |agent, _, cx| {
                this.update(cx, |this, cx| this.set_role(role, agent, cx))
                    .ok();
            },
        )
        .accessibility_label(shown.clone())
        .value(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(Icon::new(role_icon(role)))
                .child(shown),
        )
    }

    /// The rows of Where: a machine that cannot take the task says why beside its name, and Auto
    /// says which machine it would take now. An agent that starts only here counts as it is chosen.
    fn where_picks(&self, locale: Locale) -> Vec<MachinePick> {
        let agent =
            places::needed_of_here(self.stage, &self.roles_config, |role| self.role_agent(role))
                .map(places::CannotTake::Agent);
        let elsewhere = |value: &str| value != "auto" && value != "local";
        let order: Vec<String> = self.auto.iter().map(|(id, _)| id.clone()).collect();
        let now = places::auto(&order, |id| match &agent {
            Some(why) if elsewhere(id) => Says::Cannot(why.clone()),
            _ => self
                .auto
                .iter()
                .find(|(of, _)| of == id)
                .map_or(Says::Lost, |(_, says)| says.clone()),
        });
        let now = match &now {
            Auto::Takes(id) => self.machines.iter().find(|pick| pick.value == *id),
            Auto::Asks(_) | Auto::Waits(_) => None,
        };
        let picked = self.machine.as_deref().unwrap_or("auto");
        self.machines
            .iter()
            .map(|pick| {
                let shown = match (&agent, now) {
                    (Some(why), _) if elsewhere(&pick.value) && !pick.cannot => {
                        pick.clone().refused(why, locale)
                    }
                    (_, Some(now)) if pick.value == "auto" => {
                        let now = tr!(locale, "now: {machine}", machine = &now.name);
                        MachinePick::new("auto", pick.name.clone(), &now)
                    }
                    _ => pick.clone(),
                };
                MachinePick {
                    picked: pick.value == picked,
                    ..shown
                }
            })
            .collect()
    }

    /// What each machine says to Auto now: it changes while the dialog is open.
    pub fn set_auto(&mut self, auto: Vec<(String, Says)>, cx: &mut Context<Self>) {
        if self.auto != auto {
            self.auto = auto;
            cx.notify();
        }
    }

    /// The choices of Where, (value, the whole sentence, whether it can take the task) (tests).
    pub fn where_choices(&self, locale: Locale) -> Vec<(String, String, bool)> {
        let picks = self.where_picks(locale).into_iter();
        picks
            .map(|pick| (pick.value, pick.whole, !pick.cannot))
            .collect()
    }

    /// The Where select, with any other machine set up.
    fn render_where(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.machines.is_empty() {
            return None;
        }
        let locale = glint_ui::locale(cx);
        let picks = self.where_picks(locale);
        // The button says the name, and Auto what it means now; the load is the list's.
        let name = picks.iter().find(|pick| pick.picked).map_or_else(
            || self.machine.clone().unwrap_or_default(),
            |pick| match pick.value.as_str() {
                "auto" => pick.whole.clone(),
                _ if pick.cannot => pick.whole.clone(),
                _ => pick.name.clone(),
            },
        );
        let shown = tr!(locale, "Where: {machine}", machine = name);
        let this = cx.entity().downgrade();
        Some(
            machine_select(
                "new-task-where",
                picks,
                None,
                move |value, _, cx| {
                    this.update(cx, |this, cx| this.set_machine(Some(value), cx))
                        .ok();
                },
                cx,
            )
            .accessibility_label(shown.clone())
            .value(shown),
        )
    }

    fn render_form_step(&self, card: DialogCard, cx: &mut Context<Self>) -> DialogCard {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let shown = tr!(
            locale,
            "Stage: {stage}",
            stage = stage_name(self.stage, locale)
        );
        let stage_select = Select::new("new-task-stage")
            .size(SelectSize::Sm)
            .accessibility_label(shown.clone())
            .value(shown)
            .options(START_STAGES.map(|stage| SelectOption::new(stage_name(stage, locale))))
            .selected(START_STAGES.iter().position(|stage| *stage == self.stage))
            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                if let Some(stage) = START_STAGES.get(*ix) {
                    this.set_stage(*stage, cx);
                }
            }));
        let roles = div()
            .debug_selector(|| "new-task-roles".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(Role::ALL.map(|role| self.render_role_picker(role, cx)));
        let autostart = Switch::new("new-task-autostart")
            .checked(self.autostart)
            .small()
            .label(self.autostart_label(locale))
            .on_change(cx.listener(|this, on: &bool, _, cx| this.set_autostart(*on, cx)));
        let can_create = self.can_create(cx);
        let platform = glint_theme::platform(cx);
        let create = Button::new("new-task-create")
            .primary()
            .label(tr!(locale, "Create"))
            .disabled(!can_create)
            .tip(move |_, cx| glint_ui::tooltip(glint_ui::key_text(create_key(platform), cx)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.create(cx)));
        let cancel = Button::new("new-task-cancel")
            .outline()
            .label(tr!(locale, "Cancel"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)));
        let assembling = self.step == Step::Assembling;
        card.child(Input::new(&self.title))
            .child(Textarea::new(&self.description).on_paste(self.paste(cx)))
            .children(self.render_attachments(cx))
            .when_some(self.note.clone(), |card, note| {
                card.child(
                    div()
                        .debug_selector(|| "new-task-note".into())
                        .text_color(t.status.error)
                        .whitespace_normal()
                        .child(note),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(stage_select)
                    .children(self.render_where(cx)),
            )
            .child(roles)
            .child(autostart)
            .child(
                div()
                    .debug_selector(|| "new-task-change".into())
                    .child(Input::new(&self.change).disabled(assembling)),
            )
            .when(assembling, |card| {
                card.child(
                    div()
                        .debug_selector(|| "new-task-assembling".into())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(t.text.secondary)
                        .child(glint_ui::spinner(px(13.), t.text.faint, cx))
                        .child(tr!(
                            locale,
                            "Assembling the task · {agent}",
                            agent = self.assembler.clone()
                        )),
                )
            })
            .when_some(self.error.clone(), |card, error| {
                card.notice(
                    div()
                        .debug_selector(|| "new-task-error".into())
                        .text_color(t.status.error)
                        .whitespace_normal()
                        .child(tr!(locale, "Could not make the task: {why}", why = error)),
                )
            })
            .on_close(cx.listener(|this, _, _, cx| this.cancel(cx)))
            .footer_start(
                div()
                    .truncate()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(self.path(cx)),
            )
            .button(cancel)
            .button(create)
    }
}

impl Render for NewTaskDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A change by text keeps the form on screen while the agent works.
        let form = self.step == Step::Form
            || (self.step == Step::Assembling
                && self.pending.as_ref().is_some_and(|p| p.change.is_some()));
        let card = DialogCard::new("new-task", px(WIDTH))
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Create, _, cx| {
                if this.step == Step::Form {
                    this.create(cx)
                } else {
                    this.send_text(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            // Files dropped on the dialog, from Finder or the Files tree, go with the task as
            // chips, as they go with a chat's message.
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                this.attach_paths(paths.paths().to_vec(), cx);
                cx.stop_propagation();
            }))
            .on_drop(
                cx.listener(|this, dragged: &glint_tools::files::DraggedFiles, _, cx| {
                    this.attach_paths(dragged.paths.clone(), cx);
                    cx.stop_propagation();
                }),
            )
            .title(tr!(glint_ui::locale(cx), "New Task"));
        if form {
            self.render_form_step(card, cx)
        } else {
            self.render_text_step(card, cx)
        }
    }
}
