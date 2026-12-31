//! The code of extensions in Glint: which extensions have code, what asks it (a language server's
//! launch, a command), and what it asks Glint for (the document, edits, a notification, a pick
//! list, a download).
//!
//! `glint-extension-host` runs the code, each extension on a thread of its own; this module
//! gives it Glint. Nothing here runs code at start: [`sync`] only takes what the manifests
//! say, and an extension's component is read and compiled at its first call.
//!
//! What an extension asks for that needs the UI goes as an [`Ask`] to the main thread, which
//! answers over a channel; the extension's thread waits, the UI never does. A command acts in
//! the window it was run in, and so do its questions; a language server's hook, which no
//! window asked for, speaks in the window in front.

mod editing;
pub use editing::{EditRequest, EditSession};

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::SystemTime;

use anyhow::anyhow;
use futures_channel::mpsc::{UnboundedSender, unbounded};
use glint_editor::{Document, Editor};
use glint_extension_host::{
    CallError, Extension, ExtensionInfo, Host, HostOptions, Level, Origin, PickItem, Picture,
    Reply, ServiceError, Services, TextEdit, ViewFile, WASMTIME_VERSION,
};
use glint_extensions::glint::installed::Installed;
use glint_extensions::tools::Sources;
use glint_lsp::catalog::{HookCommand, HookError, Hooked, Hooks};
use glint_platform::num::saturate;
use glint_settings::SettingsStore;
use glint_settings::settings::ExtensionSettings;
use glint_text::{ChangeSet, Rope, RopeExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, Global, Task, WeakEntity, Window};
use serde_json::Value;

use crate::project_host::ProjectHost;
use glint_base::command_hub::CommandHub;
use glint_base::notifications::Notification;
use glint_base::{config, extensions};

/// Where an answer to an [`Ask`] goes. Dropped without one, the question was closed.
pub type Answer<T> = SyncSender<T>;

/// What an extension's code asks the main thread for.
enum Ask {
    Stopped,
    Projects(Answer<Vec<PathBuf>>),
    Document {
        extension: String,
        answer: Answer<Option<glint_extension_host::Document>>,
    },
    Edit {
        extension: String,
        path: PathBuf,
        /// The file's text, when the extension read it itself.
        read: Option<String>,
        edits: Vec<TextEdit>,
        answer: Answer<anyhow::Result<()>>,
    },
    Notify {
        extension: String,
        level: Level,
        message: String,
        buttons: Vec<String>,
        /// None without buttons: nothing waits.
        answer: Option<Answer<Option<u32>>>,
    },
    Pick {
        extension: String,
        title: String,
        items: Vec<PickItem>,
        answer: Answer<Option<u32>>,
    },
    Open {
        extension: String,
        path: PathBuf,
        /// The byte it asked for, and the place of that byte in the file on disk.
        place: Option<(u64, (u32, u32))>,
        answer: Answer<anyhow::Result<()>>,
    },
    /// What to fetch for a download: the extension as installed, and where from.
    Download {
        extension: String,
        answer: Answer<Option<Box<(Installed, Sources)>>>,
    },
    /// How far a download is, for the title bar; none when it ended.
    Progress {
        extension: String,
        text: Option<String>,
    },
    /// A hook failed and its server starts without it.
    Failed {
        extension: String,
        sentence: String,
    },
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The settings, read by extensions without the main thread.
type SharedSettings = Arc<Mutex<Arc<RwLock<SettingsStore>>>>;

/// Glint, as an extension's code sees it. Every method runs on the extension's own thread.
struct Bridge {
    asks: UnboundedSender<Ask>,
    settings: SharedSettings,
}

impl Bridge {
    /// Asks the main thread and waits; `None` when Glint quits or the question was closed.
    fn ask<T>(&self, ask: impl FnOnce(Answer<T>) -> Ask) -> Option<T> {
        let (answer, answered) = sync_channel(1);
        self.asks.unbounded_send(ask(answer)).ok()?;
        answered.recv().ok()
    }

    /// Tells the main thread, and goes on.
    fn tell(&self, ask: Ask) {
        if self.asks.unbounded_send(ask).is_err() {
            log::debug!("extensions: Glint is quitting");
        }
    }
}

impl Services for Bridge {
    fn stopped(&self, _: &str) {
        self.tell(Ask::Stopped);
    }

    fn log(&self, extension: &str, level: Level, message: &str) {
        match level {
            Level::Info => log::info!("{extension}: {message}"),
            Level::Warning => log::warn!("{extension}: {message}"),
            Level::Error => log::error!("{extension}: {message}"),
        }
    }

    fn setting(&self, _: &str, key: &str) -> Option<String> {
        let settings = Arc::clone(&lock(&self.settings));
        let store = settings.read().unwrap_or_else(PoisonError::into_inner);
        store.value(key).map(Value::to_string)
    }

    fn panel_setting(&self, _: &str, key: &str) -> Option<String> {
        let settings = Arc::clone(&lock(&self.settings));
        let store = settings.read().unwrap_or_else(PoisonError::into_inner);
        store.extension_user_value(key).map(Value::to_string)
    }

    fn download(&self, extension: &str, name: &str) -> Result<PathBuf, ServiceError> {
        use glint_extensions::glint::System;
        use glint_extensions::glint::download::{self, Cancel};
        let given = self.ask(|answer| Ask::Download {
            extension: extension.to_string(),
            answer,
        });
        let Some(Some(given)) = given else {
            return Err(format!("{extension} is not installed").into());
        };
        let (installed, sources) = *given;
        let wanted = installed
            .manifest
            .download(name)
            .ok_or_else(|| format!("{extension} has no download {name}"))?;
        let system = System::native()
            .ok_or_else(|| format!("no build for {}", std::env::consts::ARCH.to_uppercase()))?;
        if let Some(there) = download::fetched(wanted, system, &installed.downloads) {
            return Ok(there.dir);
        }
        let mut said = String::new();
        let fetched = download::fetch(
            wanted,
            system,
            &installed.downloads,
            &sources,
            &mut |at| {
                let text = progress_text(&installed.manifest.name, at.received, at.total);
                // The title bar changes with each tenth of a megabyte, not each packet.
                if text != said {
                    said.clone_from(&text);
                    self.tell(Ask::Progress {
                        extension: extension.to_string(),
                        text: Some(text),
                    });
                }
            },
            &Cancel::default(),
        );
        self.tell(Ask::Progress {
            extension: extension.to_string(),
            text: None,
        });
        Ok(fetched?.dir)
    }

    fn which(&self, project: &Path, name: &str) -> Option<PathBuf> {
        glint_lsp::find_program(name, project)
    }

    fn projects(&self) -> Vec<PathBuf> {
        self.ask(Ask::Projects).unwrap_or_default()
    }

    fn active_document(&self, extension: &str) -> Option<glint_extension_host::Document> {
        self.ask(|answer| Ask::Document {
            extension: extension.to_string(),
            answer,
        })
        .flatten()
    }

    fn apply_edits(
        &self,
        extension: &str,
        path: &Path,
        read: Option<&str>,
        edits: &[TextEdit],
    ) -> Result<(), ServiceError> {
        let done = self.ask(|answer| Ask::Edit {
            extension: extension.to_string(),
            path: path.to_path_buf(),
            read: read.map(str::to_string),
            edits: edits.to_vec(),
            answer,
        });
        Ok(done.unwrap_or_else(|| Err(anyhow!("Glint is quitting")))?)
    }

    fn notify(
        &self,
        extension: &str,
        level: Level,
        message: &str,
        buttons: &[String],
    ) -> Option<u32> {
        let ask = |answer| Ask::Notify {
            extension: extension.to_string(),
            level,
            message: message.to_string(),
            buttons: buttons.to_vec(),
            answer,
        };
        if buttons.is_empty() {
            self.tell(ask(None));
            return None;
        }
        self.ask(|answer| ask(Some(answer))).flatten()
    }

    fn pick(&self, extension: &str, title: &str, items: &[PickItem]) -> Option<u32> {
        self.ask(|answer| Ask::Pick {
            extension: extension.to_string(),
            title: title.to_string(),
            items: items.to_vec(),
            answer,
        })
        .flatten()
    }

    fn open(&self, extension: &str, path: &Path, offset: Option<u64>) -> Result<(), ServiceError> {
        let cannot = |error| anyhow!("cannot open {}: {error}", path.display());
        // A pipe or a device could hold this thread for good.
        if !std::fs::metadata(path).map_err(cannot)?.is_file() {
            return Err(format!("cannot open {}: it is not a file", path.display()).into());
        }
        let place = match offset {
            Some(offset) => {
                let file = std::fs::File::open(path).map_err(cannot)?;
                Some((offset, place_in(file, offset).map_err(cannot)?))
            }
            None => None,
        };
        let done = self.ask(|answer| Ask::Open {
            extension: extension.to_string(),
            path: path.to_path_buf(),
            place,
            answer,
        });
        Ok(done.unwrap_or_else(|| Err(anyhow!("Glint is quitting")))?)
    }
}

/// "Lua Tools · Downloading 4.1 of 9.3 MB", as a server's download reads.
fn progress_text(name: &str, received: u64, total: Option<u64>) -> String {
    let megabytes = |bytes: u64| format!("{:.1}", bytes as f64 / 1_000_000.0);
    match total.filter(|total| *total > 0) {
        Some(total) => format!(
            "{name} · Downloading {} of {} MB",
            megabytes(received),
            megabytes(total)
        ),
        None => format!("{name} · Downloading {} MB", megabytes(received)),
    }
}

/// The row and the byte column of the byte `offset` of `file`, as the editor counts them: its
/// text there has no byte order mark. Past the end, the end. Only what is before the byte is
/// read, and none of it is kept.
fn place_in(file: impl Read, offset: u64) -> std::io::Result<(u32, u32)> {
    const MARK: &[u8] = b"\xef\xbb\xbf";
    let mut file = file.take(offset);
    let mut start = Vec::new();
    file.by_ref()
        .take(MARK.len() as u64)
        .read_to_end(&mut start)?;
    let start = if start == MARK { &[] } else { start.as_slice() };
    let mut file = start.chain(file);
    let (mut row, mut column) = (0_u32, 0_u32);
    let mut block = [0; 16 * 1024];
    loop {
        let read = match file.read(&mut block) {
            Ok(0) => return Ok((row, column)),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        for byte in &block[..read] {
            if *byte == b'\n' {
                row = row.saturating_add(1);
                column = 0;
            } else {
                column = column.saturating_add(1);
            }
        }
    }
}

/// One extension's running code.
struct Live {
    extension: Arc<Extension>,
    /// Its component's size and time when it was taken: a folder extension built again runs
    /// its new code at the next call.
    stamp: Option<(SystemTime, u64)>,
}

/// The engine and what runs in it, made at the first call.
struct Running {
    options: HostOptions,
    host: Option<Host>,
    live: HashMap<String, Live>,
}

/// What the threads that call extensions share: the main thread only changes `infos`.
struct Shared {
    /// The extensions with code that are on, by id.
    infos: Mutex<HashMap<String, ExtensionInfo>>,
    running: Mutex<Running>,
    bridge: Arc<Bridge>,
}

impl Shared {
    /// The extension `id`, ready to be called: the first time, this starts the engine (never
    /// on the main thread). None of its code runs before the call.
    fn extension(&self, id: &str, name: &str) -> anyhow::Result<Arc<Extension>> {
        let gone = || anyhow!("The {name} extension is off or uninstalled.");
        let info = lock(&self.infos).get(id).cloned().ok_or_else(gone)?;
        let stamp = std::fs::metadata(info.dir.join(&info.wasm))
            .ok()
            .and_then(|file| Some((file.modified().ok()?, file.len())));
        let mut running = lock(&self.running);
        if let Some(live) = running.live.get(id)
            && *live.extension.info() == info
            && live.stamp == stamp
        {
            return Ok(live.extension.clone());
        }
        if running.host.is_none() {
            let services: Arc<dyn Services> = self.bridge.clone();
            let host = Host::with_options(services, running.options.clone()).map_err(|error| {
                let sentence = format!("Glint cannot run extensions' code: {error}");
                anyhow::Error::new(error).context(sentence)
            })?;
            running.host = Some(host);
        }
        let Some(host) = &running.host else {
            return Err(gone());
        };
        let extension = Arc::new(host.extension(info));
        running.live.insert(
            id.to_string(),
            Live {
                extension: extension.clone(),
                stamp,
            },
        );
        Ok(extension)
    }

    /// Calls `extension` and waits for its answer; the error is a sentence for the person.
    fn call<T>(
        &self,
        id: &str,
        name: &str,
        call: impl FnOnce(&Extension) -> Reply<T>,
    ) -> anyhow::Result<T> {
        let extension = self.extension(id, name)?;
        call(&extension).wait().map_err(|error: CallError| {
            let sentence = error.sentence(name);
            anyhow::Error::new(error).context(sentence)
        })
    }

    /// The picture of `file` in the view `view` of the extension `id`; waits for it.
    fn draw(&self, id: &str, name: &str, view: &str, file: ViewFile) -> Result<Picture, NoPicture> {
        if !lock(&self.infos).contains_key(id) {
            return Err(NoPicture::Off(format!(
                "The {name} extension is off or uninstalled."
            )));
        }
        let extension = self
            .extension(id, name)
            .map_err(|error| NoPicture::Failed(error.to_string()))?;
        extension
            .draw(view, file)
            .wait()
            .map_err(|error| NoPicture::from_call(name, error))
    }

    /// Lets go of the code of extensions that are off or changed, and removes the compiled
    /// code of those not in `installed`.
    fn prune(&self, installed: &HashSet<String>) {
        let infos = lock(&self.infos).clone();
        let mut running = lock(&self.running);
        running
            .live
            .retain(|id, live| infos.get(id) == Some(live.extension.info()));
        let Some(cache) = running.options.cache.as_deref() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(cache.join(WASMTIME_VERSION)) else {
            return;
        };
        for entry in entries.flatten() {
            if !installed.contains(entry.file_name().to_string_lossy().as_ref())
                && let Err(error) = std::fs::remove_dir_all(entry.path())
            {
                log::warn!("cannot remove {}: {error}", entry.path().display());
            }
        }
    }
}

/// What language servers ask (called on a server's launch thread).
struct ServerQuestions(Arc<Shared>);

impl ServerQuestions {
    /// An options hook's answer; a failure is said, and the server starts without it.
    fn options(
        &self,
        hooked: &Hooked,
        call: impl FnOnce(&Extension) -> Reply<Option<Value>>,
    ) -> Option<Value> {
        self.0
            .call(&hooked.extension, &hooked.extension_name, call)
            .unwrap_or_else(|error| {
                self.0.bridge.tell(Ask::Failed {
                    extension: hooked.extension.clone(),
                    sentence: error.to_string(),
                });
                None
            })
    }
}

impl Hooks for ServerQuestions {
    fn command(&self, hooked: &Hooked, root: &Path) -> Result<HookCommand, HookError> {
        let command = self
            .0
            .call(&hooked.extension, &hooked.extension_name, |extension| {
                extension.language_server_command(&hooked.server, root)
            })?;
        Ok(HookCommand {
            program: command.program,
            args: command.args,
            env: command.env,
        })
    }

    fn initialization_options(&self, hooked: &Hooked, root: &Path) -> Option<Value> {
        self.options(hooked, |extension| {
            extension.initialization_options(&hooked.server, root)
        })
    }

    fn workspace_configuration(&self, hooked: &Hooked, root: &Path) -> Option<Value> {
        self.options(hooked, |extension| {
            extension.workspace_configuration(&hooked.server, root)
        })
    }
}

/// What an extension's code may ask of a project window. Asked of one that is gone, nothing
/// happens.
pub trait ExtensionWindow {
    /// Whether it is still there.
    fn is_open(&self) -> bool;
    /// The host of its folder.
    fn host(&self, cx: &App) -> Option<Entity<ProjectHost>>;
    /// The editor in front.
    fn active_editor(&self, cx: &App) -> Option<Entity<Editor>>;
    /// Shows a notification.
    fn notify(&self, notification: Notification, cx: &mut App);
    /// Shows what the extension named `name` says. With `answer` it is a question: the button
    /// pressed goes there, or nothing when the notification is closed.
    fn say(
        &self,
        name: &str,
        level: Level,
        message: String,
        buttons: Vec<String>,
        answer: Option<Answer<Option<u32>>>,
        cx: &mut App,
    );
    /// Shows a pick list of the extension named `name`, in place of another one.
    fn pick(
        &self,
        name: String,
        title: String,
        items: Vec<PickItem>,
        answer: Answer<Option<u32>>,
        window: &mut Window,
        cx: &mut App,
    );
    /// Opens `path`, with the caret at `place` (row and byte column).
    fn open(&self, path: &Path, place: Option<(u32, u32)>, window: &mut Window, cx: &mut App);
}

/// A window and what an extension's code may ask of it.
type Asked = (AnyWindowHandle, Rc<dyn ExtensionWindow>);

/// How the window in front is found, for an extension that no window asked
/// (`glint_app::app::init` gives it).
pub struct FrontWindow(pub fn(&App) -> Option<Asked>);

impl Global for FrontWindow {}

/// A command waiting for its turn, or running.
struct Run {
    command: String,
    args: Value,
    window: AnyWindowHandle,
    asker: Rc<dyn ExtensionWindow>,
}

/// A document an extension was given, and its text then.
struct Given {
    document: WeakEntity<Document>,
    text: Rope,
    /// The same text as the extension has it, when it read the file from the disk itself: its
    /// offsets are of this.
    raw: Option<String>,
}

/// Extensions' code in this Glint (a GPUI global).
struct ExtensionCode {
    shared: Arc<Shared>,
    settings: SharedSettings,
    /// Each extension's commands in the order they were run: it runs one at a time, the
    /// first.
    commands: HashMap<String, VecDeque<Run>>,
    /// A shared channel while any of the extension's tabs edits its file.
    edits: HashMap<String, std::rc::Weak<editing::Queue>>,
    /// What the running command was given, by extension and path.
    given: HashMap<(String, PathBuf), Given>,
    /// The ids of the extensions installed, on or off: only theirs is compiled code kept.
    installed: HashSet<String>,
    /// The failures of hooks that were said.
    said: HashSet<(String, String)>,
    /// Where each extension's download shows in the title bar.
    progress: HashMap<String, WeakEntity<ProjectHost>>,
    _pump: Task<()>,
}

impl Global for ExtensionCode {}

fn state(cx: &mut App) -> &mut ExtensionCode {
    if !cx.has_global::<ExtensionCode>() {
        let (asks, mut asked) = unbounded();
        let store = store(cx);
        let settings: SharedSettings = Arc::new(Mutex::new(store));
        let options = HostOptions {
            // Where installing keeps what it compiled. An in-memory configuration (screenshots)
            // has no folder of extensions, and leaves nothing on disk.
            cache: extensions::glint_extensions_dir(cx)
                .map(|root| glint_extensions::glint::installed::compiled_folder(&root)),
            ..HostOptions::default()
        };
        let shared = Arc::new(Shared {
            infos: Mutex::default(),
            running: Mutex::new(Running {
                options,
                host: None,
                live: HashMap::new(),
            }),
            bridge: Arc::new(Bridge {
                asks,
                settings: settings.clone(),
            }),
        });
        let pump = cx.spawn(async move |cx| {
            while let Ok(ask) = asked.recv().await {
                cx.update(|cx| answer(ask, cx));
            }
        });
        cx.set_global(ExtensionCode {
            shared,
            settings,
            edits: HashMap::new(),
            commands: HashMap::new(),
            given: HashMap::new(),
            installed: HashSet::new(),
            said: HashSet::new(),
            progress: HashMap::new(),
            _pump: pump,
        });
    }
    cx.global_mut::<ExtensionCode>()
}

fn store(cx: &App) -> Arc<RwLock<SettingsStore>> {
    cx.try_global::<config::AppConfig>().map_or_else(
        || Arc::new(RwLock::new(SettingsStore::new())),
        config::AppConfig::shared_settings,
    )
}

/// Runs extensions with `options` from now on (tests: their own limits and cache folder).
pub fn set_options(options: HostOptions, cx: &mut App) {
    let mut running = lock(&state(cx).shared.running);
    *running = Running {
        options,
        host: None,
        live: HashMap::new(),
    };
}

/// Where the compiled code of the extension `id` came from; `None` before its first call.
pub fn origin(id: &str, cx: &App) -> Option<Origin> {
    let code = cx.try_global::<ExtensionCode>()?;
    lock(&code.shared.running).live.get(id)?.extension.origin()
}

/// Whether the code of the extension `id` is compiled and ready, or could not be made ready: false
/// while its first call prepares it. Never waits for that.
pub fn is_prepared(id: &str, cx: &App) -> bool {
    let Some(code) = cx.try_global::<ExtensionCode>() else {
        return false;
    };
    match code.shared.running.try_lock() {
        Ok(running) => running
            .live
            .get(id)
            .is_some_and(|live| live.extension.origin().is_some()),
        Err(_) => false,
    }
}

/// Whether the code of the extension `id` was stopped three times and stays off until Glint
/// restarts. Never waits.
pub fn is_off(id: &str, cx: &App) -> bool {
    cx.try_global::<ExtensionCode>().is_some_and(|code| {
        let running = code.shared.running.try_lock();
        running.is_ok_and(|running| running.live.get(id).is_some_and(|l| l.extension.is_off()))
    })
}

/// Delivery needs a positive result. If the component is being replaced
/// or the engine is busy changing registrations, decline the stale send.
pub fn running_for_reply(id: &str, cx: &App) -> bool {
    cx.try_global::<ExtensionCode>().is_some_and(|code| {
        code.shared.running.try_lock().is_ok_and(|running| {
            running
                .live
                .get(id)
                .is_some_and(|live| !live.extension.is_off())
        })
    })
}

/// Why an extension gave no picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoPicture {
    /// The extension says so itself: its sentence (a file that is not a drawing).
    Said(String),
    /// Its code was stopped while it drew, for its time, its memory or a crash. The next call may
    /// do better.
    Stopped(String),
    /// Its code does not run any more: it is uninstalled or turned off, or was stopped three times.
    /// The sentence says which.
    Off(String),
    /// It cannot run in this Glint, or gave something that is no picture.
    Failed(String),
}

impl NoPicture {
    fn from_call(name: &str, error: CallError) -> Self {
        let sentence = error.sentence(name);
        match error {
            CallError::Failed(said) => Self::Said(said),
            CallError::Off | CallError::Stopped { off: true, .. } => Self::Off(sentence),
            CallError::Stopped { off: false, .. } => Self::Stopped(sentence),
            _ => Self::Failed(sentence),
        }
    }

    /// The sentence for the person.
    pub fn sentence(&self) -> &str {
        match self {
            Self::Said(text) | Self::Stopped(text) | Self::Off(text) | Self::Failed(text) => text,
        }
    }
}

/// The picture the extension `id`, called `name`, draws of `text`, the file `file`'s, in its view
/// `view`. The main thread waits for nothing: neither the text nor the picture is copied on it.
pub fn draw(
    (id, name): (&str, &str),
    view: &str,
    (file, text): (String, Rope),
    dark: bool,
    cx: &mut App,
) -> Task<Result<Picture, NoPicture>> {
    let shared = state(cx).shared.clone();
    let (id, name, view) = (id.to_string(), name.to_string(), view.to_string());
    let (done, drawn) = futures_channel::oneshot::channel();
    // A thread of its own: a drawing can take ten seconds, and waits for the extension's command
    // before it, which may be asking the person something.
    let started = std::thread::Builder::new()
        .name(format!("drawing of {id}"))
        .spawn(move || {
            let file = ViewFile {
                name: file,
                text: text.to_string(),
                dark,
            };
            if done.send(shared.draw(&id, &name, &view, file)).is_err() {
                log::debug!("extensions: nobody waits for this picture");
            }
        });
    cx.background_spawn(async move {
        match started {
            Ok(_) => drawn
                .await
                .unwrap_or_else(|_| Err(NoPicture::Failed("Glint is quitting".to_string()))),
            Err(error) => Err(NoPicture::Failed(format!(
                "Glint cannot start a thread: {error}"
            ))),
        }
    })
}

/// Asks an installed extension to project one snapshot into a native panel.
/// Do not wait on the executor. The extension's thread might still be in
/// a foreground command which is waiting for the person.
pub fn update_panel(
    extension: &str,
    name: &str,
    panel: &str,
    input: Value,
    snapshot: std::sync::Weak<()>,
    cx: &mut App,
) -> Task<anyhow::Result<Value>> {
    let shared = state(cx).shared.clone();
    let offered = lock(&shared.infos).get(extension).cloned();
    let (extension, name, panel) = (extension.to_owned(), name.to_owned(), panel.to_owned());
    let (done, reply) = futures_channel::oneshot::channel();
    let started = std::thread::Builder::new()
        .name(format!("panel of {extension}"))
        .spawn(move || {
            let result = shared.call(&extension, &name, |it| {
                let same = offered.as_ref() == Some(it.info());
                // A command may hold this extension's thread while the
                // project closes, the registration changes or access ends.
                it.update_panel_while(&panel, input, move || same && snapshot.strong_count() > 0)
            });
            if done.send(result).is_err() {
                log::debug!("extensions: this panel is no longer active");
            }
        });
    cx.background_spawn(async move {
        started?;
        reply.await?
    })
}

/// What a project's language servers ask extensions through.
pub fn hooks(cx: &mut App) -> Arc<dyn Hooks> {
    Arc::new(ServerQuestions(state(cx).shared.clone()))
}

/// Follows Glint's extensions as last read, and which are off: what their code may be asked.
/// Runs none of their code.
pub fn sync(cx: &mut App) {
    let listed = extensions::glint_extensions(cx);
    // Most people have none: nothing starts for them, and nothing changes.
    let infos: HashMap<String, ExtensionInfo> = extensions::switched_on(&listed, cx)
        .into_iter()
        .filter_map(|extension| extension.manifest.code_info(&extension.dir))
        .map(|info| (info.id.clone(), info))
        .collect();
    if !infos.is_empty() || cx.has_global::<ExtensionCode>() {
        let store = store(cx);
        let code = state(cx);
        *lock(&code.settings) = store;
        let changed = {
            let mut now = lock(&code.shared.infos);
            let changed = *now != infos;
            *now = infos;
            changed
        };
        let ids: HashSet<String> = listed.iter().map(|l| l.record.id.clone()).collect();
        if changed || code.installed != ids {
            // An extension that changed may fail anew, and says so.
            code.said.clear();
            code.installed.clone_from(&ids);
            let shared = code.shared.clone();
            cx.background_spawn(async move { shared.prune(&ids) })
                .detach();
        }
    }
}

/// The settings sections of the extensions that are on in the window of the project at
/// `root`, for its Settings.
pub fn settings_sections(
    root: Option<&Path>,
    cx: &App,
) -> Vec<glint_tools::settings_view::ExtensionSection> {
    let off = extensions::disabled_for(root, cx);
    extensions::glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .map(|extension| &extension.manifest)
        .filter(|manifest| !manifest.configuration.is_empty() && !off.contains(&manifest.id))
        .map(|manifest| glint_tools::settings_view::ExtensionSection {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            settings: ExtensionSettings::new(
                manifest
                    .configuration
                    .iter()
                    .map(|key| (key.key.clone(), key.schema.clone())),
            ),
        })
        .collect()
}

/// The settings `keys` changed: the servers of an extension that has one of them, and whose
/// code answers for them, start again, since it may answer otherwise now.
pub fn settings_changed(keys: &[&str], cx: &mut App) {
    if keys.is_empty() {
        return;
    }
    let servers: Vec<String> = extensions::glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .map(|extension| &extension.manifest)
        .filter(|manifest| {
            manifest
                .configuration
                .iter()
                .any(|key| keys.contains(&key.key.as_str()))
        })
        .flat_map(|manifest| &manifest.language_servers)
        .filter(|server| !server.hooks.is_empty())
        .map(|server| server.id.clone())
        .collect();
    if servers.is_empty() {
        return;
    }
    let ids: Vec<&str> = servers.iter().map(String::as_str).collect();
    for host in ProjectHost::all(cx) {
        host.read(cx).lsp_restart_servers(&ids);
    }
}

/// Runs the extension command `command` with `args` for the window `asker`, after the
/// commands of its extension that were run before.
pub fn run_command(
    command: &str,
    args: Value,
    asker: Rc<dyn ExtensionWindow>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(extension) = cx
        .global::<CommandHub>()
        .extension_commands()
        .iter()
        .find(|known| known.id == command)
        .map(|known| known.extension.clone())
    else {
        return;
    };
    let run = Run {
        command: command.to_string(),
        args,
        window: window.window_handle(),
        asker,
    };
    let waiting = state(cx).commands.entry(extension.clone()).or_default();
    waiting.push_back(run);
    if waiting.len() == 1 {
        run_next(extension, cx);
    }
}

/// Runs the first of the commands of `extension` that wait.
fn run_next(extension: String, cx: &mut App) {
    let name = name_of(&extension, cx);
    let code = state(cx);
    let Some((command, args)) = code
        .commands
        .get(&extension)
        .and_then(VecDeque::front)
        .map(|run| (run.command.clone(), run.args.clone()))
    else {
        code.commands.remove(&extension);
        return;
    };
    let shared = code.shared.clone();
    let (done, ended) = futures_channel::oneshot::channel();
    // A thread of its own: a command waits for the person as long as they like, and the
    // background threads have other work.
    let started = std::thread::Builder::new()
        .name(format!("command of {extension}"))
        .spawn({
            let extension = extension.clone();
            move || {
                let result = shared.call(&extension, &name, |extension| {
                    extension.run_command(&command, &args)
                });
                if done.send(result).is_err() {
                    log::debug!("extensions: Glint is quitting");
                }
            }
        });
    cx.spawn(async move |cx| {
        let result = match started {
            Ok(_) => ended.await.unwrap_or(Ok(())),
            Err(error) => Err(anyhow!("Glint cannot start a thread: {error}")),
        };
        cx.update(|cx| {
            if let Err(error) = result {
                say(&extension, Notification::error(error.to_string()), cx);
            }
            let code = state(cx);
            code.given.retain(|(of, _), _| *of != extension);
            if let Some(waiting) = code.commands.get_mut(&extension) {
                waiting.pop_front();
            }
            run_next(extension, cx);
        });
    })
    .detach();
}

/// The name of the extension `id` as people read it.
fn name_of(id: &str, cx: &App) -> String {
    extensions::glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .find(|extension| extension.manifest.id == id)
        .map_or_else(
            || id.to_string(),
            |extension| extension.manifest.name.clone(),
        )
}

/// The window `extension` speaks in: the one its running command was run in, else the one in
/// front.
fn window_of(extension: &str, cx: &mut App) -> Option<Asked> {
    let running = state(cx)
        .commands
        .get(extension)
        .and_then(VecDeque::front)
        .map(|run| (run.window, run.asker.clone()));
    match running {
        // Its window was closed: nobody is there to be asked.
        Some((window, asker)) => asker.is_open().then_some((window, asker)),
        None => (cx.try_global::<FrontWindow>()?.0)(cx),
    }
}

/// Does `act` in the window `extension` speaks in; `None` without one.
fn in_window<T>(
    extension: &str,
    cx: &mut App,
    act: impl FnOnce(&dyn ExtensionWindow, &mut Window, &mut App) -> T,
) -> Option<T> {
    let (window, asker) = window_of(extension, cx)?;
    window
        .update(cx, |_, window, cx| act(&*asker, window, cx))
        .ok()
}

fn say(extension: &str, notification: Notification, cx: &mut App) {
    let said = in_window(extension, cx, |asker, _, cx| {
        asker.notify(notification.clone(), cx)
    });
    if said.is_none() {
        log::warn!("{extension}: {}", notification.title);
    }
}

/// Sends an answer. The extension may be gone already (it was uninstalled, or Glint quits).
fn reply<T>(answer: &Answer<T>, value: T) {
    if answer.try_send(value).is_err() {
        log::debug!("extensions: nobody waits for this answer");
    }
}

/// Answers what an extension's code asked for.
fn answer(ask: Ask, cx: &mut App) {
    match ask {
        Ask::Stopped => glint_base::panel::sources_changed(cx),
        Ask::Projects(answer) => reply(&answer, glint_base::windows::open_roots(cx)),
        Ask::Document { extension, answer } => {
            let document = active_document(&extension, cx);
            reply(&answer, document);
        }
        Ask::Edit {
            extension,
            path,
            read,
            edits,
            answer,
        } => {
            let result = apply_edits(&extension, &path, read, edits, cx);
            reply(&answer, result);
        }
        Ask::Notify {
            extension,
            level,
            message,
            buttons,
            answer,
        } => {
            let name = name_of(&extension, cx);
            // Without a window the answer is dropped, which closes the question.
            in_window(&extension, cx, |asker, _, cx| {
                asker.say(&name, level, message, buttons, answer, cx)
            });
        }
        Ask::Pick {
            extension,
            title,
            items,
            answer,
        } => {
            let name = name_of(&extension, cx);
            in_window(&extension, cx, |asker, window, cx| {
                asker.pick(name, title, items, answer, window, cx)
            });
        }
        Ask::Open {
            extension,
            path,
            place,
            answer,
        } => {
            let place = place.map(|(offset, on_disk)| {
                given_place(&extension, &path, offset, cx).unwrap_or(on_disk)
            });
            let opened = in_window(&extension, cx, |asker, window, cx| {
                asker.open(&path, place, window, cx)
            });
            reply(&answer, opened.ok_or_else(|| anyhow!("no window is open")));
        }
        Ask::Download { extension, answer } => {
            let sources = extensions::download_sources(cx);
            let installed = extensions::glint_extensions(cx)
                .iter()
                .filter_map(|listed| listed.extension.as_ref().ok())
                .find(|installed| installed.manifest.id == extension)
                .cloned();
            reply(
                &answer,
                installed.map(|installed| Box::new((installed, sources))),
            );
        }
        Ask::Progress { extension, text } => {
            // The end goes where the start went, whichever window is in front by then. A
            // project closed meanwhile shows nothing any more: the window in front does.
            let shown = state(cx).progress.remove(&extension);
            let mut host = shown.and_then(|host| host.upgrade());
            if host.is_none() && text.is_some() {
                host = window_of(&extension, cx).and_then(|(_, asker)| asker.host(cx));
            }
            let Some(host) = host else { return };
            if text.is_some() {
                let host = host.downgrade();
                state(cx).progress.insert(extension.clone(), host);
            }
            host.update(cx, |host, cx| {
                host.lsp_set_extension_activity(&extension, text);
                cx.notify();
            });
        }
        Ask::Failed {
            extension,
            sentence,
        } => {
            if state(cx).said.insert((extension.clone(), sentence.clone())) {
                say(&extension, Notification::error(sentence), cx);
            }
        }
    }
}

/// The document in front of the window `extension` runs in, remembered with its text, which
/// its edits will be about.
fn active_document(extension: &str, cx: &mut App) -> Option<glint_extension_host::Document> {
    let (_, asker) = window_of(extension, cx)?;
    let editor = asker.active_editor(cx)?;
    let editor = editor.read(cx);
    let entity = editor.document().clone();
    let selections = editor
        .selections()
        .iter()
        .map(|selection| (selection.anchor as u64, selection.head as u64))
        .collect();
    let document = entity.read(cx);
    if document.is_loading() || document.load_refusal().is_some() {
        return None;
    }
    // One not saved yet has no file: its tab's name stands for it.
    let path = document.path().map_or_else(
        || PathBuf::from(document.title().as_ref()),
        Path::to_path_buf,
    );
    let text = document.text().clone();
    let seen = glint_extension_host::Document {
        path: path.clone(),
        language: document
            .language()
            .map_or("plaintext", |language| language.as_str())
            .to_string(),
        text: text.to_string(),
        selections,
    };
    state(cx).given.insert(
        (extension.to_string(), path),
        Given {
            document: entity.downgrade(),
            text,
            raw: None,
        },
    );
    Some(seen)
}

/// The place of the byte `offset` in the text of `path` that `extension` was given.
fn given_place(extension: &str, path: &Path, offset: u64, cx: &mut App) -> Option<(u32, u32)> {
    let given = state(cx)
        .given
        .get(&(extension.to_string(), path.to_path_buf()))?;
    let offset = match &given.raw {
        Some(raw) => editor_offset(raw, &line_ends(raw), usize::try_from(offset).ok()?)?,
        None => usize::try_from(offset).ok()?.min(given.text.len()),
    };
    let point = given.text.offset_to_point(offset);
    Some((saturate::<u32>(point.row), saturate::<u32>(point.column)))
}

/// Applies `edits` of `extension` to the open document `path`, as one undo step. `read` is
/// the file's text as the extension read it from the disk; without it the edits are about
/// the text the extension was given last.
fn apply_edits(
    extension: &str,
    path: &Path,
    read: Option<String>,
    edits: Vec<TextEdit>,
    cx: &mut App,
) -> anyhow::Result<()> {
    let key = (extension.to_string(), path.to_path_buf());
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let changed = || anyhow!("{name} changed since the extension read it");
    let (document, text, raw) = match read {
        Some(raw) => {
            let document = ProjectHost::open_document(path, cx);
            (document, editor_text(&raw), Some(raw))
        }
        None => {
            let given = state(cx).given.get(&key).ok_or_else(changed)?;
            (
                given.document.upgrade(),
                given.text.clone(),
                given.raw.clone(),
            )
        }
    };
    let document = document.ok_or_else(|| anyhow!("{name} is not open"))?;
    let ends = raw.as_deref().map(line_ends).unwrap_or_default();
    let raw = document.update(cx, |document, cx| {
        if document.is_loading() || *document.text() != text {
            return Err(changed());
        }
        if !document.is_editable() {
            return Err(anyhow!("{name} is read-only"));
        }
        let place = |offset: u64| {
            let offset = usize::try_from(offset).ok()?;
            match &raw {
                Some(raw) => editor_offset(raw, &ends, offset),
                None => (offset <= text.len() && text.is_char_boundary(offset)).then_some(offset),
            }
        };
        let placed = edits
            .iter()
            .map(|edit| match (place(edit.start), place(edit.end)) {
                (Some(start), Some(end)) if start <= end => Ok((start..end, edit.text.clone())),
                _ => Err(anyhow!(
                    "an edit is out of {name}: bytes {}..{}",
                    edit.start,
                    edit.end
                )),
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        document.edit(ChangeSet::from_edits(placed)?, cx);
        Ok(raw.map(|raw| edited(&raw, edits)))
    })?;
    // The next edits are about the text as it is now.
    let text = document.read(cx).text().clone();
    let given = &mut state(cx).given;
    if raw.as_deref().is_some_and(|raw| editor_text(raw) != text) {
        // What the extension has cannot be followed (a line end it put together from two
        // edits): it reads the document again.
        given.remove(&key);
    } else {
        given.insert(
            key,
            Given {
                document: document.downgrade(),
                text,
                raw,
            },
        );
    }
    Ok(())
}

/// The text the editor shows for a file with the text `raw`.
fn editor_text(raw: &str) -> Rope {
    glint_text::Buffer::from_str(raw).text().clone()
}

/// Where the line ends of two bytes begin in `raw`. Found once for all the edits of a file.
fn line_ends(raw: &str) -> Vec<usize> {
    raw.match_indices("\r\n").map(|(at, _)| at).collect()
}

/// Where the byte `offset` of a file with the text `raw` is in the editor's text, which has
/// no byte order mark and one byte for each line end; `ends` are its [`line_ends`]. `None` out of the text, inside a
/// character, or between the two bytes of a line end.
fn editor_offset(raw: &str, ends: &[usize], offset: usize) -> Option<usize> {
    let before = raw.get(..offset)?;
    let passed = ends.partition_point(|end| *end < offset);
    if passed > 0 && ends[passed - 1] + 1 == offset {
        return None;
    }
    let mark = before
        .strip_prefix('\u{feff}')
        .map_or(0, |_| '\u{feff}'.len_utf8());
    Some(offset - mark - passed)
}

/// `raw` with `edits`, which are inside it and do not overlap.
fn edited(raw: &str, mut edits: Vec<TextEdit>) -> String {
    edits.sort_by_key(|edit| (edit.start, edit.end));
    let mut out = String::with_capacity(raw.len());
    let mut at = 0;
    for edit in edits {
        let place = |offset: u64| usize::try_from(offset).unwrap_or(raw.len());
        out.push_str(raw.get(at..place(edit.start)).unwrap_or_default());
        out.push_str(&edit.text);
        at = place(edit.end);
    }
    out.push_str(raw.get(at..).unwrap_or_default());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_of_a_file_has_its_row_and_column() {
        let file = "\u{feff}one\r\ntwo\n".as_bytes();
        let place = |file: &[u8], offset| place_in(file, offset).expect("read");
        assert_eq!(place(file, 0), (0, 0));
        assert_eq!(place(file, 3), (0, 0));
        assert_eq!(place(file, 5), (0, 2));
        assert_eq!(place(file, 10), (1, 2));
        assert_eq!(place(file, 900), (2, 0));
        assert_eq!(place(b"", 4), (0, 0));
        // More than one block, and a first character that only begins like a mark.
        let long = "\u{feef}\n".repeat(20_000);
        assert_eq!(place(long.as_bytes(), 4 * 15_000 + 3), (15_000, 3));
    }

    /// Every place of a file's text is the same place in the editor's, however the file ends
    /// its lines, and edits there give the same text.
    #[test]
    fn a_files_offsets_are_the_editors() {
        for raw in ["\u{feff}né\r\n\r\ntwo\r", "a\nb\r\r\nc", ""] {
            let text = editor_text(raw).to_string();
            let ends = line_ends(raw);
            for offset in (0..=raw.len()).filter(|at| raw.is_char_boundary(*at)) {
                let Some(at) = editor_offset(raw, &ends, offset) else {
                    assert_eq!(&raw[offset - 1..=offset], "\r\n");
                    continue;
                };
                assert_eq!(text[..at], editor_text(&raw[..offset]).to_string());
                if offset == 0 && raw.starts_with('\u{feff}') {
                    continue;
                }
                let insert = vec![TextEdit {
                    start: offset as u64,
                    end: offset as u64,
                    text: "x".into(),
                }];
                let mut wanted = text.clone();
                wanted.insert(at, 'x');
                assert_eq!(editor_text(&edited(raw, insert)).to_string(), wanted);
            }
            assert_eq!(editor_offset(raw, &ends, raw.len() + 1), None);
        }
    }

    #[test]
    fn a_download_reads_as_a_servers() {
        for (total, said) in [
            (Some(9_300_000), "Lua Tools · Downloading 4.1 of 9.3 MB"),
            (Some(0), "Lua Tools · Downloading 4.1 MB"),
            (None, "Lua Tools · Downloading 4.1 MB"),
        ] {
            assert_eq!(progress_text("Lua Tools", 4_100_000, total), said);
        }
    }
}
