//! Debounced file watching producing typed [`ProjectEvent`]s, on `notify`: FSEvents on
//! macOS, inotify on Linux, `ReadDirectoryChangesW` on Windows.
//!
//! Raw events are coalesced per path for [`WatcherOptions::debounce`] after the last event
//! (at most [`WatcherOptions::max_delay`] after the first), then reconciled with the disk —
//! whether a path exists now decides between created/modified and removed, which makes the
//! result independent of how the platform reports renames. Excluded paths and git-ignored
//! ones are dropped, or reported apart ([`WatchBatch::ignored`]) for a tree that lists them
//! ([`WatcherOptions::report_excluded`], [`WatcherOptions::filter_ignored`]). Changes inside the git directory collapse into one
//! [`ProjectEvent::GitStateChanged`], and an edited `.gitignore`/`.ignore` adds a
//! [`ProjectEvent::Rescan`] of its directory (`.git/info/exclude`: of the root).
//!
//! FSEvents coalesces flags, so a modified file may be reported as
//! [`ProjectEvent::Created`]; consumers should treat `Created` for a known path as a
//! modification.
//!
//! inotify watches a new folder from a moment after it appeared: the folder is reported,
//! what was put into it in that moment may not be. Read a created folder from the disk,
//! as [`ProjectIndex::apply_events`](crate::ProjectIndex::apply_events) does.
//!
//! On Linux a recursive watch is one inotify watch per folder, ignored folders included,
//! out of a number all programs of the user share (`fs.inotify.max_user_watches`). When
//! none are left, starting the watcher fails with [`Error::WatchLimit`], whose message
//! says how to raise the limit. When they run out later, for folders created while
//! watching, the watcher goes on with what it has, logs the same advice once and asks for
//! a [`ProjectEvent::Rescan`] of the root.
//!
//! ```no_run
//! use glint_project::{ProjectOptions, ProjectWatcher, WatcherOptions};
//! let (watcher, events) = ProjectWatcher::with_channel(
//!     "/path/to/project",
//!     &ProjectOptions::default(),
//!     WatcherOptions::default(),
//! )
//! .expect("watch");
//! for batch in events.iter() {
//!     println!("{:?}", batch.events);
//! }
//! # drop(watcher);
//! ```

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecursiveMode, Watcher};

use crate::error::{Error, Result};
use crate::events::{ProjectEvent, is_ignore_file};
use crate::options::{PathFilter, ProjectOptions, Verdict};

/// Tuning for [`ProjectWatcher`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatcherOptions {
    /// Quiet time after the last raw event before a batch is emitted.
    pub debounce: Duration,
    /// Upper bound on how long a batch may be held back during continuous activity.
    pub max_delay: Duration,
    /// Git directories to classify as repository state (`git_dir` and `common_dir` of the
    /// repository, see [`crate::git::Repository`]). Watched too when outside the root.
    pub git_dirs: Vec<PathBuf>,
    /// Drop events for git-ignored paths. Off (the tree lists ignored entries), they are
    /// reported apart, in [`WatchBatch::ignored`].
    pub filter_ignored: bool,
    /// Report changes to paths hidden everywhere (`.git` inside the root, `files.exclude`
    /// matches, the left-out folders) apart, in [`WatchBatch::ignored`], as ignored ones
    /// are: for a tree that lists them dimmed
    /// ([`ProjectOptions::tree_show_excluded`](crate::ProjectOptions::tree_show_excluded)).
    /// Apart from [`filter_ignored`](Self::filter_ignored): what git ignores is dropped or
    /// reported as that says.
    pub report_excluded: bool,
    /// A batch with more distinct paths than this becomes a single [`ProjectEvent::Rescan`]
    /// of the root.
    pub max_batch: usize,
}

/// One debounced batch of a [`ProjectWatcher`].
///
/// The watcher already classifies every path with rules it keeps current (it reads them
/// again when a `.gitignore`, `.ignore` or `.git/info/exclude` changes, and after it lost
/// events), so it is the one that tells what git ignores apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchBatch {
    /// What everyone follows: the tree, the index, search and git status. Exactly what the
    /// watcher reports with [`WatcherOptions::filter_ignored`] on.
    pub events: Vec<ProjectEvent>,
    /// Changes to paths git ignores, reported only with [`WatcherOptions::filter_ignored`]
    /// off: for a tree that lists ignored entries dimmed and for the open tabs of such files.
    /// The index, search and git status leave these paths out, so nothing else needs them: a
    /// build writing `target/` or a growing log must not run `git status` on each write.
    pub ignored: Vec<ProjectEvent>,
}

impl WatchBatch {
    /// Whether the batch reports nothing.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.ignored.is_empty()
    }
}

impl Default for WatcherOptions {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(80),
            max_delay: Duration::from_millis(400),
            git_dirs: Vec::new(),
            filter_ignored: true,
            report_excluded: false,
            max_batch: 10_000,
        }
    }
}

/// Watches a project root recursively and reports debounced, typed event batches.
/// Dropping the watcher stops it.
pub struct ProjectWatcher {
    _watcher: notify::RecommendedWatcher,
    /// Watches the folders of followed files outside the root, apart from the root's
    /// watcher: changing what it watches restarts its stream (FSEvents on macOS), and the
    /// root's must not miss a change meanwhile. Made with the first such folder.
    outside_watcher: parking_lot::Mutex<Option<notify::RecommendedWatcher>>,
    /// Where both watchers send what they see.
    raw_tx: crossbeam_channel::Sender<notify::Result<notify::Event>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    followed: Followed,
    /// The folders watched as a whole (the root and git directories outside it), in
    /// both spellings: a followed file elsewhere gets a watch of its own folder.
    watched: Vec<PathBuf>,
    /// The folders of followed files outside `watched`, watched for them alone.
    outside: parking_lot::Mutex<HashSet<PathBuf>>,
}

/// Paths reported even where the filters would drop them ([`ProjectWatcher::follow`]):
/// each path, and its real spelling, to the spelling the caller gave.
type Followed = Arc<parking_lot::Mutex<HashMap<PathBuf, PathBuf>>>;

impl std::fmt::Debug for ProjectWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectWatcher").finish_non_exhaustive()
    }
}

impl ProjectWatcher {
    /// Starts watching `root`; `callback` receives every non-empty batch on a background
    /// thread.
    fn new(
        root: impl AsRef<Path>,
        project: &ProjectOptions,
        options: WatcherOptions,
        callback: impl FnMut(WatchBatch) + Send + 'static,
    ) -> Result<Self> {
        let root = std::path::absolute(root.as_ref()).map_err(|e| Error::io(root.as_ref(), e))?;
        let filter = PathFilter::new(&root, project)?;
        let (raw_tx, raw_rx) = crossbeam_channel::unbounded();
        let root_tx = raw_tx.clone();
        let mut watcher = notify::recommended_watcher(move |event| {
            root_tx.send(event).ok();
        })
        .map_err(|e| Error::Watch(e.to_string()))?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|e| watch_error(&root, &e))?;

        let mut prefixes = vec![(canonical(&root), root.clone())];
        let mut git_dirs = Vec::new();
        for dir in &options.git_dirs {
            let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.clone());
            if !dir.starts_with(&root) && dir.is_dir() {
                if let Err(err) = watcher.watch(&dir, RecursiveMode::Recursive) {
                    log::warn!("{}", watch_error(&dir, &err));
                }
                prefixes.push((canonical(&dir), dir.clone()));
            }
            git_dirs.push(dir);
        }
        // The default `.git` of the root is always recognized.
        git_dirs.push(root.join(".git"));
        // Longest canonical prefix first, so nested prefixes map correctly.
        prefixes.sort_by_key(|(canon, _)| std::cmp::Reverse(canon.as_os_str().len()));

        let watched: Vec<PathBuf> = prefixes
            .iter()
            .flat_map(|(canon, user)| [canon.clone(), user.clone()])
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let followed = Followed::default();
        let mut state = State {
            root,
            prefixes,
            git_dirs,
            filter,
            options,
            limit_logged: false,
            followed: Arc::clone(&followed),
        };
        let stop_flag = Arc::clone(&stop);
        let mut callback = callback;
        let thread = std::thread::Builder::new()
            .name("glint-watch".into())
            .spawn(move || state.run(&raw_rx, &stop_flag, &mut callback))
            .map_err(|e| Error::Watch(e.to_string()))?;
        Ok(Self {
            _watcher: watcher,
            outside_watcher: parking_lot::Mutex::default(),
            raw_tx,
            stop,
            thread: Some(thread),
            followed,
            watched,
            outside: parking_lot::Mutex::default(),
        })
    }

    /// Reports changes to `paths` (absolute) even where they would be dropped, in the
    /// spelling given here: the files open in the editor from an agent's worktree, in a
    /// left-out folder ([`ProjectOptions::left_out`]) or outside the root (an absolute
    /// `glint.agent.worktreeFolder`), so their tabs reload when the agent writes them. A
    /// file outside the root gets a watch of its folder. Replaces the paths followed
    /// before.
    pub fn follow(&self, paths: impl IntoIterator<Item = PathBuf>) {
        // Each in its real spelling too: events come in the real one outside the root,
        // and a caller may spell a path through a link (`/var` is `/private/var` on macOS).
        let mut followed = HashMap::new();
        let mut folders = HashSet::new();
        for path in paths {
            let real = std::fs::canonicalize(&path).ok();
            let inside = |path: &Path| self.watched.iter().any(|dir| path.starts_with(dir));
            if !inside(&path)
                && !real.as_deref().is_some_and(inside)
                && let Some(folder) = path.parent()
            {
                folders.insert(folder.to_path_buf());
            }
            if let Some(real) = real {
                followed.insert(real, path.clone());
            }
            followed.insert(path.clone(), path);
        }
        *self.followed.lock() = followed;
        let mut outside = self.outside.lock();
        if *outside == folders {
            return;
        }
        let mut watcher = self.outside_watcher.lock();
        if folders.is_empty() {
            *watcher = None;
            outside.clear();
            return;
        }
        if watcher.is_none() {
            let tx = self.raw_tx.clone();
            match notify::recommended_watcher(move |event| {
                tx.send(event).ok();
            }) {
                Ok(made) => *watcher = Some(made),
                Err(err) => {
                    log::warn!("watching files outside the project: {err}");
                    return;
                }
            }
            outside.clear();
        }
        let Some(watcher) = watcher.as_mut() else {
            return;
        };
        for folder in outside.difference(&folders) {
            // A folder gone with its worktree has no watch left to end.
            watcher.unwatch(folder).ok();
        }
        for folder in folders.difference(&outside) {
            if let Err(err) = watcher.watch(folder, RecursiveMode::NonRecursive) {
                log::warn!("{}", watch_error(folder, &err));
            }
        }
        *outside = folders;
    }

    /// Starts watching `root`; every batch that is not empty comes through the channel.
    pub fn with_channel(
        root: impl AsRef<Path>,
        project: &ProjectOptions,
        options: WatcherOptions,
    ) -> Result<(Self, Receiver<WatchBatch>)> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let watcher = Self::new(root, project, options, move |batch| {
            tx.send(batch).ok();
        })?;
        Ok((watcher, rx))
    }
}

impl Drop for ProjectWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The debounce thread notices within its poll interval; do not block the caller.
        drop(self.thread.take());
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What to do when Linux has no inotify watches left: the second half of the sentence
/// "cannot watch <folder> for changes: …" ([`Error::WatchLimit`]).
pub(crate) const WATCH_LIMIT_ADVICE: &str = "the system's limit on watched folders is reached. \
     On Linux, raise it with `sudo sysctl fs.inotify.max_user_watches=524288` \
     (the same line without `sudo sysctl` in /etc/sysctl.conf keeps it after a restart)";

/// Whether `error` says that the system has no watches left (inotify answers `ENOSPC`,
/// which `notify` reports as its own kind so that it does not read as a full disk).
fn is_watch_limit(error: &notify::Error) -> bool {
    matches!(error.kind, notify::ErrorKind::MaxFilesWatch)
}

/// The error for a watch that could not be set up on `path`.
fn watch_error(path: &Path, error: &notify::Error) -> Error {
    if is_watch_limit(error) {
        Error::WatchLimit(path.to_path_buf())
    } else {
        Error::Watch(format!("{}: {error}", path.display()))
    }
}

/// Accumulated raw changes of one path.
#[derive(Clone, Copy, Debug, Default)]
struct Flags {
    created: bool,
    renamed: bool,
}

#[derive(Default)]
struct Pending {
    paths: BTreeMap<PathBuf, Flags>,
    pairs: Vec<(PathBuf, PathBuf)>,
    rescan: bool,
}

struct State {
    root: PathBuf,
    /// (canonical prefix, spelling we report) pairs.
    prefixes: Vec<(PathBuf, PathBuf)>,
    git_dirs: Vec<PathBuf>,
    filter: PathFilter,
    options: WatcherOptions,
    /// Whether running out of watches was logged: once says it, every new folder after
    /// that fails the same way.
    limit_logged: bool,
    followed: Followed,
}

/// How often the debounce thread checks the stop flag while idle.
const IDLE_POLL: Duration = Duration::from_millis(200);

impl State {
    fn run(
        &mut self,
        raw: &Receiver<notify::Result<notify::Event>>,
        stop: &AtomicBool,
        callback: &mut dyn FnMut(WatchBatch),
    ) {
        loop {
            let first = match raw.recv_timeout(IDLE_POLL) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) if stop.load(Ordering::SeqCst) => return,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let mut pending = Pending::default();
            self.add(&mut pending, first);
            let batch_start = Instant::now();
            let mut last = batch_start;
            let mut disconnected = false;
            loop {
                let quiet_left = self.options.debounce.saturating_sub(last.elapsed());
                let total_left = self.options.max_delay.saturating_sub(batch_start.elapsed());
                let wait = quiet_left.min(total_left);
                if wait.is_zero() {
                    break;
                }
                match raw.recv_timeout(wait) {
                    Ok(event) => {
                        self.add(&mut pending, event);
                        last = Instant::now();
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            let batch = self.resolve(pending);
            if !batch.is_empty() && !stop.load(Ordering::SeqCst) {
                callback(batch);
            }
            if disconnected {
                return;
            }
        }
    }

    /// Maps a reported (possibly canonical) path back to the caller's spelling.
    fn map_path(&self, path: &Path) -> PathBuf {
        for (canon, user) in &self.prefixes {
            if let Ok(rest) = path.strip_prefix(canon) {
                return user.join(rest);
            }
        }
        path.to_path_buf()
    }

    fn add(&mut self, pending: &mut Pending, event: notify::Result<notify::Event>) {
        let event = match event {
            Ok(event) => event,
            Err(err) => {
                if !is_watch_limit(&err) {
                    log::warn!("file watcher error: {err}");
                } else if !self.limit_logged {
                    // A folder created while watching got no watch. What was watched
                    // still is.
                    self.limit_logged = true;
                    log::warn!(
                        "folders created in {} from now on are not watched for changes: {WATCH_LIMIT_ADVICE}",
                        self.root.display()
                    );
                }
                pending.rescan = true;
                return;
            }
        };
        if event.need_rescan() {
            pending.rescan = true;
        }
        let paths: Vec<PathBuf> = event.paths.iter().map(|p| self.map_path(p)).collect();
        match event.kind {
            EventKind::Access(_) => {}
            EventKind::Create(_) => {
                for path in paths {
                    pending.paths.entry(path).or_default().created = true;
                }
            }
            EventKind::Modify(ModifyKind::Name(mode)) => {
                if mode == RenameMode::Both && paths.len() == 2 {
                    pending.pairs.push((paths[0].clone(), paths[1].clone()));
                }
                for path in paths {
                    pending.paths.entry(path).or_default().renamed = true;
                }
            }
            _ => {
                for path in paths {
                    pending.paths.entry(path).or_default();
                }
            }
        }
    }

    /// Which git directory (if any) contains `path`, and the path relative to it.
    fn git_relative<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        self.git_dirs
            .iter()
            .find_map(|dir| path.strip_prefix(dir).ok())
    }

    fn resolve(&mut self, pending: Pending) -> WatchBatch {
        if pending.rescan {
            // Events were lost: anything may have changed, ignore files and git state too.
            self.filter.reload();
            return self.rescan_everything();
        }
        if pending.paths.len() > self.options.max_batch {
            // Too many to report one by one: the root is read again. Only by a tree that
            // lists ignored entries when every path is one git ignores (a build writing
            // `target/`, `rm -rf node_modules` with the folder's contents in the same
            // burst): git status is not asked for those.
            let reach = self.reach_of_burst(&pending);
            // An ignore file may be among them.
            self.filter.reload();
            return match reach {
                Reach::Everyone => self.rescan_everything(),
                Reach::Ignored => WatchBatch {
                    ignored: vec![ProjectEvent::Rescan {
                        path: self.root.clone(),
                    }],
                    ..WatchBatch::default()
                },
                Reach::Nobody => WatchBatch::default(),
            };
        }

        // Ignore-file changes first, so the filter below already uses the new rules.
        let mut rescans: Vec<PathBuf> = Vec::new();
        for path in pending.paths.keys() {
            match self.git_relative(path) {
                // `.git/info/exclude` is an ignore file for the whole work tree.
                Some(rel) if rel == Path::new("info/exclude") => {
                    rescans.push(self.root.clone());
                }
                Some(_) => {}
                None => {
                    if is_ignore_file(path)
                        && let Some(dir) = path.parent()
                        && dir.starts_with(&self.root)
                    {
                        rescans.push(dir.to_path_buf());
                    }
                }
            }
        }
        if !rescans.is_empty() {
            self.filter.reload();
        }

        let mut batch = WatchBatch::default();
        let mut git_changed = false;
        let mut handled: HashSet<PathBuf> = HashSet::new();
        for (from, to) in &pending.pairs {
            if from.symlink_metadata().is_err()
                && let Some(is_dir) = entry_is_dir(to)
            {
                // A rename between what git ignores and what it does not is reported as
                // the removal and the creation it is to each side, below.
                let verdict = match (self.verdict(from, is_dir), self.verdict(to, is_dir)) {
                    (from, to) if from == to => from,
                    _ => continue,
                };
                let Some(side) = self.side(&mut batch, verdict) else {
                    continue;
                };
                side.push(ProjectEvent::Renamed {
                    from: from.clone(),
                    to: to.clone(),
                    is_dir,
                });
                handled.insert(from.clone());
                handled.insert(to.clone());
            }
        }

        for (path, flags) in &pending.paths {
            if handled.contains(path) {
                continue;
            }
            if let Some(rel) = self.git_relative(path) {
                git_changed |= is_git_state_path(rel);
                // A tree that lists `.git` hears of its changes too, apart from the rest.
                if !(self.options.report_excluded && path.starts_with(&self.root)) {
                    continue;
                }
            }
            if path == &self.root {
                continue;
            }
            let followed = self.followed_spelling(path);
            if !path.starts_with(&self.root) && followed.is_none() {
                continue;
            }
            let exists = entry_is_dir(path);
            let verdict = if followed.is_some() {
                Verdict::Visible
            } else if is_ignore_file(path)
                && let Some(dir) = path.parent()
            {
                self.rules_verdict(dir)
            } else {
                match exists {
                    Some(is_dir) => self.verdict(path, is_dir),
                    None if has_pending_below(&pending, path) => self.verdict(path, true),
                    None => self.verdict_unseen(path),
                }
            };
            let Some(side) = self.side(&mut batch, verdict) else {
                continue;
            };
            let path = followed.unwrap_or_else(|| path.clone());
            side.push(match exists {
                Some(is_dir) if flags.created || flags.renamed => {
                    ProjectEvent::Created { path, is_dir }
                }
                Some(true) => continue,
                Some(false) => ProjectEvent::Modified { path },
                None => ProjectEvent::Removed { path },
            });
        }
        rescans.sort();
        rescans.dedup();
        for path in rescans {
            let verdict = self.rules_verdict(&path);
            if let Some(side) = self.side(&mut batch, verdict) {
                side.push(ProjectEvent::Rescan { path });
            }
        }
        if git_changed {
            batch.events.push(ProjectEvent::GitStateChanged);
        }
        batch
    }

    /// The batch that has everyone read the whole project again, git state included.
    fn rescan_everything(&self) -> WatchBatch {
        WatchBatch {
            events: vec![
                ProjectEvent::Rescan {
                    path: self.root.clone(),
                },
                ProjectEvent::GitStateChanged,
            ],
            ignored: Vec::new(),
        }
    }

    /// Who must hear of a burst too large to report path by path. Its paths are not looked
    /// at on disk, there are too many: one with others below it in the burst is a folder,
    /// any other is judged as a file and as a folder
    /// ([`verdict_unseen`](Self::verdict_unseen)).
    fn reach_of_burst(&mut self, pending: &Pending) -> Reach {
        let followed = Arc::clone(&self.followed);
        let mut reach = Reach::Nobody;
        for path in pending.paths.keys() {
            if let Some(rel) = self.git_relative(path) {
                if is_git_state_path(rel) || rel == Path::new("info/exclude") {
                    return Reach::Everyone;
                }
                if self.options.report_excluded && path.starts_with(&self.root) {
                    reach = Reach::Ignored;
                }
                continue;
            }
            if path == &self.root {
                continue;
            }
            {
                let followed = followed.lock();
                if !followed.is_empty()
                    && (followed.contains_key(path) || !path.starts_with(&self.root))
                {
                    return Reach::Everyone;
                }
            }
            if !path.starts_with(&self.root) {
                continue;
            }
            let verdict = match path.parent() {
                Some(dir) if is_ignore_file(path) => self.rules_verdict(dir),
                _ if has_pending_below(pending, path) => self.verdict(path, true),
                _ => self.verdict_unseen(path),
            };
            match verdict {
                Verdict::Visible => return Reach::Everyone,
                Verdict::Ignored if !self.options.filter_ignored => reach = Reach::Ignored,
                Verdict::Excluded if self.options.report_excluded => reach = Reach::Ignored,
                Verdict::Ignored | Verdict::Excluded => {}
            }
        }
        reach
    }

    /// The list of `batch` that reports a path with `verdict`, if any does.
    fn side<'b>(
        &self,
        batch: &'b mut WatchBatch,
        verdict: Verdict,
    ) -> Option<&'b mut Vec<ProjectEvent>> {
        match verdict {
            Verdict::Visible => Some(&mut batch.events),
            Verdict::Ignored if !self.options.filter_ignored => Some(&mut batch.ignored),
            Verdict::Excluded if self.options.report_excluded => Some(&mut batch.ignored),
            Verdict::Ignored | Verdict::Excluded => None,
        }
    }

    /// A followed path ([`ProjectWatcher::follow`]) in the spelling it was followed by.
    fn followed_spelling(&self, path: &Path) -> Option<PathBuf> {
        let followed = self.followed.lock();
        if followed.is_empty() {
            return None;
        }
        followed.get(path).cloned().or_else(|| {
            std::fs::canonicalize(path)
                .ok()
                .and_then(|real| followed.get(&real).cloned())
        })
    }

    /// How `path` (absolute) relates to the filters. A path outside the root is excluded.
    fn verdict(&mut self, path: &Path, is_dir: bool) -> Verdict {
        match path.strip_prefix(&self.root) {
            Ok(rel) => self.filter.classify(rel, is_dir),
            Err(_) => Verdict::Excluded,
        }
    }

    /// The verdict of a path that cannot be looked at (it is gone, or one of too many) and
    /// has nothing below it among the changes: ignored only if it is ignored both as a file
    /// and as a folder, since a whitelist (`*` with `!*/`) ignores files and keeps folders,
    /// and visible if either is. A folder-only rule (`node_modules/`) thus leaves such a
    /// folder, gone on its own, to everyone: one needless git status, never a missed one.
    fn verdict_unseen(&mut self, path: &Path) -> Verdict {
        match (self.verdict(path, false), self.verdict(path, true)) {
            (Verdict::Visible, _) | (_, Verdict::Visible) => Verdict::Visible,
            (Verdict::Ignored, _) | (_, Verdict::Ignored) => Verdict::Ignored,
            (Verdict::Excluded, Verdict::Excluded) => Verdict::Excluded,
        }
    }

    /// How an ignore file of `dir` and the rescan of `dir` it brings are reported: as `dir`
    /// is. Its rules change what is ignored below `dir`, which everyone reads again when
    /// `dir` is visible. In a folder git ignores (a tool's cache writing its own
    /// `.gitignore`) what is below stays ignored whatever the file says, and in an excluded
    /// one (an agent's worktree) it stays excluded, since excludes are checked first.
    fn rules_verdict(&mut self, dir: &Path) -> Verdict {
        self.verdict(dir, true)
    }
}

/// Whether other pending changes lie below `path`: then it was a folder, gone or not. They
/// come right after it in the map, since paths order component by component.
fn has_pending_below(pending: &Pending, path: &Path) -> bool {
    pending
        .paths
        .range::<Path, _>((Bound::Excluded(path), Bound::Unbounded))
        .next()
        .is_some_and(|(next, _)| next.starts_with(path))
}

/// Who must hear of a burst of changes ([`State::reach_of_burst`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// Everyone: the tree, the index, search and git.
    Everyone,
    /// Only a tree that lists what git ignores.
    Ignored,
    /// No one: every path is left out.
    Nobody,
}

/// `Some(is_dir)` when the path exists (symlinks to directories count as directories).
fn entry_is_dir(path: &Path) -> Option<bool> {
    let meta = path.symlink_metadata().ok()?;
    if meta.file_type().is_symlink() {
        return Some(std::fs::metadata(path).is_ok_and(|m| m.is_dir()));
    }
    Some(meta.is_dir())
}

/// Files inside a git directory whose change means "refresh status/branch".
fn is_git_state_path(rel: &Path) -> bool {
    let mut components = rel.components();
    let Some(first) = components.next().and_then(|c| c.as_os_str().to_str()) else {
        return false;
    };
    if rel.extension().is_some_and(|ext| ext == "lock") {
        return false;
    }
    matches!(
        first,
        "HEAD"
            | "index"
            | "ORIG_HEAD"
            | "FETCH_HEAD"
            | "MERGE_HEAD"
            | "CHERRY_PICK_HEAD"
            | "REVERT_HEAD"
            | "packed-refs"
            | "refs"
            | "rebase-merge"
            | "rebase-apply"
            | "worktrees"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, events};
    use glint_platform::timing::HANG_GUARD;
    use notify::event::{AccessKind, CreateKind, Flag, RemoveKind};

    #[test]
    fn git_state_paths() {
        for (path, state) in [
            ("HEAD", true),
            ("index", true),
            ("refs/heads/main", true),
            ("index.lock", false),
            ("refs/heads/main.lock", false),
            ("objects/ab/cdef", false),
            ("logs/HEAD", false),
        ] {
            assert_eq!(is_git_state_path(Path::new(path)), state, "{path}");
        }
    }

    // ----- what a watcher makes of the system's events, without one -----

    /// A project with these files, empty, and this `.gitignore`.
    fn project(files: &[&str], gitignore: &str) -> TempDir {
        let tmp = TempDir::new("watch-resolve");
        for file in files {
            tmp.write(file, "");
        }
        tmp.write(".gitignore", gitignore);
        tmp
    }

    /// A watcher for a tree that lists what git `ignores`, and what is `hidden` everywhere, or not.
    fn state(tmp: &TempDir, ignored: bool, hidden: bool) -> State {
        let root = tmp.path().to_path_buf();
        State {
            prefixes: vec![(root.clone(), root.clone())],
            git_dirs: vec![root.join(".git")],
            filter: PathFilter::new(&root, &ProjectOptions::default()).expect("filter"),
            options: WatcherOptions {
                filter_ignored: !ignored,
                report_excluded: hidden,
                ..WatcherOptions::default()
            },
            limit_logged: false,
            followed: Followed::default(),
            root,
        }
    }

    /// The system's event for `said`.
    fn raw(said: ProjectEvent) -> notify::Event {
        let (kind, paths) = match said {
            ProjectEvent::Created { path, .. } => (EventKind::Create(CreateKind::Any), vec![path]),
            ProjectEvent::Modified { path } => (EventKind::Modify(ModifyKind::Any), vec![path]),
            ProjectEvent::Removed { path } => (EventKind::Remove(RemoveKind::Any), vec![path]),
            ProjectEvent::Renamed { from, to, .. } => (
                EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
                vec![from, to],
            ),
            ProjectEvent::Rescan { .. } | ProjectEvent::GitStateChanged => panic!("{said:?}"),
        };
        let event = notify::Event::new(kind);
        paths.into_iter().fold(event, notify::Event::add_path)
    }

    /// Checks what a watcher says after the system said `raw`: `everyone` hears the one, only a tree that
    /// lists such files hears of the others.
    #[track_caller]
    fn check(state: &mut State, said: &str, everyone: &str, tree_alone: &str) {
        let root = state.root.clone();
        let mut pending = Pending::default();
        for said in events(&root, said) {
            state.add(&mut pending, Ok(raw(said)));
        }
        let expected = WatchBatch {
            events: events(&root, everyone),
            ignored: events(&root, tree_alone),
        };
        let batch = state.resolve(pending);
        assert_eq!(batch, expected, "{said}");
        assert_eq!(
            batch.is_empty(),
            everyone.is_empty() && tree_alone.is_empty()
        );
    }

    #[test]
    fn raw_events_become_one_batch_or_a_rescan() {
        let tmp = project(&["kept.txt", "to.txt"], "");
        let mut state = state(&tmp, false, false);
        // One event for each file, and what the disk says now.
        check(
            &mut state,
            "+ kept.txt, ~ kept.txt, + gone.txt, from.txt > to.txt",
            "from.txt > to.txt, - gone.txt, + kept.txt",
            "",
        );
        check(&mut state, "~ ., ~ /elsewhere/file.rs", "", "");

        // Events were lost: everything is read again.
        let kept = tmp.path().join("kept.txt");
        let read = notify::Event::new(EventKind::Access(AccessKind::Any)).add_path(kept);
        let used_up = notify::Error::new(notify::ErrorKind::MaxFilesWatch);
        for (event, said) in [
            (Ok(read.clone()), ""),
            (Ok(read.set_flag(Flag::Rescan)), "! ., git"),
            (Err(notify::Error::generic("simulated")), "! ., git"),
            (Err(used_up), "! ., git"),
        ] {
            assert!(!state.limit_logged);
            let mut pending = Pending::default();
            state.add(&mut pending, event);
            assert_eq!(state.resolve(pending).events, events(tmp.path(), said));
        }
        assert!(state.limit_logged, "how to raise the limit is said once");
        state.options.max_batch = 2;
        check(&mut state, "~ a, ~ b", "- a, - b", "");
        check(&mut state, "~ a, ~ b, ~ c", "! ., git", "");
    }

    /// A tree that lists everything hears of changes in `.git`, in the worktrees folder and to
    /// `files.exclude` matches, apart: git status and the index still never see them, and `.git`'s state
    /// still reaches everyone. Whether it lists what git ignores is a setting of its own.
    #[test]
    fn what_is_hidden_everywhere_reaches_a_tree_that_lists_it() {
        let files = [
            ".git/HEAD",
            ".git/objects/ab/cd",
            ".glint/worktrees/fix-it/a.rs",
            ".DS_Store",
            "build.log",
            "src/main.rs",
        ];
        let tmp = project(&files, "*.log\n");
        let said = files.map(|file| format!("~ {file}")).join(", ");
        let hidden =
            "~ .DS_Store, ~ .git/HEAD, ~ .git/objects/ab/cd, ~ .glint/worktrees/fix-it/a.rs";
        for (lists_ignored, lists_hidden, tree_alone) in [
            (false, false, String::new()),
            (true, false, "~ build.log".to_owned()),
            (false, true, hidden.to_owned()),
            (true, true, format!("{hidden}, ~ build.log")),
        ] {
            let mut state = state(&tmp, lists_ignored, lists_hidden);
            check(&mut state, &said, "~ src/main.rs, git", &tree_alone);
        }
    }

    /// What git ignores goes to the tree alone: a growing log or a build must not run git status. A
    /// rename across the line is the removal and the creation it is to each side.
    #[test]
    fn what_git_ignores_is_reported_apart() {
        let files = [
            ".env",
            ".git/HEAD",
            "b.log",
            "node_modules/pad/index.js",
            "renamed.txt",
            "server.log",
            "src/main.rs",
        ];
        let tmp = project(&files, "*.log\nnode_modules/\n.env\n");
        let said = "~ server.log, + node_modules/pad/index.js, ~ .env, ~ src/main.rs, ~ .git/HEAD, \
                    - node_modules/gone, old.log > renamed.txt, a.log > b.log";
        let everyone = "+ renamed.txt, ~ src/main.rs, git";
        check(
            &mut state(&tmp, true, false),
            said,
            everyone,
            "a.log > b.log, ~ .env, - node_modules/gone, + node_modules/pad/index.js, - old.log, \
             ~ server.log",
        );
        check(&mut state(&tmp, false, false), said, everyone, "");
    }

    /// A removed path cannot be looked at: it is the tree's alone only if git ignores it both as a file
    /// and as a folder.
    #[test]
    fn a_removed_path_is_ignored_only_as_file_and_folder() {
        // A whitelist that ignores every file and keeps folders: a removed folder is everyone's.
        let tmp = project(&[], "*\n!*/\n!*.rs\n!.gitignore\n");
        let mut state = state(&tmp, true, false);
        check(&mut state, "- docs", "- docs", "");
        tmp.write(".gitignore", "build\n");
        let rules = "~ .gitignore, ! .";
        check(&mut state, "~ .gitignore, - build", rules, "- build");
        // A rule for folders only: `rm -rf node_modules` reports what was in it with the folder, which
        // then is the tree's alone. Gone on its own, it could have been a file the rule does not ignore.
        tmp.write(".gitignore", "node_modules/\n");
        check(&mut state, "~ .gitignore", rules, "");
        let with_its_files = "- node_modules, - node_modules/pad/index.js";
        check(&mut state, with_its_files, "", with_its_files);
        check(&mut state, "- node_modules", "- node_modules", "");
    }

    #[test]
    fn ignore_files_are_read_before_the_batch_is_split() {
        let tmp = project(&[".git/HEAD", "secret.key"], ".venv/\n");
        let mut state = state(&tmp, true, false);
        // The rule that came with this batch counts in it.
        tmp.write(".git/info/exclude", "*.key\n");
        check(
            &mut state,
            "~ .git/info/exclude, ~ secret.key",
            "! .",
            "~ secret.key",
        );
        check(&mut state, "~ .gitignore", "~ .gitignore, ! .", "");
        // An ignore file in a folder git ignores (a tool's cache writes its own) changes nothing outside
        // that folder: it is the tree's alone. One in an agent's worktree is no one's.
        for folder in [".venv", ".glint/worktrees/fix-it"] {
            tmp.write(&format!("{folder}/.gitignore"), "*\n");
        }
        let cache = "~ .venv/.gitignore, ! .venv";
        check(&mut state, "~ .venv/.gitignore", "", cache);
        check(&mut state, "~ .glint/worktrees/fix-it/.gitignore", "", "");
    }

    /// A burst too large to report path by path in which git ignores every path (a build writing `target/`)
    /// has only the tree read the root again: no git status. One visible path has everyone do it.
    #[test]
    fn a_burst_of_ignored_paths_reaches_the_tree_alone() {
        let tmp = project(&[], "target/\nnode_modules/\n");
        let build = "~ target/a.o, ~ target/b.o, ~ target/c.o";
        // A folder's own path is in the burst too (a first `npm install`): the paths below make it a folder.
        let install = "~ node_modules, ~ node_modules/a.js, ~ node_modules/b.js";
        for (lists_ignored, tree_alone) in [(true, "! ."), (false, "")] {
            let mut state = state(&tmp, lists_ignored, false);
            state.options.max_batch = 2;
            check(&mut state, build, "", tree_alone);
            check(&mut state, install, "", tree_alone);
            for visible in ["src/lib.rs", ".git/HEAD"] {
                let burst = format!("{build}, ~ {visible}");
                check(&mut state, &burst, "! ., git", "");
            }
        }
    }

    #[test]
    fn a_used_up_watch_limit_is_an_error_of_its_own() {
        let root = Path::new("project");
        let limit = notify::Error::new(notify::ErrorKind::MaxFilesWatch).add_path(root.join("src"));
        let error = watch_error(root, &limit);
        assert!(matches!(&error, Error::WatchLimit(path) if path == root));
        // The message names the folder, the limit and the way to raise it.
        let message = error.to_string();
        assert!(message.starts_with("cannot watch project"), "{message}");
        assert!(
            message.contains("sysctl fs.inotify.max_user_watches="),
            "{message}"
        );
        // Every other failure stays a general watcher error with its own text.
        let other = watch_error(root, &notify::Error::generic("simulated"));
        assert!(matches!(
            other,
            Error::Watch(text) if text.contains("simulated") && text.contains("project")
        ));
    }

    // ----- the system's own watcher -----

    fn watch(tmp: &TempDir) -> (ProjectWatcher, Receiver<WatchBatch>) {
        let (project, options) = (ProjectOptions::default(), WatcherOptions::default());
        ProjectWatcher::with_channel(tmp.path(), &project, options).expect("watch")
    }

    /// What the watcher says until `enough`.
    #[track_caller]
    fn until(
        watcher: &Receiver<WatchBatch>,
        enough: impl Fn(&[ProjectEvent]) -> bool,
    ) -> Vec<ProjectEvent> {
        let deadline = Instant::now() + HANG_GUARD;
        let mut said = Vec::new();
        while !enough(&said) {
            let left = deadline.saturating_duration_since(Instant::now());
            match watcher.recv_timeout(left) {
                Ok(batch) => said.extend(batch.events),
                Err(error) => panic!("{error} after {said:?}"),
            }
        }
        said
    }

    /// Whether a file of this path was written: a Mac may call a changed file a new one.
    fn written(said: &[ProjectEvent], file: &Path) -> bool {
        said.iter().any(|event| match event {
            ProjectEvent::Modified { path } => path == file,
            ProjectEvent::Created { path, is_dir } => path == file && !is_dir,
            _ => false,
        })
    }

    /// The paths are spelled as the root was given: a Mac reports `/private/var/…` for `/var/…`.
    #[test]
    fn the_systems_watcher_reports_what_happens_on_disk() {
        let tmp = TempDir::new("watch");
        for file in ["src/a.txt", "old/inner.rs"] {
            tmp.write(file, "old");
        }
        let (_watcher, rx) = watch(&tmp);
        // A quiet time ends no watch.
        std::thread::sleep(IDLE_POLL * 2);
        let at = |rel: &str| tmp.path().join(rel);
        let gone = |said: &[ProjectEvent], entry: &str| {
            said.iter().any(|event| match event {
                ProjectEvent::Removed { path } | ProjectEvent::Renamed { from: path, .. } => {
                    path == &at(entry)
                }
                _ => false,
            })
        };
        let folder_came = |said: &[ProjectEvent], folder: &str| {
            said.iter().any(|event| match event {
                ProjectEvent::Created { path, is_dir }
                | ProjectEvent::Renamed {
                    to: path, is_dir, ..
                } => path == &at(folder) && *is_dir,
                _ => false,
            })
        };

        tmp.write("src/new.rs", "");
        let new = events(tmp.path(), "+ src/new.rs");
        until(&rx, |said| said.contains(&new[0]));
        tmp.write("src/a.txt", "new");
        until(&rx, |said| written(said, &at("src/a.txt")));
        std::fs::remove_file(at("src/a.txt")).expect("remove");
        until(&rx, |said| gone(said, "src/a.txt"));
        tmp.mkdir("src/pkg");
        until(&rx, |said| folder_came(said, "src/pkg"));
        std::fs::rename(at("old"), at("moved")).expect("rename");
        until(&rx, |said| gone(said, "old") && folder_came(said, "moved"));
        std::fs::remove_dir_all(at("src")).expect("remove");
        until(&rx, |said| gone(said, "src"));
    }

    /// An agent's worktree is not the project's, in its folder or in one of the person's elsewhere. Only
    /// the files of it that are open in the editor are reported, and only while they are.
    #[test]
    fn only_followed_files_of_a_worktree_are_reported() {
        let tmp = TempDir::new("watch-followed");
        let elsewhere = TempDir::new("watch-followed-elsewhere");
        let worktrees = [
            tmp.mkdir(".glint/worktrees/fix-it"),
            elsewhere.mkdir("fix-it"),
        ];
        for worktree in &worktrees {
            for file in ["closed.rs", "open.rs"] {
                std::fs::write(worktree.join(file), "old").expect("write");
            }
        }
        let (watcher, rx) = watch(&tmp);
        let marker = |name: &str| {
            let marker = tmp.write(name, "");
            until(&rx, |said| written(said, &marker))
        };
        for (worktree, step) in worktrees.iter().zip(["1", "2"]) {
            let open = worktree.join("open.rs");
            watcher.follow([open.clone()]);
            for file in ["closed.rs", "added.rs", "open.rs"] {
                std::fs::write(worktree.join(file), "new").expect("write");
            }
            let said = until(&rx, |said| written(said, &open));
            let names = said.iter().flat_map(ProjectEvent::paths);
            let names: Vec<_> = names.filter_map(Path::file_name).collect();
            for file in ["closed.rs", "added.rs", "fix-it"] {
                assert!(!names.contains(&file.as_ref()), "{file}: {said:?}");
            }

            watcher.follow([]);
            marker(&format!("{step}-told"));
            std::fs::write(&open, "newer").expect("write");
            let said = marker(&format!("{step}-written"));
            assert!(!written(&said, &open), "{said:?}");
        }
    }
}
