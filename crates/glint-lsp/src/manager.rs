//! All the servers of a workspace: one per known server and project root,
//! started when the first file in its languages opens, fed every open
//! document, restarted after a crash.
//!
//! - **Starting.** [`Manager::open`] starts the file's server if it is not
//!   running: found and spawned on a thread ([`Launcher`]), then every open
//!   document of its languages and root is opened in it.
//! - **Crashes.** A server that ends on its own after it had started is
//!   started again, after 0.5 s, 1 s, 2 s, 4 s, unless it crashed five times in
//!   three minutes (as VS Code's client does); then it stays down until
//!   [`Manager::restart`]. A server that could not start is not retried.
//! - **Settings.** [`Manager::set_config`] restarts the servers whose
//!   settings changed and stops those turned off.
//! - **Extensions.** [`Manager::set_catalog`] gives it the servers of the installed extensions;
//!   servers whose entry changed start again, and those gone stop.
//! - **Downloads.** A server whose program is an extension's download that
//!   is not there yet waits for it: the [`Fetcher`] the app gives fetches it
//!   on the server's thread, its progress is reported as the server's
//!   work ("Downloading 4.1 of 9.3 MB"), and the server starts when it is in
//!   place. A failed download is said once ([`ServerState::Unavailable`]); the
//!   server stays down until [`Manager::retry_download`] or
//!   [`Manager::restart`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use glint_platform::Platform;
use glint_platform::num::saturate;
use glint_text::{ChangeSet, Rope};

use crate::catalog::{
    self, Catalog, Download, Hooks, Located, Missing, ServerSettings, ServerSpec,
};
use crate::client::{Exit, Transport};
use crate::event::{Event, Progress, Remedy, ServerId, ServerState, Unavailable};
use crate::server::{Options, Server};
use crate::signal::{Events, lock};

/// Crashes allowed in [`CRASH_WINDOW`] before a server stays down.
const MAX_CRASHES: usize = 5;
const CRASH_WINDOW: Duration = Duration::from_secs(180);
/// How long a stopping server may take before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(2);
/// The token of a download's progress among a server's work.
pub const DOWNLOAD_TOKEN: &str = "glint/download";

/// Finds and starts servers. The system's ([`SystemLauncher`]) looks for
/// the program and spawns it; tests and screenshots use an in-process one.
pub trait Launcher: Send + Sync {
    /// Finds `spec`'s program for `file` in the project at `root`
    /// ([`catalog::locate`] on this machine, by default).
    fn locate(
        &self,
        spec: &ServerSpec,
        file: &Path,
        root: &Path,
        settings: &ServerSettings,
    ) -> Result<Located, Missing> {
        locate_on(spec, file, root, settings, &glint_lint::login_path())
    }

    /// Starts `located`, `spec`'s program, in `root`. The error is what to
    /// tell the person.
    fn spawn(
        &self,
        spec: &ServerSpec,
        located: &Located,
        root: &Path,
    ) -> Result<Transport, LaunchError>;

    /// How long a server that crashed for the `crashes`th time in three
    /// minutes stays down before it starts again: 0.5 s, then twice as long
    /// each time.
    fn pause_after(&self, crashes: usize) -> Duration {
        Duration::from_millis(500 << crashes.saturating_sub(1).min(3))
    }
}

/// [`catalog::locate`] on this machine, with `path` as `PATH`.
pub fn locate_on(
    spec: &ServerSpec,
    file: &Path,
    root: &Path,
    settings: &ServerSettings,
    path: &std::ffi::OsStr,
) -> Result<Located, Missing> {
    on_this_machine(path, |search| {
        catalog::locate(
            spec,
            file,
            root,
            settings,
            search,
            &glint_platform::is_executable,
        )
    })
}

/// [`catalog::find_program`] on this machine, with `PATH` as a terminal has it.
pub fn find_program(name: &str, root: &Path) -> Option<PathBuf> {
    on_this_machine(&glint_lint::login_path(), |search| {
        catalog::find_program(name, root, search, &glint_platform::is_executable)
    })
}

/// Runs `look` with where programs are on this machine, and `path` as `PATH`.
fn on_this_machine<T>(path: &std::ffi::OsStr, look: impl FnOnce(&catalog::Search<'_>) -> T) -> T {
    let pathext = std::env::var("PATHEXT").ok();
    let gopath = std::env::var_os("GOPATH");
    let home = dirs::home_dir();
    look(&catalog::Search {
        platform: Platform::native(),
        path,
        pathext: pathext.as_deref(),
        home: home.as_deref(),
        gopath: gopath.as_deref(),
    })
}

/// Finds a server as [`catalog::locate`] says and runs it in the project
/// root, with `PATH` as a terminal has it.
pub struct SystemLauncher;

/// Why a language server could not start.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    /// Starting the configured executable failed.
    #[error("Could not start {}: {source}", program.display())]
    Spawn {
        /// Executable selected by the launcher.
        program: PathBuf,
        /// Operating system failure.
        #[source]
        source: std::io::Error,
    },
    /// The in-process server could not start.
    #[error("{0}")]
    InProcess(#[from] std::io::Error),
}

impl Launcher for SystemLauncher {
    fn spawn(
        &self,
        spec: &ServerSpec,
        located: &Located,
        root: &Path,
    ) -> Result<Transport, LaunchError> {
        let path = glint_lint::login_path();
        log::info!(
            "{}: {} {:?}",
            spec.name,
            located.program.display(),
            located.args
        );
        let mut command = glint_platform::command(&located.program);
        command
            .args(&located.args)
            .current_dir(root)
            .envs(located.env.iter().map(|(name, value)| (name, value)))
            .env("PATH", catalog::path_for(&located.program, &path));
        Transport::spawn(command).map_err(|source| LaunchError::Spawn {
            program: located.program.clone(),
            source,
        })
    }
}

/// Why a download did not happen, as the [`Fetcher`] says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// Its source did not answer, or not with the file.
    Source {
        /// The host asked: `registry.npmjs.org`.
        host: String,
        /// Why.
        why: String,
    },
    /// What came does not match the checksum the manifest pins: deleted.
    Checksum,
    /// No build for this system (its name).
    NoBuild(String),
    /// It was stopped (the server is not wanted any more).
    Stopped,
    /// It could not be put in place: why.
    Failed(String),
}

/// Fetches an extension's download (the app does it, with
/// `glint-extensions`).
pub trait Fetcher: Send + Sync {
    /// Fetches `download` and returns where its program is. `progress`
    /// hears the bytes so far and the whole when known, and answers whether
    /// the download is still wanted.
    fn fetch(
        &self,
        download: &Download,
        progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    ) -> Result<PathBuf, FetchError>;
}

/// `bytes` in megabytes, one decimal: `4.1`.
fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000.0)
}

/// What the title bar says while a download runs: `Downloading 4.1 of 9.3
/// MB`.
fn download_progress(received: u64, total: Option<u64>, done: bool) -> Progress {
    let (message, percentage) = match total {
        Some(total) if total > 0 => (
            format!("{} of {} MB", megabytes(received), megabytes(total)),
            Some(saturate(received.min(total).saturating_mul(100) / total)),
        ),
        _ => (format!("{} MB", megabytes(received)), None),
    };
    Progress {
        token: DOWNLOAD_TOKEN.to_string(),
        title: Some("Downloading".to_string()),
        message: Some(message),
        percentage,
        done,
    }
}

/// The sentence for a download that failed, and what helps.
fn unavailable(spec: &ServerSpec, download: &Download, error: &FetchError) -> Unavailable {
    let (name, version) = (&spec.name, &download.version);
    let (message, remedy) = match error {
        FetchError::Source { host, why } => {
            // The host is said once: "from registry.npmjs.org: answered 503".
            let why = why
                .strip_prefix(host.as_str())
                .map(|rest| rest.trim_start_matches(':').trim_start())
                .filter(|rest| !rest.is_empty())
                .unwrap_or(why);
            (
                format!("Could not download {name} {version} from {host}: {why}."),
                Remedy::TryAgain,
            )
        }
        FetchError::Checksum => (
            format!(
                "The download of {name} {version} did not match its published checksum and \
                 was deleted."
            ),
            Remedy::TryAgain,
        ),
        FetchError::NoBuild(system) => (
            format!("{name} has no build for this system ({system})."),
            Remedy::None,
        ),
        FetchError::Stopped => (
            format!("The download of {name} {version} was stopped."),
            Remedy::TryAgain,
        ),
        FetchError::Failed(why) => (
            format!("Could not download {name} {version}: {why}."),
            Remedy::TryAgain,
        ),
    };
    Unavailable {
        message,
        extension: download.extension.clone(),
        remedy,
    }
}

/// What the person set (`glint.lsp.*`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// Each server's settings, by id.
    pub servers: HashMap<String, ServerSettings>,
}

impl Config {
    fn of(&self, id: &str) -> ServerSettings {
        self.servers.get(id).cloned().unwrap_or_default()
    }
}

/// A server's place: which server, for which project folder.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    spec: String,
    root: PathBuf,
}

enum SlotState {
    Launching,
    /// Its program is being downloaded: the bytes so far, and the whole.
    Downloading(u64, Option<u64>),
    Running(Server),
    /// Crashed; starts again after a pause.
    Waiting,
    /// Could not start, or crashed too often.
    Down(String),
    /// Turned off in the settings.
    Off,
}

struct Slot {
    id: ServerId,
    state: SlotState,
    crashes: Vec<Instant>,
    /// The program that runs, for people ("tsc 7.0.2 (TypeScript
    /// extension)"), once found.
    program: Option<String>,
    /// The files it runs from (its program, a script Node.js runs).
    files: Vec<PathBuf>,
    /// The extension whose download it waits for or failed on.
    download: Option<String>,
}

impl Slot {
    fn new(id: ServerId, state: SlotState, crashes: Vec<Instant>) -> Self {
        Self {
            id,
            state,
            crashes,
            program: None,
            files: Vec::new(),
            download: None,
        }
    }
}

struct Doc {
    language: String,
    root: PathBuf,
    text: Rope,
}

#[derive(Default)]
struct State {
    config: Config,
    catalog: Catalog,
    docs: HashMap<PathBuf, Doc>,
    slots: HashMap<Key, Slot>,
    ids: HashMap<ServerId, Key>,
}

struct Shared {
    events: Arc<Events<Event>>,
    launcher: Arc<dyn Launcher>,
    fetcher: Mutex<Option<Arc<dyn Fetcher>>>,
    hooks: Mutex<Option<Arc<dyn Hooks>>>,
    state: Mutex<State>,
    next_id: AtomicU32,
}

/// A server as the status bar shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// The session.
    pub id: ServerId,
    /// The server.
    pub spec: ServerSpec,
    /// Its project folder.
    pub root: PathBuf,
    /// What it is doing.
    pub state: StatusState,
    /// The program that runs and where it comes from, once found: `tsc
    /// 7.0.2 (TypeScript extension)`.
    pub program: Option<String>,
}

/// Where a server is, for the status bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusState {
    /// Being found, started or initialized.
    Starting,
    /// Its program is being downloaded: the bytes so far, and the whole.
    Downloading(u64, Option<u64>),
    /// Ready.
    Running,
    /// Crashed; starts again in a moment.
    Restarting,
    /// Down: why.
    Down(String),
    /// Turned off.
    Off,
}

/// The servers of a workspace. Dropping it stops them.
pub struct Manager {
    shared: Arc<Shared>,
}

impl Manager {
    /// A manager that reports to `events` and starts servers with `launcher`.
    pub fn new(events: Arc<Events<Event>>, launcher: Arc<dyn Launcher>) -> Self {
        Self {
            shared: Arc::new(Shared {
                events,
                launcher,
                fetcher: Mutex::new(None),
                hooks: Mutex::new(None),
                state: Mutex::new(State::default()),
                next_id: AtomicU32::new(1),
            }),
        }
    }

    /// What fetches extensions' downloads. Without one, a server waiting for
    /// a download says it could not be downloaded.
    pub fn set_fetcher(&self, fetcher: Arc<dyn Fetcher>) {
        *lock(&self.shared.fetcher) = Some(fetcher);
    }

    /// What asks the code of extensions. Without one, a server whose extension
    /// says what to run does not start.
    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        *lock(&self.shared.hooks) = Some(hooks);
    }

    /// The servers: Glint's with the installed extensions'. Servers whose entry changed start
    /// again; those gone stop; a document whose language now has a server starts it.
    pub fn set_catalog(&self, catalog: Catalog) {
        let mut state = lock(&self.shared.state);
        if state.catalog == catalog {
            return;
        }
        let old = std::mem::replace(&mut state.catalog, catalog);
        // Where a download's program is now (another window fetched it) is
        // no change to a server that runs.
        let without_program = |spec: Option<&ServerSpec>| {
            spec.cloned().map(|mut spec| {
                if let Some(download) = spec.download.as_mut() {
                    download.program = None;
                }
                spec
            })
        };
        let changed: Vec<Key> = state
            .slots
            .keys()
            .filter(|key| {
                without_program(old.by_id(&key.spec))
                    != without_program(state.catalog.by_id(&key.spec))
            })
            .cloned()
            .collect();
        for key in changed {
            self.shared.relaunch(&mut state, key);
        }
        let waiting: Vec<(Key, PathBuf)> = state
            .docs
            .iter()
            .filter_map(|(path, doc)| {
                let spec = state.catalog.for_language(&doc.language)?;
                let key = Key {
                    spec: spec.id.clone(),
                    root: doc.root.clone(),
                };
                (!state.slots.contains_key(&key)).then(|| (key, path.clone()))
            })
            .collect();
        for (key, path) in waiting {
            if !state.slots.contains_key(&key) {
                self.shared.launch(&mut state, key, &path);
            }
        }
    }

    /// The servers it knows now.
    pub fn catalog(&self) -> Catalog {
        lock(&self.shared.state).catalog.clone()
    }

    /// Tries again the servers that are down because the download of the
    /// extension `extension` failed (its notification's Try Again).
    pub fn retry_download(&self, extension: &str) {
        let mut state = lock(&self.shared.state);
        let keys: Vec<Key> = state
            .slots
            .iter()
            .filter(|(_, slot)| {
                slot.download.as_deref() == Some(extension)
                    && matches!(slot.state, SlotState::Down(_))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(slot) = state.slots.get_mut(&key) {
                slot.crashes.clear();
            }
            self.shared.relaunch(&mut state, key);
        }
    }

    /// Restarts the servers with these ids (an extension's folder read
    /// again), with a fresh crash budget.
    pub fn restart_servers(&self, ids: &[&str]) {
        let mut state = lock(&self.shared.state);
        let keys: Vec<Key> = state
            .slots
            .keys()
            .filter(|key| ids.contains(&key.spec.as_str()))
            .cloned()
            .collect();
        for key in keys {
            if let Some(slot) = state.slots.get_mut(&key) {
                slot.crashes.clear();
            }
            self.shared.relaunch(&mut state, key);
        }
    }

    /// The files the running servers run from: a download in use is not
    /// removed.
    pub fn files_in_use(&self) -> Vec<PathBuf> {
        lock(&self.shared.state)
            .slots
            .values()
            .filter(|slot| !matches!(slot.state, SlotState::Down(_) | SlotState::Off))
            .flat_map(|slot| slot.files.iter().cloned())
            .collect()
    }

    /// The settings. Servers whose settings changed start again; those
    /// turned off stop.
    pub fn set_config(&self, config: Config) {
        let mut state = lock(&self.shared.state);
        if state.config == config {
            return;
        }
        let changed: Vec<Key> = state
            .slots
            .keys()
            .filter(|key| state.config.of(&key.spec) != config.of(&key.spec))
            .cloned()
            .collect();
        state.config = config;
        for key in changed {
            self.shared.relaunch(&mut state, key);
        }
    }

    /// Opens `path` (LSP language id `language`, project `root`): its server
    /// starts if it is not running, and reads it.
    pub fn open(&self, path: &Path, language: &str, root: &Path, text: &Rope) {
        let mut state = lock(&self.shared.state);
        let Some(spec) = state.catalog.for_language(language) else {
            return;
        };
        let id = spec.id.clone();
        state.docs.insert(
            path.to_path_buf(),
            Doc {
                language: language.to_string(),
                root: root.to_path_buf(),
                text: text.clone(),
            },
        );
        let key = Key {
            spec: id,
            root: root.to_path_buf(),
        };
        match state.slots.get(&key).map(|slot| &slot.state) {
            Some(SlotState::Running(server)) => server.did_open(path, language, text),
            Some(_) => {}
            None => self.shared.launch(&mut state, key, path),
        }
    }

    /// `path` changed by `changes`, applied in order to the text it had.
    /// `current` is the document's text now: used whole when the changes do
    /// not apply (an edit was missed), never otherwise (the host's events
    /// may run behind the document).
    pub fn change(&self, path: &Path, changes: &[ChangeSet], current: &Rope) {
        let mut state = lock(&self.shared.state);
        let Some(doc) = state.docs.get_mut(path) else {
            return;
        };
        let mut text = doc.text.clone();
        let applies = changes.iter().all(|set| {
            let ok = set.validate(&text).is_ok();
            if ok {
                set.apply(&mut text);
            }
            ok
        });
        let (changes, after) = if applies {
            (changes, text)
        } else {
            log::debug!("lsp: {} out of step, sent whole", path.display());
            (&[][..], current.clone())
        };
        doc.text = after.clone();
        if let Some(server) = state.server_of(path) {
            server.did_change(path, changes, &after);
        }
    }

    /// `path` was replaced as a whole (reloaded from the disk).
    pub fn replace(&self, path: &Path, text: &Rope) {
        let mut state = lock(&self.shared.state);
        let Some(doc) = state.docs.get_mut(path) else {
            return;
        };
        doc.text = text.clone();
        if let Some(server) = state.server_of(path) {
            server.did_change(path, &[], text);
        }
    }

    /// `path` was saved.
    pub fn save(&self, path: &Path) {
        let state = lock(&self.shared.state);
        if let Some(server) = state.server_of(path) {
            server.did_save(path);
        }
    }

    /// `path` was closed.
    pub fn close(&self, path: &Path) {
        let mut state = lock(&self.shared.state);
        if let Some(server) = state.server_of(path) {
            server.did_close(path);
        }
        state.docs.remove(path);
    }

    /// Whether `path` is open here.
    pub fn is_open(&self, path: &Path) -> bool {
        lock(&self.shared.state).docs.contains_key(path)
    }

    /// The running server that reads `path`.
    pub fn server_for(&self, path: &Path) -> Option<Server> {
        lock(&self.shared.state).server_of(path).cloned()
    }

    /// The running server of session `id`.
    pub fn server(&self, id: ServerId) -> Option<Server> {
        let state = lock(&self.shared.state);
        let key = state.ids.get(&id)?;
        match &state.slots.get(key)?.state {
            SlotState::Running(server) if server.id() == id => Some(server.clone()),
            _ => None,
        }
    }

    /// The server of session `id`: its name and project folder.
    pub fn describe(&self, id: ServerId) -> Option<(ServerSpec, PathBuf)> {
        let state = lock(&self.shared.state);
        let key = state.ids.get(&id)?;
        Some((state.catalog.by_id(&key.spec)?.clone(), key.root.clone()))
    }

    /// Every server and where it is.
    pub fn statuses(&self) -> Vec<Status> {
        let state = lock(&self.shared.state);
        let mut out: Vec<Status> = state
            .slots
            .iter()
            .filter_map(|(key, slot)| {
                Some(Status {
                    id: slot.id,
                    spec: state.catalog.by_id(&key.spec)?.clone(),
                    root: key.root.clone(),
                    program: slot.program.clone(),
                    state: match &slot.state {
                        SlotState::Launching => StatusState::Starting,
                        SlotState::Downloading(received, total) => {
                            StatusState::Downloading(*received, *total)
                        }
                        SlotState::Running(server) if server.capabilities().is_none() => {
                            StatusState::Starting
                        }
                        SlotState::Running(_) => StatusState::Running,
                        SlotState::Waiting => StatusState::Restarting,
                        SlotState::Down(why) => StatusState::Down(why.clone()),
                        SlotState::Off => StatusState::Off,
                    },
                })
            })
            .collect();
        out.sort_by(|a, b| (&a.spec.name, &a.root).cmp(&(&b.spec.name, &b.root)));
        out
    }

    /// The status of `path`'s server.
    pub fn status_for(&self, path: &Path) -> Option<Status> {
        let key = {
            let state = lock(&self.shared.state);
            let doc = state.docs.get(path)?;
            let spec = state.catalog.for_language(&doc.language)?;
            Key {
                spec: spec.id.clone(),
                root: doc.root.clone(),
            }
        };
        self.statuses()
            .into_iter()
            .find(|status| status.spec.id == key.spec && status.root == key.root)
    }

    /// Stops every server and starts the ones open documents need, with a
    /// fresh crash budget ("Restart Language Servers").
    pub fn restart(&self) {
        let mut state = lock(&self.shared.state);
        let keys: Vec<Key> = state.slots.keys().cloned().collect();
        for key in keys {
            self.shared.relaunch(&mut state, key);
        }
    }

    /// Stops every server; documents stay known, and opening one starts its
    /// server again.
    pub fn stop_all(&self) {
        let mut state = lock(&self.shared.state);
        let slots: Vec<Slot> = state.slots.drain().map(|(_, slot)| slot).collect();
        state.ids.clear();
        drop(state);
        for slot in slots {
            if let SlotState::Running(server) = slot.state {
                stop_in_background(server);
            }
            self.shared.events.push(Event::State {
                server: slot.id,
                state: ServerState::Stopped,
            });
        }
    }

    /// Forgets every document and stops every server.
    pub fn clear(&self) {
        self.stop_all();
        lock(&self.shared.state).docs.clear();
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn stop_in_background(server: Server) {
    if let Err(error) = std::thread::Builder::new()
        .name("glint-lsp-stop".into())
        .spawn(move || server.stop(STOP_GRACE))
    {
        log::warn!("could not start a thread: {error}");
    }
}

impl State {
    fn server_of(&self, path: &Path) -> Option<&Server> {
        let doc = self.docs.get(path)?;
        let spec = self.catalog.for_language(&doc.language)?;
        let key = Key {
            spec: spec.id.clone(),
            root: doc.root.clone(),
        };
        match &self.slots.get(&key)?.state {
            SlotState::Running(server) => Some(server),
            _ => None,
        }
    }
}

impl Shared {
    fn next_id(&self) -> ServerId {
        ServerId(self.next_id.fetch_add(1, Ordering::SeqCst))
    }

    /// Stops `key`'s server (if any) and starts it again for its documents.
    fn relaunch(self: &Arc<Self>, state: &mut State, key: Key) {
        if let Some(slot) = state.slots.remove(&key) {
            state.ids.remove(&slot.id);
            if let SlotState::Running(server) = slot.state {
                stop_in_background(server);
            }
            self.events.push(Event::State {
                server: slot.id,
                state: ServerState::Stopped,
            });
        }
        let file = state
            .docs
            .iter()
            .find(|(_, doc)| {
                doc.root == key.root
                    && state
                        .catalog
                        .for_language(&doc.language)
                        .is_some_and(|spec| spec.id == key.spec)
            })
            .map(|(path, _)| path.clone());
        if let Some(file) = file {
            self.launch(state, key, &file);
        }
    }

    /// Finds and starts `key`'s server on a thread (`file`: where to look
    /// for the project's own install), fetching its download first when it
    /// is not there yet.
    fn launch(self: &Arc<Self>, state: &mut State, key: Key, file: &Path) {
        let Some(spec) = state.catalog.by_id(&key.spec).cloned() else {
            return;
        };
        let id = self.next_id();
        let settings = state.config.of(&spec.id);
        let crashes = state
            .slots
            .get(&key)
            .map(|slot| slot.crashes.clone())
            .unwrap_or_default();
        state.ids.insert(id, key.clone());
        if settings.enabled == Some(false) {
            state
                .slots
                .insert(key, Slot::new(id, SlotState::Off, crashes));
            return;
        }
        state
            .slots
            .insert(key.clone(), Slot::new(id, SlotState::Launching, crashes));
        self.events.push(Event::State {
            server: id,
            state: ServerState::Starting,
        });
        let shared = Arc::downgrade(self);
        let launcher = self.launcher.clone();
        let file = file.to_path_buf();
        if let Err(error) = std::thread::Builder::new()
            .name("glint-lsp-launch".into())
            .spawn(move || {
                let Some(found) = shared.upgrade().map(|shared| {
                    shared.find(id, &key, &spec, &file, &settings, launcher.as_ref())
                }) else {
                    return;
                };
                let mut spec = spec;
                if let (Ok(located), Some(shared)) = (&found, shared.upgrade()) {
                    shared.ask_options(&mut spec, located, &key.root);
                }
                let launched = found.and_then(|located| {
                    launcher
                        .spawn(&spec, &located, &key.root)
                        .map(|transport| (located, transport))
                        .map_err(|error| ServerState::Failed(error.to_string()))
                });
                if let Some(shared) = shared.upgrade() {
                    shared.launched(id, key, spec, settings, launched);
                }
            })
        {
            log::warn!("could not start a thread: {error}");
        }
    }

    /// Whether the launch `id` of `key` is still the one wanted.
    fn wanted(&self, id: ServerId, key: &Key) -> bool {
        lock(&self.state)
            .slots
            .get(key)
            .is_some_and(|slot| slot.id == id)
    }

    /// Finds `spec`'s program, fetching its download first when it is not
    /// there yet. The error is the state to report.
    fn find(
        &self,
        id: ServerId,
        key: &Key,
        spec: &ServerSpec,
        file: &Path,
        settings: &ServerSettings,
        launcher: &dyn Launcher,
    ) -> Result<Located, ServerState> {
        let needs_node = |download: Box<Download>| {
            ServerState::Unavailable(Unavailable {
                message: format!("{} needs Node.js.", spec.name),
                extension: download.extension,
                remedy: Remedy::InstallNode,
            })
        };
        let download = match launcher.locate(spec, file, &key.root, settings) {
            Ok(located) => return Ok(located),
            Err(Missing::NotFound(message)) => return Err(ServerState::Failed(message)),
            Err(Missing::NeedsNode(download)) => return Err(needs_node(download)),
            Err(Missing::Hook(hooked)) => {
                let asked = lock(&self.hooks).clone();
                return match asked {
                    Some(hooks) => hooks
                        .command(&hooked, &key.root)
                        .map(|command| Located::hooked(&hooked, command))
                        .map_err(|error| ServerState::Failed(error.to_string())),
                    None => Err(ServerState::Failed(format!(
                        "This Glint cannot run the code of the {} extension.",
                        hooked.extension_name
                    ))),
                };
            }
            Err(Missing::Download(download)) => *download,
        };
        if let Some(slot) = lock(&self.state).slots.get_mut(key).filter(|s| s.id == id) {
            slot.state = SlotState::Downloading(0, None);
            slot.download = Some(download.extension.clone());
        }
        let fetcher = lock(&self.fetcher).clone();
        let fetched = match fetcher {
            Some(fetcher) => {
                // Said whenever what the title bar shows changes (a tenth of
                // a megabyte): never dropped, so a download that stalls shows
                // how far it got.
                let mut last: Option<Progress> = None;
                let result = fetcher.fetch(&download, &mut |received, total| {
                    let wanted = {
                        let mut state = lock(&self.state);
                        match state.slots.get_mut(key).filter(|slot| slot.id == id) {
                            Some(slot) => {
                                slot.state = SlotState::Downloading(received, total);
                                true
                            }
                            None => false,
                        }
                    };
                    let progress = download_progress(received, total, false);
                    if last
                        .as_ref()
                        .is_none_or(|said| said.message != progress.message)
                    {
                        last = Some(progress.clone());
                        self.events.push(Event::Progress {
                            server: id,
                            progress,
                        });
                    }
                    wanted
                });
                self.events.push(Event::Progress {
                    server: id,
                    progress: download_progress(0, None, true),
                });
                result
            }
            None => Err(FetchError::Failed("this Glint cannot download it".into())),
        };
        let program = match fetched {
            Ok(program) => program,
            Err(FetchError::Stopped) if !self.wanted(id, key) => {
                return Err(ServerState::Stopped);
            }
            Err(error) => {
                return Err(ServerState::Unavailable(unavailable(
                    spec, &download, &error,
                )));
            }
        };
        lock(&self.state)
            .catalog
            .downloaded(&spec.id, program.clone());
        let mut spec = spec.clone();
        if let Some(download) = spec.download.as_mut() {
            download.program = Some(program);
        }
        match launcher.locate(&spec, file, &key.root, settings) {
            Ok(located) => Ok(located),
            Err(Missing::NotFound(message)) => Err(ServerState::Failed(message)),
            Err(Missing::NeedsNode(download)) => Err(needs_node(download)),
            // Its hook comes before a download, so neither is left to do.
            Err(Missing::Download(_) | Missing::Hook(_)) => Err(ServerState::Failed(format!(
                "{} {} was downloaded, but its program is not where it should be.",
                spec.name, download.version
            ))),
        }
    }

    /// Puts what the hooks of `spec`'s extension answer in the place of its
    /// manifest's defaults, when the program is the extension's.
    fn ask_options(&self, spec: &mut ServerSpec, located: &Located, root: &Path) {
        // The hooks run the extension's code: not with the lock held.
        let hooks = lock(&self.hooks).clone();
        if let Some(hooks) = hooks {
            catalog::ask_options(spec, located, hooks.as_ref(), root);
        }
    }

    fn launched(
        self: &Arc<Self>,
        id: ServerId,
        key: Key,
        spec: ServerSpec,
        settings: ServerSettings,
        launched: Result<(Located, Transport), ServerState>,
    ) {
        let mut state = lock(&self.state);
        // Stopped or restarted meanwhile: this launch is not wanted.
        let current = state.slots.get(&key).is_some_and(|slot| slot.id == id);
        let (located, transport) = match launched {
            Ok(launched) => launched,
            Err(ServerState::Stopped) => return,
            Err(failure) => {
                let why = match &failure {
                    ServerState::Unavailable(unavailable) => unavailable.message.clone(),
                    ServerState::Failed(message) => message.clone(),
                    other => format!("{other:?}"),
                };
                if current && let Some(slot) = state.slots.get_mut(&key) {
                    slot.state = SlotState::Down(why);
                }
                if current {
                    self.events.push(Event::State {
                        server: id,
                        state: failure,
                    });
                }
                return;
            }
        };
        let (server_settings, initialization_options) =
            catalog::options(&spec, &located, &key.root, &settings, Platform::native());
        let options = Options {
            name: spec.name.clone(),
            root: key.root.clone(),
            initialization_options,
            settings: server_settings,
        };
        let weak: Weak<Shared> = Arc::downgrade(self);
        let server = Server::start(
            id,
            options,
            transport,
            self.events.clone(),
            move |id, exit, crashed| {
                if let Some(shared) = weak.upgrade() {
                    shared.exited(id, exit, crashed);
                }
            },
        );
        if !current {
            stop_in_background(server);
            return;
        }
        for (path, doc) in &state.docs {
            if doc.root == key.root && spec.languages.contains(&doc.language) {
                server.did_open(path, &doc.language, &doc.text);
            }
        }
        if let Some(slot) = state.slots.get_mut(&key) {
            slot.program = Some(located.describe());
            slot.files = std::iter::once(located.program.clone())
                .chain(
                    located
                        .args
                        .first()
                        .map(PathBuf::from)
                        .filter(|script| script.is_absolute()),
                )
                .collect();
            slot.state = SlotState::Running(server);
        }
    }

    fn exited(self: &Arc<Self>, id: ServerId, exit: Exit, crashed: bool) {
        let mut state = lock(&self.state);
        let Some(key) = state.ids.get(&id).cloned() else {
            return;
        };
        let Some(slot) = state.slots.get_mut(&key) else {
            return;
        };
        if slot.id != id {
            return;
        }
        if !crashed {
            let why = match exit.stderr.lines().rev().find(|l| !l.trim().is_empty()) {
                Some(line) => line.trim().to_string(),
                None => "it stopped".to_string(),
            };
            slot.state = SlotState::Down(why);
            return;
        }
        let now = Instant::now();
        slot.crashes
            .retain(|at| now.duration_since(*at) < CRASH_WINDOW);
        slot.crashes.push(now);
        let count = slot.crashes.len();
        if count >= MAX_CRASHES {
            let message = format!(
                "it crashed {count} times in 3 minutes and was not started again; \"Restart Language Servers\" starts it"
            );
            slot.state = SlotState::Down(message.clone());
            self.events.push(Event::State {
                server: id,
                state: ServerState::Failed(message),
            });
            return;
        }
        slot.state = SlotState::Waiting;
        let pause = self.launcher.pause_after(count);
        let shared = Arc::downgrade(self);
        if let Err(error) = std::thread::Builder::new()
            .name("glint-lsp-restart".into())
            .spawn(move || {
                std::thread::sleep(pause);
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let mut state = lock(&shared.state);
                let waiting = state
                    .slots
                    .get(&key)
                    .is_some_and(|slot| slot.id == id && matches!(slot.state, SlotState::Waiting));
                if waiting {
                    let file = state
                        .docs
                        .iter()
                        .find(|(_, doc)| {
                            doc.root == key.root
                                && state
                                    .catalog
                                    .for_language(&doc.language)
                                    .is_some_and(|spec| spec.id == key.spec)
                        })
                        .map(|(path, _)| path.clone());
                    match file {
                        Some(file) => shared.launch(&mut state, key, &file),
                        None => {
                            state.slots.remove(&key);
                        }
                    }
                }
            })
        {
            log::warn!("could not start a thread: {error}");
        }
    }
}
