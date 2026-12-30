//! The language servers Glint knows, the ones extensions bring, and finding
//! a server's program on this machine.
//!
//! Glint ships no server. It runs the one the project or the person already has, or the one an
//! extension downloads. A server's program is looked for in this order:
//!
//! 1. the path in the user's settings (`glint.lsp.servers.<id>.path`);
//! 2. the project's own install, from the file's folder up to the project
//!    root: Glint's programs (`node_modules/.bin` for npm, `.venv` and `venv`
//!    for Python), then an extension's (a name, a path, or a package resolved
//!    as Node.js resolves it);
//! 3. what an extension's code says to run ([`Missing::Hook`]: the [`crate::Manager`] asks it), or
//!    the extension's download ([`Missing::Download`] when it is not there yet: the
//!    [`crate::Manager`] fetches it first);
//! 4. `PATH` as the person's terminal has it ([`glint_lint::login_path`]),
//!    and where a toolchain's installer puts it (`~/.cargo/bin`,
//!    `~/go/bin`).
//!
//! The project's own comes first because it is the version the project runs
//! in CI; the extension's comes before `PATH` because installing it was the
//! choice.
//!
//! Arguments and defaults belong to the program that is found: a catalog
//! program takes the user's `args` and the catalog's defaults; an
//! extension's keeps its own arguments and its manifest's defaults, and the
//! user's `args` reach it only with `path`.
//!
//! `glint-lsp` does not depend on `glint-extensions`: the app gives the
//! [`Catalog`] the extensions' servers and the paths of their downloads as
//! values ([`ExtensionServer`]).
//!
//! Names follow the system ([`Platform`]): `typescript-language-server.cmd`
//! in `node_modules\.bin` and `.venv\Scripts` on Windows.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use glint_platform::Platform;
use serde_json::{Value, json};

/// Where a server's program may be installed by a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    /// Nowhere in particular (a toolchain's).
    None,
    /// `node_modules/.bin`.
    Node,
    /// A virtualenv (`.venv`, `venv`), or `node_modules/.bin` (pyright is on npm).
    Python,
}

/// Where a program is looked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Find {
    /// A command's name: in the project's folders of `local`, then on `PATH`
    /// and in the toolchains' folders.
    Name {
        /// The command.
        name: String,
        /// Where a project installs it.
        local: Local,
    },
    /// A path (relative, `/`-separated) searched from the file's folder up
    /// to the project root.
    Path(String),
    /// A file of a package found as Node.js finds it from the project's
    /// package `from`, after following links: npm's, pnpm's and Yarn's
    /// layouts alike. `resolve` is `<package>/<path in it>`.
    Resolve {
        /// `@typescript/typescript-darwin-arm64/lib/tsc`.
        resolve: String,
        /// `typescript`.
        from: String,
    },
}

/// One way to run a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Where it is looked for.
    pub find: Find,
    /// Its arguments.
    pub args: Vec<String>,
    /// The name of the extension that names it; `None` for Glint's own.
    pub extension: Option<String>,
}

impl Program {
    /// One of Glint's own: a command `name` with `args`, which a project
    /// installs in `local`.
    pub fn named(name: &str, args: &[&str], local: Local) -> Self {
        Self {
            find: Find::Name {
                name: name.to_string(),
                local,
            },
            args: args.iter().map(|arg| arg.to_string()).collect(),
            extension: None,
        }
    }

    /// The program's file name, for people: `typescript-language-server`,
    /// `tsc`.
    pub fn file_name(&self) -> String {
        let path = match &self.find {
            Find::Name { name, .. } => return name.clone(),
            Find::Path(path) => path,
            Find::Resolve { resolve, .. } => resolve,
        };
        path.rsplit('/').next().unwrap_or(path).to_string()
    }
}

/// An extension's download of a server's program, as the app found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// The extension's id (Try Again names it).
    pub extension: String,
    /// The extension's name, for people: "(TypeScript extension)".
    pub extension_name: String,
    /// The download's name in the manifest: `tsc`.
    pub name: String,
    /// Its version: `7.0.2`.
    pub version: String,
    /// Its program, when it is in place; `None`: to be fetched.
    pub program: Option<PathBuf>,
    /// This system's name when the download has no build for it.
    pub no_build: Option<String>,
    /// The program's arguments.
    pub args: Vec<String>,
    /// It is a script Node.js runs.
    pub runs_with_node: bool,
}

/// What the code of an extension answers for one of its servers, in place of its manifest's
/// programs, download and defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hooked {
    /// The extension's id.
    pub extension: String,
    /// The extension's name, for people.
    pub extension_name: String,
    /// The server's id in its manifest.
    pub server: String,
    /// It says which program runs.
    pub command: bool,
    /// It gives the `initializationOptions`.
    pub initialization_options: bool,
    /// It gives what the server reads through `workspace/configuration`.
    pub workspace_configuration: bool,
}

/// What an extension's `command` hook says to run, checked by the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookCommand {
    /// The program, as a full path.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The environment variables it adds.
    pub env: Vec<(String, String)>,
}

/// Why an extension's code did not say what to run: the error of whoever runs the code,
/// whole. Its text is a sentence for the person.
pub type HookError = Box<dyn std::error::Error + Send + Sync>;

/// Asks the code of extensions: glint-lsp does not depend on what runs it. Called on a server's
/// launch thread; it may wait for the answer.
pub trait Hooks: Send + Sync {
    /// The `command` hook: what runs `hooked` for the project at `root`.
    fn command(&self, hooked: &Hooked, root: &Path) -> Result<HookCommand, HookError>;

    /// The `initializationOptions` hook. `None` when it gives none, or failed: a
    /// failure is said by whoever runs the code, and the server starts without.
    fn initialization_options(&self, hooked: &Hooked, root: &Path) -> Option<Value>;

    /// The `workspaceConfiguration` hook; `None` as above.
    fn workspace_configuration(&self, hooked: &Hooked, root: &Path) -> Option<Value>;
}

/// What an extension's server reads before the user's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Defaults {
    /// What it reads through `workspace/configuration`, by section.
    pub settings: Option<Value>,
    /// Its `initializationOptions`.
    pub initialization_options: Option<Value>,
}

/// A language server: one of Glint's, one an extension brings, or one of
/// Glint's an extension adds to.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerSpec {
    /// Its id in settings (`glint.lsp.servers.<id>`).
    pub id: String,
    /// Its name for people.
    pub name: String,
    /// The LSP language ids it reads.
    pub languages: Vec<String>,
    /// The programs that serve it, in order of preference: Glint's, then
    /// the extensions'.
    pub programs: Vec<Program>,
    /// The extension's download, when one brings it.
    pub download: Option<Download>,
    /// How to install one, for the "not found" message (Glint's servers).
    pub install: String,
    /// The extension's defaults: they go with its programs.
    pub defaults: Defaults,
    /// What the extension's code answers instead of them.
    pub hooks: Option<Hooked>,
    /// One of Glint's own servers.
    pub glint: bool,
}

/// A server an extension brings, as the app gives it to the [`Catalog`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionServer {
    /// The extension's name, for people.
    pub extension_name: String,
    /// The server's id: one Glint knows is added to; a new one is a new
    /// server.
    pub id: String,
    /// Its name for people.
    pub name: String,
    /// The LSP language ids it serves.
    pub languages: Vec<String>,
    /// Where a project or its person may have it (placeholders filled).
    pub programs: Vec<(Find, Vec<String>)>,
    /// Its download.
    pub download: Option<Download>,
    /// Its manifest's defaults.
    pub defaults: Defaults,
    /// What its code answers instead of them.
    pub hooks: Option<Hooked>,
}

fn glint_servers() -> Vec<ServerSpec> {
    let server = |id: &str, name: &str, languages: &[&str], programs, install: &str| ServerSpec {
        id: id.into(),
        name: name.into(),
        languages: languages.iter().map(|l| l.to_string()).collect(),
        programs,
        download: None,
        install: install.into(),
        defaults: Defaults::default(),
        hooks: None,
        glint: true,
    };
    vec![
        server(
            "rust-analyzer",
            "rust-analyzer",
            &["rust"],
            vec![Program::named("rust-analyzer", &[], Local::None)],
            "rustup component add rust-analyzer",
        ),
        server(
            "typescript",
            "TypeScript",
            &[
                "typescript",
                "typescriptreact",
                "javascript",
                "javascriptreact",
            ],
            vec![
                Program::named("typescript-language-server", &["--stdio"], Local::Node),
                Program::named("vtsls", &["--stdio"], Local::Node),
            ],
            "npm install --save-dev typescript-language-server typescript",
        ),
        server(
            "python",
            "Pyright",
            &["python"],
            vec![
                Program::named("basedpyright-langserver", &["--stdio"], Local::Python),
                Program::named("pyright-langserver", &["--stdio"], Local::Python),
            ],
            "pip install basedpyright (or npm install --save-dev pyright)",
        ),
        server(
            "gopls",
            "gopls",
            &["go"],
            vec![Program::named("gopls", &[], Local::None)],
            "go install golang.org/x/tools/gopls@latest",
        ),
    ]
}

/// The servers of a workspace: Glint's own, then those of installed
/// extensions. A file gets one server: the first that reads its language.
#[derive(Clone, Debug, PartialEq)]
pub struct Catalog {
    servers: Vec<ServerSpec>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::glint().clone()
    }
}

impl Catalog {
    /// Glint's own servers.
    pub fn glint() -> &'static Catalog {
        static GLINT: OnceLock<Catalog> = OnceLock::new();
        GLINT.get_or_init(|| Catalog {
            servers: glint_servers(),
        })
    }

    /// Glint's servers with `servers` from extensions, in install order. A
    /// server with a known id adds its programs to that server, and its
    /// download, defaults and hooks when it has none yet (the first installed
    /// wins them). A new id serves its languages that no server before it serves.
    pub fn with_extensions(servers: impl IntoIterator<Item = ExtensionServer>) -> Self {
        let mut catalog = Self::glint().clone();
        for server in servers {
            let programs = server.programs.into_iter().map(|(find, args)| Program {
                find,
                args,
                extension: Some(server.extension_name.clone()),
            });
            if let Some(known) = catalog.servers.iter_mut().find(|s| s.id == server.id) {
                known.programs.extend(programs);
                if known.download.is_none() {
                    known.download = server.download;
                }
                if known.defaults == Defaults::default() {
                    known.defaults = server.defaults;
                }
                if known.hooks.is_none() {
                    known.hooks = server.hooks;
                }
                continue;
            }
            let languages: Vec<String> = server
                .languages
                .into_iter()
                .filter(|language| catalog.for_language(language).is_none())
                .collect();
            catalog.servers.push(ServerSpec {
                id: server.id,
                name: server.name.clone(),
                languages,
                programs: programs.collect(),
                download: server.download,
                install: String::new(),
                defaults: server.defaults,
                hooks: server.hooks,
                glint: false,
            });
        }
        catalog
    }

    /// The server for LSP language id `language`.
    pub fn for_language(&self, language: &str) -> Option<&ServerSpec> {
        self.servers
            .iter()
            .find(|spec| spec.languages.iter().any(|l| l == language))
    }

    /// The server with settings id `id`.
    pub fn by_id(&self, id: &str) -> Option<&ServerSpec> {
        self.servers.iter().find(|spec| spec.id == id)
    }

    /// Every server, Glint's first.
    pub fn servers(&self) -> &[ServerSpec] {
        &self.servers
    }

    /// The server `id` with its download's program now at `program` (a
    /// download just fetched).
    pub fn downloaded(&mut self, id: &str, program: PathBuf) {
        if let Some(download) = self
            .servers
            .iter_mut()
            .find(|spec| spec.id == id)
            .and_then(|spec| spec.download.as_mut())
        {
            download.program = Some(program);
        }
    }
}

/// Glint's own server for LSP language id `language`.
pub fn for_language(language: &str) -> Option<&'static ServerSpec> {
    Catalog::glint().for_language(language)
}

/// Glint's own server with settings id `id`.
pub fn by_id(id: &str) -> Option<&'static ServerSpec> {
    Catalog::glint().by_id(id)
}

/// The user's settings for one server (`glint.lsp.servers.<id>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerSettings {
    /// `false` turns it off.
    pub enabled: Option<bool>,
    /// Its program (a path, or a name on `PATH`).
    pub path: Option<String>,
    /// Its arguments, instead of the usual ones.
    pub args: Option<Vec<String>>,
    /// Settings it reads (`workspace/configuration`), by section.
    pub settings: Option<Value>,
    /// Its `initializationOptions`.
    pub initialization_options: Option<Value>,
}

/// Where a found program comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// `glint.lsp.servers.<id>.path`.
    Settings,
    /// The project's own install.
    Project,
    /// An extension's download: the extension's name and the version.
    Download {
        /// The extension's name.
        extension: String,
        /// The download's version.
        version: String,
    },
    /// What an extension's code said to run: the extension's name.
    Hook(String),
    /// `PATH`, or a toolchain's folder.
    Path,
}

/// What to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    /// The program.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The program for people: its name.
    pub name: String,
    /// Where it comes from.
    pub origin: Origin,
    /// It is an extension's program: its manifest's defaults go with it,
    /// not the catalog's.
    pub extension: bool,
    /// The environment variables an extension's code adds for it.
    pub env: Vec<(String, String)>,
}

impl Located {
    /// What `hooked`'s `command` hook said to run.
    pub fn hooked(hooked: &Hooked, command: HookCommand) -> Self {
        Self {
            name: command
                .program
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| hooked.server.clone()),
            program: command.program,
            args: command.args,
            origin: Origin::Hook(hooked.extension_name.clone()),
            extension: true,
            env: command.env,
        }
    }

    /// The program and where it comes from, for the ⚡ tooltip: `tsc 7.0.2
    /// (TypeScript extension)`, `typescript-language-server (project)`.
    pub fn describe(&self) -> String {
        match &self.origin {
            Origin::Settings => format!("{} (settings)", self.name),
            Origin::Project => format!("{} (project)", self.name),
            Origin::Download { extension, version } => {
                format!("{} {version} ({extension} extension)", self.name)
            }
            Origin::Hook(extension) => format!("{} ({extension} extension)", self.name),
            Origin::Path => format!("{} (PATH)", self.name),
        }
    }
}

/// Why no program was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The extension's code says what to run: ask it.
    Hook(Hooked),
    /// The extension's download is not there yet: fetch it, then look again.
    Download(Box<Download>),
    /// The download is a script Node.js runs, and there is no Node.js.
    NeedsNode(Box<Download>),
    /// Nothing was found: what to tell the person.
    NotFound(String),
}

/// Where to look, as values (so other systems are tested on any machine).
#[derive(Clone, Debug)]
pub struct Search<'a> {
    /// The system.
    pub platform: Platform,
    /// `PATH`, as a terminal has it.
    pub path: &'a OsStr,
    /// `PATHEXT` on Windows.
    pub pathext: Option<&'a str>,
    /// The home folder.
    pub home: Option<&'a Path>,
    /// `GOPATH`, if set.
    pub gopath: Option<&'a OsStr>,
}

impl Search<'_> {
    fn find(
        &self,
        name: &str,
        dirs: Vec<PathBuf>,
        is_runnable: &dyn Fn(&Path) -> bool,
    ) -> Option<PathBuf> {
        glint_platform::process::search(name, dirs, self.platform, self.pathext, is_runnable)
    }

    /// `path` itself or, on Windows, with a runnable suffix.
    fn file(&self, path: &Path, is_runnable: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
        let dir = path.parent()?;
        let name = path.file_name()?.to_str()?;
        if is_runnable(path) {
            return Some(path.to_path_buf());
        }
        self.find(name, vec![dir.to_path_buf()], is_runnable)
    }
}

/// The folders from `file`'s folder up to `root`.
fn folders(file: &Path, root: &Path) -> Vec<PathBuf> {
    match file.parent() {
        Some(parent) if parent.starts_with(root) => parent
            .ancestors()
            .take_while(|dir| dir.starts_with(root))
            .map(Path::to_path_buf)
            .collect(),
        Some(parent) => vec![parent.to_path_buf()],
        None => vec![root.to_path_buf()],
    }
}

/// The folders a project installs `local` programs to, from `file`'s folder
/// up to `root`.
fn local_dirs(local: Local, file: &Path, root: &Path, platform: Platform) -> Vec<PathBuf> {
    let venv_bin = if platform.is_windows() {
        "Scripts"
    } else {
        "bin"
    };
    let mut dirs = Vec::new();
    for folder in folders(file, root) {
        match local {
            Local::None => {}
            Local::Node => dirs.push(folder.join("node_modules").join(".bin")),
            Local::Python => {
                dirs.push(folder.join(".venv").join(venv_bin));
                dirs.push(folder.join("venv").join(venv_bin));
                dirs.push(folder.join("node_modules").join(".bin"));
            }
        }
    }
    dirs
}

/// `/`-separated `relative` under `dir`.
fn under(dir: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .fold(dir.to_path_buf(), |path, part| path.join(part))
}

/// A package's name and the path in it: `@scope/name/lib/x` →
/// (`@scope/name`, `lib/x`).
fn split_package(resolve: &str) -> Option<(&str, &str)> {
    let at = if resolve.starts_with('@') {
        resolve.match_indices('/').nth(1)?.0
    } else {
        resolve.find('/')?
    };
    Some((&resolve[..at], &resolve[at + 1..]))
}

/// The folders Node.js looks for packages in from `dir`: `node_modules` in
/// it and in each folder above, a folder that is itself `node_modules`
/// skipped.
fn node_module_paths(dir: &Path) -> Vec<PathBuf> {
    dir.ancestors()
        .filter(|folder| folder.file_name() != Some(OsStr::new("node_modules")))
        .map(|folder| folder.join("node_modules"))
        .collect()
}

/// `resolve` (`<package>/<path>`) found as Node.js finds it from the
/// project's package `from`: the nearest `node_modules/<from>` from `file`'s
/// folder up to `root`, its links followed (pnpm's `.pnpm` store), then the
/// package looked for from there.
fn resolve_package(
    resolve: &str,
    from: &str,
    file: &Path,
    root: &Path,
    search: &Search<'_>,
    is_runnable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let (package, inner) = split_package(resolve)?;
    let installed = folders(file, root)
        .into_iter()
        .map(|folder| under(&folder.join("node_modules"), from))
        .find(|candidate| candidate.is_dir())?;
    let real = std::fs::canonicalize(&installed).ok()?;
    node_module_paths(&real)
        .into_iter()
        .map(|modules| under(&modules, package))
        .find(|dir| dir.is_dir())
        .and_then(|dir| search.file(&under(&dir, inner), is_runnable))
}

/// Where a toolchain's installer puts `spec`'s program.
fn toolchain_dirs(spec: &ServerSpec, search: &Search<'_>) -> Vec<PathBuf> {
    let home = search.home.map(Path::to_path_buf);
    match spec.id.as_str() {
        "rust-analyzer" => home
            .map(|h| h.join(".cargo").join("bin"))
            .into_iter()
            .collect(),
        "gopls" => {
            let mut dirs: Vec<PathBuf> = search
                .gopath
                .map(|gopath| {
                    std::env::split_paths(gopath)
                        .map(|p| p.join("bin"))
                        .collect()
                })
                .unwrap_or_default();
            dirs.extend(home.map(|h| h.join("go").join("bin")));
            dirs
        }
        _ => Vec::new(),
    }
}

/// Finds the program `name` for the project at `root`: the project's own copy
/// (`node_modules/.bin`, a virtualenv's), then `PATH`.
pub fn find_program(
    name: &str,
    root: &Path,
    search: &Search<'_>,
    is_runnable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    // A file right in the root: its folder is the only one looked in.
    let mut dirs = local_dirs(Local::Python, &root.join(name), root, search.platform);
    dirs.extend(std::env::split_paths(search.path));
    search.find(name, dirs, is_runnable)
}

/// Finds `spec`'s program for `file` of the project at `root`, in the order
/// this module's documentation gives.
pub fn locate(
    spec: &ServerSpec,
    file: &Path,
    root: &Path,
    settings: &ServerSettings,
    search: &Search<'_>,
    is_runnable: &dyn Fn(&Path) -> bool,
) -> Result<Located, Missing> {
    if let Some(configured) = settings.path.as_deref().filter(|p| !p.trim().is_empty()) {
        let path = Path::new(configured);
        let found = if path.components().count() > 1 {
            is_runnable(path).then(|| path.to_path_buf()).or_else(|| {
                let dir = path.parent()?;
                let name = path.file_name()?.to_str()?;
                search.find(name, vec![dir.to_path_buf()], is_runnable)
            })
        } else {
            search.find(
                configured,
                std::env::split_paths(search.path).collect(),
                is_runnable,
            )
        };
        return match found {
            Some(program) => Ok(Located {
                name: program
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| configured.to_string()),
                program,
                args: settings.args.clone().unwrap_or_else(|| {
                    spec.programs
                        .first()
                        .map(|p| p.args.clone())
                        .unwrap_or_default()
                }),
                origin: Origin::Settings,
                // A server of Glint's takes its catalog's defaults; a new
                // one its manifest's.
                extension: !spec.glint,
                env: Vec::new(),
            }),
            None => Err(Missing::NotFound(format!(
                "\"{configured}\" (glint.lsp.servers.{}.path) was not found.",
                spec.id
            ))),
        };
    }
    let located = |program: &Program, path: PathBuf, origin: Origin| Located {
        program: path,
        // The user's arguments are for a catalog program; an extension's
        // keeps its own.
        args: match (&program.extension, &settings.args) {
            (None, Some(args)) => args.clone(),
            _ => program.args.clone(),
        },
        name: program.file_name(),
        origin,
        extension: program.extension.is_some(),
        env: Vec::new(),
    };
    // The project's own install first: it matches the project's versions.
    // Glint's programs, then the extensions'.
    for program in &spec.programs {
        let found = match &program.find {
            Find::Name { name, local } => {
                let dirs = local_dirs(*local, file, root, search.platform);
                search.find(name, dirs, is_runnable)
            }
            Find::Path(path) => folders(file, root)
                .into_iter()
                .find_map(|folder| search.file(&under(&folder, path), is_runnable)),
            Find::Resolve { resolve, from } => {
                resolve_package(resolve, from, file, root, search, is_runnable)
            }
        };
        if let Some(path) = found {
            return Ok(located(program, path, Origin::Project));
        }
    }
    // What the extension's code says.
    if let Some(hooked) = spec.hooks.as_ref().filter(|hooked| hooked.command) {
        return Err(Missing::Hook(hooked.clone()));
    }
    // The extension's download.
    let mut no_build = None;
    if let Some(download) = &spec.download {
        match (&download.no_build, &download.program) {
            (Some(system), _) => no_build = Some(system.clone()),
            (None, Some(program))
                if is_runnable(program) || (download.runs_with_node && program.is_file()) =>
            {
                let name = Path::new(program)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| download.name.clone());
                let origin = Origin::Download {
                    extension: download.extension_name.clone(),
                    version: download.version.clone(),
                };
                if !download.runs_with_node {
                    return Ok(Located {
                        program: program.clone(),
                        args: download.args.clone(),
                        name,
                        origin,
                        extension: true,
                        env: Vec::new(),
                    });
                }
                let path_dirs: Vec<PathBuf> = std::env::split_paths(search.path).collect();
                let Some(node) = search.find("node", path_dirs, is_runnable) else {
                    return Err(Missing::NeedsNode(Box::new(download.clone())));
                };
                let mut args = vec![program.to_string_lossy().into_owned()];
                args.extend(download.args.iter().cloned());
                return Ok(Located {
                    program: node,
                    args,
                    name,
                    origin,
                    extension: true,
                    env: Vec::new(),
                });
            }
            (None, _) => return Err(Missing::Download(Box::new(download.clone()))),
        }
    }
    // `PATH`, and the toolchains' folders.
    for program in &spec.programs {
        let Find::Name { name, .. } = &program.find else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = std::env::split_paths(search.path).collect();
        dirs.extend(toolchain_dirs(spec, search));
        if let Some(path) = search.find(name, dirs, is_runnable) {
            return Ok(located(program, path, Origin::Path));
        }
    }
    Err(Missing::NotFound(match no_build {
        Some(system) => format!("{} has no build for this system ({system}).", spec.name),
        None if spec.glint => format!(
            "No {} language server was found. Install one ({}), or set its path in \"glint.lsp.servers\".",
            spec.name, spec.install
        ),
        None => format!(
            "No {} language server was found. Set its path in \"glint.lsp.servers\".",
            spec.name
        ),
    }))
}

/// The settings a server reads, before the user's: what the project tells
/// about itself (the virtualenv Pyright should use).
pub fn default_settings(spec: &ServerSpec, root: &Path, platform: Platform) -> Value {
    match spec.id.as_str() {
        "python" => {
            let (dir, exe) = if platform.is_windows() {
                ("Scripts", "python.exe")
            } else {
                ("bin", "python")
            };
            let python = [".venv", "venv"]
                .iter()
                .map(|venv| root.join(venv).join(dir).join(exe))
                .find(|p| p.is_file());
            match python {
                Some(python) => json!({ "python": { "pythonPath": python.to_string_lossy() } }),
                None => json!({}),
            }
        }
        "gopls" => json!({ "gopls": {} }),
        _ => json!({}),
    }
}

/// `initializationOptions` before the user's (rust-analyzer reads its
/// configuration from them).
pub fn default_initialization_options(spec: &ServerSpec, settings: &Value) -> Option<Value> {
    match spec.id.as_str() {
        "rust-analyzer" => Some(
            settings
                .get("rust-analyzer")
                .cloned()
                .unwrap_or_else(|| json!({})),
        ),
        "typescript" => Some(json!({ "hostInfo": "glint" })),
        _ => None,
    }
}

/// Puts what the hooks of `spec`'s extension answer in the place of its
/// manifest's defaults, when `located` is the extension's program: the user's
/// settings are then merged over them ([`options`]).
pub fn ask_options(spec: &mut ServerSpec, located: &Located, hooks: &dyn Hooks, root: &Path) {
    let Some(hooked) = spec.hooks.clone().filter(|_| located.extension) else {
        return;
    };
    if hooked.initialization_options {
        spec.defaults.initialization_options = hooks.initialization_options(&hooked, root);
    }
    if hooked.workspace_configuration {
        spec.defaults.settings = hooks.workspace_configuration(&hooked, root);
    }
}

/// What the program `located` reads: its settings (`workspace/configuration`)
/// and its `initializationOptions`. A catalog program: the catalog's
/// defaults with the user's settings merged over them, and the user's
/// `initializationOptions` instead of the catalog's. An extension's program:
/// its manifest's defaults with the user's merged over both.
pub fn options(
    spec: &ServerSpec,
    located: &Located,
    root: &Path,
    settings: &ServerSettings,
    platform: Platform,
) -> (Value, Option<Value>) {
    if located.extension {
        let mut server_settings = spec.defaults.settings.clone().unwrap_or_else(|| json!({}));
        if let Some(own) = &settings.settings {
            merge(&mut server_settings, own);
        }
        let initialization_options = match (
            &spec.defaults.initialization_options,
            &settings.initialization_options,
        ) {
            (Some(base), Some(own)) => {
                let mut options = base.clone();
                merge(&mut options, own);
                Some(options)
            }
            (base, own) => own.clone().or_else(|| base.clone()),
        };
        return (server_settings, initialization_options);
    }
    let mut server_settings = default_settings(spec, root, platform);
    if let Some(own) = &settings.settings {
        merge(&mut server_settings, own);
    }
    let initialization_options = settings
        .initialization_options
        .clone()
        .or_else(|| default_initialization_options(spec, &server_settings));
    (server_settings, initialization_options)
}

/// Deep-merges `over` into `base` (objects merge, anything else replaces).
pub fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (key, value) in over {
                merge(base.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (base, over) => *base = over.clone(),
    }
}

/// `PATH` for a server: its program's folder first (a `node` script next to
/// its `node`), then the terminal's.
pub fn path_for(program: &Path, path: &OsStr) -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = program.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        dirs.push(dir.to_path_buf());
    }
    dirs.extend(std::env::split_paths(path));
    std::env::join_paths(dirs).unwrap_or_else(|_| path.to_os_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn search<'a>(platform: Platform, path: &'a OsStr, home: &'a Path) -> Search<'a> {
        Search {
            platform,
            path,
            pathext: None,
            home: Some(home),
            gopath: None,
        }
    }

    fn exists(files: &[&str]) -> impl Fn(&Path) -> bool + use<> {
        let files: HashSet<PathBuf> = files.iter().map(PathBuf::from).collect();
        move |path: &Path| files.contains(path)
    }

    /// The TypeScript extension's server, as the app gives it (the fixture's): the project's
    /// TypeScript 7, then its download.
    fn typescript_extension(program: Option<PathBuf>, no_build: Option<&str>) -> ExtensionServer {
        ExtensionServer {
            extension_name: "TypeScript".into(),
            id: "typescript".into(),
            name: "TypeScript".into(),
            languages: vec![
                "typescript".into(),
                "typescriptreact".into(),
                "javascript".into(),
                "javascriptreact".into(),
            ],
            programs: vec![
                (
                    Find::Resolve {
                        resolve: "@typescript/typescript-darwin-arm64/lib/tsc".into(),
                        from: "typescript".into(),
                    },
                    vec!["--lsp".into(), "--stdio".into()],
                ),
                (Find::Path("tools/tsc".into()), vec!["--lsp".into()]),
            ],
            download: Some(Download {
                extension: "typescript".into(),
                extension_name: "TypeScript".into(),
                name: "tsc".into(),
                version: "7.0.2".into(),
                program,
                no_build: no_build.map(str::to_string),
                args: vec!["--lsp".into(), "--stdio".into()],
                runs_with_node: false,
            }),
            defaults: Defaults::default(),
            hooks: None,
        }
    }

    /// A temporary folder with `files` (executable), removed when dropped.
    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str, files: &[&str]) -> Self {
            let dir = glint_platform::temp::run_dir(&format!("glint-lsp-catalog-{name}"));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).expect("temp dir");
            let dir = std::fs::canonicalize(&dir).expect("canonical");
            let tree = Self(dir);
            for file in files {
                tree.file(file);
            }
            tree
        }

        fn file(&self, relative: &str) -> PathBuf {
            let path = under(&self.0, relative);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folders");
            std::fs::write(&path, "#!/bin/sh\n").expect("file");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("executable");
            }
            path
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    /// The setting, the project's (Glint's programs, then the extension's `path` and `resolve`),
    /// the extension's download, then `PATH`.
    #[test]
    fn an_extensions_server_is_looked_for_in_order() {
        let tree = Tree::new("order", &[]);
        let root = tree.0.join("w");
        let file = root.join("src").join("app.ts");
        let bin = tree.0.join("bin");
        let platform = Platform::native();
        // The program's path as the app gives it: with Windows' suffix.
        let downloaded = tree
            .0
            .join("downloads")
            .join("tsc")
            .join("7.0.2")
            .join("lib")
            .join(if platform.is_windows() {
                "tsc.exe"
            } else {
                "tsc"
            });
        let path = std::env::join_paths([&bin]).expect("path");
        let home = tree.0.join("home");
        let s = Search {
            platform,
            path: &path,
            pathext: None,
            home: Some(&home),
            gopath: None,
        };
        let runnable = |path: &Path| glint_platform::is_executable(path);
        let catalog =
            Catalog::with_extensions([typescript_extension(Some(downloaded.clone()), None)]);
        let spec = catalog.by_id("typescript").expect("typescript");
        let exe = if platform.is_windows() { ".cmd" } else { "" };
        let tsc_exe = if platform.is_windows() { ".exe" } else { "" };
        let find = |settings: &ServerSettings| locate(spec, &file, &root, settings, &s, &runnable);

        // Nothing but PATH has one: the download comes before PATH, and it
        // is to be fetched while it is not there.
        tree.file(&format!("bin/typescript-language-server{exe}"));
        match find(&ServerSettings::default()) {
            Err(Missing::Download(download)) => assert_eq!(download.name, "tsc"),
            other => panic!("the download first: {other:?}"),
        }
        // It is there: it runs, with its own arguments.
        tree.file(&format!("downloads/tsc/7.0.2/lib/tsc{tsc_exe}"));
        let found = find(&ServerSettings::default()).expect("the download");
        assert_eq!(found.program, downloaded);
        assert_eq!(found.args, ["--lsp", "--stdio"]);
        assert_eq!(found.describe(), "tsc 7.0.2 (TypeScript extension)");
        assert!(found.extension);
        // The project's TypeScript 7 (a `resolve`) comes before it.
        tree.file(&format!(
            "w/node_modules/@typescript/typescript-darwin-arm64/lib/tsc{tsc_exe}"
        ));
        std::fs::create_dir_all(root.join("node_modules").join("typescript")).expect("typescript");
        let found = find(&ServerSettings::default()).expect("the project's");
        assert_eq!(found.origin, Origin::Project);
        assert_eq!(found.name, "tsc");
        assert!(found.program.starts_with(&root));
        // A `path` of the extension's, nearer the file than the root.
        tree.file(&format!("w/src/tools/tsc{tsc_exe}"));
        std::fs::remove_dir_all(root.join("node_modules")).expect("no resolve");
        let found = find(&ServerSettings::default()).expect("the path");
        assert_eq!(
            found.program,
            root.join("src").join("tools").join(format!("tsc{tsc_exe}"))
        );
        assert_eq!(found.args, ["--lsp"]);
        // Glint's own programs come before the extension's.
        tree.file(&format!(
            "w/node_modules/.bin/typescript-language-server{exe}"
        ));
        let found = find(&ServerSettings::default()).expect("Glint's program");
        assert_eq!(found.name, "typescript-language-server");
        assert!(!found.extension);
        assert_eq!(found.describe(), "typescript-language-server (project)");
        // The setting comes first of all.
        let configured = tree.file(&format!("opt/my-ts{exe}"));
        let settings = ServerSettings {
            path: Some(configured.to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert_eq!(find(&settings).expect("the setting").program, configured);
        // No build for this system: PATH, and without it the reason.
        std::fs::remove_dir_all(root.join("node_modules")).expect("clean");
        std::fs::remove_dir_all(root.join("src")).expect("clean");
        let catalog = Catalog::with_extensions([typescript_extension(None, Some("linux-aarch64"))]);
        let spec = catalog.by_id("typescript").expect("typescript");
        let found = locate(
            spec,
            &file,
            &root,
            &ServerSettings::default(),
            &s,
            &runnable,
        )
        .expect("PATH");
        assert_eq!(found.origin, Origin::Path);
        std::fs::remove_dir_all(&bin).expect("no PATH");
        assert_eq!(
            locate(
                spec,
                &file,
                &root,
                &ServerSettings::default(),
                &s,
                &runnable
            ),
            Err(Missing::NotFound(
                "TypeScript has no build for this system (linux-aarch64).".into()
            ))
        );
        // A script Node.js runs, and no Node.js on PATH.
        let script = tree.file("downloads/srv/1.0.0/server.js");
        let mut node_server = typescript_extension(Some(script.clone()), None);
        node_server.id = "srv".into();
        node_server.name = "Srv".into();
        node_server.languages = vec!["markdown".into()];
        node_server.programs.clear();
        if let Some(download) = node_server.download.as_mut() {
            download.runs_with_node = true;
            download.args = vec!["--stdio".into()];
        }
        let catalog = Catalog::with_extensions([node_server]);
        let spec = catalog.by_id("srv").expect("srv");
        let md = root.join("notes.md");
        assert!(matches!(
            locate(spec, &md, &root, &ServerSettings::default(), &s, &runnable),
            Err(Missing::NeedsNode(_))
        ));
        let node = tree.file(&format!("bin/node{exe}"));
        let found =
            locate(spec, &md, &root, &ServerSettings::default(), &s, &runnable).expect("node");
        assert_eq!(found.program, node);
        assert_eq!(
            found.args,
            [script.to_string_lossy().into_owned(), "--stdio".into()]
        );
        assert_eq!(found.name, "server");
    }

    /// `resolve` finds the project's TypeScript 7 in npm's flat layout and in pnpm's, through its
    /// links.
    #[test]
    fn resolve_follows_npm_and_pnpm() {
        let platform = Platform::native();
        let tsc_exe = if platform.is_windows() { ".exe" } else { "" };
        let path = OsString::new();
        let s = Search {
            platform,
            path: &path,
            pathext: None,
            home: None,
            gopath: None,
        };
        let runnable = |path: &Path| glint_platform::is_executable(path);
        let resolve = "@typescript/typescript-darwin-arm64/lib/tsc";
        // npm: `node_modules/typescript` and its system's package beside it.
        let npm = Tree::new("npm", &[]);
        let root = npm.0.clone();
        std::fs::create_dir_all(root.join("node_modules").join("typescript")).expect("typescript");
        let tsc = npm.file(&format!(
            "node_modules/@typescript/typescript-darwin-arm64/lib/tsc{tsc_exe}"
        ));
        let file = root.join("packages").join("app").join("index.ts");
        assert_eq!(
            resolve_package(resolve, "typescript", &file, &root, &s, &runnable),
            Some(tsc)
        );
        // Nested under the package (an older npm).
        let nested = Tree::new("npm-nested", &[]);
        let tsc = nested.file(&format!(
            "node_modules/typescript/node_modules/@typescript/typescript-darwin-arm64/lib/tsc{tsc_exe}"
        ));
        assert_eq!(
            resolve_package(
                resolve,
                "typescript",
                &nested.0.join("a.ts"),
                &nested.0,
                &s,
                &runnable
            ),
            Some(tsc)
        );
        // No `typescript` in the project: nothing, even with the package.
        let none = Tree::new("npm-none", &[]);
        none.file(&format!(
            "node_modules/@typescript/typescript-darwin-arm64/lib/tsc{tsc_exe}"
        ));
        assert_eq!(
            resolve_package(
                resolve,
                "typescript",
                &none.0.join("a.ts"),
                &none.0,
                &s,
                &runnable
            ),
            None
        );
        // pnpm: `node_modules/typescript` links into `.pnpm`, where the
        // system's package sits beside it.
        let pnpm = Tree::new("pnpm", &[]);
        let store = pnpm
            .0
            .join("node_modules")
            .join(".pnpm")
            .join("typescript@7.0.2")
            .join("node_modules");
        std::fs::create_dir_all(store.join("typescript")).expect("store");
        let tsc = pnpm.file(&format!(
            "node_modules/.pnpm/typescript@7.0.2/node_modules/@typescript/typescript-darwin-arm64/lib/tsc{tsc_exe}"
        ));
        let link = pnpm.0.join("node_modules").join("typescript");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(store.join("typescript"), &link).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(store.join("typescript"), &link).is_ok();
        if linked {
            let found = resolve_package(
                resolve,
                "typescript",
                &pnpm.0.join("src").join("a.ts"),
                &pnpm.0,
                &s,
                &runnable,
            );
            assert_eq!(
                found.map(|p| std::fs::canonicalize(p).expect("canonical")),
                Some(std::fs::canonicalize(tsc).expect("canonical"))
            );
        } else {
            // Windows without the right to make links: nothing to follow.
            eprintln!("resolve_follows_npm_and_pnpm: no symbolic link could be made here");
        }
        assert_eq!(split_package("@a/b/lib/x"), Some(("@a/b", "lib/x")));
        assert_eq!(split_package("a/bin/x"), Some(("a", "bin/x")));
        assert_eq!(split_package("a"), None);
    }

    /// A new id serves a language Glint has no server for; a known id adds to Glint's; the first
    /// installed wins a language two extensions serve.
    #[test]
    fn extensions_add_servers() {
        let new = |extension: &str, id: &str, languages: &[&str]| ExtensionServer {
            extension_name: extension.into(),
            id: id.into(),
            name: id.to_uppercase(),
            languages: languages.iter().map(|l| l.to_string()).collect(),
            programs: vec![(
                Find::Name {
                    name: format!("{id}-ls"),
                    local: Local::None,
                },
                vec![],
            )],
            download: None,
            defaults: Defaults::default(),
            hooks: None,
        };
        let catalog = Catalog::with_extensions([
            new("Markdown One", "marksman", &["markdown"]),
            new("Markdown Two", "mdls", &["markdown", "rust"]),
            typescript_extension(None, None),
        ]);
        // A new id: Markdown, which Glint has no server for.
        let markdown = catalog.for_language("markdown").expect("markdown");
        assert_eq!(markdown.id, "marksman");
        assert!(!markdown.glint);
        assert_eq!(
            markdown.programs[0].extension.as_deref(),
            Some("Markdown One")
        );
        // The second extension gets none of Markdown, nor Rust (Glint's).
        let second = catalog.by_id("mdls").expect("listed");
        assert!(second.languages.is_empty(), "{:?}", second.languages);
        assert_eq!(
            catalog.for_language("rust").map(|s| s.id.as_str()),
            Some("rust-analyzer")
        );
        // A known id: Glint's TypeScript gets the extension's programs after
        // its own, and its download.
        let typescript = catalog.for_language("typescript").expect("typescript");
        assert!(typescript.glint);
        let names: Vec<String> = typescript.programs.iter().map(Program::file_name).collect();
        assert_eq!(names, ["typescript-language-server", "vtsls", "tsc", "tsc"]);
        assert_eq!(
            typescript.download.as_ref().map(|d| d.name.as_str()),
            Some("tsc")
        );
        assert_eq!(
            catalog.servers().len(),
            Catalog::glint().servers().len() + 2
        );
        // A second extension adding to TypeScript: the first's download stays.
        let mut other = typescript_extension(None, None);
        other.extension_name = "Other".into();
        if let Some(download) = other.download.as_mut() {
            download.name = "other".into();
        }
        let catalog = Catalog::with_extensions([typescript_extension(None, None), other]);
        assert_eq!(
            catalog
                .by_id("typescript")
                .and_then(|s| s.download.as_ref())
                .map(|d| d.name.as_str()),
            Some("tsc")
        );
        // A download just fetched.
        let mut catalog = catalog;
        catalog.downloaded("typescript", PathBuf::from("/d/tsc"));
        assert_eq!(
            catalog
                .by_id("typescript")
                .and_then(|s| s.download.as_ref())
                .and_then(|d| d.program.clone()),
            Some(PathBuf::from("/d/tsc"))
        );
    }

    fn located(extension: bool) -> Located {
        Located {
            program: PathBuf::from("/p"),
            args: vec![],
            name: "p".into(),
            origin: Origin::Project,
            extension,
            env: Vec::new(),
        }
    }

    /// An extension's code that answers for its server `lua`, and writes down
    /// what it was asked.
    #[derive(Default)]
    struct Answers(std::sync::Mutex<Vec<String>>);

    impl Answers {
        fn ask(&self, what: &str, hooked: &Hooked, root: &Path) {
            let asked = format!("{what} {} {}", hooked.server, root.display());
            self.0.lock().expect("lock").push(asked);
        }
    }

    impl Hooks for Answers {
        fn command(&self, hooked: &Hooked, root: &Path) -> Result<HookCommand, HookError> {
            self.ask("command", hooked, root);
            Ok(HookCommand {
                program: PathBuf::from("/lua/lua-language-server"),
                args: vec!["--configpath=/w/.luarc.json".into()],
                env: vec![("LUA_LOG".into(), "1".into())],
            })
        }

        fn initialization_options(&self, hooked: &Hooked, root: &Path) -> Option<Value> {
            self.ask("initializationOptions", hooked, root);
            Some(json!({ "a": 1, "b": 1 }))
        }

        fn workspace_configuration(&self, hooked: &Hooked, root: &Path) -> Option<Value> {
            self.ask("workspaceConfiguration", hooked, root);
            Some(json!({ "Lua": { "hint": true, "style": "std" } }))
        }
    }

    /// A server with hooks takes its program from its extension's code, after the person's path and
    /// the project's own install and before `PATH`; its options and settings are the hooks' answers
    /// with the person's merged over them.
    #[cfg(unix)]
    #[test]
    fn hooks_are_asked_and_merged() {
        let server = |id: &str, languages: &[&str], options: bool| ExtensionServer {
            extension_name: "Lua Tools".into(),
            id: id.into(),
            name: "Lua".into(),
            languages: languages.iter().map(|l| l.to_string()).collect(),
            programs: vec![],
            download: None,
            defaults: Defaults::default(),
            hooks: Some(Hooked {
                extension: "lua-tools".into(),
                extension_name: "Lua Tools".into(),
                server: id.into(),
                command: true,
                initialization_options: options,
                workspace_configuration: options,
            }),
        };
        let catalog = Catalog::with_extensions([
            server("lua", &["lua"], true),
            server("typescript", &["typescript"], false),
        ]);
        let hooks = Answers::default();
        let root = Path::new("/w");
        let file = Path::new("/w/a.lua");
        let path = std::env::join_paths(["/bin"]).expect("path");
        let home = Path::new("/home/me");
        let looked = |id: &str, settings: &ServerSettings, files: &[&str]| {
            locate(
                catalog.by_id(id).expect("listed"),
                file,
                root,
                settings,
                &search(Platform::Mac, &path, home),
                &exists(files),
            )
        };

        // The extension's code says what runs.
        let mut lua = catalog.by_id("lua").expect("lua").clone();
        let Err(Missing::Hook(hooked)) = looked("lua", &ServerSettings::default(), &[]) else {
            panic!("the code is to be asked");
        };
        let command = hooks.command(&hooked, root).expect("answers");
        let located = Located::hooked(&hooked, command);
        assert_eq!(located.program, Path::new("/lua/lua-language-server"));
        assert_eq!(located.args, ["--configpath=/w/.luarc.json"]);
        assert_eq!(located.env, [("LUA_LOG".to_string(), "1".to_string())]);
        assert_eq!(
            located.describe(),
            "lua-language-server (Lua Tools extension)"
        );
        ask_options(&mut lua, &located, &hooks, root);
        let user = ServerSettings {
            settings: Some(json!({ "Lua": { "style": "compact" } })),
            initialization_options: Some(json!({ "b": 2 })),
            ..Default::default()
        };
        let (settings, init) = options(&lua, &located, root, &user, Platform::Mac);
        assert_eq!(
            settings,
            json!({ "Lua": { "hint": true, "style": "compact" } })
        );
        assert_eq!(init, Some(json!({ "a": 1, "b": 2 })));
        assert_eq!(
            *hooks.0.lock().expect("lock"),
            [
                "command lua /w",
                "initializationOptions lua /w",
                "workspaceConfiguration lua /w"
            ]
        );

        // The person's path wins over the hook.
        let own = ServerSettings {
            path: Some("/own/luals".into()),
            ..Default::default()
        };
        assert_eq!(
            looked("lua", &own, &["/own/luals"]).map(|l| l.origin),
            Ok(Origin::Settings)
        );
        // For a server Glint knows: the project's own install first, then the hook,
        // and what is on PATH not at all.
        let theirs = "/w/node_modules/.bin/typescript-language-server";
        let on_path = "/bin/typescript-language-server";
        let found = looked("typescript", &ServerSettings::default(), &[theirs, on_path])
            .expect("the project's");
        assert_eq!(found.origin, Origin::Project);
        assert!(matches!(
            looked("typescript", &ServerSettings::default(), &[on_path]),
            Err(Missing::Hook(_))
        ));
        // The project's program is Glint's: no hook answers for it.
        let mut typescript = catalog.by_id("typescript").expect("listed").clone();
        let before = typescript.clone();
        ask_options(&mut typescript, &found, &hooks, root);
        assert_eq!(typescript, before);
    }

    /// The settings a program reads and what it is started with: for one of Glint's, the catalog's
    /// defaults under the settings of the person; for an extension's, its manifest's. Both merge
    /// deep, key by key.
    #[test]
    fn what_a_server_reads_when_it_starts() {
        let with_defaults = |id: &str, language: &str, settings: Value, options: Value| {
            let mut server = typescript_extension(None, None);
            server.id = id.into();
            server.languages = vec![language.into()];
            server.defaults = Defaults {
                settings: Some(settings),
                initialization_options: Some(options),
            };
            server
        };
        let theirs = json!({ "from": "manifest" });
        let extended = Catalog::with_extensions([
            with_defaults(
                "zls",
                "markdown",
                json!({ "zls": { "a": 1, "b": { "c": 2 } } }),
                json!({ "hostInfo": "glint", "x": { "y": 1 } }),
            ),
            with_defaults("typescript", "typescript", theirs.clone(), theirs.clone()),
        ]);
        let plain = Catalog::with_extensions([typescript_extension(None, None)]);
        let none = Value::Null;
        for (catalog, id, extension, settings, options_set, want) in [
            (
                Catalog::glint(),
                "rust-analyzer",
                false,
                json!({ "rust-analyzer": { "check": { "command": "clippy" } } }),
                none.clone(),
                (
                    json!({ "rust-analyzer": { "check": { "command": "clippy" } } }),
                    json!({ "check": { "command": "clippy" } }),
                ),
            ),
            (
                &extended,
                "zls",
                true,
                json!({ "zls": { "b": { "d": 3 } }, "x": true }),
                json!({ "x": { "z": 2 } }),
                (
                    json!({ "zls": { "a": 1, "b": { "c": 2, "d": 3 } }, "x": true }),
                    json!({ "hostInfo": "glint", "x": { "y": 1, "z": 2 } }),
                ),
            ),
            (
                &extended,
                "zls",
                true,
                none.clone(),
                none.clone(),
                (
                    json!({ "zls": { "a": 1, "b": { "c": 2 } } }),
                    json!({ "hostInfo": "glint", "x": { "y": 1 } }),
                ),
            ),
            // A server of Glint's that an extension adds a program to.
            (
                &extended,
                "typescript",
                false,
                none.clone(),
                none.clone(),
                (json!({}), json!({ "hostInfo": "glint" })),
            ),
            (
                &extended,
                "typescript",
                true,
                none.clone(),
                none.clone(),
                (theirs.clone(), theirs),
            ),
            (
                &plain,
                "typescript",
                true,
                none.clone(),
                none.clone(),
                (json!({}), none),
            ),
        ] {
            let given = |value: Value| Some(value).filter(|value| !value.is_null());
            let user = ServerSettings {
                settings: given(settings),
                initialization_options: given(options_set),
                ..Default::default()
            };
            let spec = catalog.by_id(id).expect(id);
            let root = Path::new("/w");
            let (settings, init) = options(spec, &located(extension), root, &user, Platform::Mac);
            assert_eq!(
                (settings, init),
                (want.0, given(want.1)),
                "{id} {extension}"
            );
        }
    }

    /// The program that runs for a file, its arguments and how Glint names it: the one in the
    /// settings, the project's own, a toolchain's, one on `PATH`, an extension's download. The
    /// arguments in the settings are for a program of Glint's; an extension's keeps its own unless
    /// the settings name the program too.
    #[test]
    fn a_server_is_found_where_it_is_installed() {
        let glint = Catalog::glint();
        #[cfg(unix)]
        {
            type Found<'a> = (&'a str, &'a [&'a str], &'a str);
            type Row<'a> = (&'a Catalog, &'a str, &'a str, &'a [&'a str], &'a [&'a str]);
            let extended =
                Catalog::with_extensions([typescript_extension(Some("/d/tsc".into()), None)]);
            let local = "/w/node_modules/.bin/typescript-language-server";
            let global = "/usr/bin/typescript-language-server";
            let cargo = "/home/me/.cargo/bin/rust-analyzer";
            let gopls = "/home/me/go/bin/gopls";
            let look = |(catalog, file, path, args, there): Row<'_>| {
                let id = match Path::new(file).extension().and_then(OsStr::to_str) {
                    Some("rs") => "rust-analyzer",
                    Some("go") => "gopls",
                    _ => "typescript",
                };
                let settings = ServerSettings {
                    path: Some(path.into()),
                    args: Some(args.iter().map(|arg| arg.to_string()).collect())
                        .filter(|args: &Vec<_>| !args.is_empty()),
                    ..Default::default()
                };
                locate(
                    catalog.by_id(id).expect(id),
                    Path::new(file),
                    Path::new("/w"),
                    &settings,
                    &search(Platform::Mac, OsStr::new("/usr/bin"), Path::new("/home/me")),
                    &exists(there),
                )
            };
            let rows: &[(Row<'_>, Found<'_>)] = &[
                (
                    (glint, "/w/src/app.ts", "", &[], &[global, local]),
                    (local, &["--stdio"], "typescript-language-server (project)"),
                ),
                (
                    (glint, "/other/app.ts", "", &[], &[global, local]),
                    (global, &["--stdio"], "typescript-language-server (PATH)"),
                ),
                (
                    (glint, "/w/main.rs", "", &[], &[cargo, "/opt/ra"]),
                    (cargo, &[], "rust-analyzer (PATH)"),
                ),
                (
                    (glint, "/w/main.go", "", &[], &[gopls]),
                    (gopls, &[], "gopls (PATH)"),
                ),
                (
                    (
                        glint,
                        "/w/main.rs",
                        "/opt/ra",
                        &["--log"],
                        &[cargo, "/opt/ra"],
                    ),
                    ("/opt/ra", &["--log"], "ra (settings)"),
                ),
                (
                    (
                        glint,
                        "/w/main.rs",
                        "ra",
                        &["--log"],
                        &[cargo, "/usr/bin/ra"],
                    ),
                    ("/usr/bin/ra", &["--log"], "ra (settings)"),
                ),
                (
                    (&extended, "/w/app.ts", "", &["--log"], &[local, "/d/tsc"]),
                    (local, &["--log"], "typescript-language-server (project)"),
                ),
                (
                    (&extended, "/w/app.ts", "", &["--log"], &[global, "/d/tsc"]),
                    (
                        "/d/tsc",
                        &["--lsp", "--stdio"],
                        "tsc 7.0.2 (TypeScript extension)",
                    ),
                ),
                (
                    (
                        &extended,
                        "/w/app.ts",
                        "/opt/tsc",
                        &["--log"],
                        &["/opt/tsc", "/d/tsc"],
                    ),
                    ("/opt/tsc", &["--log"], "tsc (settings)"),
                ),
            ];
            for (row, (program, args, name)) in rows {
                let found = look(*row).expect("found");
                assert_eq!(found.program, Path::new(program));
                assert_eq!(found.args, *args, "{name}");
                assert_eq!(found.describe(), *name);
            }
            // Nothing there: what to change or to install.
            for (file, path, hint) in [
                (
                    "/w/main.rs",
                    "/nope/ra",
                    "glint.lsp.servers.rust-analyzer.path",
                ),
                ("/w/main.go", "", "go install golang.org/x/tools/gopls"),
            ] {
                match look((glint, file, path, &[], &[cargo])) {
                    Err(Missing::NotFound(why)) => assert!(why.contains(hint), "{why}"),
                    other => panic!("{file}: {other:?}"),
                }
            }
        }

        // A virtual environment's folder on Windows, and the suffixes of its programs.
        let root = Path::new(r"C:\w");
        for (id, [folder, bin], program) in [
            (
                "python",
                [".venv", "Scripts"],
                "basedpyright-langserver.exe",
            ),
            (
                "typescript",
                ["node_modules", ".bin"],
                "typescript-language-server.cmd",
            ),
        ] {
            let there = root.join(folder).join(bin).join(program);
            let search = Search {
                pathext: Some(".EXE;.CMD"),
                ..search(Platform::Windows, OsStr::new(""), Path::new(r"C:\Users\me"))
            };
            let file = root.join("pkg").join("mod");
            let (spec, settings) = (glint.by_id(id).expect(id), ServerSettings::default());
            let found = locate(spec, &file, root, &settings, &search, &|path| path == there);
            assert_eq!(found.expect("found").program, there);
        }
    }
}
