//! A folder's language servers: the host runs them for every window that shows the folder. It feeds
//! them the folder's open documents, whichever window shows them, and keeps what they said; a
//! window draws it (`workspace/lsp.rs` asks them for an editor: completion, hover, definitions,
//! rename, quick fixes). The servers stop with the host.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use glint_editor::Document;
use glint_lsp::features;
use glint_lsp::{Event, Events, Launcher, Level, Manager, ServerId, ServerState, Signal};
use glint_platform::num::saturate;
use glint_text::{ChangeSet, Rope, RopeExt as _};
use glint_tools::errors::saying;
use glint_tools::problems;
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Task};
use serde_json::Value;

use super::{HostEvent, ProjectHost};
use glint_base::config;
use glint_base::notifications::Notification;

/// What a folder's servers say that every window reads at any time, without the app at
/// hand: the title bar's activity.
#[derive(Default)]
pub struct LspReadout {
    /// What the servers are doing ("rust-analyzer · Indexing 45%").
    pub activity: Option<String>,
}

/// How long a server that loads the project may have nothing to do before the load counts as over.
/// A server reports its load in parts (rust-analyzer: fetching, building the crate graph,
/// indexing), with pauses between them: under a third of a second in Glint's own workspace.
const LOAD_PAUSE: Duration = Duration::from_secs(5);

/// A folder's language-server state.
pub struct HostLsp {
    /// What runs the servers, once one is wanted.
    pub manager: Option<Manager>,
    events: Arc<Events<Event>>,
    _pump: Option<Task<()>>,
    /// Starts the servers instead of the system (tests, screenshots).
    launcher: Option<Arc<dyn Launcher>>,
    /// Runs although no window keeps state (tests, screenshots).
    unattended: bool,
    /// The path each open document was opened under.
    pub docs: HashMap<EntityId, PathBuf>,
    /// A missing language server should not report a failure while its extension is
    /// still being looked up. The editor remains usable during the lookup.
    language_waiters: HashMap<EntityId, gpui_kit::WeakEntity<Document>>,
    /// The file each server was last found for without an extension, by the server's id.
    found: HashMap<String, PathBuf>,
    /// What each server said about each file.
    pub diagnostics: HashMap<(ServerId, PathBuf), Vec<glint_lsp::Diagnostic>>,
    /// Work each server reports, by token.
    progress: HashMap<ServerId, BTreeMap<String, glint_lsp::Progress>>,
    /// The servers that have loaded the project. The title bar says nothing of what they do from
    /// then on: rust-analyzer fetches and indexes again whenever `Cargo.lock` changes.
    loaded: HashSet<ServerId>,
    /// The servers that pause in their load, each with the timer that calls it over.
    pausing: HashMap<ServerId, Task<()>>,
    /// What was already told (once is enough).
    told: HashSet<String>,
    /// The servers: Glint's with the enabled extensions'.
    pub catalog: glint_lsp::catalog::Catalog,
    /// The extensions offered for this folder this session.
    pub offered: HashSet<String>,
    /// What an install from the store is doing, for the title bar.
    store_activity: Option<String>,
    /// The download each extension's code is doing, by its id, for the title bar.
    extension_activity: BTreeMap<String, String>,
    /// The extensions the servers were given last: an updated store extension whose server runs
    /// keeps its version here until the server next starts.
    applied: Arc<Vec<glint_extensions::glint::Listed>>,
    /// The ids of the extensions kept at their running version.
    pinned: HashSet<String>,
    /// A server started again on an updated extension's new version: the
    /// old version's files go once it runs.
    prune_when_running: bool,
    /// What every window reads without the app at hand.
    pub readout: Rc<RefCell<LspReadout>>,
}

impl HostLsp {
    fn launcher(&self) -> Arc<dyn Launcher> {
        self.launcher
            .clone()
            .unwrap_or_else(|| Arc::new(glint_lsp::SystemLauncher))
    }
}

impl Default for HostLsp {
    fn default() -> Self {
        Self {
            manager: None,
            events: Events::new(Signal::new()),
            _pump: None,
            launcher: None,
            unattended: false,
            docs: HashMap::new(),
            language_waiters: HashMap::new(),
            found: HashMap::new(),
            diagnostics: HashMap::new(),
            progress: HashMap::new(),
            loaded: HashSet::new(),
            pausing: HashMap::new(),
            told: HashSet::new(),
            catalog: glint_lsp::catalog::Catalog::default(),
            offered: HashSet::new(),
            store_activity: None,
            extension_activity: BTreeMap::new(),
            applied: Arc::new(Vec::new()),
            pinned: HashSet::new(),
            prune_when_running: false,
            readout: Rc::default(),
        }
    }
}

/// An extension that may be offered for a server that could not start.
#[derive(Clone)]
struct Offer {
    /// The extension's id.
    extension: String,
    /// The server.
    spec: glint_lsp::catalog::ServerSpec,
    /// A file of its languages.
    file: PathBuf,
    /// The project's folder.
    root: PathBuf,
    /// The person's settings of the server.
    settings: glint_lsp::catalog::ServerSettings,
}

/// An extension's server's download, fetched for the manager with `glint-extensions`.
struct ExtensionDownloads {
    listed: Arc<Vec<glint_extensions::glint::Listed>>,
    sources: glint_extensions::tools::Sources,
}

impl glint_lsp::Fetcher for ExtensionDownloads {
    fn fetch(
        &self,
        download: &glint_lsp::catalog::Download,
        progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    ) -> Result<PathBuf, glint_lsp::FetchError> {
        use glint_extensions::glint::download::{self, Cancel, Error};
        use glint_lsp::FetchError;
        let installed = self
            .listed
            .iter()
            .filter_map(|listed| listed.extension.as_ref().ok())
            .find(|installed| installed.manifest.id == download.extension)
            .ok_or_else(|| {
                FetchError::Failed(format!("{} is not installed", download.extension))
            })?;
        let wanted = installed.manifest.download(&download.name).ok_or_else(|| {
            FetchError::Failed(format!(
                "{} has no download {}",
                download.extension, download.name
            ))
        })?;
        let system = glint_extensions::glint::System::native()
            .ok_or_else(|| FetchError::NoBuild(std::env::consts::ARCH.to_string()))?;
        let host = download::resolve(wanted, system, &self.sources)
            .map(|resolved| resolved.host)
            .unwrap_or_default();
        let cancel = Cancel::default();
        let stopper = cancel.clone();
        let fetched = download::fetch(
            wanted,
            system,
            &installed.downloads,
            &self.sources,
            &mut |at| {
                if !progress(at.received, at.total) {
                    stopper.stop();
                }
            },
            &cancel,
        );
        match fetched {
            Ok(fetched) => Ok(fetched.program),
            Err(Error::Source(why)) => Err(FetchError::Source { host, why }),
            Err(Error::Checksum) => Err(FetchError::Checksum),
            Err(Error::NoBuild(system)) => Err(FetchError::NoBuild(system)),
            Err(Error::Stopped) => Err(FetchError::Stopped),
            Err(Error::Failed(why)) => Err(FetchError::Failed(why)),
            Err(error @ Error::Zip { .. }) => Err(FetchError::Failed(error.to_string())),
        }
    }
}

/// The servers of Glint's catalog with those of the enabled Glint
/// extensions, in install order, for this system: each extension's programs
/// with their placeholders filled, its download where it is (or to be
/// fetched, or with no build here), its defaults.
pub fn extension_catalog(
    listed: &[glint_extensions::glint::Listed],
    disabled: &glint_base::extensions::Disabled,
) -> glint_lsp::catalog::Catalog {
    use glint_extensions::glint::System;
    use glint_extensions::glint::download;
    use glint_extensions::glint::manifest::{Hook, Program, Project};
    use glint_lsp::catalog::{Defaults, Download, ExtensionServer, Find, Hooked, Local};
    let system = System::native();
    let servers = listed
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .filter(|installed| !disabled.contains(&installed.manifest.id))
        .flat_map(|installed| {
            let manifest = &installed.manifest;
            manifest.language_servers.iter().map(move |server| {
                let fill = |text: &str| system.map_or_else(|| text.to_string(), |s| s.fill(text));
                let programs = server
                    .programs
                    .iter()
                    .map(|program| match program {
                        Program::Name {
                            name,
                            args,
                            project,
                        } => (
                            Find::Name {
                                name: name.clone(),
                                local: match project {
                                    Project::Node => Local::Node,
                                    Project::Python => Local::Python,
                                    Project::None => Local::None,
                                },
                            },
                            args.clone(),
                        ),
                        Program::Path { path, args } => (Find::Path(fill(path)), args.clone()),
                        Program::Resolve {
                            resolve,
                            from,
                            args,
                        } => (
                            Find::Resolve {
                                resolve: fill(resolve),
                                from: from.clone(),
                            },
                            args.clone(),
                        ),
                    })
                    .collect();
                let download = server.download.as_ref().and_then(|from| {
                    let wanted = manifest.download(&from.from)?;
                    let no_build = match system {
                        Some(system) => match download::resolve(
                            wanted,
                            system,
                            &glint_extensions::tools::Sources::default(),
                        ) {
                            Err(download::Error::NoBuild(name)) => Some(name),
                            _ => None,
                        },
                        None => Some(std::env::consts::ARCH.to_string()),
                    };
                    let program = system
                        .and_then(|system| download::fetched(wanted, system, &installed.downloads))
                        .map(|fetched| fetched.program);
                    Some(Download {
                        extension: manifest.id.clone(),
                        extension_name: manifest.name.clone(),
                        name: wanted.name.clone(),
                        version: wanted.version().to_string(),
                        program,
                        no_build,
                        args: from.args.clone(),
                        runs_with_node: wanted.runs_with_node,
                    })
                });
                ExtensionServer {
                    extension_name: manifest.name.clone(),
                    id: server.id.clone(),
                    name: server.name.clone(),
                    languages: server.languages.clone(),
                    programs,
                    download,
                    defaults: Defaults {
                        settings: server.settings.clone(),
                        initialization_options: server.initialization_options.clone(),
                    },
                    hooks: (!server.hooks.is_empty()).then(|| Hooked {
                        extension: manifest.id.clone(),
                        extension_name: manifest.name.clone(),
                        server: server.id.clone(),
                        command: server.hooks.contains(&Hook::Command),
                        initialization_options: server.hooks.contains(&Hook::InitializationOptions),
                        workspace_configuration: server
                            .hooks
                            .contains(&Hook::WorkspaceConfiguration),
                    }),
                }
            })
        })
        .collect::<Vec<_>>();
    glint_lsp::catalog::Catalog::with_extensions(servers)
}

/// The servers' settings from `glint.lsp.servers`.
fn lsp_config(settings: &glint_settings::settings::Settings) -> glint_lsp::Config {
    glint_lsp::Config {
        servers: settings
            .glint
            .lsp_servers
            .iter()
            .map(|(id, server)| {
                (
                    id.clone(),
                    glint_lsp::catalog::ServerSettings {
                        enabled: server.enabled,
                        path: server.path.clone(),
                        args: server.args.clone(),
                        settings: server.settings.clone(),
                        initialization_options: server.initialization_options.clone(),
                    },
                )
            })
            .collect(),
    }
}

fn problem(path: &Path, d: &glint_lsp::Diagnostic, server: &str) -> problems::Diagnostic {
    let position = |p: glint_text::Point| {
        glint_tools::TextPosition::new(saturate::<u32>(p.row), saturate::<u32>(p.column))
    };
    problems::Diagnostic {
        path: path.to_path_buf(),
        range: position(d.range.start)..position(d.range.end),
        severity: match d.severity {
            glint_lsp::Severity::Error => problems::Severity::Error,
            glint_lsp::Severity::Warning => problems::Severity::Warning,
            glint_lsp::Severity::Info => problems::Severity::Info,
            glint_lsp::Severity::Hint => problems::Severity::Hint,
        },
        message: d.message.clone(),
        source: Some(d.source.clone().unwrap_or_else(|| server.to_string())),
        code: d.code.clone(),
    }
}

impl ProjectHost {
    /// Whether language servers may run here: smart mode and
    /// `glint.lsp.enabled` are on, a project is open and its folder is
    /// trusted.
    pub fn lsp_allowed(&mut self, cx: &Context<Self>) -> bool {
        // The real app only, unless asked for: a test or a screenshot would
        // start this machine's servers on its fixtures.
        if !(self.attended || self.lsp.unattended) {
            return false;
        }
        let settings = config::settings(cx);
        if !(settings.glint.smart_mode && settings.glint.lsp_enabled) {
            return false;
        }
        self.folder_trusted()
    }

    /// Runs language servers in a workspace that keeps no state (tests,
    /// screenshots), started by `launcher` (a stand-in) when given.
    pub fn lsp_unattended(&mut self, launcher: Option<Arc<dyn Launcher>>, cx: &mut Context<Self>) {
        self.lsp.unattended = true;
        self.lsp.launcher = launcher;
        self.lsp_reset(cx);
    }

    fn lsp_manager(&mut self, cx: &mut Context<Self>) -> &Manager {
        if let Some(manager) = self.lsp.manager.take() {
            return self.lsp.manager.insert(manager);
        }
        {
            let launcher = self.lsp.launcher();
            // A queue of its own: the servers of the manager before this one may still be
            // stopping, and its ids are counted from 1 as well.
            self.lsp.events = Events::new(Signal::new());
            let manager = Manager::new(self.lsp.events.clone(), launcher);
            manager.set_config(lsp_config(&config::settings(cx)));
            manager.set_fetcher(Arc::new(ExtensionDownloads {
                listed: glint_base::extensions::glint_extensions(cx),
                sources: glint_base::extensions::download_sources(cx),
            }));
            if let Some(hooks) = cx.try_global::<ServerHooks>().map(|hooks| hooks.0) {
                manager.set_hooks(hooks(cx));
            }
            manager.set_catalog(self.lsp.catalog.clone());
            let signal = self.lsp.events.signal().clone();
            self.lsp._pump = Some(cx.spawn(async move |this, cx| {
                loop {
                    signal.wait().await;
                    if this.update(cx, |this, cx| this.lsp_drain(cx)).is_err() {
                        break;
                    }
                }
            }));
            self.lsp.manager.insert(manager)
        }
    }

    /// Stops every server and forgets what they said; opens the documents
    /// again if servers may run now (another folder, trust, settings).
    pub fn lsp_reset(&mut self, cx: &mut Context<Self>) {
        if let Some(manager) = self.lsp.manager.take() {
            manager.clear();
        }
        self.lsp._pump = None;
        self.lsp.docs.clear();
        self.lsp.progress.clear();
        self.lsp.loaded.clear();
        self.lsp.pausing.clear();
        let had = !self.lsp.diagnostics.is_empty();
        self.lsp.diagnostics.clear();
        let documents: Vec<Entity<Document>> = self
            .documents
            .all()
            .into_iter()
            .map(|(_, document)| document)
            .collect();
        for document in &documents {
            self.lsp_open(document, cx);
        }
        // Every window forgets what it asked the servers that went.
        cx.emit(HostEvent::ServersReset);
        if had {
            self.diagnostics_changed(documents, cx);
        }
        self.lsp_refresh_readout();
        cx.notify();
    }

    /// Settings changed: servers start or stop, or take their new settings
    /// (`glint.extensions.disabled` among them).
    pub fn lsp_settings_changed(&mut self, cx: &mut Context<Self>) {
        let allowed = self.lsp_allowed(cx);
        match (&self.lsp.manager, allowed) {
            (Some(manager), true) => manager.set_config(lsp_config(&config::settings(cx))),
            (Some(_), false) => self.lsp_reset(cx),
            (None, true) if !self.documents.all().is_empty() => self.lsp_reset(cx),
            _ => {}
        }
        self.lsp_extensions_changed(cx);
    }

    /// The Glint extensions or the ones turned off changed: the servers follow. A server whose
    /// extension went stops; one whose entry changed starts again; open files of a language that
    /// has a server now start it. Downloads no server runs any more go. Returns whether the servers
    /// changed.
    pub fn lsp_extensions_changed(&mut self, cx: &mut Context<Self>) -> bool {
        self.lsp_follow_extensions(false, cx)
    }

    /// [`Self::lsp_extensions_changed`]. An extension the store updated keeps the version its
    /// running server runs (`unpin`: the servers start again now, and take the new one): an update
    /// never restarts a running server, which moves to it when it next starts.
    fn lsp_follow_extensions(&mut self, unpin: bool, cx: &mut Context<Self>) -> bool {
        use glint_extensions::glint::installed::Origin;
        glint_base::extensions::follow_disabled(cx);
        let now = glint_base::extensions::glint_extensions(cx);
        let in_use = self
            .lsp
            .manager
            .as_ref()
            .map(Manager::files_in_use)
            .unwrap_or_default();
        let mut pinned = HashSet::new();
        let mut moved_off_running = false;
        // A withdrawn version is never kept running: the store says it is malicious or dangerous.
        let index = glint_extensions_ui::extensions_store::peek(cx)
            .and_then(|state| state.lookup.as_ref())
            .and_then(|lookup| lookup.index.clone());
        let kept: Vec<glint_extensions::glint::Listed> = now
            .iter()
            .map(|listed| {
                if unpin || listed.record.origin != Origin::Store {
                    return listed.clone();
                }
                let before = self.lsp.applied.iter().find(|before| {
                    before.record.id == listed.record.id && before.record.origin == Origin::Store
                });
                let Some(before) = before.filter(|b| b.record.version != listed.record.version)
                else {
                    return listed.clone();
                };
                let Ok(old) = &before.extension else {
                    return listed.clone();
                };
                // Its server runs the old version's download: it keeps it.
                let runs_old = old.manifest.downloads.iter().any(|download| {
                    let dir = old.downloads.join(&download.name).join(download.version());
                    in_use.iter().any(|file| file.starts_with(&dir))
                });
                let withdrawn = index.as_ref().is_some_and(|index| {
                    index
                        .withdrawn(&before.record.id, &before.record.version)
                        .is_some()
                });
                if runs_old && !withdrawn {
                    pinned.insert(listed.record.id.clone());
                    before.clone()
                } else {
                    moved_off_running |= runs_old;
                    listed.clone()
                }
            })
            .collect();
        let listed = Arc::new(kept);
        self.lsp.applied = listed.clone();
        if (unpin && !self.lsp.pinned.is_empty()) || moved_off_running {
            self.lsp.prune_when_running = true;
        }
        self.lsp.pinned = pinned;
        let root = self.root.clone();
        let mut disabled = glint_base::extensions::disabled_for(root.as_deref(), cx);
        // One being uninstalled gives no servers: they stop before its files
        // go.
        disabled.user.extend(glint_base::extensions::removing(cx));
        let catalog = extension_catalog(&listed, &disabled);
        if catalog == self.lsp.catalog {
            // Files that waited for the first read at start open now.
            self.lsp_open_waiting(cx);
            return false;
        }
        self.lsp.catalog = catalog.clone();
        if let Some(manager) = &self.lsp.manager {
            manager.set_fetcher(Arc::new(ExtensionDownloads {
                listed: listed.clone(),
                sources: glint_base::extensions::download_sources(cx),
            }));
            manager.set_catalog(catalog);
            let in_use = manager.files_in_use();
            let pinned = self.lsp.pinned.clone();
            let keep: Vec<(PathBuf, String, String)> = listed
                .iter()
                .filter(|listed| !pinned.contains(&listed.record.id))
                .filter_map(|listed| listed.extension.as_ref().ok())
                .flat_map(|installed| {
                    installed.manifest.downloads.iter().map(|download| {
                        (
                            installed.downloads.clone(),
                            download.name.clone(),
                            download.version().to_string(),
                        )
                    })
                })
                .collect();
            cx.background_spawn(async move {
                for (downloads, name, version) in keep {
                    glint_extensions::glint::download::prune(&downloads, &name, &version, &|dir| {
                        in_use.iter().any(|file| file.starts_with(dir))
                    });
                }
            })
            .detach();
        }
        // Files whose language had no server before.
        self.lsp_open_waiting(cx);
        cx.notify();
        true
    }

    /// Opens in their servers the documents not opened yet (a language that
    /// has a server now, the first read of the extensions done).
    fn lsp_open_waiting(&mut self, cx: &mut Context<Self>) {
        for (_, document) in self.documents.all() {
            if !self.lsp.docs.contains_key(&document.entity_id()) {
                self.lsp_open(&document, cx);
            }
        }
    }

    /// Removes the downloads of the extensions' versions no server runs any
    /// more (an updated extension's old version, once its server moved to
    /// the new one).
    fn lsp_prune_downloads(&mut self, cx: &mut Context<Self>) {
        let Some(manager) = &self.lsp.manager else {
            return;
        };
        let in_use = manager.files_in_use();
        let pinned = self.lsp.pinned.clone();
        let keep: Vec<(PathBuf, String, String)> = glint_base::extensions::glint_extensions(cx)
            .iter()
            .filter(|listed| !pinned.contains(&listed.record.id))
            .filter_map(|listed| listed.extension.as_ref().ok())
            .flat_map(|installed| {
                installed.manifest.downloads.iter().map(|download| {
                    (
                        installed.downloads.clone(),
                        download.name.clone(),
                        download.version().to_string(),
                    )
                })
            })
            .collect();
        cx.background_spawn(async move {
            for (downloads, name, version) in keep {
                glint_extensions::glint::download::prune(&downloads, &name, &version, &|dir| {
                    in_use.iter().any(|file| file.starts_with(dir))
                });
            }
        })
        .detach();
    }

    /// Restarts the servers `ids` that run here.
    pub fn lsp_restart_servers(&self, ids: &[&str]) {
        if let Some(manager) = &self.lsp.manager {
            manager.restart_servers(ids);
        }
    }

    /// Restarts the servers of the extension `id` (its folder was read again).
    pub fn lsp_restart_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        let servers: Vec<String> = glint_base::extensions::glint_extensions(cx)
            .iter()
            .filter_map(|listed| listed.extension.as_ref().ok())
            .filter(|installed| installed.manifest.id == id)
            .flat_map(|installed| {
                installed
                    .manifest
                    .language_servers
                    .iter()
                    .map(|s| s.id.clone())
            })
            .collect();
        if let Some(manager) = &self.lsp.manager {
            let ids: Vec<&str> = servers.iter().map(String::as_str).collect();
            manager.restart_servers(&ids);
        }
    }

    /// Try Again on a failed download of the extension `id`.
    pub fn lsp_retry_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let prefix = format!("unavailable {id} ");
        self.lsp.told.retain(|told| !told.starts_with(&prefix));
        match &self.lsp.manager {
            Some(manager) => manager.retry_download(id),
            None => self.lsp_reset(cx),
        }
    }

    /// "Restart Language Servers".
    pub fn lsp_restart(&mut self, cx: &mut Context<Self>) {
        if !self.lsp_allowed(cx) {
            self.notify(
                Notification::info("Language servers are off").message(
                    "They run in a trusted folder, with \"glint.smartMode\" and \
                     \"glint.lsp.enabled\" on.",
                ),
                cx,
            );
            return;
        }
        self.lsp.told.clear();
        // An updated extension's servers take its new version now.
        if !self.lsp.pinned.is_empty() {
            self.lsp_follow_extensions(true, cx);
        }
        match &self.lsp.manager {
            Some(manager) => manager.restart(),
            None => self.lsp_reset(cx),
        }
    }

    /// Looks for a server the project or the person already has for `language`: the same search
    /// that starts one. One server serves every file of the folder in its languages, so a file
    /// whose own package has none asks for the open file it was found for too. The answer is
    /// that file. It reads the disk and may start a shell for `PATH`: call it off the UI thread.
    pub(super) fn look_for_server(
        &self,
        language: &str,
        file: &Path,
        root: &Path,
        settings: &glint_settings::Settings,
    ) -> impl FnOnce() -> Option<PathBuf> + Send + 'static {
        let launcher = self.lsp.launcher();
        let spec = self.lsp.catalog.for_language(language).cloned();
        let settings = spec
            .as_ref()
            .and_then(|spec| lsp_config(settings).servers.remove(&spec.id))
            .unwrap_or_default();
        let earlier = spec
            .as_ref()
            .and_then(|spec| self.lsp.found.get(&spec.id))
            .filter(|found| self.lsp.docs.values().any(|open| open == *found));
        let files: Vec<PathBuf> = [file.to_path_buf()]
            .into_iter()
            .chain(earlier.cloned())
            .collect();
        let root = root.to_path_buf();
        move || {
            let spec = spec?;
            files
                .into_iter()
                .find(|file| launcher.locate(&spec, file, &root, &settings).is_ok())
        }
    }

    /// The server of `language` was found for `file`.
    pub(super) fn found_server(&mut self, language: &str, file: PathBuf) {
        if let Some(spec) = self.lsp.catalog.for_language(language) {
            self.lsp.found.insert(spec.id.clone(), file);
        }
    }

    /// Whether `language` and `other` are served by one server.
    pub(super) fn same_server(&self, language: &str, other: &str) -> bool {
        let id = |language| self.lsp.catalog.for_language(language).map(|spec| &spec.id);
        id(language).is_some() && id(language) == id(other)
    }

    /// Resume normal server discovery after a language lookup, including offline,
    /// stopped and failed installs. A closed document has no work left.
    pub(super) fn resume_language_servers(&mut self, cx: &mut Context<Self>) {
        if self.lsp.language_waiters.is_empty() {
            return;
        }
        let mut waiting: Vec<_> = std::mem::take(&mut self.lsp.language_waiters)
            .into_iter()
            .collect();
        // A server is looked for from the first file opened in it.
        waiting.sort_by_key(|(_, weak)| {
            !weak.upgrade().is_some_and(|doc| {
                let path = doc.read(cx).path();
                path.is_some_and(|path| self.lsp.found.values().any(|found| found == path))
            })
        });
        for (id, weak) in waiting {
            if !self.lsp.docs.contains_key(&id)
                && let Some(doc) = weak.upgrade()
            {
                self.lsp_open(&doc, cx);
            }
        }
    }

    /// Opens `document` in its server (started if needed).
    pub fn lsp_open(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let (path, language, loading, text) = {
            let doc = document.read(cx);
            (
                doc.path().map(Path::to_path_buf),
                doc.language().map(|l| l.as_str().to_string()),
                doc.is_loading(),
                doc.text().clone(),
            )
        };
        let (Some(path), Some(language), false) = (path, language, loading) else {
            return;
        };
        if self.lsp.catalog.for_language(&language).is_none() || !self.lsp_allowed(cx) {
            return;
        }
        // At start, Glint's extensions are still being read: the file opens
        // in its server once they are (`lsp_extensions_changed`).
        if glint_base::extensions::glint_extensions_pending(cx) {
            return;
        }
        if self.attended
            && let Some(id) = glint_extensions_ui::extensions_store::offered_for(&language)
            && self.language_install_in_progress(id, cx)
        {
            self.lsp
                .language_waiters
                .insert(document.entity_id(), document.downgrade());
            return;
        }
        self.lsp.language_waiters.remove(&document.entity_id());
        // A worktree's file is another checkout of the project: no server for it here (Open in New
        // Window gives the worktree its own), as Cursor does.
        if self.worktree_of(&path, cx).is_some() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        self.lsp.docs.insert(document.entity_id(), path.clone());
        self.lsp_manager(cx).open(&path, &language, &root, &text);
        // Its server may run already (the lightbulb).
        cx.emit(HostEvent::ServersChanged);
    }

    /// `document` was edited by `changes`.
    pub fn lsp_changed(
        &mut self,
        document: &Entity<Document>,
        changes: &[ChangeSet],
        cx: &mut Context<Self>,
    ) {
        let (Some(path), Some(manager)) =
            (self.lsp.docs.get(&document.entity_id()), &self.lsp.manager)
        else {
            return;
        };
        manager.change(path, changes, document.read(cx).text());
    }

    /// `document` was read again from the disk.
    pub fn lsp_reloaded(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        match (self.lsp.docs.get(&document.entity_id()), &self.lsp.manager) {
            (Some(path), Some(manager)) => manager.replace(path, document.read(cx).text()),
            // Loaded (it was not known while it loaded).
            _ => self.lsp_open(document, cx),
        }
    }

    /// `document` was saved.
    pub fn lsp_saved(&mut self, document: &Entity<Document>) {
        if let (Some(path), Some(manager)) =
            (self.lsp.docs.get(&document.entity_id()), &self.lsp.manager)
        {
            manager.save(path);
        }
    }

    /// `document` got another path or language: closed under the old one,
    /// opened under the new.
    pub fn lsp_path_changed(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        if let Some(old) = self.lsp.docs.remove(&document.entity_id())
            && let Some(manager) = &self.lsp.manager
        {
            manager.close(&old);
        }
        self.lsp_open(document, cx);
    }

    /// Closes in their servers the documents no tab shows any more.
    pub fn lsp_prune(&mut self, cx: &mut Context<Self>) {
        let open: HashSet<EntityId> = self
            .documents
            .all()
            .into_iter()
            .map(|(_, d)| d.entity_id())
            .collect();
        let gone: Vec<(EntityId, PathBuf)> = self
            .lsp
            .docs
            .iter()
            .filter(|(id, _)| !open.contains(id))
            .map(|(id, path)| (*id, path.clone()))
            .collect();
        for (id, path) in gone {
            self.lsp.docs.remove(&id);
            if let Some(manager) = &self.lsp.manager {
                manager.close(&path);
            }
        }
        // What heard them goes too, and what their linters said.
        self.tracked.retain(|id, _| open.contains(id));
        self.lint_prune(cx);
        self.follow_worktree_files(cx);
    }

    /// What the servers said since the last call.
    fn lsp_drain(&mut self, cx: &mut Context<Self>) {
        let events = self.lsp.events.drain();
        if events.is_empty() {
            return;
        }
        let mut touched: HashSet<PathBuf> = HashSet::new();
        let started = events
            .iter()
            .any(|event| matches!(event, Event::State { .. }));
        for event in events {
            match event {
                Event::State { server, state } => self.lsp_state(server, state, &mut touched, cx),
                Event::Diagnostics {
                    server,
                    path,
                    diagnostics,
                } => {
                    let key = (server, path.clone());
                    if diagnostics.is_empty() {
                        self.lsp.diagnostics.remove(&key);
                    } else {
                        self.lsp.diagnostics.insert(key, diagnostics);
                    }
                    touched.insert(path);
                }
                Event::Progress { server, progress } => {
                    // A download comes before the server's start, so it is no part of its load.
                    let loads = progress.token != glint_lsp::DOWNLOAD_TOKEN;
                    let work = self.lsp.progress.entry(server).or_default();
                    if progress.done {
                        work.remove(&progress.token);
                    } else {
                        // A report keeps the title its begin gave.
                        let title = progress
                            .title
                            .clone()
                            .or_else(|| work.get(&progress.token).and_then(|p| p.title.clone()));
                        work.insert(
                            progress.token.clone(),
                            glint_lsp::Progress { title, ..progress },
                        );
                    }
                    if loads {
                        self.lsp_follow_load(server, cx);
                    }
                }
                Event::ApplyEdit {
                    server,
                    id,
                    label,
                    edit,
                } => self.lsp_apply_edit(server, id, label, edit, cx),
                Event::Message {
                    server,
                    level,
                    text,
                } => {
                    let name = self.lsp_server_name(server);
                    match level {
                        Level::Error | Level::Warning => {
                            if self.lsp.told.insert(format!("{name}: {text}")) {
                                let title = format!("{name} says");
                                let notification = if level == Level::Error {
                                    Notification::error(title)
                                } else {
                                    Notification::warning(title)
                                };
                                self.notify(notification.message(text), cx);
                            }
                        }
                        Level::Info | Level::Log => log::info!("{name}: {text}"),
                    }
                }
            }
        }
        if !touched.is_empty() {
            let documents: Vec<Entity<Document>> = self
                .documents
                .all()
                .into_iter()
                .filter(|(path, _)| touched.contains(path))
                .map(|(_, document)| document)
                .collect();
            self.diagnostics_changed(documents, cx);
        }
        if started {
            cx.emit(HostEvent::ServersChanged);
        }
        self.lsp_refresh_readout();
        cx.notify();
    }

    /// Notes whether `server`, whose work has just changed, still loads the project: its load is
    /// over once it had nothing to do for [`LOAD_PAUSE`].
    fn lsp_follow_load(&mut self, server: ServerId, cx: &mut Context<Self>) {
        if self.lsp.loaded.contains(&server) {
            return;
        }
        let works = self.lsp.progress.get(&server);
        if works.is_some_and(|work| !work.is_empty()) {
            self.lsp.pausing.remove(&server);
            return;
        }
        let over = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOAD_PAUSE).await;
            this.update(cx, |this, _| {
                this.lsp.loaded.insert(server);
                this.lsp.pausing.remove(&server);
            })
            .ok();
        });
        self.lsp.pausing.insert(server, over);
    }

    fn lsp_state(
        &mut self,
        server: ServerId,
        state: ServerState,
        touched: &mut HashSet<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let name = self.lsp_server_name(server);
        let gone = matches!(
            state,
            ServerState::Stopped
                | ServerState::Failed(_)
                | ServerState::Crashed(_)
                | ServerState::Unavailable(_)
        );
        if gone {
            self.lsp.progress.remove(&server);
            self.lsp.loaded.remove(&server);
            self.lsp.pausing.remove(&server);
            let before = self.lsp.diagnostics.len();
            self.lsp.diagnostics.retain(|(id, path), _| {
                let keep = *id != server;
                if !keep {
                    touched.insert(path.clone());
                }
                keep
            });
            let _ = before;
        }
        // The servers were started again or stopped while this waited to be read: how a replaced
        // server ended is no news.
        let known = self.lsp.manager.as_ref();
        if known.is_none_or(|manager| manager.describe(server).is_none()) {
            return;
        }
        match state {
            ServerState::Failed(message) => {
                log::warn!("{name}: {message}");
                if self.lsp.told.insert(format!("failed {name}")) {
                    let notification =
                        Notification::warning(format!("{name} could not start")).message(message);
                    match self.lsp_offer_for(server, cx) {
                        // Where the server was not found and an extension brings one, the offer to
                        // install it is said in place of "No … language server was found".
                        Some(offer) => self.lsp_offer_or(offer, notification, cx),
                        None => self.notify(notification, cx),
                    }
                }
            }
            ServerState::Crashed(message) => {
                log::warn!("{name}: {message}");
                // A crash starts it again: with an updated extension's new
                // version.
                if !self.lsp.pinned.is_empty() {
                    self.lsp_follow_extensions(true, cx);
                }
                if self.lsp.told.insert(format!("crashed {name}")) {
                    self.notify(
                        Notification::warning(format!("{name} stopped"))
                            .message(format!("{message}. It is starting again.")),
                        cx,
                    );
                }
            }
            ServerState::Unavailable(unavailable) => {
                log::warn!("{name}: {}", unavailable.message);
                let key = format!(
                    "unavailable {} {}",
                    unavailable.extension, unavailable.message
                );
                if self.lsp.told.insert(key) {
                    let notification = Notification::warning(format!("{name} could not start"))
                        .message(unavailable.message);
                    let notification = match unavailable.remedy {
                        glint_lsp::Remedy::TryAgain => notification.action_with(
                            "Try Again",
                            glint_base::extensions::RETRY_COMMAND,
                            unavailable.extension,
                        ),
                        glint_lsp::Remedy::InstallNode => notification
                            .action("Install Guide", glint_base::extensions::NODE_GUIDE_COMMAND),
                        glint_lsp::Remedy::None => notification,
                    };
                    self.notify(notification, cx);
                }
            }
            ServerState::Running => {
                log::info!("{name}: running");
                if std::mem::take(&mut self.lsp.prune_when_running) {
                    self.lsp_prune_downloads(cx);
                }
            }
            ServerState::Starting | ServerState::Stopped => {}
        }
    }

    /// What an install from the store is doing, for the title bar
    /// ("TypeScript · Downloading 4.1 of 9.3 MB"), or nothing.
    pub fn lsp_set_store_activity(&mut self, activity: Option<String>) {
        self.lsp.store_activity = activity;
        self.lsp_refresh_readout();
    }

    /// What the download of the extension `id`'s own code is doing, or nothing.
    pub fn lsp_set_extension_activity(&mut self, id: &str, activity: Option<String>) {
        match activity {
            Some(activity) => {
                self.lsp.extension_activity.insert(id.to_string(), activity);
            }
            None => {
                self.lsp.extension_activity.remove(id);
            }
        }
        self.lsp_refresh_readout();
    }

    /// The extension `id` was offered for the folder.
    pub fn lsp_mark_offered(&mut self, id: &str) {
        self.lsp.offered.insert(id.to_string());
    }

    /// The extension to offer for the server `server` that could not start,
    /// with what is needed to tell whether it was not found: its spec, a file
    /// of its languages and the project's folder. `None` when nothing is
    /// offered for its languages, the offer was answered or made already,
    /// or the person set the server's path.
    fn lsp_offer_for(&self, server: ServerId, cx: &Context<Self>) -> Option<Offer> {
        let (spec, root) = self.lsp.manager.as_ref()?.describe(server)?;
        let extension = spec
            .languages
            .iter()
            .find_map(|language| glint_extensions_ui::extensions_store::offered_for(language))?;
        if !self.may_offer(extension, cx) {
            return None;
        }
        let settings = lsp_config(&config::settings(cx))
            .servers
            .get(&spec.id)
            .cloned()
            .unwrap_or_default();
        if settings
            .path
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty())
        {
            return None;
        }
        let file = self.documents.all().into_iter().find_map(|(_, document)| {
            let document = document.read(cx);
            let language = document.language()?;
            spec.languages
                .iter()
                .any(|served| served == language.as_str())
                .then(|| document.path().map(Path::to_path_buf))
                .flatten()
        })?;
        Some(Offer {
            extension: extension.to_string(),
            spec,
            file,
            root,
            settings,
        })
    }

    /// Looks for `offer`'s server again, off the UI thread: when none is found, the offer is shown;
    /// otherwise `notification`, the server's own failure.
    fn lsp_offer_or(&mut self, offer: Offer, notification: Notification, cx: &mut Context<Self>) {
        let launcher = self.lsp.launcher();
        let task = cx.background_spawn({
            let offer = offer.clone();
            async move {
                matches!(
                    launcher.locate(&offer.spec, &offer.file, &offer.root, &offer.settings),
                    Err(glint_lsp::catalog::Missing::NotFound(_))
                )
            }
        });
        cx.spawn(async move |this, cx| {
            let not_found = task.await;
            this.update(cx, |this, cx| {
                if not_found && this.may_offer(&offer.extension, cx) {
                    cx.emit(HostEvent::OfferExtension(offer.extension.clone()));
                } else {
                    this.notify(notification, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn lsp_server_name(&self, server: ServerId) -> String {
        self.lsp
            .manager
            .as_ref()
            .and_then(|m| m.describe(server))
            .map_or_else(|| "The language server".to_string(), |(spec, _)| spec.name)
    }

    /// Writes down what every window reads at any time: what the servers are doing.
    pub fn lsp_refresh_readout(&mut self) {
        let activity = self.lsp_activity();
        *self.lsp.readout.borrow_mut() = LspReadout { activity };
    }

    /// The editor diagnostics the servers give `path`, in `text`.
    pub fn lsp_diagnostics(&self, path: &Path, text: &Rope) -> Vec<glint_editor::Diagnostic> {
        self.lsp
            .diagnostics
            .iter()
            .filter(|((_, file), _)| file == path)
            .flat_map(|((server, _), items)| {
                let name = self.lsp_server_name(*server);
                items
                    .iter()
                    .map(move |d| editor_diagnostic(d, &name, text))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Every server diagnostic, for Problems.
    pub fn lsp_problems(&self) -> Vec<problems::Diagnostic> {
        let mut out: Vec<problems::Diagnostic> = self
            .lsp
            .diagnostics
            .iter()
            .flat_map(|((server, path), items)| {
                let name = self.lsp_server_name(*server);
                items
                    .iter()
                    .map(move |d| problem(path, d, &name))
                    .collect::<Vec<_>>()
            })
            .collect();
        out.sort_by(|a, b| (&a.path, a.range.start).cmp(&(&b.path, b.range.start)));
        out
    }

    /// What the title bar says: a download, or what a server does while it loads the project
    /// ("rust-analyzer · Indexing 45%"). What it does later is in
    /// [`language_server_line`](Self::language_server_line) alone.
    pub fn lsp_activity(&self) -> Option<String> {
        let downloads = self.lsp.extension_activity.values();
        if let Some(activity) = self.lsp.store_activity.iter().chain(downloads).next() {
            return Some(activity.clone());
        }
        let loading = |server: &ServerId, progress: &glint_lsp::Progress| {
            progress.token == glint_lsp::DOWNLOAD_TOKEN || !self.lsp.loaded.contains(server)
        };
        let (server, progress) = self
            .lsp
            .progress
            .iter()
            .filter_map(|(server, work)| {
                let progress = work.values().find(|progress| loading(server, progress))?;
                Some((server, progress))
            })
            .min_by_key(|(server, _)| **server)?;
        let name = self.lsp_server_name(*server);
        Some(format!("{name} · {}", work_text(progress)))
    }

    /// The texts the editors have, by file: positions are placed in them, not
    /// in the disk's.
    fn open_texts(&self, cx: &Context<Self>) -> HashMap<PathBuf, Rope> {
        self.documents
            .all()
            .into_iter()
            .map(|(path, document)| (path, document.read(cx).text().clone()))
            .collect()
    }

    /// Makes a workspace edit (a rename's, a code action's): in the open
    /// documents (one undo step each, left unsaved), and on disk for the
    /// other files. Nothing is changed when an open document changed since
    /// the request. Returns the places, the files and the open files left
    /// unsaved.
    pub fn apply_workspace_edits(
        &mut self,
        edits: WorkspaceEdits,
        snapshot: &HashMap<PathBuf, Rope>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<(usize, usize, usize)> {
        let WorkspaceEdits { open, closed } = edits;
        let documents: Vec<(Entity<Document>, glint_lsp::features::FileEdit)> = open
            .into_iter()
            .filter_map(|file| Some((self.documents.get(&file.path)?.0, file)))
            .collect();
        for (document, file) in &documents {
            let unchanged = snapshot
                .get(&file.path)
                .is_some_and(|before| before == document.read(cx).text());
            if !unchanged {
                anyhow::bail!(
                    "{} changed while the server worked on it",
                    file.path.display()
                );
            }
        }
        let places = documents.iter().map(|(_, f)| f.edits.len()).sum::<usize>()
            + closed.iter().map(|(f, _)| f.edits.len()).sum::<usize>();
        let files = documents.len() + closed.len();
        // The closed files first: when one cannot be written, nothing is
        // changed in the editors either.
        let mut written = Vec::new();
        for (file, mut loaded) in closed {
            let changes = glint_text::ChangeSet::from_edits(
                file.edits
                    .iter()
                    .map(|(range, text)| (range.clone(), text.clone())),
            )
            .map_err(|error| saying(error, |e| format!("{}: {e}", file.path.display())))?;
            loaded
                .buffer
                .edit(changes)
                .map_err(|error| saying(error, |e| format!("{}: {e}", file.path.display())))?;
            glint_editor::io::save_as(&file.path, &loaded.buffer.snapshot(), loaded.encoding)
                .map_err(|error| saying(error, |e| format!("{}: {e}", file.path.display())))?;
            written.push(file.path);
        }
        let mut unsaved = 0;
        for (document, file) in documents {
            let Ok(changes) = glint_text::ChangeSet::from_edits(
                file.edits
                    .iter()
                    .map(|(range, text)| (range.clone(), text.clone())),
            ) else {
                continue;
            };
            let edited = document.update(cx, |doc, cx| doc.edit(changes, cx));
            if edited && document.read(cx).is_dirty() {
                unsaved += 1;
            }
        }
        if !written.is_empty() {
            cx.emit(HostEvent::Written(written));
        }
        Ok((places, files, unsaved))
    }

    /// The server asks for edits (`workspace/applyEdit`, while it runs a
    /// command): made as a rename's are, then answered.
    fn lsp_apply_edit(
        &mut self,
        server: ServerId,
        id: u64,
        label: Option<String>,
        edit: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(running) = self.lsp.manager.as_ref().and_then(|m| m.server(server)) else {
            return;
        };
        let encoding = running.encoding();
        let open = self.open_texts(cx);
        let texts = open.clone();
        let task = cx.background_spawn(async move { WorkspaceEdits::read(edit, encoding, &open) });
        cx.spawn(async move |this, cx| {
            let edits = task.await;
            let result = this
                .update(cx, |this, cx| {
                    let result = match edits {
                        Ok(edits) => this.apply_workspace_edits(edits, &texts, cx).map(|_| ()),
                        Err(error) => Err(error.into()),
                    };
                    if let Err(error) = &result {
                        this.notify(
                            Notification::error(match &label {
                                Some(label) => format!("Cannot {label}"),
                                None => "Cannot make the server's edit".to_string(),
                            })
                            .message(error.to_string()),
                            cx,
                        );
                    }
                    result
                })
                .unwrap_or_else(|_| Err(anyhow::anyhow!("the window closed")));
            running.answer_apply_edit(id, result);
        })
        .detach();
    }
}

/// A workspace edit's edits: those of the open documents (made in their
/// editors) and those of other files, loaded to be written.
pub struct WorkspaceEdits {
    open: Vec<glint_lsp::features::FileEdit>,
    closed: Vec<(glint_lsp::features::FileEdit, glint_editor::io::LoadedFile)>,
}

impl WorkspaceEdits {
    /// Reads a workspace edit; files not open are loaded (off the main
    /// thread) to place its ranges and to be written.
    pub fn read(
        value: Value,
        encoding: glint_lsp::Encoding,
        open: &HashMap<PathBuf, Rope>,
    ) -> Result<Self, features::EditError> {
        let loaded = std::cell::RefCell::new(HashMap::new());
        let text_of = |path: &Path| -> Option<Rope> {
            if let Some(text) = open.get(path) {
                return Some(text.clone());
            }
            let file = glint_editor::io::load_file(path, 0).ok()?;
            let text = file.buffer.text().clone();
            loaded.borrow_mut().insert(path.to_path_buf(), file);
            Some(text)
        };
        let files = features::workspace_edit(value, encoding, &text_of)?;
        let mut loaded = loaded.into_inner();
        let mut edits = WorkspaceEdits {
            open: Vec::new(),
            closed: Vec::new(),
        };
        for file in files {
            match loaded.remove(&file.path) {
                Some(load) => edits.closed.push((file, load)),
                None => edits.open.push(file),
            }
        }
        Ok(edits)
    }
}

/// A server's diagnostic as the editor draws it, in `text`.
pub fn editor_diagnostic(
    d: &glint_lsp::Diagnostic,
    server: &str,
    text: &Rope,
) -> glint_editor::Diagnostic {
    let offset =
        |p: glint_text::Point| text.point_to_offset(text.clip_point(p, glint_text::Bias::Left));
    let start = offset(d.range.start);
    let end = offset(d.range.end).max(start);
    let severity = match d.severity {
        glint_lsp::Severity::Error => glint_editor::Severity::Error,
        glint_lsp::Severity::Warning => glint_editor::Severity::Warning,
        glint_lsp::Severity::Info => glint_editor::Severity::Info,
        glint_lsp::Severity::Hint => glint_editor::Severity::Hint,
    };
    let source = d.source.as_deref().unwrap_or(server);
    let who = match &d.code {
        Some(code) => format!("{source}({code})"),
        None => source.to_string(),
    };
    glint_editor::Diagnostic::new(start..end, severity, format!("{} {who}", d.message))
        .with_detail(crate::problem_detail::of_server(d, server))
}

impl ProjectHost {
    /// ⚡'s line for `document`'s language server, in whichever window shows it (a project
    /// window, or the Agents window). See
    /// `Workspace::language_server_line`.
    pub fn language_server_line(
        &mut self,
        document: &Entity<glint_editor::Document>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let language = document.read(cx).language()?.as_str().to_string();
        let name = self.lsp.catalog.for_language(&language)?.name.clone();
        let settings = config::settings(cx);
        if !(settings.glint.smart_mode && settings.glint.lsp_enabled) {
            let key = if settings.glint.smart_mode {
                "glint.lsp.enabled"
            } else {
                "glint.smartMode"
            };
            return Some(format!("{name} · Off ({key})"));
        }
        if self.root().is_some() && !self.folder_trusted() {
            return Some(format!("{name} · waits for Trust Folder"));
        }
        let path = self.lsp.docs.get(&document.entity_id())?.clone();
        let status = self.lsp.manager.as_ref()?.status_for(&path)?;
        let state = match &status.state {
            glint_lsp::StatusState::Starting => "Starting".to_string(),
            glint_lsp::StatusState::Downloading(received, total) => {
                let mb = |bytes: u64| format!("{:.1}", bytes as f64 / 1_000_000.0);
                match total {
                    Some(total) => format!("Downloading {} of {} MB", mb(*received), mb(*total)),
                    None => format!("Downloading {} MB", mb(*received)),
                }
            }
            glint_lsp::StatusState::Running => {
                let work = self.lsp.progress.get(&status.id);
                match work.and_then(|work| work.values().next()) {
                    Some(progress) => format!("Running · {}", work_text(progress)),
                    None => "Running".to_string(),
                }
            }
            glint_lsp::StatusState::Restarting => "Restarting".to_string(),
            glint_lsp::StatusState::Down(why) => format!("Not running: {why}"),
            glint_lsp::StatusState::Off => "Off".to_string(),
        };
        Some(match &status.program {
            Some(program) => format!("{} · {program} · {state}", status.spec.name),
            None => format!("{} · {state}", status.spec.name),
        })
    }
}

/// One piece of a server's work, in words: "Indexing 45%".
fn work_text(progress: &glint_lsp::Progress) -> String {
    let mut text = progress.title.as_deref().unwrap_or("Working").to_string();
    if let Some(message) = &progress.message {
        text.push(' ');
        text.push_str(message);
    } else if let Some(percentage) = progress.percentage {
        text.push_str(&format!(" {percentage}%"));
    }
    text
}

/// What the extensions' code answers a folder's language servers with
/// ([`crate::extension_host::hooks`], which `glint_app::app::init` gives).
pub struct ServerHooks(pub fn(&mut App) -> Arc<dyn glint_lsp::catalog::Hooks>);

impl gpui_kit::Global for ServerHooks {}
