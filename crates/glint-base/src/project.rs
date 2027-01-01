//! The open folder as a GPUI entity: glint-project's [`Project`], its background
//! file index, the file watcher and git state (branch, ahead/behind, branches,
//! per-file status). Tools subscribe to [`ProjectUpdate`]s instead of watching the
//! disk themselves.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use glint_project::git::{ChangeKind, GitOptions, GitPath, Head, StatusMap, StatusOptions};
use glint_project::{
    IndexStatus, Project, ProjectEvent, ProjectIndex, ProjectOptions, ProjectWatcher, RecentFiles,
    WatchBatch, WatcherOptions,
};
use glint_settings::Settings;
use gpui_kit::{AppContext as _, Context, EventEmitter, Task, WeakEntity};

/// Git facts shown in the title bar and used by the tree.
#[derive(Clone, Debug, Default)]
pub struct GitInfo {
    /// Branch name, or the short commit id when detached.
    pub head: Option<String>,
    /// HEAD is detached.
    pub detached: bool,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// Local branches.
    pub branches: Vec<String>,
    /// Per-file status (repository-relative keys).
    pub status: Arc<StatusMap>,
}

/// What changed.
#[derive(Clone, Debug)]
pub enum ProjectUpdate {
    /// Files changed on disk (absolute paths).
    Files(Arc<Vec<ProjectEvent>>),
    /// Files git ignores changed on disk (absolute paths). Only the Files tree lists them,
    /// dimmed (`explorer.excludeGitIgnore` off), so only the tree and the open tabs of such
    /// files take these. Git's status, the index, search, lint, import links and the other
    /// views leave them out: no git status runs for them.
    IgnoredFiles(Arc<Vec<ProjectEvent>>),
    /// Git state was refreshed.
    Git,
    /// What [`ProjectState::indexing`] says changed.
    Index,
    /// The repository handle was replaced (`git init`, the folder became trusted):
    /// re-read [`ProjectState::project`]`.repository()`.
    Repository,
    /// The filters changed with the settings (`explorer.excludeGitIgnore`,
    /// `files.exclude`): re-read [`ProjectState::project`]`.options()`, and read the disk
    /// again. The repository is the same one.
    Options,
}

/// How long a folder's first walk runs before the title bar says so. Most end sooner, and a line
/// that only flashes distracts and tells nothing.
const INDEXING_SHOWN_AFTER: Duration = Duration::from_secs(1);

/// What the title bar says of an index that is `status` after `time`: the files found so far
/// while the first walk takes long, nothing otherwise. A later walk goes on behind a list that
/// has the whole project, so it is no news.
fn indexing(status: IndexStatus, time: Duration) -> Option<usize> {
    match status {
        IndexStatus::Indexing { files } if time >= INDEXING_SHOWN_AFTER => Some(files),
        IndexStatus::Indexing { .. } | IndexStatus::Ready { .. } => None,
    }
}

/// The open project (a GPUI entity).
pub struct ProjectState {
    project: Arc<Project>,
    watch: bool,
    index: ProjectIndex,
    /// When `index` began its first walk.
    index_began: Instant,
    indexing: Option<usize>,
    git: GitInfo,
    /// Recently opened files (root-relative), most recent first.
    pub recent: RecentFiles,
    watcher: Option<(ProjectWatcher, crossbeam_channel::Receiver<WatchBatch>)>,
    /// What the watcher reports even where its filters would drop it
    /// ([`ProjectState::follow`]), so that a new watcher follows it too.
    followed: Vec<PathBuf>,
    git_task: Option<Task<()>>,
    git_dirty: bool,
    /// How many times git state was read (see [`ProjectState::git_refreshes`]).
    git_refreshes: u64,
    /// Options refused because their globs do not compile, so that they are reported once.
    refused: Option<ProjectOptions>,
    _poll: Task<()>,
}

impl EventEmitter<ProjectUpdate> for ProjectState {}

/// Filtering options from the settings (`files.exclude` on top of the defaults).
pub fn project_options(settings: &Settings) -> ProjectOptions {
    let mut options = ProjectOptions {
        // The Files tree lists what git ignores, dimmed, as VS Code does (`.env` was nowhere
        // to be seen): `explorer.excludeGitIgnore` hides it. The index and search still
        // leave it out. The watcher then reports ignored paths too, apart from the rest,
        // and `poll` sends those to the tree and the open tabs alone.
        tree_show_ignored: !settings.explorer.exclude_git_ignore,
        // The tree hides nothing, not `.git`, `files.exclude` or the worktrees folder either
        // (the product owner wants to see everything in it); `explorer.showExcluded` hides them.
        tree_show_excluded: settings.explorer.show_excluded,
        ..ProjectOptions::default()
    };
    for glob in settings.files.excluded_globs() {
        if !options.exclude.iter().any(|g| g == glob) {
            options.exclude.push(glob.to_string());
        }
    }
    // The folder of agent chats' worktrees, when it is inside the project: other checkouts of the
    // project, left out on their own as `.git` is.
    options.left_out = glint_project::git::worktree::worktrees_folder(
        Path::new("."),
        &settings.glint.agent_worktree_folder,
        dirs::home_dir().as_deref(),
    )
    .ok()
    .and_then(|folder| folder.inside_project)
    .into_iter()
    .collect();
    options
}

/// The `PATH` the person's programs run with where [`program_path`] says, once the app gave
/// one ([`use_login_path`]).
static GIT_PATH: OnceLock<GitPath> = OnceLock::new();

/// Git in a trusted folder, and the hooks, filters and credential helpers it runs, and an
/// agent's CLI and what it runs, find programs as a terminal does from now on: on the login
/// shell's `PATH`. An app started from Finder or the Dock has a bare one, without Homebrew,
/// nvm or volta, so a husky hook's `npm` was not found, nor `node` for Claude Code installed
/// with npm. The shell is asked now, in the background, and has usually answered before the
/// first git runs; a program that starts sooner waits for it on its own thread, never the
/// UI's. Only the real app calls this: tests and screenshots start no shell.
pub fn use_login_path() {
    use_program_path(GitPath::new(glint_lint::login_path));
    use_agent_trust();
    // The skills the person keeps at home, for every agent.
    if let Some(home) = dirs::home_dir() {
        glint_agent::skills::use_home(home);
    }
    let asked = std::thread::Builder::new()
        .name("glint-login-path".into())
        .spawn(|| {
            let _ = glint_lint::login_path();
        });
    if let Err(error) = asked {
        log::warn!("cannot ask the login shell for its PATH: {error}");
    }
}

/// The person's programs run with `path` from now on, where [`program_path`] says: git in a
/// trusted folder, and an agent's CLI ([`use_login_path`] gives the login shell's; tests give
/// a folder of their own). Only the first call counts, and folders already open keep the
/// options they were opened with.
pub fn use_program_path(path: GitPath) {
    GIT_PATH.set(path).ok();
    glint_agent::program_path::use_source(program_path);
}

/// Agents' CLIs take each folder's trust from now on ([`agent_trusts`]): in a folder the
/// person has not trusted, Claude Code runs none of the folder's own configuration, and an
/// ACP agent does not start (`glint_agent::acp::starts_in`). Only the real app calls this
/// (and tests of it): elsewhere every folder counts as trusted.
pub fn use_agent_trust() {
    glint_agent::program_path::use_trust(agent_trusts);
}

/// Whether an agent's CLI started in `folder` may run the folder's own configuration and use
/// its relative `PATH` entries: a trusted folder ([`crate::persistence::is_trusted`]: a
/// linked worktree of a trusted project is), and the home folder, where a chat with no folder
/// works: the person's own, as a terminal's first folder is. Reads files: never on the UI
/// thread.
pub fn agent_trusts(folder: &Path) -> bool {
    crate::persistence::is_trusted(folder) || is_home(folder)
}

/// The `PATH` an agent's CLI started for `folder` gets (`None`: for no folder, as a
/// sign-in is), from the one the app gave ([`use_program_path`]); `None` before it gave one
/// (tests, screenshots): this process's own. Whole for no folder, for a trusted one
/// ([`crate::persistence::is_trusted`]: a linked worktree of a trusted project is) and for the
/// home folder, where a chat with no folder works: the person's own, as a terminal's first
/// folder is. In a folder the person has not trusted, without its relative entries (`.`,
/// `node_modules/.bin`, an empty one): they would name the folder's own files, which could
/// stand in for `node`. Git there gets none of it ([`git_options`]).
/// Reads `trusted.json`, and the login shell's `PATH` may take seconds the first time: never
/// on the UI thread.
pub fn program_path(folder: Option<&Path>) -> Option<std::ffi::OsString> {
    let path = GIT_PATH.get()?.get();
    match folder {
        Some(folder) if !agent_trusts(folder) => absolute_entries(&path),
        _ => Some(path),
    }
}

/// `path` with only its absolute entries; `None` if they cannot be joined again.
fn absolute_entries(path: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    std::env::join_paths(std::env::split_paths(path).filter(|entry| entry.is_absolute())).ok()
}

/// Whether `folder` is the person's home folder.
fn is_home(folder: &Path) -> bool {
    let canonical =
        |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    dirs::home_dir().is_some_and(|home| canonical(&home) == canonical(folder))
}

/// How git runs for a folder: an untrusted folder's repository runs none of its own
/// programs (hooks, clean/smudge filters, external diff, ssh, credential and signing
/// programs, fsmonitor), so opening a downloaded repository cannot execute code.
pub fn git_options(trusted: bool) -> GitOptions {
    GitOptions {
        untrusted: !trusted,
        // Passphrases and passwords are asked in Glint (`askpass`).
        env: crate::askpass::git_env(),
        // Hooks, filters and credential helpers are the person's tools: git finds them as a
        // terminal does. An untrusted folder runs none of them and keeps Glint's `PATH`.
        path: GIT_PATH.get().filter(|_| trusted).cloned(),
        ..GitOptions::default()
    }
}

fn start_watcher(
    project: &Project,
    followed: &[PathBuf],
) -> Option<(ProjectWatcher, crossbeam_channel::Receiver<WatchBatch>)> {
    match project.watch_channel(WatcherOptions::default()) {
        Ok((watcher, batches)) => {
            if !followed.is_empty() {
                watcher.follow(followed.iter().cloned());
            }
            Some((watcher, batches))
        }
        Err(error) => {
            log::warn!("file watcher: {error}");
            None
        }
    }
}

impl ProjectState {
    /// Opens `root` with the filtering options of `settings` (cheap: discovers the
    /// repository from files, spawns nothing). Git runs hardened unless `trusted`
    /// (see [`git_options`]).
    pub fn open_project(
        root: &Path,
        settings: &Settings,
        trusted: bool,
    ) -> glint_project::Result<Arc<Project>> {
        Ok(Arc::new(Project::open_with_git(
            root,
            project_options(settings),
            git_options(trusted),
        )?))
    }

    /// Starts indexing, watching (when `watch`) and the first git refresh.
    pub fn new(project: Arc<Project>, watch: bool, cx: &mut Context<Self>) -> Self {
        let index = project.spawn_index(|_| {});
        let watcher = if watch {
            start_watcher(&project, &[])
        } else {
            None
        };
        let poll = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                    break;
                }
            }
        });
        let mut state = Self {
            project,
            watch,
            index,
            index_began: cx.background_executor().now(),
            indexing: None,
            git: GitInfo::default(),
            recent: RecentFiles::new(50, 4),
            watcher,
            followed: Vec::new(),
            git_task: None,
            git_dirty: true,
            git_refreshes: 0,
            refused: None,
            _poll: poll,
        };
        state.refresh_git(cx);
        state
    }

    /// The project root.
    pub fn root(&self) -> &Path {
        self.project.root()
    }

    /// The glint-project handle.
    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    /// Whether git may run the repository's own programs (hooks, filters…).
    pub fn is_trusted(&self) -> bool {
        self.project
            .repository()
            .is_none_or(|repo| !repo.options().untrusted)
    }

    /// Discovers the repository again (after `git init`, or with new trust) without
    /// touching anything else: tabs, the index and the tree stay as they are.
    pub fn reload_repository(&mut self, trusted: bool, cx: &mut Context<Self>) {
        let reopened = Project::open_with_git(
            self.project.root(),
            self.project.options().clone(),
            git_options(trusted),
        );
        match reopened {
            Ok(project) => {
                let project = Arc::new(project);
                if self.watch {
                    // The watcher also follows the (possibly new) git directory.
                    self.watcher = start_watcher(&project, &self.followed);
                }
                self.project = project;
                self.git = GitInfo::default();
                cx.emit(ProjectUpdate::Repository);
                self.refresh_git(cx);
                cx.notify();
            }
            Err(error) => log::warn!("cannot re-open the repository: {error}"),
        }
    }

    /// Filters with `options` from now on (the settings changed): the Files tree hides or
    /// lists what git ignores, or other excluded files, without the folder being opened
    /// again, as VS Code does. The watcher starts again with them and the index is built
    /// again; tools re-read the options on [`ProjectUpdate::Options`].
    ///
    /// Options whose globs do not compile (a mistyped `files.exclude`) change nothing: the
    /// folder keeps its filters, its watcher and its index. The error is returned once for
    /// those options, not on every later change of settings.
    pub fn set_options(
        &mut self,
        options: ProjectOptions,
        cx: &mut Context<Self>,
    ) -> glint_project::Result<()> {
        if *self.project.options() == options {
            // Back to what applies: the same mistake made again is said again.
            self.refused = None;
            return Ok(());
        }
        if self.refused.as_ref() == Some(&options) {
            return Ok(());
        }
        if let Err(error) = options.check(self.project.root()) {
            self.refused = Some(options);
            return Err(error);
        }
        self.refused = None;
        let project = Arc::new(self.project.with_options(options));
        if self.watch {
            let mut watcher = start_watcher(&project, &self.followed);
            if watcher.is_none() {
                // Linux counts the watches of both watchers, and a large folder may not
                // have room for two: the old one goes first, with what it reported.
                self.poll(cx);
                self.watcher = None;
                watcher = start_watcher(&project, &self.followed);
            }
            // What the old watcher reported until the new one started is taken.
            self.poll(cx);
            self.watcher = watcher;
        }
        self.project = project;
        // Changes still in the old watcher's debounce window go with it, so everything
        // reads the disk again: the index is built again, git state is read again, and on
        // `Options` the tree reads its open folders and the open tabs check their files.
        self.index = self.project.spawn_index(|_| {});
        self.index_began = cx.background_executor().now();
        self.indexing = None;
        cx.emit(ProjectUpdate::Index);
        self.git_dirty = true;
        cx.emit(ProjectUpdate::Options);
        cx.notify();
        Ok(())
    }

    /// Reports changes to `paths` even inside a left-out folder (an agent worktree's
    /// files open in the editor, so their tabs reload when the agent writes them).
    pub fn follow(&mut self, paths: Vec<PathBuf>) {
        if let Some((watcher, _)) = &self.watcher {
            watcher.follow(paths.iter().cloned());
        }
        self.followed = paths;
    }

    /// The background index.
    pub fn index(&self) -> &ProjectIndex {
        &self.index
    }

    /// The files found so far, for the title bar, while the folder's first walk takes long.
    pub fn indexing(&self) -> Option<usize> {
        self.indexing
    }

    /// Git state.
    pub fn git(&self) -> &GitInfo {
        &self.git
    }

    /// The folder name.
    pub fn name(&self) -> String {
        self.root()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root().display().to_string())
    }

    /// Root-relative path with `/` separators (`None` outside the root).
    pub fn relative(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(self.root()).ok()?;
        Some(
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// Git change of a file or directory (absolute path).
    pub fn git_status(&self, path: &Path) -> Option<ChangeKind> {
        let repo = self.project.repository()?;
        let rel = repo.relative_path(path).ok()?;
        self.git.status.kind_for(&rel)
    }

    /// Records an opened file for the recency boost.
    pub fn touch_recent(&mut self, path: &Path) {
        if let Some(rel) = self.relative(path) {
            self.recent.touch(&rel);
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let time = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.index_began);
        let indexing = indexing(self.index.status(), time);
        if indexing != self.indexing {
            self.indexing = indexing;
            cx.emit(ProjectUpdate::Index);
            cx.notify();
        }
        let mut batches: Vec<ProjectEvent> = Vec::new();
        let mut ignored: Vec<ProjectEvent> = Vec::new();
        if let Some((_, rx)) = &self.watcher {
            while let Ok(batch) = rx.try_recv() {
                batches.extend(batch.events);
                ignored.extend(batch.ignored);
            }
        }
        // What git ignores, told apart by the watcher, goes to the tree and the open tabs
        // alone: a build writing `target/` or a growing log must not run git status and
        // refresh every view on each write.
        if !ignored.is_empty() {
            cx.emit(ProjectUpdate::IgnoredFiles(Arc::new(ignored)));
        }
        if !batches.is_empty() {
            // Any change can change a file's status; HEAD moves arrive as
            // GitStateChanged. Refreshes are coalesced by `git_task`.
            self.git_dirty = true;
            let events = Arc::new(batches);
            let index = self.index.clone();
            let for_index = Arc::clone(&events);
            cx.background_spawn(async move { index.apply_events(&for_index) })
                .detach();
            cx.emit(ProjectUpdate::Files(events));
        }
        if self.git_dirty && self.git_task.is_none() {
            self.refresh_git(cx);
        }
    }

    /// How many times git state was read since the folder was opened (tests: a change
    /// to what git ignores reads nothing).
    pub fn git_refreshes(&self) -> u64 {
        self.git_refreshes
    }

    /// Re-reads git state on a background thread.
    pub fn refresh_git(&mut self, cx: &mut Context<Self>) {
        self.git_dirty = false;
        let Some(repo) = self.project.repository().cloned() else {
            return;
        };
        self.git_refreshes += 1;
        let task = cx.background_spawn(async move {
            let head = repo.head().ok();
            let upstream = repo.upstream().ok().flatten();
            let branches = repo.branches().unwrap_or_default();
            let status = repo
                .status(StatusOptions::default())
                .map(|report| StatusMap::new(&report))
                .unwrap_or_default();
            (head, upstream, branches, status)
        });
        self.git_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let (head, upstream, branches, status) = task.await;
            this.update(cx, |this, cx| {
                this.git = GitInfo {
                    detached: matches!(head, Some(Head::Detached { .. })),
                    head: head.map(|h| h.label()),
                    ahead: upstream.as_ref().map_or(0, |u| u.ahead),
                    behind: upstream.as_ref().map_or(0, |u| u.behind),
                    branches,
                    status: Arc::new(status),
                };
                this.git_task = None;
                cx.emit(ProjectUpdate::Git);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Checks out a local branch; the result arrives as a git refresh (errors as
    /// `Err` text).
    pub fn checkout(&mut self, branch: String, cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        let Some(repo) = self.project.repository().cloned() else {
            return Task::ready(Err(anyhow::anyhow!("No repository")));
        };
        let run = cx.background_spawn(async move {
            // `--` ends the ref list: a branch named like a file stays a branch.
            repo.run(["checkout", branch.as_str(), "--"])?;
            Ok(())
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let result = run.await;
            this.update(cx, |this, cx| this.refresh_git(cx)).ok();
            result
        })
    }
}

/// glint-project change kind → glint-ui status badge.
pub fn ui_git_status(kind: ChangeKind) -> glint_ui::GitStatus {
    use glint_ui::GitStatus as G;
    match kind {
        ChangeKind::Ignored => G::Ignored,
        ChangeKind::Untracked => G::Untracked,
        ChangeKind::Added => G::Added,
        ChangeKind::Renamed => G::Renamed,
        ChangeKind::TypeChanged | ChangeKind::Modified => G::Modified,
        ChangeKind::Deleted => G::Deleted,
        ChangeKind::Conflicted => G::Conflict,
    }
}

#[cfg(test)]
mod tests {
    use glint_tools::test_support::views::record;
    use glint_tools::test_support::{TempDir, init_repo};
    use gpui_kit::TestAppContext;

    use super::*;

    /// The tree lists everything unless a setting hides it, as VS Code does: what git ignores, and
    /// what `files.exclude` names. Go to File and Search leave both out either way.
    #[test]
    fn what_the_tree_shows_follows_the_settings() {
        // Whether the tree shows both, and whether the others leave both out.
        let tree = |hides_ignored: bool, shows_excluded: bool| {
            let mut settings = Settings::default();
            settings.explorer.exclude_git_ignore = hides_ignored;
            settings.explorer.show_excluded = shows_excluded;
            let options = project_options(&settings);
            let excluded = options.exclude.iter().any(|glob| glob == "**/.DS_Store");
            (
                [options.tree_show_ignored, options.tree_show_excluded],
                [options.respect_gitignore, excluded],
            )
        };
        assert_eq!(tree(false, true), ([true, true], [true, true]));
        assert_eq!(tree(true, true), ([false, true], [true, true]));
        assert_eq!(tree(false, false), ([true, false], [true, true]));
        let default = project_options(&Settings::default());
        assert!(default.tree_show_ignored && default.tree_show_excluded);
    }

    /// The title bar speaks of the first walk alone, and only of a long one.
    #[test]
    fn only_a_long_first_walk_is_shown() {
        let walking = IndexStatus::Indexing { files: 7 };
        let just_before = INDEXING_SHOWN_AFTER - Duration::from_millis(1);
        assert_eq!(indexing(walking, just_before), None);
        assert_eq!(indexing(walking, INDEXING_SHOWN_AFTER), Some(7));
        let ready = IndexStatus::Ready { files: 7 };
        assert_eq!(indexing(ready, INDEXING_SHOWN_AFTER), None);
    }

    /// The watcher tells a change to what git ignores apart from the others, and git is not read
    /// for it: a build writes `target/` all the time. For any other change it is.
    #[gpui_kit::test]
    fn a_change_git_ignores_is_told_apart_and_reads_no_git(cx: &mut TestAppContext) {
        let folder = TempDir::new("project-state").expect("a folder");
        init_repo(folder.path()).expect("a repository");
        let project = ProjectState::open_project(folder.path(), &Settings::default(), false);
        let project = project.expect("the folder");
        let state = cx.new(|cx| ProjectState::new(project, true, cx));
        // The test tells what the watcher would.
        let (watched, batches) = crossbeam_channel::unbounded();
        state.update(cx, |state, _| {
            state.watcher.as_mut().expect("a watcher").1 = batches;
        });
        let updates = record::<_, ProjectUpdate>(cx, &state);
        // What was told after a while, and how often git was read by then.
        let told = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            let updates = updates.take().into_iter();
            let paths = updates.filter_map(|update| match update {
                ProjectUpdate::Files(events) => Some(("files", events.to_vec())),
                ProjectUpdate::IgnoredFiles(events) => Some(("ignored", events.to_vec())),
                ProjectUpdate::Git => Some(("git", Vec::new())),
                _ => None,
            });
            let paths = paths.collect::<Vec<_>>();
            (paths, state.read_with(cx, |state, _| state.git_refreshes()))
        };
        assert_eq!(told(cx), (vec![("git", Vec::new())], 1), "as it opens");
        let changed = |name: &str| {
            let path = folder.path().join(name);
            vec![ProjectEvent::Modified { path }]
        };
        let batch = |events, ignored| WatchBatch { events, ignored };
        let log = changed("build.log");
        watched.send(batch(Vec::new(), log.clone())).expect("told");
        assert_eq!(told(cx), (vec![("ignored", log)], 1));
        let notes = changed("notes.md");
        watched
            .send(batch(notes.clone(), Vec::new()))
            .expect("told");
        assert_eq!(told(cx), (vec![("files", notes), ("git", Vec::new())], 2));
    }
}
