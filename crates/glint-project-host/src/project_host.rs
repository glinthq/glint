//! A project host shared by windows: what belongs to a folder rather than to the window that shows
//! it.
//!
//! - **One per folder.** A window asks for the host of a folder ([`ProjectHost::of_folder`]).
//!   The first request makes it; the next ones, from any window, get the same host. A
//!   project window and the Agents window showing files of one folder share its project
//!   (watcher, git, index), its documents (one [`glint_editor::Document`] per file) and its
//!   language servers ([`lsp`]), linters and formatters ([`lint`], [`format`]).
//! - **Held by its windows.** A window keeps the host of each folder it shows something of.
//!   The host ends when the last window lets go of it: the project window closes, and no
//!   Agents window tab shows a file or tool of the folder. Its servers stop with it. The app
//!   keeps only a weak list.
//! - **It speaks through its windows** ([`HostEvent`]): what it says, what editors and
//!   Problems show, an extension to offer.
//! - **A window with no folder** has a host of its own ([`ProjectHost::loose`]): the files
//!   it opens are its own, as before.

pub mod format;
mod given;
mod language_packs;
pub mod links;
pub mod lint;
pub mod lsp;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glint_editor::{Document, DocumentEvent};
use glint_project::git::{GitOptions, Head, Repository};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, WeakEntity};
use lint::LintTrigger;

use crate::documents::{Documents, GitGutter, gutter_enabled};
use glint_base::notifications::Notification;
use glint_base::project::ProjectState;

/// The command of a Trust Folder button.
pub const TRUST_COMMAND: &str = "glint.trustWorkspace";

/// The hosts of the folders some window uses, by folder (its links resolved), and every
/// host there is, the ones of windows with no folder too.
#[derive(Default)]
struct Hosts {
    folders: HashMap<PathBuf, WeakEntity<ProjectHost>>,
    all: Vec<WeakEntity<ProjectHost>>,
}

impl Global for Hosts {}

/// What a host tells the windows that hold it.
#[derive(Clone, Debug)]
pub enum HostEvent {
    /// Say this, once: in the Agents window when it is in front or no project window shows
    /// the folder, else in the folder's project window.
    Notify(Notification),
    /// Offer the Glint extension `id` (a server was not found and the store has one).
    OfferExtension(String),
    /// What linters or language servers say about these documents changed (it is drawn in
    /// them already): every Problems lists it again.
    Diagnostics(Vec<Entity<Document>>),
    /// ESLint answered about this file (a ⌘. may be waiting for it).
    Linted(PathBuf),
    /// What the extensions give changed: what the formatter tooltip knows goes.
    ToolsChanged,
    /// A document moved to a new path got a gutter (its first one): the editors that show it
    /// where no project window moved it take it.
    Gutter(Entity<Document>, Entity<GitGutter>),
    /// A document's linters fixed it as it was saved (`glint.lint.fixOnSave`): a window
    /// that shows it saves it.
    Fixed(Entity<Document>),
    /// A language server started or stopped: the editors ask again what it offers (the
    /// lightbulb).
    ServersChanged,
    /// Every language server stopped: what a window asked them is forgotten.
    ServersReset,
    /// A server's edit was written to these files on disk: their diffs are read again.
    Written(Vec<PathBuf>),
    /// The links of `document`'s text of `version` were found: its editors get them.
    Links {
        /// The document.
        document: Entity<Document>,
        /// The version of its text they were found in.
        version: u64,
        /// The links, each with the id its place is kept under.
        links: Vec<glint_editor::EditorLink>,
    },
}

/// What belongs to one folder, shared by every window that shows it. See the
/// [module docs](self).
pub struct ProjectHost {
    /// The folder (`None`: the host of a window with no folder).
    root: Option<PathBuf>,
    /// The folder's project: its watcher, git and index (`None` with no folder).
    project: Option<Entity<ProjectState>>,
    /// One document per file, shared by every tab of any window that shows the file.
    documents: Documents,
    /// The folder's language servers.
    pub lsp: lsp::HostLsp,
    /// The links of the folder's documents.
    pub links: links::HostLinks,
    /// The folder's linting.
    pub lint: lint::LintState,
    /// The folder's formats on save.
    pub format: format::HostFormat,
    /// What the installed extensions give the folder (tools, formatters).
    pub given: given::Given,
    /// The version of the settings the host last followed.
    config_version: u64,
    /// What hears the extensions and the settings.
    _globals: Vec<gpui_kit::Subscription>,
    /// The real app made it: language servers and linters may run on their own. Tests and
    /// screenshots ask for them (`lsp_unattended`).
    attended: bool,
    /// Whether the folder is trusted, asked once ([`ProjectHost::trusted_now`] asks again).
    trusted: std::cell::OnceCell<bool>,
    /// Language settings shared by every view, invalidated by either global generation.
    languages: language_packs::Cache,
    /// Files waiting for the initial extension scan or a shared signed store lookup.
    language_pending: Vec<language_packs::Pending>,
    /// What hears each document it serves ([`ProjectHost::track`]).
    tracked: HashMap<gpui_kit::EntityId, gpui_kit::Subscription>,
    /// What hears its project's files change.
    _project: Option<gpui_kit::Subscription>,
    /// The `task.md` files of tasks in worktrees, which the Work tool follows.
    task_files: Vec<PathBuf>,
}

impl EventEmitter<HostEvent> for ProjectHost {}

impl ProjectHost {
    /// The host of the folder at `root`, made (with its project) the first time a window
    /// asks for it. `watch`: the project watches its files; `attended`: the real app's
    /// window asks (tests and screenshots do not), as the window asking first has it.
    pub fn of_folder(
        root: &Path,
        watch: bool,
        attended: bool,
        cx: &mut App,
    ) -> anyhow::Result<Entity<ProjectHost>> {
        let key = key(root);
        if let Some(host) = Self::existing(root, cx) {
            return Ok(host);
        }
        // The folder's own `.glint/settings.json` filters its files from the start
        // (`files.exclude`, `explorer.excludeGitIgnore`).
        let absolute = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        let settings = glint_base::config::settings_for_project(&absolute, cx);
        let trusted = glint_base::persistence::is_trusted(root);
        let project = ProjectState::open_project(root, &settings, trusted)?;
        let project = cx.new(|cx| ProjectState::new(project, watch, cx));
        let host = cx.new(|cx: &mut Context<ProjectHost>| {
            // Its documents follow the disk once, whichever window shows them.
            let follows = cx.subscribe(
                &project,
                |host: &mut ProjectHost, _, update: &glint_base::project::ProjectUpdate, cx| {
                    use glint_base::project::ProjectUpdate;
                    // An ignored file the tree lists follows the disk too, when it is open.
                    // A linter's configuration among the others may change its linters.
                    match update {
                        ProjectUpdate::Files(events) => {
                            host.follow_the_disk(events, cx);
                            host.lint_files_changed(events, cx);
                        }
                        ProjectUpdate::IgnoredFiles(events) => host.follow_the_disk(events, cx),
                        _ => {}
                    }
                },
            );
            let mut host = Self::new(Some(root.to_path_buf()), attended, cx);
            host.project = Some(project.clone());
            host.trusted = std::cell::OnceCell::new();
            host._project = Some(follows);
            host
        });
        let hosts = cx.default_global::<Hosts>();
        hosts.folders.retain(|_, host| host.upgrade().is_some());
        hosts.folders.insert(key, host.downgrade());
        Self::remember(&host, cx);
        Ok(host)
    }

    /// Every host some window holds.
    pub fn all(cx: &App) -> Vec<Entity<ProjectHost>> {
        cx.try_global::<Hosts>()
            .map(|hosts| hosts.all.iter().filter_map(WeakEntity::upgrade).collect())
            .unwrap_or_default()
    }

    /// The document of the file `path`, if some window has it open.
    pub fn open_document(path: &Path, cx: &App) -> Option<Entity<Document>> {
        Self::holding_path(path, cx)?
            .read(cx)
            .documents
            .get(path)
            .map(|(document, _)| document)
    }

    /// The host of the folder at `root`, if some window holds it.
    pub fn existing(root: &Path, cx: &App) -> Option<Entity<ProjectHost>> {
        cx.try_global::<Hosts>()?.folders.get(&key(root))?.upgrade()
    }

    /// The host of a window with no folder: its own, shared with no other.
    pub fn loose(attended: bool, cx: &mut App) -> Entity<ProjectHost> {
        let host = cx.new(|cx: &mut Context<ProjectHost>| Self::new(None, attended, cx));
        Self::remember(&host, cx);
        host
    }

    fn new(root: Option<PathBuf>, attended: bool, cx: &mut Context<Self>) -> ProjectHost {
        let given = Self::given_now(root.as_deref(), cx);
        ProjectHost {
            root,
            project: None,
            documents: Documents::default(),
            lsp: lsp::HostLsp::default(),
            links: links::HostLinks::default(),
            lint: Default::default(),
            format: Default::default(),
            given,
            config_version: cx.global::<glint_base::config::AppConfig>().version,
            // An install or Disable in any window, a setting changed anywhere: the
            // folder follows once, whichever windows show it.
            _globals: vec![
                cx.observe_global::<glint_extensions_ui::extensions_store::StoreState>(
                    |host, cx| {
                        host.install_pending_languages(cx);
                    },
                ),
                cx.observe_global::<glint_base::extensions::GlintExtensions>(|host, cx| {
                    host.follow_given(cx);
                    host.install_pending_languages(cx);
                }),
                cx.observe_global::<glint_base::config::AppConfig>(|host, cx| {
                    host.settings_changed(cx)
                }),
            ],
            attended,
            trusted: std::cell::OnceCell::new(),
            languages: Default::default(),
            language_pending: Vec::new(),
            tracked: HashMap::new(),
            _project: None,
            task_files: Vec::new(),
        }
    }

    fn remember(host: &Entity<ProjectHost>, cx: &mut App) {
        let hosts = cx.default_global::<Hosts>();
        hosts.all.retain(|host| host.upgrade().is_some());
        hosts.all.push(host.downgrade());
    }

    /// The host that serves `document` (some window shows it).
    pub fn serving(document: &Entity<Document>, cx: &App) -> Option<Entity<ProjectHost>> {
        cx.try_global::<Hosts>()?
            .all
            .iter()
            .filter_map(WeakEntity::upgrade)
            .find(|host| host.read(cx).tracked.contains_key(&document.entity_id()))
    }

    /// Apply editor language choices from the one folder serving this shared document.
    /// Only a view with no host yet uses the folder it was created in.
    pub fn apply_language(document: &Entity<Document>, fallback: Option<&Path>, cx: &mut App) {
        if let Some(host) = Self::serving(document, cx) {
            let folder = host.read(cx).language_settings(cx);
            crate::language::apply_with(document, &folder, cx);
        } else {
            crate::language::apply_in(document, fallback, cx);
        }
    }

    /// The host that has `path` open already, if one does: a file is one document, whatever
    /// folder it is asked from.
    pub fn holding_path(path: &Path, cx: &App) -> Option<Entity<ProjectHost>> {
        cx.try_global::<Hosts>()?
            .all
            .iter()
            .filter_map(WeakEntity::upgrade)
            .find(|host| host.read(cx).documents.get(path).is_some())
    }

    /// Tells the watcher which open files of agent worktrees to report: the project's folder
    /// of worktrees is left out otherwise, and a folder set elsewhere
    /// (`glint.agent.worktreeFolder`) is outside the project. A file open in any window.
    pub fn follow_worktree_files(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let (root, left_out) = {
            let project = project.read(cx);
            (
                project.root().to_path_buf(),
                project.project().options().left_out.clone(),
            )
        };
        let paths: Vec<PathBuf> = self
            .documents
            .all()
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        let followed: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| {
                left_out
                    .iter()
                    .any(|folder| path.starts_with(root.join(folder)))
                    || (!path.starts_with(&root) && self.worktree_of(path, cx).is_some())
            })
            .collect();
        // The Work tool's tasks in worktrees, wherever they are.
        let mut followed: Vec<PathBuf> = followed
            .into_iter()
            .chain(self.task_files.iter().cloned())
            .collect();
        // The global settings watcher follows only one project. Revoking a
        // panel's access in another must work even if git ignores .glint.
        if glint_base::panel::active(cx) {
            followed.push(glint_settings::paths::project_settings_path(&root));
            followed.push(root.join(".glint"));
        }
        project.update(cx, |project, _| project.follow(followed));
    }

    /// Follows the `task.md` of every task whose live copy is in a worktree: the watcher reports
    /// them as it reports an open file of a worktree.
    pub fn follow_task_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.task_files != files {
            self.task_files = files;
            self.follow_worktree_files(cx);
        }
    }

    /// Whether some window already works with the host's documents: another that opens
    /// the folder joins it, and its servers and findings stay.
    pub fn serves_documents(&self) -> bool {
        !self.tracked.is_empty()
    }

    /// Whether the real app made it.
    pub fn attended(&self) -> bool {
        self.attended
    }

    /// The server of `document`'s file, if one runs, with the file.
    pub fn server_of(&self, document: &Entity<Document>) -> Option<(glint_lsp::Server, PathBuf)> {
        let path = self.lsp.docs.get(&document.entity_id())?.clone();
        let server = self.lsp.manager.as_ref()?.server_for(&path)?;
        Some((server, path))
    }

    /// Settings changed: the folder's linters, servers, links and tools follow.
    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let version = cx.global::<glint_base::config::AppConfig>().version;
        if version == self.config_version {
            return;
        }
        self.config_version = version;
        self.lint_settings_changed(cx);
        self.lsp_settings_changed(cx);
        self.links_settings_changed(cx);
        // A project the settings do not follow reads its own list of turned-off
        // extensions again.
        self.follow_given(cx);
    }

    /// The folder, unless this is the host of a window with no folder.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The folder's project: its watcher, git and index.
    pub fn project(&self) -> Option<&Entity<ProjectState>> {
        self.project.as_ref()
    }

    /// The open documents, one per file.
    pub fn documents(&self) -> &Documents {
        &self.documents
    }

    /// Serves `document`, a file of the folder some window shows: its language server hears
    /// it opened, edited, read again, saved and moved, whichever window shows it, once.
    pub fn track(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let id = document.entity_id();
        if let std::collections::hash_map::Entry::Vacant(entry) = self.tracked.entry(id) {
            entry.insert(
                cx.subscribe(document, |host, document, event: &DocumentEvent, cx| {
                    host.document_event(&document, event, cx)
                }),
            );
            // Its last view gone (whenever the last holder lets go of it): the server and
            // the linters forget it.
            let host = cx.entity().downgrade();
            cx.observe_release(document, move |_, _, cx| {
                let host = host;
                cx.defer(move |cx| {
                    host.update(cx, |host, cx| host.lsp_prune(cx)).ok();
                });
            })
            .detach();
            // An editable diff may be the only tab showing this file.
            self.language_opened(document, cx);
            // Already read (an untitled file that got a path, a restored tab): the
            // others are linted when they are loaded.
            self.lint_document(document, LintTrigger::Opened, cx);
            // A worktree's file is followed on disk, wherever the agent writes it.
            self.follow_worktree_files(cx);
        }
        self.lsp_open(document, cx);
    }

    /// What a document of the folder did, for its links, language server and linters.
    fn document_event(
        &mut self,
        document: &Entity<Document>,
        event: &DocumentEvent,
        cx: &mut Context<Self>,
    ) {
        self.links_document_event(document, event, cx);
        match event {
            DocumentEvent::PathChanged => {
                self.lsp_path_changed(document, cx);
                // What was said was about the old path. A window moves the document's
                // entry to the new one as it hears of this: after it, then.
                let (host, document) = (cx.entity().downgrade(), document.clone());
                cx.defer(move |cx| {
                    host.update(cx, |host, cx| {
                        // Its entry follows, whichever window saved it under a new name.
                        let repo = host
                            .project
                            .as_ref()
                            .and_then(|project| project.read(cx).project().repository().cloned());
                        let gutter = gutter_enabled(cx);
                        if let Some(created) = host.documents.repath(&document, repo, gutter, cx) {
                            cx.emit(HostEvent::Gutter(document.clone(), created));
                        }
                        host.lint_prune(cx);
                        host.lint_document(&document, LintTrigger::Opened, cx);
                    })
                    .ok();
                });
            }
            DocumentEvent::Edited { changes, .. } => {
                self.lsp_changed(document, changes, cx);
                self.lint_document(document, LintTrigger::Edited, cx);
            }
            DocumentEvent::Loaded | DocumentEvent::Reloaded => {
                if matches!(event, DocumentEvent::Loaded) {
                    self.language_opened(document, cx);
                } else {
                    crate::language::apply_with(document, &self.language_settings(cx), cx);
                }
                self.lsp_reloaded(document, cx);
                self.lint_document(document, LintTrigger::Opened, cx);
            }
            DocumentEvent::Saved => {
                // A save replaces the file (another inode): its entry follows.
                self.documents.refresh_identity(document);
                self.lsp_saved(document);
                self.lint_saved(document, cx);
            }
            _ => {}
        }
    }

    /// Files changed on disk: the open documents of them read their files again (once,
    /// whichever windows show them), and follow a move made outside the app.
    // One stat per rename the watcher reports, to tell a rename outside Glint from one made here.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    fn follow_the_disk(&mut self, events: &[glint_project::ProjectEvent], cx: &mut Context<Self>) {
        use glint_project::ProjectEvent;
        let mut paths: Vec<&Path> = Vec::new();
        let mut rescan = false;
        for event in events {
            match event {
                ProjectEvent::Created { path, .. } | ProjectEvent::Modified { path } => {
                    paths.push(path)
                }
                ProjectEvent::Renamed { from, to, .. } => {
                    // Moved outside the app (`git mv`, a shell): open documents follow.
                    if !from.exists() {
                        for (document, new) in self.documents.renamed(from, to) {
                            document.update(cx, |doc, cx| doc.set_path(new, cx));
                        }
                    }
                    paths.push(to)
                }
                ProjectEvent::Rescan { .. } => rescan = true,
                // The tab shows "(deleted)"; a save writes the file again.
                ProjectEvent::Removed { path } => paths.push(path),
                ProjectEvent::GitStateChanged => {}
            }
        }
        for (path, document) in self.documents.all() {
            // A removed folder takes the open files below it along.
            if rescan || paths.iter().any(|p| path.starts_with(p)) {
                document.update(cx, |doc, cx| doc.check_disk(cx));
            }
        }
    }

    /// Says `notification` through the windows that hold the host.
    pub fn notify(&mut self, notification: Notification, cx: &mut Context<Self>) {
        cx.emit(HostEvent::Notify(notification));
    }

    /// Whether the folder is trusted (asked once): servers and linters run only then. A
    /// host with no folder has nothing to trust.
    pub fn folder_trusted(&self) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        *self
            .trusted
            .get_or_init(|| glint_base::persistence::is_trusted(root))
    }

    /// The folder was trusted (Trust Folder in any window): asked again, and its servers
    /// start for its open documents.
    pub fn trusted_now(&mut self, cx: &mut Context<Self>) {
        self.trusted = std::cell::OnceCell::new();
        for (_, document) in self.documents.all() {
            self.language_opened(&document, cx);
        }
        self.lint_reset(cx);
        self.lsp_reset(cx);
    }

    /// Whether the extension `id` would be offered for a file of the folder: offers are on,
    /// it is not installed, and it was not offered for the folder yet.
    pub fn may_offer(&self, id: &str, cx: &App) -> bool {
        let language = glint_extensions_ui::extensions_store::OFFERS
            .iter()
            .any(|(_, candidate)| *candidate == id);
        !(language && self.automatic_languages_enabled(cx))
            && !self.recommendations_ignored(cx)
            && !self.language_settings(cx).disabled.contains(id)
            && glint_extensions_ui::extensions_store::offer_allowed(id, cx)
            && !self.lsp.offered.contains(id)
            && !self.language_install_in_progress(id, cx)
    }

    /// The agent worktree `path` is in: its folder and branch. A worktree in the project's
    /// folder of worktrees, or the worktree of an open chat in any window.
    pub fn worktree_of(&self, path: &Path, cx: &mut App) -> Option<(PathBuf, String)> {
        if let Some(project) = &self.project
            && let Some(found) = left_out_worktree(project.read(cx), path)
        {
            return Some(found);
        }
        let chats = glint_agent_ui::agent::chats_list::chats(cx);
        chats.read(cx).live().into_iter().find_map(|chat| {
            let worktree = chat.read(cx).chat_worktree()?;
            path.starts_with(&worktree.path)
                .then(|| (worktree.path.clone(), worktree.branch.clone()))
        })
    }

    /// The folders whose hosts some window holds now (tests).
    pub fn folders(cx: &App) -> Vec<PathBuf> {
        cx.try_global::<Hosts>()
            .map(|hosts| {
                hosts
                    .folders
                    .values()
                    .filter_map(|host| host.upgrade()?.read(cx).root.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// How the hosts are keyed: the folder with its links resolved, so `~/p` and `/Users/me/p/`
/// find one host.
fn key(root: &Path) -> PathBuf {
    std::fs::canonicalize(root)
        .or_else(|_| std::path::absolute(root))
        .unwrap_or_else(|_| root.to_path_buf())
}

/// The branch of the worktree at `folder` (its short commit when detached), read from its
/// files; `None` when it is no worktree.
fn branch_at(folder: &Path) -> Option<String> {
    let repo = Repository::discover_with(folder, GitOptions::default()).ok()??;
    if repo.git_dir() == repo.common_dir() {
        return None;
    }
    Some(match repo.head().ok()? {
        Head::Branch { name, .. } | Head::Unborn { name } => name,
        Head::Detached { oid } => glint_project::git::worktree::short_id(&oid).to_owned(),
    })
}

/// The worktree in `project`'s folder of agent worktrees that `path` is in: its folder and
/// branch.
pub fn left_out_worktree(
    project: &glint_base::project::ProjectState,
    path: &Path,
) -> Option<(PathBuf, String)> {
    let root = project.root();
    for left_out in &project.project().options().left_out {
        let folder = root.join(left_out);
        if let Ok(rest) = path.strip_prefix(&folder)
            && let Some(name) = rest.components().next()
        {
            let worktree = folder.join(name);
            if let Some(branch) = branch_at(&worktree) {
                return Some((worktree, branch));
            }
        }
    }
    None
}
