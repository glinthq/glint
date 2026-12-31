//! A chat folder's dev servers: the configurations of Claude Code's `.claude/launch.json`, each run
//! in a terminal tab of its own in the window it was asked for in, with the port it gets, whether
//! it answers there, and stop and restart.
//!
//! - **Where**: in the chat's folder (its worktree, when it has one), found as an agent's
//!   CLI finds programs there (the login shell's `PATH`), with no shell between, and only in
//!   a folder the person trusts: the program is the project's own code.
//! - **Port**: `PORT` says it. A port another program holds moves to the next free one, in
//!   the arguments' `--port`/`-p` too, unless the configuration says `"autoPort": false`;
//!   two worktrees run their copies side by side so.
//! - **Ready** is the first time the port takes a connection: the browser opens the address
//!   once for that start (`glint.preview.openBrowser`). No answer in two minutes turns the
//!   chip amber; the program keeps running.
//! - **Stop** ends the program's process group and keeps its tab with the log; closing the
//!   tab stops it; Restart starts it again in the same tab. Removing a worktree stops its
//!   servers first ([`stop_in`]); closing a chat leaves them, as they are the person's.
//!
//! The app keeps one list ([`Previews`]) and shows it to every chat through
//! [`glint_agent_ui::agent::preview::DevServers`].

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use glint_agent_ui::agent::preview::{
    self as model, DevServer, PreviewRequest, SILENT_AFTER, ServerId, ServerState,
};
use glint_l10n::{Locale, tr};
use glint_platform::Platform;
use glint_settings::settings::PreviewOpenBrowser;
use glint_settings::settings::launch_json::{self, LaunchConfiguration};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, Task, WeakEntity, Window,
};

use crate::items::terminal::{OnExit, TerminalTool};
use glint_base::notifications::Notification;

/// How often a starting server's port is asked whether it answers.
pub const PROBE_EVERY: Duration = Duration::from_millis(250);

/// How long a stopped server's programs have to end before they are killed.
pub const STOP_GRACE: Duration = Duration::from_secs(3);

/// How far a taken port moves at most.
const PORT_RANGE: u16 = 100;

/// What the window a server's tab is in does for it. Asked of one that is gone, nothing happens.
pub trait ServerWindow {
    /// Puts `tab` in the window's bottom panel, in front.
    fn add_tab(&self, tab: Entity<TerminalTool>, window: &mut Window, cx: &mut App);
    /// Brings `tab` to the front, with the keyboard in it.
    fn show_tab(&self, tab: &Entity<TerminalTool>, window: &mut Window, cx: &mut App);
    /// Brings `tab` to the front of its panel, which shows, with the keyboard left where it
    /// is: a server started again in its tab, as a first start leaves it.
    fn reveal_tab(&self, tab: &Entity<TerminalTool>, cx: &mut App);
    /// Offers the picker's rows, over the window.
    fn pick(&self, picker: PreviewPicker, window: &mut Window, cx: &mut App);
    /// Says `notification` in the window.
    fn notify(&self, notification: Notification, cx: &mut App);
}

/// The window a server's tab is in.
pub type Host = Rc<dyn ServerWindow>;

/// A start waiting for its turn.
struct Pending {
    folder: PathBuf,
    project: Option<PathBuf>,
    name: String,
    host: Host,
    window: AnyWindowHandle,
    /// The server whose tab it starts in again (a restart, or a start of a configuration
    /// that ran there before).
    reuse: Option<ServerId>,
}

/// A server the app keeps: one whose tab is open.
struct Server {
    id: ServerId,
    name: String,
    folder: PathBuf,
    project: Option<PathBuf>,
    port: u16,
    url: String,
    state: ServerState,
    tab: WeakEntity<TerminalTool>,
    host: Host,
    window: AnyWindowHandle,
    /// Its program's process id, which leads the program's process group.
    pid: Option<u32>,
    /// The start it is in: an end or an answer of an earlier one is old news.
    run: u64,
    /// The browser was opened for this start.
    opened: bool,
    /// Stop was asked: its end is a stop.
    stopping: bool,
    /// Restart was asked: it starts again once it has ended, with what it started.
    restart: bool,
    /// Asks its port whether it answers.
    _watch: Option<Task<()>>,
}

impl Server {
    fn is_running(&self) -> bool {
        matches!(
            self.state,
            ServerState::Starting | ServerState::Ready | ServerState::Silent
        )
    }

    fn shown(&self) -> DevServer {
        DevServer {
            id: self.id,
            name: self.name.clone(),
            folder: self.folder.clone(),
            port: self.port,
            url: self.url.clone(),
            state: self.state.clone(),
        }
    }
}

/// The app's dev servers.
#[derive(Default)]
pub struct Previews {
    servers: Vec<Server>,
    /// Starts that wait: one is got ready at a time, so each sees the ports the ones before
    /// it took.
    queue: VecDeque<Pending>,
    /// The folder and configuration being got ready.
    preparing: Option<(PathBuf, String)>,
    /// The folder of the start being got ready is going (Remove Worktree): it does not start.
    dropped: bool,
    last_id: ServerId,
    last_run: u64,
}

/// Where the app keeps its [`Previews`].
struct Registry(Entity<Previews>);

impl Global for Registry {}

/// Makes the app's dev servers, and lets the chats stop them before a worktree goes
/// ([`model::stop_in`]).
pub fn init(cx: &mut App) {
    previews(cx);
}

/// The app's dev servers (made the first time they are asked for).
pub fn previews(cx: &mut App) -> Entity<Previews> {
    if let Some(registry) = cx.try_global::<Registry>() {
        return registry.0.clone();
    }
    let previews = cx.new(|_| Previews::default());
    cx.set_global(Registry(previews.clone()));
    let stopper: model::Stopper = Rc::new(stop_in);
    model::dev_servers(cx).update(cx, |servers, _| servers.set_stopper(stopper));
    previews
}

/// Does what a chat, a chip or a command asked about a server, in `window` (`host`).
pub fn request(request: PreviewRequest, host: Host, window: &Window, cx: &mut App) {
    let previews = previews(cx);
    match request {
        PreviewRequest::Start {
            folder,
            project,
            name,
        } => {
            let pending = Pending {
                folder,
                project,
                name,
                host,
                window: window.window_handle(),
                reuse: None,
            };
            previews.update(cx, |previews, cx| previews.start(pending, cx));
        }
        PreviewRequest::Stop(id) => previews.update(cx, |previews, cx| previews.stop(id, cx)),
        PreviewRequest::Restart(id) => previews.update(cx, |previews, cx| previews.restart(id, cx)),
        PreviewRequest::OpenInBrowser(id) => {
            previews.update(cx, |previews, cx| previews.open_in_browser(id, cx))
        }
        PreviewRequest::ShowLog(id) => show_log(&previews, id, cx),
    }
}

/// Brings server `id`'s tab to the front, in its own window, once the window that asked
/// is done with what it does now (it may be that window).
fn show_log(previews: &Entity<Previews>, id: ServerId, cx: &mut App) {
    let Some((tab, host, handle)) = previews.read(cx).get(id).and_then(|server| {
        let tab = server.tab.upgrade()?;
        Some((tab, server.host.clone(), server.window))
    }) else {
        return;
    };
    cx.defer(move |cx| {
        handle
            .update(cx, |_, window, cx| {
                window.activate_window();
                host.show_tab(&tab, window, cx);
            })
            .ok();
    });
}

/// Stops the servers running in `folder` or a folder inside it, and finishes once they
/// have ended, or once they were killed and had the time to end (Remove Worktree).
pub fn stop_in(folder: &Path, cx: &mut App) -> Task<()> {
    let previews = previews(cx);
    previews.update(cx, |previews, _| previews.drop_starts_in(folder));
    let ids: Vec<ServerId> = previews
        .read(cx)
        .servers
        .iter()
        .filter(|server| server.is_running() && server.folder.starts_with(folder))
        .map(|server| server.id)
        .collect();
    if ids.is_empty() {
        return Task::ready(());
    }
    previews.update(cx, |previews, cx| {
        for id in &ids {
            previews.stop(*id, cx);
        }
    });
    let executor = cx.background_executor().clone();
    let deadline = executor.now() + STOP_GRACE * 2;
    let previews = previews.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let running = previews
                .read_with(cx, |previews, _| {
                    ids.iter()
                        .any(|id| previews.get(*id).is_some_and(Server::is_running))
                })
                .unwrap_or(false);
            if !running || executor.now() >= deadline {
                break;
            }
            executor.timer(Duration::from_millis(50)).await;
        }
    })
}

/// The palette's commands about dev servers.
pub const COMMANDS: &[&str] = &[
    "glint.preview.start",
    "glint.preview.stop",
    "glint.preview.restart",
    "glint.preview.openInBrowser",
    "glint.preview.setUp",
];

/// What a palette command acts on: the chat in front's folder, else the project.
pub struct Target {
    /// The folder the servers run in.
    pub folder: PathBuf,
    /// Its project, where `.claude/launch.json` is looked for next.
    pub project: Option<PathBuf>,
}

/// Runs the palette's command `id` (one of [`COMMANDS`] but Set Up, which the window does
/// with its chat) on `target`: one server or configuration is acted on at once; several are
/// offered to pick from.
pub fn run_command(id: &str, target: Target, host: Host, window: &mut Window, cx: &mut App) {
    if id == "glint.preview.start" {
        let (folder, project) = (target.folder.clone(), target.project.clone());
        let locale = glint_ui::locale(cx);
        let read = cx.background_spawn(async move {
            launch_json::find_in(&folder, project.as_deref().unwrap_or(&folder), locale)
        });
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let found = read.await;
            handle
                .update(cx, |_, window, cx| {
                    start_from_palette(found, target, host, window, cx)
                })
                .ok();
        })
        .detach();
        return;
    }
    let make: fn(ServerId) -> PreviewRequest = match id {
        "glint.preview.stop" => PreviewRequest::Stop,
        "glint.preview.restart" => PreviewRequest::Restart,
        "glint.preview.openInBrowser" => PreviewRequest::OpenInBrowser,
        _ => return,
    };
    let running: Vec<DevServer> = previews(cx)
        .read(cx)
        .servers
        .iter()
        .filter(|server| server.is_running() && server.folder == target.folder)
        .map(Server::shown)
        .collect();
    // The window that runs the command is in the middle of an update of its own: its pick or
    // its note waits until that is over.
    window.defer(cx, move |window, cx| {
        let locale = glint_ui::locale(cx);
        match running.as_slice() {
            [] => host.notify(
                Notification::info(tr!(locale, "No dev server is running here")).message(tr!(
                    locale,
                    "Start one from the chat's Preview button, or Preview: Start Dev Server…."
                )),
                cx,
            ),
            [server] => request(make(server.id), host, window, cx),
            servers => {
                let rows = servers
                    .iter()
                    .map(|server| PickRow {
                        label: server.name.clone(),
                        detail: server.url.clone(),
                        request: make(server.id),
                    })
                    .collect();
                let picker =
                    PreviewPicker::new(tr!(locale, "Dev server"), rows, host.clone(), locale);
                host.pick(picker, window, cx);
            }
        }
    });
}

/// Preview: Start Dev Server… once `.claude/launch.json` was read: its one configuration
/// starts; several are offered; none says how to get one.
fn start_from_palette(
    found: Option<Result<launch_json::LaunchJson, launch_json::LaunchError>>,
    target: Target,
    host: Host,
    window: &mut Window,
    cx: &mut App,
) {
    let locale = glint_ui::locale(cx);
    // No file, or one that lists nothing: the agent can write it.
    let say_none = |host: &Host, cx: &mut App| {
        host.notify(
            Notification::info(tr!(locale, "No dev servers for this project yet"))
                .message(tr!(
                    locale,
                    "The agent can write .claude/launch.json for this project's dev server."
                ))
                .action(tr!(locale, "Set Up with the Agent"), "glint.preview.setUp"),
            cx,
        );
    };
    let configurations = match found {
        None => {
            say_none(&host, cx);
            return;
        }
        Some(Err(error)) => {
            host.notify(
                Notification::error(tr!(locale, "Cannot read .claude/launch.json"))
                    .message(error.message),
                cx,
            );
            return;
        }
        Some(Ok(file)) => file.configurations,
    };
    let start = |name: &str| PreviewRequest::Start {
        folder: target.folder.clone(),
        project: target.project.clone(),
        name: name.to_string(),
    };
    match configurations.as_slice() {
        [] => say_none(&host, cx),
        [config] => request(start(&config.name), host, window, cx),
        configs => {
            let rows = configs
                .iter()
                .map(|config| PickRow {
                    label: config.name.clone(),
                    detail: config
                        .problem
                        .clone()
                        .or_else(|| {
                            config
                                .command()
                                .map(|(program, args)| [vec![program], args].concat().join(" "))
                        })
                        .unwrap_or_else(|| config.url_for(config.port)),
                    request: start(&config.name),
                })
                .collect();
            let picker = PreviewPicker::new(
                tr!(locale, "Dev server to start"),
                rows,
                host.clone(),
                locale,
            );
            host.pick(picker, window, cx);
        }
    }
}

/// A row of the pick: a configuration to start, or a running server to act on.
#[derive(Clone, Debug)]
pub struct PickRow {
    /// Its name.
    pub label: String,
    /// What it runs, or its address.
    pub detail: String,
    request: PreviewRequest,
}

/// The pick of a dev server, when a command finds several.
pub struct PreviewPicker {
    placeholder: &'static str,
    rows: Vec<PickRow>,
    shown: Vec<usize>,
    selected: usize,
    host: Host,
    /// The interface's language, for the pick's own words.
    locale: Locale,
}

impl PreviewPicker {
    fn new(placeholder: &'static str, rows: Vec<PickRow>, host: Host, locale: Locale) -> Self {
        let shown = (0..rows.len()).collect();
        Self {
            placeholder,
            rows,
            shown,
            selected: 0,
            host,
            locale,
        }
    }

    /// The rows as shown: each name (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.shown
            .iter()
            .map(|&ix| self.rows[ix].label.clone())
            .collect()
    }
}

impl glint_ui::picker::PickerDelegate for PreviewPicker {
    fn placeholder(&self) -> gpui_kit::SharedString {
        self.placeholder.into()
    }

    fn match_count(&self) -> usize {
        self.shown.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        _: &mut Window,
        _: &mut Context<glint_ui::picker::Picker<Self>>,
    ) {
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<glint_ui::picker::Picker<Self>>,
    ) -> Task<()> {
        let query = query.trim().to_lowercase();
        self.shown = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                query.is_empty()
                    || row.label.to_lowercase().contains(&query)
                    || row.detail.to_lowercase().contains(&query)
            })
            .map(|(ix, _)| ix)
            .collect();
        self.selected = 0;
        Task::ready(())
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<glint_ui::picker::Picker<Self>>,
    ) -> gpui_kit::AnyElement {
        use gpui_kit::IntoElement as _;
        let t = glint_theme::theme(cx);
        let Some(row) = self.shown.get(ix).and_then(|&i| self.rows.get(i)) else {
            return gpui_kit::div().into_any_element();
        };
        glint_ui::picker::PickerRow::new(glint_ui::HighlightedLabel::new(
            row.label.clone(),
            Vec::new(),
        ))
        .leading(glint_ui::icon(
            glint_ui::IconName::Globe,
            gpui_kit::px(14.),
            t.text.primary,
        ))
        .selected(selected)
        .trailing_text(row.detail.clone())
        .into_any_element()
    }

    fn confirm(
        &mut self,
        _secondary: bool,
        window: &mut Window,
        cx: &mut Context<glint_ui::picker::Picker<Self>>,
    ) {
        let Some(row) = self
            .shown
            .get(self.selected)
            .and_then(|&ix| self.rows.get(ix))
            .cloned()
        else {
            return;
        };
        cx.emit(gpui_kit::DismissEvent);
        let host = self.host.clone();
        window.defer(cx, move |window, cx| request(row.request, host, window, cx));
    }

    fn key_hints(&self) -> Vec<glint_ui::picker::KeyHint> {
        vec![glint_ui::picker::KeyHint::new(
            "enter",
            tr!(self.locale, "pick"),
        )]
    }

    fn empty_text(&self) -> gpui_kit::SharedString {
        tr!(self.locale, "No dev server matches").into()
    }
}

impl Previews {
    fn get(&self, id: ServerId) -> Option<&Server> {
        self.servers.iter().find(|server| server.id == id)
    }

    fn get_mut(&mut self, id: ServerId) -> Option<&mut Server> {
        self.servers.iter_mut().find(|server| server.id == id)
    }

    /// The ports the running servers took, and the one a start being got ready may take.
    fn ports_in_use(&self) -> Vec<u16> {
        self.servers
            .iter()
            .filter(|server| server.is_running())
            .map(|server| server.port)
            .collect()
    }

    /// Shows the app's list to the chats.
    fn publish(&self, cx: &mut Context<Self>) {
        let shown: Vec<DevServer> = self.servers.iter().map(Server::shown).collect();
        model::dev_servers(cx).update(cx, |servers, cx| servers.set(shown, cx));
    }

    /// Starts a configuration for a folder: a running one's tab comes to the front instead,
    /// and one that ran before in this window starts again in its tab. A tab in another
    /// window (a chat can show in a project window and in the Agents window at once) is left
    /// with its log: the start gets a tab here.
    fn start(&mut self, mut pending: Pending, cx: &mut Context<Self>) {
        pending.reuse = self
            .servers
            .iter()
            .find(|server| {
                server.folder == pending.folder
                    && server.name == pending.name
                    && server.window == pending.window
            })
            .map(|server| server.id);
        self.enqueue(pending, cx);
    }

    /// Queues a start, unless its configuration runs already for its folder (that tab comes
    /// to the front) or a start of it is on its way.
    fn enqueue(&mut self, pending: Pending, cx: &mut Context<Self>) {
        let same = |folder: &Path, name: &str| folder == pending.folder && name == pending.name;
        if let Some(server) = self
            .servers
            .iter()
            .find(|server| same(&server.folder, &server.name) && server.is_running())
        {
            let id = server.id;
            let previews = cx.entity();
            cx.defer(move |cx| show_log(&previews, id, cx));
            return;
        }
        // A start of it is queued, being got ready, or comes with a restart that waits for
        // what the last run left.
        let waiting = self
            .queue
            .iter()
            .any(|queued| same(&queued.folder, &queued.name))
            || self
                .preparing
                .as_ref()
                .is_some_and(|(folder, name)| same(folder, name))
            || self.servers.iter().any(|server| {
                same(&server.folder, &server.name) && server.restart && !server.is_running()
            });
        if waiting {
            return;
        }
        self.queue.push_back(pending);
        self.next(cx);
    }

    /// Gets the next start ready in the background (the folder's trust, the file, the
    /// program, the port), then starts it.
    fn next(&mut self, cx: &mut Context<Self>) {
        if self.preparing.is_some() {
            return;
        }
        let Some(pending) = self.queue.pop_front() else {
            return;
        };
        self.preparing = Some((pending.folder.clone(), pending.name.clone()));
        self.dropped = false;
        let reserved = self.ports_in_use();
        let id = pending.reuse.unwrap_or_else(|| {
            self.last_id += 1;
            self.last_id
        });
        self.last_run += 1;
        let run = self.last_run;
        let (folder, project, name) = (
            pending.folder.clone(),
            pending.project.clone(),
            pending.name.clone(),
        );
        let locale = glint_ui::locale(cx);
        let prepared = cx.background_spawn(async move {
            prepare(&folder, project.as_deref(), &name, &reserved, locale)
        });
        cx.spawn(async move |this, cx| {
            let prepared = prepared.await;
            let dropped = this
                .update(cx, |this, _| std::mem::take(&mut this.dropped))
                .unwrap_or(true);
            if !dropped {
                cx.update(|cx| launch(&this, id, run, pending, prepared, cx));
            }
            this.update(cx, |this, cx| {
                this.preparing = None;
                this.next(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Server `id` started (again) in `tab`: its port is watched from now on.
    fn started(
        &mut self,
        id: ServerId,
        run: u64,
        pending: Pending,
        launch: Launch,
        tab: Entity<TerminalTool>,
        cx: &mut Context<Self>,
    ) {
        let pid = tab.read(cx).pid(cx);
        // An earlier run of the configuration in another window that ended with an error
        // says so no more: this run is its news now.
        for old in self.servers.iter_mut().filter(|old| {
            old.id != id
                && old.folder == pending.folder
                && old.name == pending.name
                && !old.is_running()
        }) {
            old.state = ServerState::Stopped;
        }
        let fresh_tab = match self.get_mut(id) {
            Some(server) => {
                let fresh = server.tab != tab.downgrade();
                server.port = launch.port;
                server.url = launch.url;
                server.state = ServerState::Starting;
                server.tab = tab.downgrade();
                server.host = pending.host;
                server.window = pending.window;
                server.pid = pid;
                server.run = run;
                server.opened = false;
                server.stopping = false;
                server.restart = false;
                fresh
            }
            None => {
                self.servers.push(Server {
                    id,
                    name: pending.name,
                    folder: pending.folder,
                    project: pending.project,
                    port: launch.port,
                    url: launch.url,
                    state: ServerState::Starting,
                    tab: tab.downgrade(),
                    host: pending.host,
                    window: pending.window,
                    pid,
                    run,
                    opened: false,
                    stopping: false,
                    restart: false,
                    _watch: None,
                });
                true
            }
        };
        if fresh_tab {
            // The tab closed (its ×, its window closing): the server stops with it.
            cx.observe_release(&tab, move |this, _, cx| this.tab_closed(id, cx))
                .detach();
        }
        self.watch(id, run, cx);
        self.publish(cx);
    }

    /// Asks server `id`'s port every [`PROBE_EVERY`] whether it answers, until it does.
    fn watch(&mut self, id: ServerId, run: u64, cx: &mut Context<Self>) {
        let Some(server) = self.get_mut(id) else {
            return;
        };
        let port = server.port;
        let executor = cx.background_executor().clone();
        let started = executor.now();
        let task = cx.spawn(async move |this, cx| {
            loop {
                executor.timer(PROBE_EVERY).await;
                let answered = executor.spawn(async move { answers(port) }).await;
                let waited = executor.now().saturating_duration_since(started);
                let go_on = this
                    .update(cx, |this, cx| this.probed(id, run, answered, waited, cx))
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        });
        if let Some(server) = self.get_mut(id) {
            server._watch = Some(task);
        }
    }

    /// What server `id`'s port said after `waited`; `false`: no need to ask again.
    fn probed(
        &mut self,
        id: ServerId,
        run: u64,
        answered: bool,
        waited: Duration,
        cx: &mut Context<Self>,
    ) -> bool {
        let open_browser = glint_base::config::settings(cx).glint.preview_open_browser;
        let Some(server) = self.get_mut(id) else {
            return false;
        };
        if server.run != run || !server.is_running() {
            return false;
        }
        if answered {
            server.state = ServerState::Ready;
            let url = (!server.opened && open_browser == PreviewOpenBrowser::WhenReady)
                .then(|| server.url.clone());
            if let Some(url) = url {
                server.opened = true;
                cx.open_url(&url);
            }
            self.publish(cx);
            return false;
        }
        if waited >= SILENT_AFTER && server.state == ServerState::Starting {
            server.state = ServerState::Silent;
            self.publish(cx);
        }
        true
    }

    /// Server `id`'s program ended (`code`: its exit code; `None`: a signal ended it). After
    /// Stop, or a Ctrl+C the person typed in its tab, the end is a stop and leaves no chip (the
    /// owner, 2026-12-12); otherwise it is an exit, red unless its code is 0.
    fn ended(&mut self, id: ServerId, run: u64, code: Option<i32>, cx: &mut Context<Self>) {
        let interrupted = self
            .get(id)
            .and_then(|server| server.tab.upgrade())
            .is_some_and(|tab| tab.read(cx).interrupted());
        let Some(server) = self.get_mut(id) else {
            return;
        };
        if server.run != run || !server.is_running() {
            return;
        }
        server._watch = None;
        server.state = if server.stopping || interrupted {
            ServerState::Stopped
        } else {
            ServerState::Exited(code)
        };
        server.stopping = false;
        let (restart, pid) = (server.restart, server.pid);
        self.publish(cx);
        if restart {
            self.restart_after(id, run, pid, cx);
        }
    }

    /// Starts server `id` again once what its last run started has ended too: a child still
    /// on the port would push the new run off it, as if another program held it. What does not
    /// end was killed by the stop after [`STOP_GRACE`]; past twice that, it starts anyway.
    /// A start of it meanwhile comes with the restart; a stop of its folder ([`stop_in`])
    /// drops it.
    fn restart_after(&mut self, id: ServerId, run: u64, pid: Option<u32>, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            if let Some(pid) = pid {
                let deadline = executor.now() + STOP_GRACE * 2;
                while executor.now() < deadline
                    && executor
                        .spawn(async move { glint_platform::process::group_alive(pid) })
                        .await
                {
                    executor.timer(Duration::from_millis(100)).await;
                }
            }
            this.update(cx, |this, cx| {
                let again = this.get_mut(id).is_some_and(|server| {
                    server.run == run && !server.is_running() && std::mem::take(&mut server.restart)
                });
                if again {
                    this.start_again(id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Stops server `id`: its program and what it started get `SIGTERM`, and what is left
    /// after [`STOP_GRACE`] is killed, whether or not the program itself has ended by then.
    /// Its tab stays, with the log. A Restart asked before, still on its way, is dropped: the
    /// server stays stopped.
    fn stop(&mut self, id: ServerId, cx: &mut Context<Self>) {
        if let Some(server) = self.get_mut(id) {
            server.restart = false;
        }
        self.end(id, cx);
    }

    /// Ends server `id`'s program and what it started, as [`Previews::stop`] says, keeping a
    /// Restart that was asked.
    fn end(&mut self, id: ServerId, cx: &mut Context<Self>) {
        let Some(server) = self.get_mut(id) else {
            return;
        };
        if !server.is_running() || server.stopping {
            return;
        }
        server.stopping = true;
        if let Some(pid) = server.pid {
            end_program(pid, cx);
        }
    }

    /// Restarts server `id` in its tab: once it has ended, when it runs.
    fn restart(&mut self, id: ServerId, cx: &mut Context<Self>) {
        let Some(server) = self.get_mut(id) else {
            return;
        };
        if server.is_running() {
            server.restart = true;
            self.end(id, cx);
        } else {
            self.start_again(id, cx);
        }
    }

    /// Starts server `id`'s configuration again in its tab, as the file says it now.
    fn start_again(&mut self, id: ServerId, cx: &mut Context<Self>) {
        let Some(server) = self.get(id) else {
            return;
        };
        let pending = Pending {
            folder: server.folder.clone(),
            project: server.project.clone(),
            name: server.name.clone(),
            host: server.host.clone(),
            window: server.window,
            reuse: Some(id),
        };
        self.enqueue(pending, cx);
    }

    /// Drops the starts on their way for `folder` or a folder inside it, and its servers'
    /// restarts: the folder is going.
    fn drop_starts_in(&mut self, folder: &Path) {
        self.queue
            .retain(|pending| !pending.folder.starts_with(folder));
        if self
            .preparing
            .as_ref()
            .is_some_and(|(at, _)| at.starts_with(folder))
        {
            self.dropped = true;
        }
        for server in &mut self.servers {
            if server.folder.starts_with(folder) {
                server.restart = false;
            }
        }
    }

    /// Opens server `id`'s address in the system browser.
    fn open_in_browser(&mut self, id: ServerId, cx: &mut Context<Self>) {
        if let Some(server) = self.get(id) {
            cx.open_url(&server.url);
        }
    }

    /// Server `id`'s tab closed: its program and what it started end, and the app forgets
    /// it.
    fn tab_closed(&mut self, id: ServerId, cx: &mut Context<Self>) {
        let Some(at) = self.servers.iter().position(|server| server.id == id) else {
            return;
        };
        let server = self.servers.remove(at);
        if server.is_running()
            && !server.stopping
            && let Some(pid) = server.pid
        {
            end_program(pid, cx);
        }
        self.publish(cx);
    }
}

/// Ends the program `pid` leads with what it started: `SIGTERM` to its process group now, and
/// `SIGKILL` to whatever of the group is left after [`STOP_GRACE`] (a child that does not hear
/// `SIGTERM` outlives a program that does). The group's number cannot be taken by another
/// group while any of it lives. In the background: it runs `kill`, and waits.
fn end_program(pid: u32, cx: &mut App) {
    let executor = cx.background_executor().clone();
    cx.background_spawn(async move {
        glint_platform::process::end_group(pid, false);
        executor.timer(STOP_GRACE).await;
        if glint_platform::process::group_alive(pid) {
            glint_platform::process::end_group(pid, true);
        }
    })
    .detach();
}

/// What a start found it can do.
enum Prepared {
    /// A configuration with a `url` and nothing to run: a server the person runs already,
    /// whose address opens.
    Address(String),
    /// A program to run.
    Program(Launch),
}

/// A program to run for a server.
struct Launch {
    /// Its tab's title: the configuration's name.
    title: String,
    /// Where it runs.
    cwd: PathBuf,
    /// The program, found.
    program: PathBuf,
    args: Vec<String>,
    env: Vec<(String, String)>,
    port: u16,
    url: String,
}

/// Why a start did not happen.
struct Refused {
    message: String,
    /// The folder is not trusted: the window offers Trust Folder.
    untrusted: bool,
}

impl Refused {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            untrusted: false,
        }
    }
}

/// Gets the start of `name` for `folder` ready: whether the folder is trusted, the
/// configuration, its program on the `PATH` an agent gets there, its port. Reads files
/// and asks ports: never on the UI thread.
fn prepare(
    folder: &Path,
    project: Option<&Path>,
    name: &str,
    reserved: &[u16],
    locale: Locale,
) -> Result<Prepared, Refused> {
    if !glint_agent::acp::starts_in(folder) {
        return Err(Refused {
            message: tr!(locale, "Runs only in a trusted folder.").to_owned(),
            untrusted: true,
        });
    }
    let file = match launch_json::find_in(folder, project.unwrap_or(folder), locale) {
        None => {
            return Err(Refused::new(tr!(
                locale,
                "There is no .claude/launch.json for this folder."
            )));
        }
        Some(Err(error)) => return Err(Refused::new(error.message)),
        Some(Ok(file)) => file,
    };
    let Some(config) = file
        .configurations
        .into_iter()
        .find(|config| config.name == name)
    else {
        return Err(Refused::new(tr!(
            locale,
            ".claude/launch.json has no configuration named \"{name}\".",
            name = name
        )));
    };
    if let Some(problem) = &config.problem {
        return Err(Refused::new(problem.clone()));
    }
    let Some((program, args)) = config.command() else {
        return Ok(Prepared::Address(config.url_for(config.port)));
    };
    let cwd = config.working_dir(folder);
    // A program started in a folder that is not there runs in Glint's own folder on macOS and
    // Linux (the terminal goes on when it cannot change to it), and fails on Windows.
    if !cwd.is_dir() {
        return Err(Refused::new(if cwd.exists() {
            tr!(locale, "{folder} is not a folder.", folder = cwd.display())
        } else {
            tr!(
                locale,
                "The folder {folder} does not exist.",
                folder = cwd.display()
            )
        }));
    }
    let path = glint_base::project::program_path(Some(folder));
    let found = {
        let search = path.clone().or_else(|| std::env::var_os("PATH"));
        resolve(&program, &cwd, search.as_deref())
    };
    let Some(found) = found else {
        return Err(Refused::new(tr!(
            locale,
            "Could not find {program} on the PATH an agent gets here.",
            program = program.as_str()
        )));
    };
    let port = pick_port(&config, reserved, locale)?;
    let args = if port == config.port {
        args
    } else {
        LaunchConfiguration::args_with_port(&args, port)
    };
    let mut env = Vec::new();
    // The login shell's, as the agents get it; the configuration's own `env` comes after
    // and wins.
    if let Some(path) = path.as_deref().and_then(OsStr::to_str) {
        env.push(("PATH".to_owned(), path.to_owned()));
    }
    env.push(("PORT".to_owned(), port.to_string()));
    env.extend(
        config
            .env
            .iter()
            .map(|(key, value)| (key.clone(), value.clone())),
    );
    Ok(Prepared::Program(Launch {
        title: config.name.clone(),
        cwd,
        program: found,
        args,
        env,
        port,
        url: config.url_for(port),
    }))
}

/// The program `program` names, for a server that runs in `cwd`: a path from there, or a
/// name looked up on `path` (`npm` is `npm.cmd` on Windows).
fn resolve(program: &str, cwd: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
    let named = Path::new(program);
    if named.is_absolute() || named.components().count() > 1 {
        return glint_platform::process::resolve_executable(&cwd.join(named));
    }
    let pathext = std::env::var("PATHEXT").ok();
    let dirs: Vec<PathBuf> = std::env::split_paths(path?)
        .map(|dir| {
            if dir.is_absolute() {
                dir
            } else {
                cwd.join(dir)
            }
        })
        .collect();
    glint_platform::process::search(
        program,
        dirs,
        Platform::native(),
        pathext.as_deref(),
        glint_platform::process::is_executable,
    )
}

/// The port a server gets: its own, else the next free one up to [`PORT_RANGE`] above it,
/// unless it says `"autoPort": false`. `reserved` are the ports Glint's running servers
/// took (one may not answer yet).
fn pick_port(
    config: &LaunchConfiguration,
    reserved: &[u16],
    locale: Locale,
) -> Result<u16, Refused> {
    let busy = |port: u16| reserved.contains(&port) || taken(port);
    let wanted = config.port;
    if !busy(wanted) {
        return Ok(wanted);
    }
    if config.auto_port == Some(false) {
        return Err(Refused::new(tr!(
            locale,
            "Port {port} is taken by another program.",
            port = wanted
        )));
    }
    let last = wanted.saturating_add(PORT_RANGE);
    (wanted.saturating_add(1)..=last)
        .find(|port| !busy(*port))
        .ok_or_else(|| {
            Refused::new(tr!(
                locale,
                "Ports {first} to {last} are all taken.",
                first = wanted,
                last = last
            ))
        })
}

/// Whether another program holds `port` on this machine: it answers there, or it cannot be
/// taken.
fn taken(port: u16) -> bool {
    answers(port) || TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err()
}

/// Whether something takes connections on `port` of this machine, IPv4 or IPv6 (a dev
/// server that listens on `localhost` may take only one of them).
fn answers(port: u16) -> bool {
    [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ]
    .iter()
    .any(|address| TcpStream::connect_timeout(address, Duration::from_millis(200)).is_ok())
}

/// Starts a got-ready server in its window: a new tab, or the tab it ran in before.
fn launch(
    previews: &WeakEntity<Previews>,
    id: ServerId,
    run: u64,
    pending: Pending,
    prepared: Result<Prepared, Refused>,
    cx: &mut App,
) {
    let locale = glint_ui::locale(cx);
    let launch = match prepared {
        Err(refused) => {
            let mut notification = Notification::error(tr!(
                locale,
                "Cannot start {name}",
                name = pending.name.as_str()
            ))
            .message(refused.message);
            if refused.untrusted {
                // The chat's folder, which need not be the window's; a worktree is trusted with
                // its project.
                let asked = pending.project.as_ref().unwrap_or(&pending.folder);
                notification = notification.action_with(
                    tr!(locale, "Trust Folder"),
                    "glint.trustWorkspace",
                    asked.to_string_lossy().into_owned(),
                );
            }
            pending.host.notify(notification, cx);
            return;
        }
        Ok(Prepared::Address(url)) => {
            cx.open_url(&url);
            return;
        }
        Ok(Prepared::Program(launch)) => launch,
    };
    let Some(previews) = previews.upgrade() else {
        return;
    };
    let ended: OnExit = {
        let previews = previews.downgrade();
        Box::new(move |code, cx: &mut App| {
            // Heard after what ends it is done: a tab's own update, its release.
            cx.defer(move |cx| {
                previews
                    .update(cx, |previews, cx| previews.ended(id, run, code, cx))
                    .ok();
            });
        })
    };
    let reused = pending
        .reuse
        .and_then(|id| previews.read(cx).get(id)?.tab.upgrade());
    let settings = glint_base::config::settings(cx);
    let host = pending.host.clone();
    let opened = pending.window.update(cx, |_, window, cx| match reused {
        Some(tab) => {
            tab.update(cx, |tab, cx| {
                tab.respawn_program(
                    Some(launch.cwd.clone()),
                    &settings,
                    &launch.program,
                    &launch.args,
                    &launch.env,
                    ended,
                    window,
                    cx,
                )
            });
            host.reveal_tab(&tab, cx);
            tab
        }
        None => {
            let tab = cx.new(|cx| {
                TerminalTool::spawn_program(
                    Some(launch.cwd.clone()),
                    &settings,
                    launch.title.clone(),
                    &launch.program,
                    &launch.args,
                    &launch.env,
                    ended,
                    window,
                    cx,
                )
                .as_server()
            });
            host.add_tab(tab.clone(), window, cx);
            tab
        }
    });
    let Ok(tab) = opened else {
        return;
    };
    if let Some(error) = tab.read(cx).start_error() {
        pending.host.notify(
            Notification::error(tr!(
                locale,
                "Cannot start {name}",
                name = pending.name.as_str()
            ))
            .message(error),
            cx,
        );
        return;
    }
    previews.update(cx, |previews, cx| {
        previews.started(id, run, pending, launch, tab, cx)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(port: u16, auto_port: Option<bool>) -> LaunchConfiguration {
        LaunchConfiguration {
            name: "my-app".into(),
            runtime_executable: Some("npm".into()),
            port,
            auto_port,
            ..LaunchConfiguration::default()
        }
    }

    /// A program started in a folder that is not there would run in Glint's own.
    #[cfg(unix)]
    #[test]
    fn what_a_start_runs_or_why_it_cannot() {
        use std::os::unix::fs::PermissionsExt as _;

        use glint_tools::test_support::TempDir;

        let folder = TempDir::new("preview").expect("a folder");
        let root = folder.path().to_path_buf();
        for path in ["bin", "web", ".claude"] {
            std::fs::create_dir(root.join(path)).expect("a folder in it");
        }
        std::fs::write(root.join("web/page.html"), "").expect("a file");
        let node = root.join("bin/node");
        std::fs::write(&node, "").expect("a program");
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(node, executable).expect("an executable");
        let bin = root.join("bin").into_os_string();
        glint_base::project::use_program_path(glint_project::git::GitPath::new(move || {
            bin.clone()
        }));

        let says = |member: &str| {
            let file = format!(r#"{{ "configurations": [{{ "name": "web", {member} }}] }}"#);
            std::fs::write(root.join(".claude/launch.json"), file).expect("the file");
            let said = match prepare(&root, None, "web", &[], Locale::En) {
                Ok(Prepared::Address(url)) => url,
                Ok(Prepared::Program(run)) => {
                    let (program, args) = (run.program.display(), run.args.join(" "));
                    format!("{program} {args} in {}", run.cwd.display())
                }
                Err(refused) => refused.message,
            };
            said.replace(&root.display().to_string(), "~")
        };
        for (member, said) in [
            (
                r#""program": "a.js", "args": ["--x"]"#,
                "~/bin/node a.js --x in ~",
            ),
            (
                r#""runtimeExecutable": "node", "cwd": "web""#,
                "~/bin/node  in ~/web",
            ),
            (
                r#""program": "a.js", "cwd": "missing""#,
                "The folder ~/missing does not exist.",
            ),
            (
                r#""program": "a.js", "cwd": "web/page.html""#,
                "~/web/page.html is not a folder.",
            ),
            (
                r#""runtimeExecutable": "missing""#,
                "Could not find missing on the PATH an agent gets here.",
            ),
            (r#""url": "http://localhost:4000""#, "http://localhost:4000"),
        ] {
            assert_eq!(says(member), said, "{member}");
        }
    }

    /// A port held by a listener here is taken; the next free one is picked, past the
    /// ports Glint's own servers took; `autoPort: false` refuses.
    #[test]
    fn a_held_port_moves_to_the_next_free_one() {
        // Asked for by number: Windows hands out its ports in order, so near 65535 every one it
        // gives for a while has no room above it for the ports the test walks past.
        let (_held, port) = (20_000..60_000)
            .step_by(997)
            .find_map(|port| {
                let held = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok()?;
                Some((held, port))
            })
            .expect("a port to hold");
        assert!(taken(port));
        let picked = pick_port(&config(port, None), &[], Locale::En)
            .unwrap_or_else(|r| panic!("{}", r.message));
        assert!(picked > port && picked <= port + PORT_RANGE, "{picked}");
        let past = pick_port(&config(port, None), &[picked], Locale::En)
            .unwrap_or_else(|r| panic!("{}", r.message));
        assert!(
            past > picked,
            "{past} after {picked}, which Glint's server took"
        );
        match pick_port(&config(port, Some(false)), &[], Locale::En) {
            Err(refused) => assert_eq!(
                refused.message,
                format!("Port {port} is taken by another program.")
            ),
            Ok(port) => panic!("started on {port}"),
        }
    }
}
