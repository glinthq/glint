//! Terminal chats: any agent's own CLI, or a shell, as a chat in the list.
//!
//! - **What it is.** A chat whose body is a terminal running a command, in place of the
//!   thread. It is one of the app's live chats like any other ([`super::chats_list`]), so
//!   the list, the tab marks, the title bar's count, the sound and badge and the system
//!   notifications all read its [`Activity`].
//! - **Starting one.** A blank chat's cards end in **Terminal**: it opens the list of
//!   `glint.agent.terminalCommands` found on this machine, each with its agent's mark when Glint
//!   knows it, and **Shell** (the login shell). "Agent: New Terminal Chat" opens a new chat with
//!   that list open. The place the blank chat picked holds: Worktree runs the command in a new
//!   worktree of its own.
//! - **Title.** The program's terminal title (OSC 0/2) when it sets one, else the command's
//!   name; a name given by hand wins over both.
//! - **State.** Working while the program printed in the last [`PRINTING_FOR`]; Waiting
//!   after a bell until the chat is seen in a window in front; when the program exits,
//!   Finished until seen, and a failed mark for an exit code other than 0.
//! - **What it leaves out.** Nothing that needs the agent's protocol: search in the chat,
//!   rewind, the queue, continue in another agent and the usage meter
//!   ([`AgentView::offers`]). Glint does not read the screen: the terminal is the chat.
//! - **After a restart** the chat comes back ended, with its last screen and Run Again;
//!   the program does not live on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use glint_agent::Agent;
use glint_kit::button::Button;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_settings::settings::TerminalChatCommand;
use glint_terminal::{
    GridSize, ShellCommand, SpawnOptions, Terminal, TerminalStyle, TerminalView, TerminalViewEvent,
};
use glint_ui::{IconName, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Global, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, px,
};
use serde_json::{Value, json};

use super::worktree::{Place, WorktreeInfo, read_worktree};
use super::{Activity, AgentEvent, AgentView};

/// How long after the program last printed a terminal chat still counts as working.
pub const PRINTING_FOR: Duration = Duration::from_secs(2);

/// How long a bell waits to be seen before the chat says it needs the person: long enough
/// for a window in front to draw the chat, which sees it.
pub const BELL_SETTLES_IN: Duration = Duration::from_millis(100);

/// What the help line above a Claude Code terminal says, in `locale`.
pub fn claude_bell_hint(locale: glint_l10n::Locale) -> String {
    glint_l10n::tr!(
        locale,
        "Claude Code rings the terminal bell when it needs you only with its Local Notifications set to Terminal Bell (/config)."
    )
    .to_string()
}

/// The lines of the last screen a terminal chat keeps for after a restart.
const KEPT_LINES: usize = 400;

/// What a terminal chat runs, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The name the menu showed: the chat's title until the program names itself.
    pub name: String,
    /// The program, found (`None`: the login shell).
    pub program: Option<PathBuf>,
    /// Its arguments.
    pub args: Vec<String>,
    /// The folder it runs in: the project's, or its new worktree's.
    pub cwd: PathBuf,
}

impl Launch {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "program": self.program,
            "args": self.args,
            "cwd": self.cwd,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Launch {
            name: value.get("name")?.as_str()?.to_string(),
            program: value
                .get("program")
                .and_then(Value::as_str)
                .map(PathBuf::from),
            args: value
                .get("args")
                .and_then(Value::as_array)
                .map(|args| {
                    args.iter()
                        .filter_map(|arg| arg.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            cwd: PathBuf::from(value.get("cwd")?.as_str()?),
        })
    }
}

/// One row of the Terminal list: a configured command found on this machine, or the
/// shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// What the row says.
    pub name: String,
    /// The program found (`None`: the login shell).
    pub program: Option<PathBuf>,
    /// Its arguments.
    pub args: Vec<String>,
    /// The agent Glint knows it as, for its mark.
    pub agent: Option<Agent>,
}

impl Offer {
    /// The Shell row: the person's login shell.
    pub fn shell() -> Self {
        Offer {
            name: glint_l10n::en!("Shell").to_string(),
            program: None,
            args: Vec::new(),
            agent: None,
        }
    }

    /// Whether it runs Claude Code: its help line is about Claude Code's bell.
    pub fn is_claude(&self) -> bool {
        self.agent == Some(Agent::Claude)
    }
}

/// The agent a program is, by its file's name: Claude Code, Codex or Cursor's agent.
pub fn known_agent(program: &Path) -> Option<Agent> {
    let stem = program.file_stem()?.to_string_lossy().to_lowercase();
    match stem.as_str() {
        "claude" => Some(Agent::Claude),
        "codex" => Some(Agent::Codex),
        "cursor-agent" => Some(Agent::Cursor),
        _ => None,
    }
}

/// The Terminal list for `commands` as found: each found command in order, then Shell.
/// `find` looks a command up (a name in `PATH`, else the login shell's `PATH`; a path as
/// it is) and may take a while, so not on the UI thread.
pub fn offers_of(
    commands: &[TerminalChatCommand],
    find: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<Offer> {
    let mut offers: Vec<Offer> = commands
        .iter()
        .filter(|command| !command.name.trim().is_empty())
        .filter_map(|command| {
            let program = find(&command.command)?;
            Some(Offer {
                name: command.name.clone(),
                agent: known_agent(&program).or_else(|| known_agent(Path::new(&command.command))),
                program: Some(program),
                args: command.args.clone(),
            })
        })
        .collect();
    offers.push(Offer::shell());
    offers
}

/// The app's Terminal list: looked for once per set of commands, in the background.
#[derive(Default)]
struct Found {
    commands: Option<Vec<TerminalChatCommand>>,
    offers: Option<Vec<Offer>>,
    /// The list may be out of date (a program installed since): the next ask looks again,
    /// showing the old rows meanwhile.
    stale: bool,
    _look: Option<Task<()>>,
}

impl Global for Found {}

/// The Terminal list for `commands`, once looked for (`None` while it is). The first ask
/// for a set of commands looks for them in the background and draws the windows again when
/// that is done.
pub fn offers(commands: &[TerminalChatCommand], cx: &mut App) -> Option<Vec<Offer>> {
    if let Some(offers) = offers_stand_in() {
        return Some(offers);
    }
    let mut shown = None;
    if let Some(found) = cx.try_global::<Found>()
        && found.commands.as_deref() == Some(commands)
    {
        if !found.stale {
            return found.offers.clone();
        }
        shown = found.offers.clone();
    }
    let wanted = commands.to_vec();
    let looked = cx.background_spawn({
        let wanted = wanted.clone();
        async move { offers_of(&wanted, glint_agent::process::find_command) }
    });
    let look = cx.spawn(async move |cx| {
        let offers = looked.await;
        cx.update(|cx| {
            let found = cx.default_global::<Found>();
            if found.commands.as_deref() == Some(wanted.as_slice()) {
                found.offers = Some(offers);
            }
            cx.refresh_windows();
        });
    });
    let found = cx.default_global::<Found>();
    found.commands = Some(commands.to_vec());
    found.offers = shown.clone();
    found.stale = false;
    found._look = Some(look);
    shown
}

/// The next ask for the Terminal list looks for the commands again: each time the list
/// opens, so a program installed while Glint runs shows up.
pub fn look_again(cx: &mut App) {
    if cx.has_global::<Found>() {
        cx.global_mut::<Found>().stale = true;
    }
}

static OFFERS_STAND_IN: Mutex<Option<Vec<Offer>>> = Mutex::new(None);

/// Makes every Terminal list show `offers` in place of what the machine has (screenshots:
/// the same rows on any machine); `None` looks for the commands again.
pub fn stand_in_offers(offers: Option<Vec<Offer>>) {
    *OFFERS_STAND_IN
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = offers;
}

/// What starts a terminal chat's terminal in place of a real one, while set.
pub type StandIn = Arc<dyn Fn(&Launch) -> std::io::Result<Terminal> + Send + Sync>;

static STAND_IN: Mutex<Option<StandIn>> = Mutex::new(None);

/// The stand-in offers, if a test or a screenshot set them.
// The lock guards a value only tests and screenshots set, and it is held just for a clone, so
// it never waits on IO; the lint sees a lock and cannot tell.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn offers_stand_in() -> Option<Vec<Offer>> {
    OFFERS_STAND_IN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The stand-in that starts terminals, if a test or a screenshot set one.
// Held just for a clone of an `Arc`, like `offers_stand_in`.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn terminal_stand_in() -> Option<StandIn> {
    STAND_IN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Makes every terminal chat start its terminal with `stand_in` (tests and screenshots: a
/// display-only terminal they feed); `None` starts real programs again.
pub fn stand_in_terminals(stand_in: Option<StandIn>) {
    *STAND_IN.lock().unwrap_or_else(PoisonError::into_inner) = stand_in;
}

/// How terminal chats run: the person's settings, as values.
#[derive(Clone, Default)]
pub struct TerminalOptions {
    /// `glint.agent.terminalCommands`.
    pub commands: Vec<TerminalChatCommand>,
    /// `glint.agent.terminalBellHint`.
    pub bell_hint: bool,
    /// How the terminal draws (`terminal.integrated.*`).
    pub style: Option<TerminalStyle>,
    /// What every terminal of the app gets in its environment.
    pub env: HashMap<String, String>,
    /// The shell the Shell row runs (`None`: the login shell).
    pub shell: Option<ShellCommand>,
    /// How many lines a terminal keeps above its screen (`0`: the terminal's default).
    pub scrollback: usize,
}

/// How a terminal chat's program stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run {
    /// Its worktree is being made.
    Starting,
    /// It runs.
    Running,
    /// It ended, with its exit code when it exited normally.
    Exited(Option<i32>),
    /// It could not start, and why.
    Failed(String),
    /// It ran before Glint restarted: its last screen, to run again.
    Restored,
}

/// A terminal chat's state, held by its [`AgentView`].
pub(super) struct TerminalChat {
    /// What it runs.
    pub(super) launch: Launch,
    /// The terminal (`None` while its worktree is made, or when it could not start).
    pub(super) view: Option<Entity<TerminalView>>,
    /// How the program stands.
    pub(super) run: Run,
    /// The program printed in the last [`PRINTING_FOR`].
    pub(super) printing: bool,
    /// A bell rang that was not seen yet.
    pub(super) bell: bool,
    /// It runs Claude Code: the help line may show.
    pub(super) claude: bool,
    /// The agent Glint knows its program as: the chat's mark, and who a notification names.
    pub(super) agent: Option<Agent>,
    /// It was started in a new worktree of its own: Run Again makes the worktree first when
    /// it could not be made, rather than run in the project's folder.
    wants_worktree: bool,
    /// Its command's name as the person reads it (Shell is translated).
    label: String,
    /// The title the program set (OSC 0/2).
    title: Option<String>,
    /// The last screen, kept for after a restart (a restored chat's).
    kept_screen: Option<String>,
    _quiet: Option<Task<()>>,
    _bell: Option<Task<()>>,
    _events: Option<Subscription>,
    _worktree: Option<Task<()>>,
}

impl TerminalChat {
    fn new(launch: Launch, claude: bool, run: Run) -> Self {
        TerminalChat {
            launch,
            view: None,
            run,
            printing: false,
            bell: false,
            claude,
            agent: None,
            wants_worktree: false,
            label: String::new(),
            title: None,
            kept_screen: None,
            _quiet: None,
            _bell: None,
            _events: None,
            _worktree: None,
        }
    }

    /// Its exit code says it failed (or it ended without one, killed).
    pub(super) fn failed(&self) -> bool {
        matches!(self.run, Run::Exited(code) if code != Some(0))
            || matches!(self.run, Run::Failed(_))
    }

    /// The program runs. While its worktree is made nothing runs yet: closing then asks
    /// nothing.
    pub(super) fn running(&self) -> bool {
        matches!(self.run, Run::Running)
    }
}

/// The chat features that need the agent's protocol, which a terminal chat leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// Find in the chat.
    Search,
    /// Going back to a message, editing one, forking.
    Rewind,
    /// Queueing and steering while the agent works.
    Queue,
    /// Continuing in another agent.
    ContinueIn,
    /// The plan's usage limits and the context ring.
    Usage,
}

impl Feature {
    /// Every one of them.
    pub const ALL: [Feature; 5] = [
        Feature::Search,
        Feature::Rewind,
        Feature::Queue,
        Feature::ContinueIn,
        Feature::Usage,
    ];
}

impl AgentView {
    // ----- settings -----

    /// The person's terminal chat settings.
    pub fn set_terminal_options(&mut self, options: TerminalOptions, cx: &mut Context<Self>) {
        if let (Some(style), Some(view)) = (&options.style, self.terminal_view()) {
            let style = style.clone();
            view.update(cx, |view, cx| view.set_style(style, cx));
        }
        self.terminal_options = options;
        cx.notify();
    }

    // ----- what it is -----

    /// Whether this chat is a terminal chat.
    pub fn is_terminal(&self) -> bool {
        self.terminal.is_some()
    }

    /// What a terminal chat runs.
    pub fn terminal_launch(&self) -> Option<&Launch> {
        self.terminal.as_ref().map(|terminal| &terminal.launch)
    }

    /// How a terminal chat's program stands.
    pub fn terminal_run(&self) -> Option<&Run> {
        self.terminal.as_ref().map(|terminal| &terminal.run)
    }

    /// A terminal chat's terminal.
    pub fn terminal_view(&self) -> Option<Entity<TerminalView>> {
        self.terminal
            .as_ref()
            .and_then(|terminal| terminal.view.clone())
    }

    /// A terminal chat whose program ended badly: its row and tab show the failed mark.
    pub fn terminal_failed(&self) -> bool {
        self.terminal.as_ref().is_some_and(TerminalChat::failed)
    }

    /// A terminal chat whose program still runs: closing it ends the program, asked first.
    pub fn terminal_running(&self) -> bool {
        self.terminal.as_ref().is_some_and(TerminalChat::running)
    }

    /// A terminal chat whose program is printing now, whether or not it rang the bell before
    /// ([`AgentView::activity`] tells the bell first).
    pub(super) fn terminal_printing(&self) -> bool {
        self.terminal
            .as_ref()
            .is_some_and(|terminal| terminal.printing && terminal.running())
    }

    /// Whether the chat offers `feature`: a terminal chat has none of those that need the
    /// agent's protocol.
    pub fn offers(&self, feature: Feature) -> bool {
        match feature {
            Feature::Search
            | Feature::Rewind
            | Feature::Queue
            | Feature::ContinueIn
            | Feature::Usage => self.terminal.is_none(),
        }
    }

    /// A terminal chat's title: the program's, else the command's name.
    pub(super) fn terminal_title(&self) -> Option<String> {
        let terminal = self.terminal.as_ref()?;
        Some(
            terminal
                .title
                .clone()
                .unwrap_or_else(|| terminal.label.clone()),
        )
    }

    /// The name of what a terminal chat runs, as the person reads it: what "End …?" and a
    /// notification name.
    pub fn terminal_name(&self) -> Option<&str> {
        self.terminal
            .as_ref()
            .map(|terminal| terminal.label.as_str())
    }

    /// A terminal chat's activity (see the [module docs](self)).
    pub(super) fn terminal_activity(&self) -> Option<Activity> {
        let terminal = self.terminal.as_ref()?;
        Some(if terminal.bell {
            Activity::Waiting
        } else if terminal.printing && terminal.running() {
            Activity::Working
        } else if self.unseen {
            Activity::Finished
        } else {
            Activity::Idle
        })
    }

    /// Whether the Terminal list is open under a blank chat's cards.
    pub fn terminal_list_open(&self) -> bool {
        self.terminal_list
    }

    /// Opens or closes the Terminal list under a blank chat's cards.
    pub fn set_terminal_list_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.terminal_list = open && self.takes_a_chat() && !self.goes_there();
        if self.terminal_list {
            look_again(cx);
        }
        cx.notify();
    }

    /// The Terminal list's rows, once the commands were looked for.
    pub fn terminal_offers(&self, cx: &mut App) -> Option<Vec<Offer>> {
        offers(&self.terminal_options.commands, cx)
    }

    // ----- starting -----

    /// Makes this blank chat a terminal chat running `offer`, in the place it picked: the
    /// project's folder, or a new worktree of its own.
    pub fn start_terminal(&mut self, offer: &Offer, window: &mut Window, cx: &mut Context<Self>) {
        // Its program would run here, not on the machine that is picked.
        if !self.takes_a_chat() || self.goes_there() {
            return;
        }
        self.used_in(window);
        self.terminal_list = false;
        let in_worktree = self.root.is_some() && self.place() == Place::Worktree;
        let launch = Launch {
            name: offer.name.clone(),
            program: offer.program.clone(),
            args: offer.args.clone(),
            cwd: self.session.cwd().to_path_buf(),
        };
        let mut chat = TerminalChat::new(launch, offer.is_claude(), Run::Starting);
        chat.agent = offer.agent;
        chat.wants_worktree = in_worktree;
        chat.label = glint_l10n::translate(glint_ui::locale(cx), &offer.name).to_string();
        self.terminal = Some(chat);
        // Its program is given no MCP servers: Glint's own offers it nothing.
        self.refresh_mcp_now(cx);
        if in_worktree {
            self.make_terminal_worktree(window, cx);
        } else {
            self.spawn_terminal(window, cx);
        }
        self.check_tab(cx);
        cx.notify();
    }

    /// Makes the worktree a terminal chat runs in, then starts it there.
    fn make_terminal_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.terminal.as_ref().map(|t| t.launch.name.clone()) else {
            return;
        };
        let project = self.project_root();
        let options = self.worktree.options.clone();
        let made = cx.background_spawn(async move {
            let created = glint_project::git::worktree::create(
                &project,
                &name,
                &options.settings,
                &options.git,
            )?;
            let info = read_worktree(&project, &created.cwd, &options.git);
            anyhow::Ok((created, info, project))
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            this.update_in(cx, |this, window, cx| {
                match made {
                    Ok((created, info, project)) => {
                        let info = info.unwrap_or_else(|| WorktreeInfo {
                            project,
                            path: created.path.clone(),
                            cwd: created.cwd.clone(),
                            branch: created.branch.clone(),
                            base: glint_project::git::merge::MergeBase {
                                branch: created.record.base_branch.clone(),
                                commit: created.record.base_commit.clone(),
                            },
                            made_by_glint: true,
                        });
                        self::move_into(this, info);
                        this.spawn_terminal(window, cx);
                    }
                    Err(error) => {
                        if let Some(terminal) = &mut this.terminal {
                            terminal.run = Run::Failed(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not create the worktree: {error}",
                                error = error
                            ));
                        }
                    }
                }
                this.check_tab(cx);
                cx.notify();
            })
            .ok();
        });
        if let Some(terminal) = &mut self.terminal {
            terminal._worktree = Some(task);
        }
    }

    /// Starts the terminal chat's program in its folder.
    fn spawn_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(launch) = self.terminal.as_ref().map(|t| t.launch.clone()) else {
            return;
        };
        let stand_in = terminal_stand_in();
        let started = match stand_in {
            Some(stand_in) => stand_in(&launch),
            None => {
                let shell = match &launch.program {
                    Some(program) => Some(ShellCommand::new(
                        program.to_string_lossy().into_owned(),
                        launch.args.clone(),
                    )),
                    None => self.terminal_options.shell.clone(),
                };
                let mut options = SpawnOptions {
                    shell,
                    cwd: Some(launch.cwd),
                    env: self.terminal_options.env.clone(),
                    ..SpawnOptions::default()
                };
                if self.terminal_options.scrollback > 0 {
                    options.scrollback = self.terminal_options.scrollback;
                }
                Terminal::spawn(options)
            }
        };
        match started {
            Ok(terminal) => {
                let view = self.wrap_terminal(terminal, window, cx);
                if let Some(chat) = &mut self.terminal {
                    chat.view = Some(view.clone());
                    chat.run = Run::Running;
                }
                // The keyboard goes to the program at once.
                let focus = view.focus_handle(cx);
                window.focus(&focus, cx);
            }
            Err(error) => {
                if let Some(chat) = &mut self.terminal {
                    chat.run = Run::Failed(error.to_string());
                }
            }
        }
        self.check_tab(cx);
        cx.notify();
    }

    /// A view of `terminal` that tells the chat what its program does.
    fn wrap_terminal(
        &mut self,
        terminal: Terminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let style = self.terminal_options.style.clone();
        let view = cx.new(|cx| {
            let mut view = TerminalView::new(terminal, window, cx);
            if let Some(style) = style {
                view.set_style(style, cx);
            }
            view
        });
        let events = cx.subscribe(&view, |this, view, event: &TerminalViewEvent, cx| {
            if *event == TerminalViewEvent::TitleChanged
                && let Some(chat) = &mut this.terminal
            {
                chat.title = view
                    .read(cx)
                    .title()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .map(str::to_string);
            }
            this.terminal_event(event, cx)
        });
        if let Some(chat) = &mut self.terminal {
            chat._events = Some(events);
        }
        view
    }

    /// What the program did.
    fn terminal_event(&mut self, event: &TerminalViewEvent, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.terminal else {
            return;
        };
        match event {
            TerminalViewEvent::Output => {
                let was = chat.printing;
                chat.printing = true;
                // Quiet for a while: no longer working. A newer output starts the wait over.
                chat._quiet = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PRINTING_FOR).await;
                    this.update(cx, |this, cx| {
                        if let Some(chat) = &mut this.terminal {
                            chat.printing = false;
                        }
                        // What a restart keeps is the last screen copied out: copy it now,
                        // drawn or not (a chat in a tab behind others is not drawn).
                        this.sync_terminal(cx);
                        this.check_tab(cx);
                        cx.notify();
                    })
                    .ok();
                }));
                // Already working: nothing the list or the tab shows changed.
                if was {
                    return;
                }
            }
            // A bell is news until the chat is seen (see `render`): one rung while it is in
            // front is seen as it is drawn.
            TerminalViewEvent::Bell => {
                chat.bell = true;
                // Told only if no window in front drew it meanwhile: a bell in the chat
                // the person looks at is seen, not news (see `render`).
                chat._bell = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(BELL_SETTLES_IN).await;
                    this.update(cx, |this, cx| {
                        if this.terminal.as_ref().is_some_and(|chat| chat.bell) {
                            this.check_tab(cx);
                            cx.notify();
                        }
                    })
                    .ok();
                }));
                cx.notify();
                return;
            }
            TerminalViewEvent::Exited(code) => {
                if let Some(view) = &chat.view {
                    view.update(cx, |view, _| {
                        view.terminal_mut().sync();
                    });
                }
                chat.run = Run::Exited(*code);
                chat.printing = false;
                chat._quiet = None;
                self.unseen = true;
            }
            TerminalViewEvent::TitleChanged => {}
            TerminalViewEvent::Interrupted => {}
            TerminalViewEvent::OpenLink { target, position } => {
                match glint_terminal::links::file_path(target) {
                    Some(path) => cx.emit(AgentEvent::OpenFile {
                        path,
                        line: position.map(|(line, _)| line),
                    }),
                    None => cx.open_url(target),
                }
            }
        }
        self.check_tab(cx);
        cx.notify();
    }

    /// Copies the terminal's screen out of the emulator, as drawing it does.
    fn sync_terminal(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.terminal.as_ref().and_then(|chat| chat.view.clone()) {
            view.update(cx, |view, _| {
                view.terminal_mut().sync();
            });
        }
    }

    /// Run Again, on a chat whose program ended (or ran before Glint restarted).
    pub fn run_terminal_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.terminal else {
            return;
        };
        if chat.running() {
            return;
        }
        chat.view = None;
        chat._events = None;
        chat.kept_screen = None;
        chat.bell = false;
        chat.run = Run::Starting;
        let make_worktree = chat.wants_worktree && self.chat_worktree().is_none();
        self.unseen = false;
        if make_worktree {
            self.make_terminal_worktree(window, cx);
        } else {
            self.spawn_terminal(window, cx);
        }
        self.check_tab(cx);
        cx.notify();
    }

    /// Don't Show Again on the help line: the host writes `glint.agent.terminalBellHint`.
    pub fn dismiss_terminal_hint(&mut self, cx: &mut Context<Self>) {
        self.terminal_options.bell_hint = false;
        cx.emit(AgentEvent::TerminalHintDismissed);
        cx.notify();
    }

    /// Whether the help line about Claude Code's bell shows above the terminal.
    pub fn shows_terminal_hint(&self) -> bool {
        self.terminal_options.bell_hint
            && self
                .terminal
                .as_ref()
                .is_some_and(|chat| chat.claude && chat.view.is_some() && chat.run != Run::Restored)
    }

    /// A bell out of sight is seen as the chat is drawn in a window in front.
    pub(super) fn terminal_seen(&mut self) -> bool {
        match &mut self.terminal {
            Some(chat) if chat.bell => {
                chat.bell = false;
                true
            }
            _ => false,
        }
    }

    // ----- kept across a restart -----

    /// A terminal chat as kept with its tab: what it ran, its name and its last screen.
    pub(super) fn terminal_state(&self, cx: &App) -> Option<Value> {
        let chat = self.terminal.as_ref()?;
        let screen = match (&chat.view, &chat.kept_screen) {
            (Some(view), _) => Some(last_screen(view.read(cx).terminal().snapshot())),
            (None, Some(kept)) => Some(kept.clone()),
            (None, None) => None,
        };
        Some(json!({
            "launch": chat.launch.to_json(),
            "claude": chat.claude,
            "title": chat.title,
            "screen": screen,
            "branch": self.chat_worktree().map(|worktree| worktree.branch.clone()),
            "worktree": self.chat_worktree().map(|worktree| worktree.cwd.clone()),
        }))
    }

    /// A terminal chat as kept with its tab when no context is at hand: what it ran, and the
    /// last screen it kept, if any.
    pub(super) fn terminal_state_bare(&self) -> Option<Value> {
        let chat = self.terminal.as_ref()?;
        Some(json!({
            "launch": chat.launch.to_json(),
            "claude": chat.claude,
            "title": chat.title,
            "screen": chat.kept_screen,
            "branch": self.chat_worktree().map(|worktree| worktree.branch.clone()),
            "worktree": self.chat_worktree().map(|worktree| worktree.cwd.clone()),
        }))
    }

    /// Brings back a terminal chat kept with its tab: ended, with its last screen and Run
    /// Again. `false`: `state` is no terminal chat's.
    pub fn restore_terminal(
        &mut self,
        state: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(kept) = state.get("terminal") else {
            return false;
        };
        let Some(launch) = kept.get("launch").and_then(Launch::from_json) else {
            return false;
        };
        let claude = kept.get("claude").and_then(Value::as_bool).unwrap_or(false);
        let screen = kept
            .get("screen")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let (Some(folder), Some(branch)) = (
            kept.get("worktree").and_then(Value::as_str),
            kept.get("branch").and_then(Value::as_str),
        ) {
            self.enter_worktree(Path::new(folder), branch, cx);
        }
        if let Some(title) = state.get("title").and_then(Value::as_str) {
            self.custom_title = Some(title.to_string());
        }
        let agent = launch.program.as_deref().and_then(known_agent);
        let label = glint_l10n::translate(glint_ui::locale(cx), &launch.name).to_string();
        let mut chat = TerminalChat::new(launch, claude, Run::Restored);
        chat.agent = agent;
        chat.label = label;
        chat.title = kept
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_string);
        chat.kept_screen = Some(screen.clone());
        self.terminal = Some(chat);
        // The last screen, to read: a terminal with no program.
        let mut terminal = Terminal::display_only(GridSize::default(), KEPT_LINES);
        terminal.feed(screen.replace('\n', "\r\n").as_bytes());
        // Readable before it is first drawn (what a restart keeps again, if nothing drew it).
        terminal.sync();
        let view = self.wrap_terminal(terminal, window, cx);
        if let Some(chat) = &mut self.terminal {
            chat.view = Some(view);
        }
        self.check_tab(cx);
        cx.notify();
        true
    }

    // ----- drawing -----

    /// The terminal chat's body: the help line, the terminal, and how the program ended.
    pub(super) fn render_terminal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let Some(chat) = self.terminal.as_ref() else {
            return div().into_any_element();
        };
        // The tab took the keyboard: it goes to the program.
        if let Some(view) = &chat.view
            && self.focus_handle.is_focused(window)
        {
            let focus = view.focus_handle(cx);
            window.focus(&focus, cx);
        }
        let hint = self.shows_terminal_hint().then(|| {
            div()
                .id("agent-terminal-hint")
                .debug_selector(|| "agent-terminal-hint".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(4.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(div().flex_1().min_w_0().child(claude_bell_hint(locale)))
                .child(
                    div()
                        .debug_selector(|| "agent-terminal-hint-dismiss".into())
                        .child(
                            Button::new("agent-terminal-hint-dismiss")
                                .ghost()
                                .xsmall()
                                .label(glint_l10n::tr!(locale, "Don't Show Again"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.dismiss_terminal_hint(cx)),
                                ),
                        ),
                )
                .into_any_element()
        });
        let body = match (&chat.view, &chat.run) {
            (Some(view), _) => div()
                .flex_1()
                .min_h_0()
                .child(view.clone())
                .into_any_element(),
            (None, Run::Starting) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(glint_l10n::tr!(locale, "Creating the worktree…"))
                .into_any_element(),
            (None, _) => div().flex_1().into_any_element(),
        };
        let ended = self.render_terminal_ended(cx);
        div()
            .id("agent-chat")
            .debug_selector(|| "agent-terminal-chat".into())
            .key_context(super::KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .capture_any_mouse_down(cx.listener(|this, _, window, _| this.used_in(window)))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.surface.panel)
            // It fills its island's body down to the island's rounded bottom.
            .rounded_b(glint_ui::island_inner_radius(cx))
            .when_some(hint, |column, hint| column.child(hint))
            .child(body)
            .when_some(ended, |column, ended| column.child(ended))
            .into_any_element()
    }

    /// Under an ended program: how it ended, and Run Again.
    fn render_terminal_ended(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.terminal.as_ref()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let name = glint_l10n::translate(locale, &chat.launch.name).to_string();
        let (text, failed): (SharedString, bool) = match &chat.run {
            Run::Starting | Run::Running => return None,
            Run::Exited(Some(0)) => (
                glint_l10n::tr!(locale, "{name} exited.", name = name).into(),
                false,
            ),
            Run::Exited(Some(code)) => (
                glint_l10n::tr!(
                    locale,
                    "{name} exited with code {code}.",
                    name = name,
                    code = code
                )
                .into(),
                true,
            ),
            Run::Exited(None) => (
                glint_l10n::tr!(locale, "{name} was stopped.", name = name).into(),
                true,
            ),
            Run::Failed(why) => (why.clone().into(), true),
            Run::Restored => (
                glint_l10n::tr!(locale, "This ran before Glint restarted.").into(),
                false,
            ),
        };
        Some(
            div()
                .id("agent-terminal-ended")
                .debug_selector(|| "agent-terminal-ended".into())
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .border_t_1()
                .border_color(t.border.subtle)
                .child(icon(
                    if failed {
                        IconName::CircleAlert
                    } else {
                        IconName::CircleCheck
                    },
                    px(14.),
                    if failed { t.status.error } else { t.text.faint },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(text),
                )
                .child(
                    div()
                        .debug_selector(|| "agent-terminal-run-again".into())
                        .child(
                            Button::new("agent-terminal-run-again")
                                .primary()
                                .small()
                                .label(glint_l10n::tr!(locale, "Run Again"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run_terminal_again(window, cx)
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The Terminal card at the end of a blank chat's cards: opens the list. Dimmed while the chat
    /// is to go to another machine: a terminal runs only here.
    pub(super) fn render_terminal_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let away = self.goes_there();
        let open = self.terminal_list && !away;
        let (glyph, words) = if away {
            (t.text.faint, t.text.faint)
        } else {
            (t.text.secondary, t.text.primary)
        };
        let title = glint_l10n::tr!(locale, "Terminal");
        div()
            .id("agent-card-terminal")
            .debug_selector(|| "agent-card-terminal".into())
            .text_left()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .h(px(36.))
            .rounded(t.radius.xl)
            .border_1()
            .border_color(if open {
                t.border.strong
            } else {
                t.border.subtle
            })
            .map(|card| {
                if away {
                    let platform = glint_theme::platform(cx);
                    let why = super::paired::runs_only_here(title, locale, platform);
                    let why = SharedString::from(why);
                    return card.tip(move |_, _| glint_ui::tooltip(why.clone()));
                }
                card.cursor_pointer()
                    .hover(|style| style.border_color(t.border.strong))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.used_in(window);
                        this.set_terminal_list_open(!open, cx);
                    }))
            })
            .child(icon(IconName::Terminal, px(16.), glyph))
            .child(
                div()
                    .flex_1()
                    .text_size(t.font.ui_size)
                    .text_color(words)
                    .child(title),
            )
            .child(icon(
                if open {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                },
                px(12.),
                t.text.faint,
            ))
            .into_any_element()
    }

    /// The Terminal list: the commands found, and Shell.
    pub(super) fn render_terminal_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.terminal_list || self.goes_there() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let offers = self.terminal_offers(cx);
        let mut list = div()
            .id("agent-terminal-list")
            .debug_selector(|| "agent-terminal-list".into())
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(t.radius.lg)
            .border_1()
            .border_color(t.border.subtle);
        let Some(offers) = offers else {
            return Some(
                list.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(glint_l10n::tr!(locale, "Looking for programs…")),
                )
                .into_any_element(),
            );
        };
        for (ix, offer) in offers.into_iter().enumerate() {
            let mark = match offer.agent {
                Some(agent) => glint_tools::agents::mark(agent, px(14.), cx),
                None => icon(IconName::Terminal, px(14.), t.text.secondary).into_any_element(),
            };
            let hover = t.surface.hover;
            let name: SharedString = glint_l10n::translate(locale, &offer.name)
                .to_string()
                .into();
            let selector = format!("agent-terminal-offer-{}", offer.name);
            list = list.child(
                div()
                    .id(("agent-terminal-offer", ix))
                    .debug_selector(move || selector)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(t.radius.md)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_terminal(&offer, window, cx)
                    }))
                    .child(mark)
                    .child(
                        div()
                            .text_size(t.font.ui_size)
                            .text_color(t.text.primary)
                            .child(name),
                    ),
            );
        }
        Some(list.into_any_element())
    }
}

/// Puts a terminal chat into the worktree made for it.
fn move_into(this: &mut AgentView, info: WorktreeInfo) {
    if let Some(chat) = &mut this.terminal {
        chat.launch.cwd = info.cwd.clone();
    }
    this.session
        .set_folder(&info.cwd, Some(info.chat_worktree()));
    this.worktree.worktree = Some(info);
}

/// The last screen's text, without the blank lines at its end.
fn last_screen(snapshot: &glint_terminal::Snapshot) -> String {
    let text = snapshot.text();
    text.trim_end().to_string()
}
