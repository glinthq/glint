//! A chat's dev servers: the programs the app runs from `.claude/launch.json` for a folder, as
//! every chat sees them.
//!
//! The app starts and stops the programs, each in a terminal tab of its own, and keeps the
//! list here ([`DevServers`]). A chat draws the servers of its folder as chips on the bar on
//! its field's top edge, and its Preview menu lists the folder's configurations with them.
//! What the person asks of a server goes to the app as an
//! [`AgentEvent::Preview`](super::AgentEvent::Preview).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_agent::acp;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::Locale;
use glint_settings::settings::launch_json::{self, LaunchError, LaunchJson};
use glint_ui::IconName;
use glint_ui::Says as _;
use glint_ui::menu::described;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, Global,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _, Task,
    WeakEntity, Window, div, px,
};

use super::worktree::MenuRow;
use super::{AgentEvent, AgentView};

/// A dev server's number, unique while the app runs.
pub type ServerId = u64;

/// Where a dev server stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Started; its port has not answered yet.
    Starting,
    /// Its port answered.
    Ready,
    /// Its port has not answered within [`SILENT_AFTER`]; it keeps running.
    Silent,
    /// It ended by itself, with its exit code (`None`: a signal ended it).
    Exited(Option<i32>),
    /// The person stopped it.
    Stopped,
}

/// How long a server may take to answer on its port before its chip turns amber.
pub const SILENT_AFTER: std::time::Duration = std::time::Duration::from_secs(120);

/// A dev server, as chats draw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevServer {
    /// Its number.
    pub id: ServerId,
    /// Its configuration's name in `.claude/launch.json` ("my-app").
    pub name: String,
    /// The folder it runs for: a chat's folder (a worktree, or the project).
    pub folder: PathBuf,
    /// The port it was given.
    pub port: u16,
    /// What opens in the browser.
    pub url: String,
    /// Where it stands.
    pub state: ServerState,
}

impl DevServer {
    /// Whether its program runs: starting, answering, or silent.
    pub fn is_running(&self) -> bool {
        matches!(
            self.state,
            ServerState::Starting | ServerState::Ready | ServerState::Silent
        )
    }

    /// The chip's words: its name and port ("my-app :3000").
    pub fn label(&self) -> String {
        format!("{} :{}", self.name, self.port)
    }

    /// What is wrong with it, as its chip says it in `locale`: an exit with an error, or no
    /// answer.
    pub fn problem(&self, locale: Locale) -> Option<String> {
        let name = self.name.as_str();
        match self.state {
            ServerState::Exited(Some(0)) | ServerState::Stopped => None,
            ServerState::Exited(Some(code)) => Some(glint_l10n::tr!(
                locale,
                "{name} exited with code {code}",
                name = name,
                code = code
            )),
            ServerState::Exited(None) => Some(glint_l10n::tr!(
                locale,
                "{name} was ended by a signal",
                name = name
            )),
            ServerState::Silent => Some(glint_l10n::tr!(
                locale,
                "{name} has not answered on port {port}. Set \"port\" in .claude/launch.json if it serves another one.",
                name = name,
                port = self.port
            )),
            ServerState::Starting | ServerState::Ready => None,
        }
    }

    /// Whether it has a chip: it runs, or it ended with an error. A server the person
    /// stopped, or one that ended well, leaves only its tab with the log.
    pub fn has_chip(&self) -> bool {
        self.is_running() || matches!(self.state, ServerState::Exited(code) if code != Some(0))
    }

    /// Whether it runs for `folder`: in it, or in a folder inside it.
    pub fn runs_in(&self, folder: &Path) -> bool {
        self.folder.starts_with(folder)
    }
}

/// What a chat asks of the app about its dev servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewRequest {
    /// Start the configuration `name` of `.claude/launch.json` for `folder`.
    Start {
        /// The chat's folder: where the program runs, and where the file is looked for
        /// first.
        folder: PathBuf,
        /// The chat's project, where the file is looked for next.
        project: Option<PathBuf>,
        /// The configuration's name.
        name: String,
    },
    /// Stop a server: its program and what it started.
    Stop(ServerId),
    /// Stop a server and start it again in the same tab.
    Restart(ServerId),
    /// Open a server's address in the system browser.
    OpenInBrowser(ServerId),
    /// Bring a server's tab to the front.
    ShowLog(ServerId),
}

/// How the app stops the servers in a folder, and says when they have ended (Remove
/// Worktree).
pub type Stopper = Rc<dyn Fn(&Path, &mut App) -> Task<()>>;

/// The app's dev servers, for every chat.
#[derive(Default)]
pub struct DevServers {
    servers: Vec<DevServer>,
    stopper: Option<Stopper>,
}

impl DevServers {
    /// Every server the app keeps (with a tab), in the order they started.
    pub fn servers(&self) -> &[DevServer] {
        &self.servers
    }

    /// The servers of `folder`, in the order they started.
    pub fn in_folder<'a>(&'a self, folder: &'a Path) -> impl Iterator<Item = &'a DevServer> {
        self.servers
            .iter()
            .filter(move |server| server.folder == folder)
    }

    /// The server `id`, while the app keeps it.
    pub fn get(&self, id: ServerId) -> Option<&DevServer> {
        self.servers.iter().find(|server| server.id == id)
    }

    /// The app's list, as it is now.
    pub fn set(&mut self, servers: Vec<DevServer>, cx: &mut Context<Self>) {
        if self.servers != servers {
            self.servers = servers;
            cx.notify();
        }
    }

    /// How the app stops the servers in a folder ([`stop_in`]).
    pub fn set_stopper(&mut self, stopper: Stopper) {
        self.stopper = Some(stopper);
    }
}

/// Where the app keeps its [`DevServers`].
struct Registry(Entity<DevServers>);

impl Global for Registry {}

/// The app's dev servers (made the first time they are asked for).
pub fn dev_servers(cx: &mut App) -> Entity<DevServers> {
    if let Some(registry) = cx.try_global::<Registry>() {
        return registry.0.clone();
    }
    let servers = cx.new(|_| DevServers::default());
    cx.set_global(Registry(servers.clone()));
    servers
}

/// The app's dev servers, if any were ever asked for (drawing reads them without making
/// them).
pub fn dev_servers_if_any(cx: &App) -> Option<Entity<DevServers>> {
    cx.try_global::<Registry>()
        .map(|registry| registry.0.clone())
}

/// Stops the servers running in `folder` or a folder inside it, and finishes once they
/// have ended: a worktree is removed only then, since a running program holds its folder
/// on Windows. Finishes at once when the app runs none there.
pub fn stop_in(folder: &Path, cx: &mut App) -> Task<()> {
    let stopper = dev_servers_if_any(cx).and_then(|servers| servers.read(cx).stopper.clone());
    match stopper {
        Some(stop) => stop(folder, cx),
        None => Task::ready(()),
    }
}

impl AgentView {
    /// The folder the chat's dev servers run in: its worktree when it has one, else its
    /// project.
    pub fn preview_folder(&self) -> &Path {
        self.session.cwd()
    }

    /// The chat's dev servers: the app's servers of its folder, in the order they started.
    pub fn dev_servers(&self, cx: &App) -> Vec<DevServer> {
        let folder = self.preview_folder();
        dev_servers_if_any(cx)
            .map(|servers| servers.read(cx).in_folder(folder).cloned().collect())
            .unwrap_or_default()
    }

    /// Starts the configuration `name` of `.claude/launch.json` in the chat's folder (a
    /// row of the Preview menu).
    pub fn start_dev_server(&mut self, name: &str, cx: &mut Context<Self>) {
        let request = PreviewRequest::Start {
            folder: self.preview_folder().to_path_buf(),
            project: self.root().map(Path::to_path_buf),
            name: name.to_string(),
        };
        self.preview_request(request, cx);
    }

    /// Asks the app to do `request` for the chat (a chip's or the Preview menu's action).
    pub fn preview_request(&mut self, request: PreviewRequest, cx: &mut Context<Self>) {
        cx.emit(AgentEvent::Preview(request));
    }

    /// Set Up Preview: asks the chat's agent, as the person, to write `.claude/launch.json`
    /// for the project's dev server. In a blank chat it is the first message; while a turn
    /// runs it waits as a sent message does.
    pub fn set_up_preview(&mut self, cx: &mut Context<Self>) {
        // The file is for this computer's project, and so is the dev server.
        self.use_this_computer(cx);
        let text = setup_message(glint_ui::locale(cx));
        self.send_text(&text, cx);
    }
}

/// Set Up Preview's message, in the interface's language, with an example of the file.
pub fn setup_message(locale: glint_l10n::Locale) -> String {
    let mut text = glint_l10n::tr!(
        locale,
        "Create .claude/launch.json for this project's dev server, in the format Claude Code's desktop app uses. Each entry of \"configurations\" has a \"name\"; \"runtimeExecutable\" and \"runtimeArgs\" (or \"program\" and \"args\" for a script run with node); the \"port\" it serves (3000 if left out); \"cwd\" when it runs in a subfolder; and \"env\" for the variables it needs. The server gets its port in PORT; set \"autoPort\": false only if it cannot run on another port. Read the project's scripts to find the dev server and its port, and write only this file. For example:"
    )
    .to_string();
    text.push_str(SETUP_EXAMPLE);
    text
}

/// The example Set Up Preview's message ends with.
const SETUP_EXAMPLE: &str = r#"

```json
{
  "version": "0.0.1",
  "configurations": [
    {
      "name": "web",
      "runtimeExecutable": "npm",
      "runtimeArgs": ["run", "dev"],
      "port": 3000
    }
  ]
}
```"#;

// ----- the Preview menu and the chips -----

/// What the Preview menu knows of the chat's folder, read in the background: its
/// `.claude/launch.json` and whether the folder is trusted.
#[derive(Default)]
pub(super) struct Launch {
    /// The last read.
    read: Option<LaunchRead>,
    /// A read under way, of this folder.
    reading: Option<(PathBuf, Task<()>)>,
}

/// One read of a chat's folder for the Preview menu.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LaunchRead {
    /// The folder read.
    folder: PathBuf,
    /// Its `.claude/launch.json`, else its project's; `None`: neither has one.
    file: Option<Result<LaunchJson, LaunchError>>,
    /// Whether the person trusts the folder: its servers start only then.
    trusted: bool,
}

/// Reads `folder`'s `.claude/launch.json` (else `project`'s), its reasons in `locale`, and
/// whether `folder` is trusted. It reads files: off the UI thread.
fn read_launch(folder: PathBuf, project: PathBuf, locale: Locale) -> LaunchRead {
    let file = launch_json::find_in(&folder, &project, locale);
    let trusted = acp::starts_in(&folder);
    LaunchRead {
        folder,
        file,
        trusted,
    }
}

/// What a row of the Preview menu, or of a server chip's menu, does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewRow {
    /// Starts the configuration of this name.
    Start(String),
    /// Opens a server's address in the system browser.
    OpenInBrowser(ServerId),
    /// Brings a server's terminal tab to the front.
    ShowLog(ServerId),
    /// Copies a server's address.
    CopyUrl(ServerId),
    /// Stops a server and starts it again in its tab.
    Restart(ServerId),
    /// Stops a server and what it started.
    Stop(ServerId),
    /// Opens the `.claude/launch.json` the menu was read from.
    OpenFile(PathBuf),
    /// Set Up Preview: asks the chat's agent to write the file.
    SetUp,
    /// Trusts the chat's folder, so its servers may start.
    TrustFolder,
}

/// A configuration of `.claude/launch.json` in the Preview menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewEntry {
    /// Its row: the name ("my-app :3000" while it runs) and, under it, what it runs or its
    /// address; dimmed with why it cannot start.
    pub row: MenuRow,
    /// What a click on the row does: start it. `None` while it runs (its server's rows act
    /// instead) or while it cannot start.
    pub click: Option<PreviewRow>,
    /// While it runs: its server and the server's rows (Open in Browser, Show Log, Restart,
    /// Stop), in a menu of their own.
    pub running: Option<(DevServer, Vec<(MenuRow, PreviewRow)>)>,
}

/// The Preview menu, as it opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewMenu {
    /// The line at the top: why the file cannot be read, or that there are no servers yet.
    pub note: Option<String>,
    /// The configurations, in the file's order.
    pub entries: Vec<PreviewEntry>,
    /// The rows at the end: Trust Folder, Open .claude/launch.json or Set Up Preview.
    pub end: Vec<(MenuRow, PreviewRow)>,
}

/// How a server's chip looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    /// A spinner: started, its port has not answered yet.
    Starting,
    /// A green dot: its port answered.
    Ready,
    /// Amber: its port has not answered in [`SILENT_AFTER`].
    Silent,
    /// Red: it ended with an error.
    Failed,
}

/// A dev server's chip on the bar above the field, as tests read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerChip {
    /// The server.
    pub id: ServerId,
    /// What it says: "my-app :3000", or "my-app exited with code 1".
    pub label: String,
    /// How it looks.
    pub tone: ChipTone,
    /// What it says on hover.
    pub tooltip: String,
    /// What a click does: open it once it answers, else show its log.
    pub click: PreviewRow,
}

/// A row of a menu: its words, enabled.
fn menu_row(label: impl Into<String>) -> MenuRow {
    MenuRow {
        label: label.into(),
        description: String::new(),
        ticked: false,
        dimmed: None,
        destructive: false,
    }
}

/// A server's rows: Open in Browser, Show Log, Copy URL (`copy`), Restart and Stop while it
/// runs; Show Log, Copy URL and Restart once it has ended.
fn server_rows(server: &DevServer, copy: bool, locale: Locale) -> Vec<(MenuRow, PreviewRow)> {
    let id = server.id;
    let running = server.is_running();
    let mut rows = Vec::new();
    if running {
        rows.push((
            menu_row(glint_l10n::tr!(locale, "Open in Browser")),
            PreviewRow::OpenInBrowser(id),
        ));
    }
    rows.push((
        menu_row(glint_l10n::tr!(locale, "Show Log")),
        PreviewRow::ShowLog(id),
    ));
    if copy {
        rows.push((
            menu_row(glint_l10n::tr!(locale, "Copy URL")),
            PreviewRow::CopyUrl(id),
        ));
    }
    rows.push((
        menu_row(glint_l10n::tr!(locale, "Restart")),
        PreviewRow::Restart(id),
    ));
    if running {
        rows.push((
            menu_row(glint_l10n::tr!(locale, "Stop")),
            PreviewRow::Stop(id),
        ));
    }
    rows
}

impl AgentView {
    /// The places the chat's `.claude/launch.json` is looked for: its folder, then its
    /// project.
    fn launch_places(&self) -> (PathBuf, PathBuf) {
        let folder = self.preview_folder().to_path_buf();
        let project = self
            .root()
            .map_or_else(|| folder.clone(), Path::to_path_buf);
        (folder, project)
    }

    /// Reads the chat's `.claude/launch.json` and whether its folder is trusted, in the
    /// background, for the Preview menu. The menu reads them again each time it opens (the
    /// agent may have written the file meanwhile).
    pub fn read_launch_json(&mut self, cx: &mut Context<Self>) {
        let (folder, project) = self.launch_places();
        let locale = glint_ui::locale(cx);
        let read = cx.background_spawn({
            let folder = folder.clone();
            async move { read_launch(folder, project, locale) }
        });
        let task = cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| this.launch_read(read, cx)).ok();
        });
        self.launch.reading = Some((folder, task));
    }

    /// Reads the chat's folder for the Preview menu unless it was read, or is being read.
    pub(super) fn read_launch_json_once(&mut self, cx: &mut Context<Self>) {
        let folder = self.preview_folder();
        let read = self
            .launch
            .read
            .as_ref()
            .is_some_and(|read| read.folder == folder);
        let reading = self
            .launch
            .reading
            .as_ref()
            .is_some_and(|(asked, _)| asked == folder);
        if !read && !reading {
            self.read_launch_json(cx);
        }
    }

    /// Whether the chat's folder has been read for the Preview menu (tests wait for it).
    pub fn launch_json_read(&self) -> bool {
        self.launch.reading.is_none()
            && self
                .launch
                .read
                .as_ref()
                .is_some_and(|read| read.folder == self.preview_folder())
    }

    /// A read of the chat's folder arrived: kept when it is of the folder the chat has now.
    /// `true`: the menu changed.
    fn launch_read(&mut self, read: LaunchRead, cx: &mut Context<Self>) -> bool {
        if self
            .launch
            .reading
            .as_ref()
            .is_some_and(|(asked, _)| *asked == read.folder)
        {
            self.launch.reading = None;
        }
        // The chat moved meanwhile (into its worktree): that folder is read when it matters.
        if read.folder != self.preview_folder() || self.launch.read.as_ref() == Some(&read) {
            return false;
        }
        self.launch.read = Some(read);
        cx.notify();
        true
    }

    /// The Preview menu as it opens now: the configurations of `.claude/launch.json`, a
    /// running one with its server's rows; at the end Trust Folder in a folder the person
    /// has not trusted, and Open .claude/launch.json; with no file, Set Up Preview and the
    /// line that says so.
    pub fn preview_menu(&self, cx: &App) -> PreviewMenu {
        let locale = glint_ui::locale(cx);
        let folder = self.preview_folder();
        let Some(read) = self
            .launch
            .read
            .as_ref()
            .filter(|read| read.folder == folder)
        else {
            return PreviewMenu {
                note: Some(glint_l10n::tr!(locale, "Reading .claude/launch.json…").to_string()),
                ..PreviewMenu::default()
            };
        };
        let mut menu = PreviewMenu::default();
        let file = match &read.file {
            None => {
                menu.note = Some(
                    glint_l10n::tr!(locale, "No dev servers for this project yet.").to_string(),
                );
                menu.end.push((
                    menu_row(glint_l10n::tr!(locale, "Set Up Preview")),
                    PreviewRow::SetUp,
                ));
                return menu;
            }
            Some(Err(error)) => {
                menu.note = Some(error.message.clone());
                menu.end.push((
                    menu_row(glint_l10n::tr!(locale, "Open .claude/launch.json")),
                    PreviewRow::OpenFile(error.path.clone()),
                ));
                return menu;
            }
            Some(Ok(file)) => file,
        };
        let servers = self.dev_servers(cx);
        let untrusted =
            (!read.trusted).then(|| glint_l10n::tr!(locale, "Runs only in a trusted folder."));
        for config in &file.configurations {
            // The newest of its servers that runs: a restart keeps the same one.
            let running = servers
                .iter()
                .rev()
                .find(|server| server.name == config.name && server.is_running());
            let entry = match running {
                Some(server) => PreviewEntry {
                    row: MenuRow {
                        description: server.url.clone(),
                        ..menu_row(server.label())
                    },
                    click: None,
                    running: Some((server.clone(), server_rows(server, false, locale))),
                },
                None => {
                    let description = match config.command() {
                        Some((program, args)) => std::iter::once(program)
                            .chain(args)
                            .collect::<Vec<_>>()
                            .join(" "),
                        None => config
                            .url
                            .clone()
                            .unwrap_or_else(|| config.problem.clone().unwrap_or_default()),
                    };
                    let dimmed = config
                        .problem
                        .clone()
                        .or_else(|| untrusted.map(str::to_owned));
                    PreviewEntry {
                        click: dimmed
                            .is_none()
                            .then(|| PreviewRow::Start(config.name.clone())),
                        row: MenuRow {
                            description,
                            dimmed,
                            ..menu_row(config.name.clone())
                        },
                        running: None,
                    }
                }
            };
            menu.entries.push(entry);
        }
        if file.configurations.is_empty() {
            menu.note =
                Some(glint_l10n::tr!(locale, "No dev servers for this project yet.").to_string());
            menu.end.push((
                menu_row(glint_l10n::tr!(locale, "Set Up Preview")),
                PreviewRow::SetUp,
            ));
        }
        if untrusted.is_some() {
            menu.end.push((
                menu_row(glint_l10n::tr!(locale, "Trust Folder")),
                PreviewRow::TrustFolder,
            ));
        }
        menu.end.push((
            menu_row(glint_l10n::tr!(locale, "Open .claude/launch.json")),
            PreviewRow::OpenFile(file.path.clone()),
        ));
        menu
    }

    /// The chips of the chat's dev servers, in the order they started: each one that runs,
    /// or that ended with an error.
    pub fn dev_server_chips(&self, cx: &App) -> Vec<ServerChip> {
        let locale = glint_ui::locale(cx);
        self.dev_servers(cx)
            .iter()
            .filter(|server| server.has_chip())
            .map(|server| {
                let problem = server.problem(locale);
                let (label, tone) = match server.state {
                    ServerState::Starting => (server.label(), ChipTone::Starting),
                    ServerState::Ready => (server.label(), ChipTone::Ready),
                    ServerState::Silent => (server.label(), ChipTone::Silent),
                    ServerState::Exited(_) | ServerState::Stopped => (
                        problem.clone().unwrap_or_else(|| server.label()),
                        ChipTone::Failed,
                    ),
                };
                let (tooltip, click) = match tone {
                    ChipTone::Ready => (
                        glint_l10n::tr!(locale, "Open {url}", url = server.url.as_str()),
                        PreviewRow::OpenInBrowser(server.id),
                    ),
                    ChipTone::Starting => (
                        glint_l10n::tr!(
                            locale,
                            "Waiting for port {port} to answer",
                            port = server.port
                        ),
                        PreviewRow::ShowLog(server.id),
                    ),
                    ChipTone::Silent | ChipTone::Failed => (
                        problem.unwrap_or_else(|| server.label()),
                        PreviewRow::ShowLog(server.id),
                    ),
                };
                ServerChip {
                    id: server.id,
                    label,
                    tone,
                    tooltip,
                    click,
                }
            })
            .collect()
    }

    /// The rows of server `id`'s chip menu: Open in Browser, Show Log, Copy URL, Restart,
    /// Stop (the ones that fit where it stands).
    pub fn server_chip_rows(&self, id: ServerId, cx: &App) -> Vec<(MenuRow, PreviewRow)> {
        let locale = glint_ui::locale(cx);
        self.dev_servers(cx)
            .iter()
            .find(|server| server.id == id)
            .map(|server| server_rows(server, true, locale))
            .unwrap_or_default()
    }

    /// Does what a row of the Preview menu or of a chip's menu says.
    pub fn run_preview_row(&mut self, row: PreviewRow, cx: &mut Context<Self>) {
        match row {
            PreviewRow::Start(name) => self.start_dev_server(&name, cx),
            PreviewRow::OpenInBrowser(id) => {
                self.preview_request(PreviewRequest::OpenInBrowser(id), cx)
            }
            PreviewRow::ShowLog(id) => self.preview_request(PreviewRequest::ShowLog(id), cx),
            PreviewRow::Restart(id) => self.preview_request(PreviewRequest::Restart(id), cx),
            PreviewRow::Stop(id) => self.preview_request(PreviewRequest::Stop(id), cx),
            PreviewRow::CopyUrl(id) => {
                let url = dev_servers_if_any(cx)
                    .and_then(|servers| servers.read(cx).get(id).map(|server| server.url.clone()));
                if let Some(url) = url {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                }
            }
            PreviewRow::OpenFile(path) => cx.emit(AgentEvent::OpenFile { path, line: None }),
            PreviewRow::SetUp => self.set_up_preview(cx),
            PreviewRow::TrustFolder => cx.emit(AgentEvent::TrustFolder),
        }
    }

    // ----- drawing -----

    /// The Preview button, at the right end of the field's lower row: a globe whose menu
    /// lists the folder's dev servers.
    pub(super) fn render_preview_button(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Read once the chat is drawn in a folder, so the menu opens with what is there.
        self.read_launch_json_once(cx);
        let locale = glint_ui::locale(cx);
        let this = cx.entity().downgrade();
        glint_ui::IconMenuButton::new("agent-preview", IconName::Globe)
            .tooltip(glint_l10n::tr!(locale, "Preview"))
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, window, cx| {
                let Some(view) = this.upgrade() else {
                    return menu;
                };
                let shown = view.read(cx).preview_menu(cx);
                // Read again (the agent may have written the file): the menu is drawn
                // again when that changed what it shows.
                let (folder, project) = view.read(cx).launch_places();
                let locale = glint_ui::locale(cx);
                let read = cx.background_spawn(async move { read_launch(folder, project, locale) });
                let again = this.clone();
                cx.spawn_in(window, async move |menu, cx| {
                    let read = read.await;
                    let changed = again
                        .update(cx, |view, cx| view.launch_read(read, cx))
                        .unwrap_or(false);
                    let shown = again.read_with(cx, |view, cx| view.preview_menu(cx));
                    if let (true, Ok(shown)) = (changed, shown) {
                        menu.update_in(cx, |menu, window, cx| {
                            menu.refill(window, cx, |menu, window, cx| {
                                preview_menu_items(menu, &again, shown, window, cx)
                            })
                        })
                        .ok();
                    }
                })
                .detach();
                preview_menu_items(menu, &this, shown, window, cx)
            })
            .into_any_element()
    }

    /// The bar on the field's top edge with the chat's dev servers, as chips: a spinner while
    /// one starts, a green dot once it answers, amber when it has not answered, red when it
    /// ended with an error.
    pub(super) fn render_servers_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chips = self.dev_server_chips(cx);
        if chips.is_empty() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let mut bar = crate::agent::tab_bar("agent-servers-bar", &t)
            .flex_wrap()
            .pl(px(6.));
        for (index, chip) in chips.into_iter().enumerate() {
            bar = bar.child(self.render_server_chip(index, chip, cx));
        }
        Some(bar.into_any_element())
    }

    /// One server's chip: its mark and words (a click opens it, or shows its log), and the
    /// caret of its menu.
    fn render_server_chip(
        &self,
        index: usize,
        chip: ServerChip,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let (dot, words) = match chip.tone {
            ChipTone::Starting => (None, t.text.secondary),
            ChipTone::Ready => (Some(t.status.success), t.text.secondary),
            ChipTone::Silent => (Some(t.status.warning), t.text.secondary),
            ChipTone::Failed => (Some(t.status.error), t.status.error),
        };
        let mark = match dot {
            Some(color) => div()
                .flex_none()
                .size(px(7.))
                .rounded_full()
                .bg(color)
                .into_any_element(),
            None => glint_ui::spinner(px(12.), t.text.muted, cx),
        };
        let tooltip = SharedString::from(chip.tooltip.clone());
        let click = chip.click.clone();
        let id = chip.id;
        let this = cx.entity().downgrade();
        // A split button: the label runs the server's main row, the caret drops its menu.
        let main = glint_kit::button::Button::new(("agent-server-chip", index))
            .outline()
            .xsmall()
            .rounded_r_none()
            .child(mark)
            .child(
                div()
                    .max_w(px(260.))
                    .truncate()
                    .text_color(words)
                    .child(chip.label),
            )
            .says(tooltip)
            .on_click(cx.listener(move |this, _, _, cx| this.run_preview_row(click.clone(), cx)));
        let locale = glint_ui::locale(cx);
        let caret = glint_kit::button::Button::new(("agent-server-menu", index))
            .outline()
            .xsmall()
            .rounded_l_none()
            .border_l_0()
            .dropdown_caret(true)
            .accessibility_label(glint_l10n::tr!(locale, "More Actions"))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, cx| {
                let Some(view) = this.upgrade() else {
                    return menu;
                };
                let rows = view.read(cx).server_chip_rows(id, cx);
                for (row, action) in rows {
                    let this = this.clone();
                    menu = menu.item(PopupMenuItem::new(row.label).on_click(move |_, _, cx| {
                        let action = action.clone();
                        this.update(cx, |view, cx| view.run_preview_row(action, cx))
                            .ok();
                    }));
                }
                menu
            });
        div()
            .debug_selector(move || format!("agent-server-chip-{index}"))
            .flex()
            .flex_none()
            .child(main)
            .child(caret)
            .into_any_element()
    }
}

/// The Preview menu's items from `shown`, a row's click going to the chat `this`.
fn preview_menu_items(
    menu: PopupMenu,
    this: &WeakEntity<AgentView>,
    shown: PreviewMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu.min_w(px(220.)).max_w(px(super::MENU_WIDTH + 40.));
    let has_note = shown.note.is_some();
    if let Some(note) = shown.note {
        let note = SharedString::from(note);
        menu = menu.item(
            PopupMenuItem::element(move |_, cx| {
                glint_ui::menu::note(note.clone(), cx)
                    .debug_selector(|| "agent-preview-note".into())
                    .max_w(px(super::MENU_WIDTH))
            })
            .disabled(true),
        );
    }
    for (index, entry) in shown.entries.into_iter().enumerate() {
        if let Some((server, rows)) = entry.running {
            let glyph = match server.state {
                ServerState::Ready => IconName::CircleCheck,
                ServerState::Silent => IconName::CircleDashed,
                _ => IconName::LoaderCircle,
            };
            let this = this.clone();
            menu = menu.submenu_with_icon(
                Some(glyph.into()),
                entry.row.label.clone(),
                window,
                cx,
                move |mut sub, _, _| {
                    for (row, action) in rows.clone() {
                        sub = sub.item(row_item(&this, row, action));
                    }
                    sub
                },
            );
            continue;
        }
        let row = entry.row;
        let (label, description) = (
            SharedString::from(row.label.clone()),
            SharedString::from(row.description.clone()),
        );
        let dimmed = row.dimmed;
        let item = PopupMenuItem::element(move |_, cx| {
            described(label.clone(), description.clone(), cx)
                .id(("agent-preview-row", index))
                .max_w(px(super::MENU_WIDTH))
                .when_some(dimmed.clone(), |row, reason| {
                    row.tip(move |_, _| glint_ui::tooltip(reason.clone()))
                })
        })
        .icon(IconName::Play)
        .disabled(entry.click.is_none());
        menu = match entry.click {
            Some(action) => {
                let this = this.clone();
                menu.item(item.on_click(move |_, _, cx| {
                    let action = action.clone();
                    this.update(cx, |view, cx| view.run_preview_row(action, cx))
                        .ok();
                }))
            }
            None => menu.item(item),
        };
    }
    if !shown.end.is_empty() {
        if has_note && menu.is_empty() {
            // Only the note: nothing to set apart.
        } else {
            menu = menu.separator();
        }
        for (row, action) in shown.end {
            menu = menu.item(row_item(this, row, action));
        }
    }
    menu
}

/// A plain row of a preview menu, which does `action` for the chat `this`.
fn row_item(this: &WeakEntity<AgentView>, row: MenuRow, action: PreviewRow) -> PopupMenuItem {
    let glyph = match &action {
        PreviewRow::OpenInBrowser(_) => IconName::ExternalLink,
        PreviewRow::ShowLog(_) => IconName::ScrollText,
        PreviewRow::CopyUrl(_) => IconName::Copy,
        PreviewRow::Restart(_) => IconName::RotateCcw,
        PreviewRow::Stop(_) => IconName::CircleStop,
        PreviewRow::OpenFile(_) => IconName::File,
        PreviewRow::SetUp => IconName::Sparkles,
        PreviewRow::TrustFolder => IconName::Lock,
        PreviewRow::Start(_) => IconName::Play,
    };
    let this = this.clone();
    PopupMenuItem::new(row.label)
        .icon(glyph)
        .disabled(row.dimmed.is_some())
        .on_click(move |_, _, cx| {
            let action = action.clone();
            this.update(cx, |view, cx| view.run_preview_row(action, cx))
                .ok();
        })
}
