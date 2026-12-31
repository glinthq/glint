//! What the host's tests share: a test's own folders with a fixture component in an
//! extension folder, an app that records what it was asked, and the probe's description.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use glint_extension_host::*;

/// The committed component `name` (`probe`, `sockets`, `newer-api`, `views`), built by
/// `scripts/build-extension-fixtures.sh`.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(format!("{name}.wasm"))
}

/// A test's folders, all inside its own temporary folder.
pub struct Folders {
    /// The test's own folder.
    pub root: PathBuf,
    /// The extension's folder, with the component as `extension.wasm`.
    pub extension: PathBuf,
    /// An open project.
    pub project: PathBuf,
}

/// Makes the folders of the test `test`, with the fixture component `component` in the
/// extension folder. Everything is under this run's temporary folder.
pub fn folders(test: &str, component: &str) -> Folders {
    let root = glint_platform::temp::run_dir("glint-extension-host").join(test);
    if root.exists() {
        std::fs::remove_dir_all(&root).expect("clear the test's own folder");
    }
    let extension = root.join("extensions").join("probe");
    let project = root.join("project");
    std::fs::create_dir_all(&extension).expect("extension folder");
    std::fs::create_dir_all(&project).expect("project folder");
    std::fs::copy(fixture(component), extension.join("extension.wasm")).expect("copy component");
    Folders {
        root: root.canonicalize().expect("root"),
        extension: extension.canonicalize().expect("extension"),
        project: project.canonicalize().expect("project"),
    }
}

/// The servers of the probe, each with every hook.
const SERVERS: [(&str, &str); 12] = [
    ("probe", "Probe Server"),
    ("named", "Named Server"),
    ("sh", "Shell Server"),
    ("preload", "Preload Server"),
    ("undeclared", "Undeclared Server"),
    ("relative", "Relative Server"),
    ("download", "Download Server"),
    ("escape", "Escape Server"),
    ("link", "Link Server"),
    ("wait", "Waiting Server"),
    ("download-wait", "Download Waiting Server"),
    ("active-document", "Active Document Server"),
];

/// The probe's commands.
const COMMANDS: [&str; 10] = [
    "probe.print",
    "probe.wasi",
    "probe.loop",
    "probe.alloc",
    "probe.notify-then-loop",
    "probe.fail",
    "probe.trap",
    "probe.exit",
    "probe.call",
    "probe.edit",
];

/// The probe as its manifest would describe it: it may run `probe-server` and read the
/// project's files, and declares the download `server`.
pub fn probe(folders: &Folders) -> ExtensionInfo {
    let all = vec![
        Hook::Command,
        Hook::InitializationOptions,
        Hook::WorkspaceConfiguration,
    ];
    ExtensionInfo {
        id: "probe".into(),
        name: "Probe".into(),
        dir: folders.extension.clone(),
        wasm: PathBuf::from("extension.wasm"),
        api: "0.1".into(),
        permissions: Permissions {
            programs: vec!["probe-server".into()],
            project_files: true,
        },
        downloads: vec!["server".into()],
        servers: SERVERS
            .iter()
            .map(|(id, name)| ServerHooks {
                id: (*id).into(),
                name: (*name).into(),
                hooks: all.clone(),
            })
            .chain(std::iter::once(ServerHooks {
                id: "bad-json".into(),
                name: "Bad JSON Server".into(),
                hooks: all.clone(),
            }))
            .collect(),
        commands: COMMANDS.iter().map(|id| (*id).into()).collect(),
        views: Vec::new(),
        editable_views: Vec::new(),
        panels: Vec::new(),
    }
}

/// The extension with a view, for the component `views` in the extension folder. It has
/// everything the probe has, so that what a drawing is refused is refused for being a drawing.
pub fn views(folders: &Folders) -> ExtensionInfo {
    ExtensionInfo {
        name: "Views".into(),
        api: "0.2".into(),
        views: vec!["probe.picture".into()],
        ..probe(folders)
    }
}

/// The file `a.view` with `text`, in a dark theme.
pub fn view_file(text: &str) -> ViewFile {
    ViewFile {
        name: "a.view".into(),
        text: text.into(),
        dark: true,
    }
}

/// Something the app was asked, in the order it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Setting(String),
    Download(String),
    Which(PathBuf, String),
    ActiveDocument,
    /// The document, the file's text if the extension read it, the edits.
    ApplyEdits(PathBuf, Option<String>, Vec<TextEdit>),
    Notify(String, Vec<String>),
    Pick(String, Vec<PickItem>),
    Open(PathBuf, Option<u64>),
}

type WaitHook = Box<dyn Fn() + Send + Sync>;

/// An app that answers from what a test gives it and records what it was asked.
#[derive(Default)]
pub struct App {
    pub logs: Mutex<Vec<(String, Level, String)>>,
    pub asked: Mutex<Vec<Asked>>,
    pub settings: Mutex<HashMap<String, String>>,
    pub downloads: Mutex<HashMap<String, PathBuf>>,
    pub programs: Mutex<HashMap<String, PathBuf>>,
    pub projects: Mutex<Vec<PathBuf>>,
    pub document: Mutex<Option<Document>>,
    pub notify_answer: Mutex<Option<u32>>,
    pub pick_answer: Mutex<Option<u32>>,
    /// Runs inside every wait for the person or a download: a test moves a manual clock
    /// on here, as if the person took their time.
    pub during_wait: Mutex<Option<WaitHook>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    pub fn new() -> Arc<App> {
        Arc::new(App::default())
    }

    /// The log's lines, without the extension's id and level.
    pub fn lines(&self) -> Vec<String> {
        lock(&self.logs)
            .iter()
            .map(|(_, _, line)| line.clone())
            .collect()
    }

    pub fn has_line(&self, level: Level, line: &str) -> bool {
        lock(&self.logs)
            .iter()
            .any(|(id, l, text)| id == "probe" && *l == level && text == line)
    }

    pub fn asked(&self) -> Vec<Asked> {
        lock(&self.asked).clone()
    }

    pub fn open_project(&self, project: &Path) {
        lock(&self.projects).push(project.to_path_buf());
    }

    pub fn set_download(&self, name: &str, folder: &Path) {
        lock(&self.downloads).insert(name.into(), folder.to_path_buf());
    }

    pub fn set_program(&self, name: &str, path: &Path) {
        lock(&self.programs).insert(name.into(), path.to_path_buf());
    }

    pub fn set_setting(&self, key: &str, json: &str) {
        lock(&self.settings).insert(key.into(), json.into());
    }

    pub fn set_document(&self, document: Document) {
        *lock(&self.document) = Some(document);
    }

    pub fn while_waiting(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.during_wait) = Some(Box::new(hook));
    }

    fn waits(&self) {
        if let Some(hook) = lock(&self.during_wait).as_ref() {
            hook();
        }
    }

    fn ask(&self, asked: Asked) {
        lock(&self.asked).push(asked);
    }
}

impl Services for App {
    fn log(&self, extension: &str, level: Level, message: &str) {
        lock(&self.logs).push((extension.into(), level, message.into()));
    }

    fn setting(&self, _extension: &str, key: &str) -> Option<String> {
        self.ask(Asked::Setting(key.into()));
        lock(&self.settings).get(key).cloned()
    }

    fn download(&self, _extension: &str, name: &str) -> Result<PathBuf, ServiceError> {
        self.ask(Asked::Download(name.into()));
        self.waits();
        lock(&self.downloads)
            .get(name)
            .cloned()
            .ok_or_else(|| format!("no download {name}").into())
    }

    fn which(&self, project: &Path, name: &str) -> Option<PathBuf> {
        self.ask(Asked::Which(project.into(), name.into()));
        lock(&self.programs).get(name).cloned()
    }

    fn projects(&self) -> Vec<PathBuf> {
        lock(&self.projects).clone()
    }

    fn active_document(&self, _extension: &str) -> Option<Document> {
        self.ask(Asked::ActiveDocument);
        lock(&self.document).clone()
    }

    fn apply_edits(
        &self,
        _extension: &str,
        path: &Path,
        read: Option<&str>,
        edits: &[TextEdit],
    ) -> Result<(), ServiceError> {
        self.ask(Asked::ApplyEdits(
            path.into(),
            read.map(str::to_string),
            edits.to_vec(),
        ));
        Ok(())
    }

    fn notify(
        &self,
        _extension: &str,
        _level: Level,
        message: &str,
        buttons: &[String],
    ) -> Option<u32> {
        self.ask(Asked::Notify(message.into(), buttons.to_vec()));
        self.waits();
        *lock(&self.notify_answer)
    }

    fn pick(&self, _extension: &str, title: &str, items: &[PickItem]) -> Option<u32> {
        self.ask(Asked::Pick(title.into(), items.to_vec()));
        self.waits();
        *lock(&self.pick_answer)
    }

    fn open(&self, _extension: &str, path: &Path, offset: Option<u64>) -> Result<(), ServiceError> {
        self.ask(Asked::Open(path.into(), offset));
        Ok(())
    }
}

/// A host with Glint's own options, for `app`.
pub fn host(app: &Arc<App>, folders: &Folders) -> Host {
    host_with(app, folders, HostOptions::default())
}

/// A host with `options`, for `app`, caching compiled code in the test's own folder
/// `compiled` unless `options` names another.
pub fn host_with(app: &Arc<App>, folders: &Folders, mut options: HostOptions) -> Host {
    if options.cache.is_none() {
        options.cache = Some(compiled(folders));
    }
    Host::with_options(app.clone(), options).expect("host")
}

/// Glint's own folder for compiled code, in the test's folder.
pub fn compiled(folders: &Folders) -> PathBuf {
    folders.root.join("compiled")
}

/// The JSON array of strings a `probe.call` takes.
pub fn args(parts: &[&str]) -> serde_json::Value {
    serde_json::Value::Array(
        parts
            .iter()
            .map(|part| serde_json::Value::String((*part).into()))
            .collect(),
    )
}

/// Makes an empty file at `path`, with its folders: a program a hook may name.
pub fn program(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
    std::fs::write(path, b"").expect("program");
    path.canonicalize().expect("program path")
}

/// `path` as the host gives it to an extension: on Windows without the `\\?\` that
/// `canonicalize` puts before a drive (`C:\x`, not `\\?\C:\x`).
pub fn guest(path: &Path) -> String {
    let text = path.to_str().expect("a UTF-8 path");
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => text.to_string(),
    }
}
