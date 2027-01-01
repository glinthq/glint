//! # glint-extension-host
//!
//! Runs the code in Glint's extensions: WebAssembly components built for Glint's extension API,
//! `glint:extension@0.1.0`, `@0.2.0` and `@0.3.0` (`wit/`).
//!
//! - **No native code.** Cranelift compiles a component to Pulley's bytecode and
//!   wasmtime's interpreter runs it, so the notarized macOS app needs no JIT
//!   entitlement ([`Host::runs_on_pulley`]).
//! - **Glint's own WASI.** A guest gets the WASI 0.2 a Rust `wasm32-wasip2` program
//!   imports, with nothing reaching the system: its output goes to its log, there are no
//!   folders, no environment and no network. A component that imports anything else is
//!   refused when it loads ([`LoadError::Imports`]).
//! - **One thread per extension.** Each extension's instance lives on its own std thread,
//!   started on its first call; a call returns a [`Reply`] at once, and the caller never
//!   waits on the extension unless it asks to. No async runtime.
//! - **Limits.** A hook may run 2 s, a picture or an edit 10 s and a command 30 s of its own time (waiting for the
//!   person or a download is not counted), and an extension may use 256 MB ([`Limits`]).
//!   A stop drops the instance and the next call starts a new one; the third stop in ten
//!   minutes leaves the extension off until Glint restarts.
//! - **Permissions, enforced.** Every host function checks the extension's
//!   [`Permissions`] before the app's [`Services`] are asked: its own settings keys only,
//!   its declared downloads and programs only, files of an open project only with the
//!   `files` permission. A `command` hook's program is checked the same way, and its
//!   environment may not make that program load other code (`LD_PRELOAD`).
//! - **Nothing runs at start.** Making a [`Host`] or an [`Extension`] compiles nothing;
//!   the first call does, and caches the compiled code in Glint's own folder for it
//!   ([`HostOptions::cache`]), which the next start of Glint reads. Never in the
//!   extension's folder: compiled code runs unchecked, and an archive fills that folder.
//!
//! ```no_run
//! use std::path::{Path, PathBuf};
//! use std::sync::Arc;
//! use glint_extension_host::*;
//! struct App;
//! impl Services for App {
//!     fn log(&self, extension: &str, level: Level, message: &str) {
//!         println!("[{extension}] {level:?}: {message}");
//!     }
//!     fn setting(&self, _: &str, _: &str) -> Option<String> { None }
//!     fn download(&self, _: &str, name: &str) -> Result<PathBuf, ServiceError> {
//!         Err(format!("no download {name}").into())
//!     }
//!     fn which(&self, _: &Path, _: &str) -> Option<PathBuf> { None }
//!     fn projects(&self) -> Vec<PathBuf> { vec![PathBuf::from("/work/app")] }
//!     fn active_document(&self, _: &str) -> Option<Document> { None }
//!     fn apply_edits(&self, _: &str, _: &Path, _: Option<&str>, _: &[TextEdit]) -> Result<(), ServiceError> { Ok(()) }
//!     fn notify(&self, _: &str, _: Level, _: &str, _: &[String]) -> Option<u32> { None }
//!     fn pick(&self, _: &str, _: &str, _: &[PickItem]) -> Option<u32> { None }
//!     fn open(&self, _: &str, _: &Path, _: Option<u64>) -> Result<(), ServiceError> { Ok(()) }
//! }
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let host = Host::new(Arc::new(App))?;
//! let lua = host.extension(ExtensionInfo {
//!     id: "lua-tools".into(),
//!     name: "Lua Tools".into(),
//!     dir: PathBuf::from("/data/extensions/lua-tools"),
//!     wasm: PathBuf::from("extension.wasm"),
//!     api: "0.1".into(),
//!     permissions: Permissions {
//!         programs: vec!["lua-language-server".into()],
//!         project_files: true,
//!     },
//!     servers: vec![ServerHooks {
//!         id: "lua".into(),
//!         name: "Lua Language Server".into(),
//!         hooks: vec![Hook::Command],
//!     }],
//!     ..ExtensionInfo::default()
//! });
//! // Off the UI thread: the reply comes when the extension has answered.
//! match lua.language_server_command("lua", Path::new("/work/app")).wait() {
//!     Ok(command) => println!("start {}", command.program.display()),
//!     Err(error) => println!("{}", error.sentence("Lua Tools")),
//! }
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

mod api;
mod clock;
mod environment;
mod error;
mod info;
mod instance;
mod limits;
mod load;
mod paths;
mod runner;
mod services;
mod state;
mod v0_1;
mod v0_2;
mod v0_3;
mod wasi;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use glint_platform::Platform;
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine};

pub use api::Api;
pub use clock::ManualClock;
pub use error::{CallError, LoadError, Stop, Unusable};
pub use info::{
    Document, ExtensionInfo, Hook, Level, Origin, Permissions, PickItem, Picture, ServerCommand,
    ServerHooks, TextEdit, ViewFile,
};
pub use limits::Limits;
pub use load::WASMTIME_VERSION;
pub use services::{ServiceError, Services};
pub use v0_3::{
    ActionState, Align, Answer, Button, Cursor, EditFile, EditText, Event, Layer, Line, Mark,
    Paste, Phase, Point, Pointer, Rect, TextField,
};

use clock::Clock;
use instance::InstancePre;
use runner::{Job, Runner, Shared};
use state::{Context, State};

/// How a [`Host`] is set up. [`HostOptions::default`] is what Glint runs with.
#[derive(Clone, Debug)]
pub struct HostOptions {
    /// The limits every extension runs under.
    pub limits: Limits,
    /// The system an extension's `platform()` reports.
    pub platform: Platform,
    /// The CPU it reports: `aarch64` or `x86_64`.
    pub arch: String,
    /// Time passes only when a test advances [`Host::manual_clock`], instead of every
    /// 10 ms: for tests of the limits that wait for nothing.
    pub manual_clock: bool,
    /// Glint's own folder for compiled code (`<cache>/<wasmtime version>/<extension
    /// id>/`), read on the next start; `None` compiles on every start. It must be a
    /// folder only Glint writes, outside every extension's folder: compiled code runs
    /// without checks, and an extension's folder holds what its archive brought. It holds
    /// nothing else: the host removes the folders of other wasmtime versions in it.
    pub cache: Option<PathBuf>,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            platform: Platform::native(),
            arch: std::env::consts::ARCH.to_string(),
            manual_clock: false,
            cache: None,
        }
    }
}

/// Why a [`Host`] could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError {
    /// What went wrong.
    pub message: String,
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot start the extension host: {}", self.message)
    }
}

impl std::error::Error for HostError {}

fn host_error(error: impl std::fmt::Display) -> HostError {
    HostError {
        message: error.to_string(),
    }
}

/// What every extension shares: the engine, the host functions, the clock.
pub(crate) struct HostInner {
    pub(crate) engine: Engine,
    pub(crate) linker: Linker<State>,
    pub(crate) clock: Clock,
    pub(crate) limits: Limits,
    pub(crate) services: Arc<dyn Services>,
    /// What `platform()` reports: the system's and the CPU's names.
    pub(crate) system: (String, String),
    /// Glint's folder for compiled code, if any.
    pub(crate) cache: Option<PathBuf>,
}

/// The extension host: one per Glint.
#[derive(Clone)]
pub struct Host {
    inner: Arc<HostInner>,
}

/// The Pulley target of this machine's pointer width.
const PULLEY: &str = if cfg!(target_pointer_width = "64") {
    "pulley64"
} else {
    "pulley32"
};

impl Host {
    /// A host with Glint's limits and a real clock. Nothing is compiled yet.
    pub fn new(services: Arc<dyn Services>) -> Result<Host, HostError> {
        Host::with_options(services, HostOptions::default())
    }

    /// A host set up by `options`.
    pub fn with_options(
        services: Arc<dyn Services>,
        options: HostOptions,
    ) -> Result<Host, HostError> {
        let mut config = Config::new();
        // Cranelift writes Pulley's bytecode, never native code.
        config.target(PULLEY).map_err(host_error)?;
        config.epoch_interruption(true);
        config.wasm_component_model(true);
        let engine = Engine::new(&config).map_err(host_error)?;
        let mut linker = Linker::new(&engine);
        wasi::add_to_linker(&mut linker).map_err(host_error)?;
        v0_1::add_to_linker(&mut linker).map_err(host_error)?;
        v0_2::add_to_linker(&mut linker).map_err(host_error)?;
        v0_3::add_to_linker(&mut linker).map_err(host_error)?;
        let clock = if options.manual_clock {
            Clock::manual(&engine)
        } else {
            Clock::real(&engine).map_err(host_error)?
        };
        let os = match options.platform {
            Platform::Mac => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        };
        Ok(Host {
            inner: Arc::new(HostInner {
                engine,
                linker,
                clock,
                limits: options.limits,
                services,
                system: (os.to_string(), options.arch),
                cache: options.cache,
            }),
        })
    }

    /// The extension `info` describes. Nothing is read, compiled or started until its
    /// first call.
    pub fn extension(&self, info: ExtensionInfo) -> Extension {
        let context = Arc::new(Context {
            host: self.inner.clone(),
            info,
            downloads: Mutex::new(Vec::new()),
        });
        Extension {
            shared: Arc::new(Shared::new(context)),
            worker: Mutex::new(None),
        }
    }

    /// Checks that the component `wasm` can run in this Glint for an extension whose
    /// manifest says it was built for API `api`, for installing: the API is one this
    /// Glint gives, it imports nothing else, and it exports what the API's world does.
    /// It compiles the component (on the calling thread, which is never the UI's) and
    /// caches nothing. [`LoadError::NeedsNewerGlint`] says "Needs a newer Glint".
    pub fn check(&self, wasm: &[u8], api: &str) -> Result<Api, LoadError> {
        let (component, api) = load::compile_checked(&self.inner.engine, wasm, api)?;
        self.exports_all(&component, api, false)?;
        Ok(api)
    }

    /// [`Host::check`] for the extension `id` as it is installed: what it compiled is kept in
    /// [`HostOptions::cache`], so its first call does not compile it again. Of a component it
    /// refuses nothing is kept.
    pub fn check_and_keep(&self, id: &str, wasm: &[u8], api: &str) -> Result<Api, LoadError> {
        self.check_exports(id, wasm, api, false)
    }

    /// Like [`Host::check`], requiring the additional panel export.
    pub fn check_panels(&self, wasm: &[u8], api: &str) -> Result<Api, LoadError> {
        let (component, api) = load::compile_checked(&self.inner.engine, wasm, api)?;
        self.exports_all(&component, api, true)?;
        Ok(api)
    }

    /// Like [`Host::check_and_keep`], validating the extra export before caching.
    pub fn check_and_keep_panels(
        &self,
        id: &str,
        wasm: &[u8],
        api: &str,
    ) -> Result<Api, LoadError> {
        self.check_exports(id, wasm, api, true)
    }

    fn check_exports(
        &self,
        id: &str,
        wasm: &[u8],
        api: &str,
        panels: bool,
    ) -> Result<Api, LoadError> {
        let inner = &self.inner;
        let cache = inner.cache.as_deref();
        let accept = |component: &Component, api| self.exports_all(component, api, panels);
        let (_, _, api) = load::load_bytes(&inner.engine, cache, id, wasm, api, accept)?;
        Ok(api)
    }

    /// Whether `component` has every function the world of `api` exports.
    fn exports_all(&self, component: &Component, api: Api, panels: bool) -> Result<(), LoadError> {
        InstancePre::new(&self.inner.linker, component, api, panels)
            .map(|_| ())
            .map_err(|error| LoadError::Invalid {
                message: error.to_string(),
            })
    }

    /// Whether the engine runs Pulley's bytecode: always, so no native code is made.
    pub fn runs_on_pulley(&self) -> bool {
        self.inner.engine.is_pulley()
    }

    /// The hand of the clock, when the host was made with
    /// [`HostOptions::manual_clock`].
    pub fn manual_clock(&self) -> Option<ManualClock> {
        // A real clock stops on its own; only a manual one is handed out.
        self.inner
            .clock
            .is_manual()
            .then(|| self.inner.clock.hand())
    }
}

/// An extension with code. Its calls run on its own thread, one at a time, in the
/// order they were made; dropping the handle ends the thread after the call it runs.
pub struct Extension {
    shared: Arc<Shared>,
    worker: Mutex<Option<mpsc::Sender<Job>>>,
}

impl Extension {
    /// What the host was told about it.
    pub fn info(&self) -> &ExtensionInfo {
        &self.shared.context.info
    }

    /// Where its compiled code came from, once its first call has loaded it.
    pub fn origin(&self) -> Option<Origin> {
        *self
            .shared
            .origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether it stopped three times within ten minutes and stays off until Glint
    /// restarts.
    pub fn is_off(&self) -> bool {
        self.shared.off.load(Ordering::SeqCst)
    }

    /// The `command` hook of its server `server` in `project`: the program to start,
    /// checked against what the extension may run.
    pub fn language_server_command(&self, server: &str, project: &Path) -> Reply<ServerCommand> {
        let server = server.to_string();
        let project = project.to_path_buf();
        self.submit(move |runner| runner.language_server_command(&server, &project))
    }

    /// The `initializationOptions` hook of its server `server` in `project`.
    pub fn initialization_options(
        &self,
        server: &str,
        project: &Path,
    ) -> Reply<Option<serde_json::Value>> {
        let server = server.to_string();
        let project = project.to_path_buf();
        self.submit(move |runner| runner.json_hook(&server, &project, Hook::InitializationOptions))
    }

    /// The `workspaceConfiguration` hook of its server `server` in `project`.
    pub fn workspace_configuration(
        &self,
        server: &str,
        project: &Path,
    ) -> Reply<Option<serde_json::Value>> {
        let server = server.to_string();
        let project = project.to_path_buf();
        self.submit(move |runner| runner.json_hook(&server, &project, Hook::WorkspaceConfiguration))
    }

    /// Runs its command `id` with a key binding's `args` (`null` without).
    pub fn run_command(&self, id: &str, args: &serde_json::Value) -> Reply<()> {
        let id = id.to_string();
        let args = args.clone();
        self.submit(move |runner| runner.run_command(&id, &args))
    }

    /// The picture of `file` in its view `view` (one of its manifest's `contributes.views`).
    pub fn draw(&self, view: &str, file: ViewFile) -> Reply<Picture> {
        let view = view.to_string();
        self.submit(move |runner| runner.draw(&view, file))
    }

    /// Sends one event to an editable view, on the extension's lasting thread.
    /// Each tab starts its own `session` with [`Event::Opened`]. Send that again
    /// after [`CallError::SessionLost`] and [`Event::Closed`] when the tab goes.
    /// The caller checks and applies the answer's edits to that document only.
    pub fn edit(&self, view: &str, session: u64, event: Event) -> Reply<Answer> {
        self.edit_while(view, session, event, || true)
    }

    /// Checks that the tab and its registration still allow this call
    /// after any command waiting ahead of it on the extension's thread.
    pub fn edit_while(
        &self,
        view: &str,
        session: u64,
        event: Event,
        allowed: impl Fn() -> bool + Send + 'static,
    ) -> Reply<Answer> {
        let view = view.to_owned();
        self.submit(move |runner| runner.edit(&view, session, event, allowed))
    }

    /// Runs the pure panel export with a host-provided snapshot. The caller
    /// checks the granted data sources and validates the returned view.
    pub fn update_panel(&self, id: &str, input: &serde_json::Value) -> Reply<serde_json::Value> {
        self.update_panel_while(id, input.clone(), || true)
    }

    /// A snapshot can be revoked while a command ahead of it waits for the
    /// person or while the component loads. Check on the extension's thread
    /// before loading and again before giving the snapshot to the guest.
    pub fn update_panel_while(
        &self,
        id: &str,
        input: serde_json::Value,
        allowed: impl Fn() -> bool + Send + 'static,
    ) -> Reply<serde_json::Value> {
        let id = id.to_owned();
        self.submit(move |runner| runner.update_panel(&id, &input, allowed))
    }

    fn submit<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Runner) -> Result<T, CallError> + Send + 'static,
    ) -> Reply<T> {
        let (reply, receiver) = mpsc::sync_channel(1);
        let answer = Reply {
            receiver,
            taken: false,
        };
        if self.is_off() {
            reply.send(Err(CallError::Off)).ok();
            return answer;
        }
        let failed = reply.clone();
        let job: Job = Box::new(move |runner| {
            reply.send(work(runner)).ok();
        });
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        let job = match worker.as_ref() {
            Some(sender) => match sender.send(job) {
                Ok(()) => return answer,
                // Its thread ended (a bug in the host panicked it): start another.
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        let (sender, jobs) = mpsc::channel::<Job>();
        let shared = self.shared.clone();
        let started = std::thread::Builder::new()
            .name(format!("extension {}", self.shared.context.info.id))
            .spawn(move || {
                let mut runner = Runner::new(shared);
                for job in jobs {
                    job(&mut runner);
                }
            });
        match started {
            Ok(_) => {
                sender.send(job).ok();
                *worker = Some(sender);
            }
            Err(error) => {
                failed
                    .send(Err(CallError::Failed(format!(
                        "its thread could not start: {error}"
                    ))))
                    .ok();
            }
        }
        answer
    }
}

/// The answer to a call, when the extension has given it.
pub struct Reply<T> {
    receiver: mpsc::Receiver<Result<T, CallError>>,
    taken: bool,
}

/// What a reply says when the extension's thread ended without answering.
fn thread_ended() -> CallError {
    CallError::Stopped {
        stop: Stop::Trap {
            message: "the extension's thread ended".to_string(),
        },
        off: false,
    }
}

impl<T> Reply<T> {
    /// Waits for the answer. Never on the UI thread.
    pub fn wait(self) -> Result<T, CallError> {
        self.receiver.recv().unwrap_or_else(|_| Err(thread_ended()))
    }

    /// Waits for the answer up to `timeout`; `None` when it has not come (or was
    /// already taken).
    pub fn wait_for(&mut self, timeout: Duration) -> Option<Result<T, CallError>> {
        if self.taken {
            return None;
        }
        let answer = match self.receiver.recv_timeout(timeout) {
            Ok(answer) => answer,
            Err(mpsc::RecvTimeoutError::Timeout) => return None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(thread_ended()),
        };
        self.taken = true;
        Some(answer)
    }

    /// The answer if it has come, without waiting; `None` before (or once taken).
    pub fn try_take(&mut self) -> Option<Result<T, CallError>> {
        if self.taken {
            return None;
        }
        let answer = match self.receiver.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(thread_ended()),
        };
        self.taken = true;
        Some(answer)
    }
}
