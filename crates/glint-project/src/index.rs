//! Background file index (all non-ignored files of a project) feeding the fuzzy finder.
//!
//! [`ProjectIndex`] walks the project on background threads with `ignore`'s parallel walker
//! into a sorted snapshot that answers [`ProjectIndex::query`]. The first walk publishes partial
//! snapshots, a later one only the whole one at its end, and watcher events keep it fresh.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ignore::WalkState;
use parking_lot::{Condvar, Mutex, RwLock};

use crate::error::Result;
use crate::events::{ProjectEvent, is_ignore_file};
use crate::fuzzy::{FuzzyMatch, NoBoost, PathEntry, Query, ScoreBoost, top_matches};
use crate::options::{PathFilter, ProjectOptions, Verdict};

/// How often partial results are published while the first walk runs. In this crate's tests at
/// every batch, so that no test depends on how long a walk takes.
const PUBLISH_INTERVAL: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 150 });
/// Walker threads hand files to the collector in batches of this size.
const BATCH: usize = 512;

/// Converts a root-relative path into the index's string form (`/` separators).
fn rel_string(rel: &Path) -> String {
    let text = rel.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        text.into_owned()
    } else {
        text.replace(std::path::MAIN_SEPARATOR, "/")
    }
}

/// An immutable snapshot of the project's files, sorted by path.
#[derive(Clone, Default)]
struct FileIndex {
    entries: Vec<PathEntry>,
}

impl FileIndex {
    /// Builds an index from root-relative paths (`/` separators). Duplicates are removed.
    fn from_paths<I, S>(paths: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut paths: Vec<String> = paths.into_iter().map(Into::into).collect();
        paths.sort_unstable();
        paths.dedup();
        Self {
            entries: paths
                .into_iter()
                .map(|p| PathEntry::new(Arc::from(p)))
                .collect(),
        }
    }

    fn position(&self, rel: &str) -> std::result::Result<usize, usize> {
        self.entries.binary_search_by(|e| (*e.path).cmp(rel))
    }

    /// Inserts a path; returns false if it was already present.
    fn insert(&mut self, rel: &str) -> bool {
        match self.position(rel) {
            Ok(_) => false,
            Err(at) => {
                self.entries.insert(at, PathEntry::new(Arc::from(rel)));
                true
            }
        }
    }

    /// Removes a file, or every file below a directory. Returns the number removed.
    fn remove_path_or_dir(&mut self, rel: &str) -> usize {
        let before = self.entries.len();
        if let Ok(at) = self.position(rel) {
            self.entries.remove(at);
        }
        let prefix = format!("{rel}/");
        let start = self.entries.partition_point(|e| *e.path < *prefix);
        let end = start + self.entries[start..].partition_point(|e| e.path.starts_with(&prefix));
        self.entries.drain(start..end);
        before - self.entries.len()
    }
}

/// Walks `walk_root` (inside `root`) in parallel and hands root-relative file paths to `sink`
/// in batches. Stops early once `stop` returns true (checked for every entry).
fn walk_files(
    root: &Path,
    walk_root: &Path,
    options: &ProjectOptions,
    stop: &(dyn Fn() -> bool + Sync),
    mut sink: impl FnMut(Vec<String>),
) -> Result<()> {
    let builder = options.walk_builder(root, walk_root, &[], &[])?;
    let (tx, rx) = crossbeam_channel::unbounded::<Vec<String>>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let mut visitors = CollectorBuilder { root, stop, tx };
            builder.build_parallel().visit(&mut visitors);
        });
        for batch in rx {
            sink(batch);
        }
    });
    Ok(())
}

/// Creates one [`Collector`] per walker thread.
struct CollectorBuilder<'a> {
    root: &'a Path,
    stop: &'a (dyn Fn() -> bool + Sync),
    tx: crossbeam_channel::Sender<Vec<String>>,
}

impl<'s> ignore::ParallelVisitorBuilder<'s> for CollectorBuilder<'s> {
    fn build(&mut self) -> Box<dyn ignore::ParallelVisitor + 's> {
        Box::new(Collector {
            root: self.root,
            stop: self.stop,
            tx: self.tx.clone(),
            batch: Vec::with_capacity(BATCH),
        })
    }
}

/// Collects file paths on one walker thread; flushes its last partial batch on drop.
struct Collector<'a> {
    root: &'a Path,
    stop: &'a (dyn Fn() -> bool + Sync),
    tx: crossbeam_channel::Sender<Vec<String>>,
    batch: Vec<String>,
}

impl ignore::ParallelVisitor for Collector<'_> {
    fn visit(&mut self, entry: std::result::Result<ignore::DirEntry, ignore::Error>) -> WalkState {
        if (self.stop)() {
            return WalkState::Quit;
        }
        let Ok(entry) = entry else {
            return WalkState::Continue;
        };
        let is_file = entry
            .file_type()
            .is_some_and(|t| t.is_file() || (t.is_symlink() && entry.path().is_file()));
        if is_file && let Ok(rel) = entry.path().strip_prefix(self.root) {
            self.batch.push(rel_string(rel));
            if self.batch.len() >= BATCH {
                let full = std::mem::replace(&mut self.batch, Vec::with_capacity(BATCH));
                if self.tx.send(full).is_err() {
                    return WalkState::Quit;
                }
            }
        }
        WalkState::Continue
    }
}

impl Drop for Collector<'_> {
    fn drop(&mut self) {
        if !self.batch.is_empty() {
            self.tx.send(std::mem::take(&mut self.batch)).ok();
        }
    }
}

/// Progress of a [`ProjectIndex`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexStatus {
    /// The first walk is running; `files` found so far.
    Indexing {
        /// Files found so far.
        files: usize,
    },
    /// The first walk is over: the index has the whole project and is kept up to date from
    /// events. It stays so through a later walk (an ignore file of the root changed, events
    /// were lost), which takes the old list's place only when it ends.
    Ready {
        /// Indexed files.
        files: usize,
    },
}

impl IndexStatus {
    fn with_files(self, files: usize) -> Self {
        match self {
            IndexStatus::Indexing { .. } => IndexStatus::Indexing { files },
            IndexStatus::Ready { .. } => IndexStatus::Ready { files },
        }
    }
}

/// Mutable bookkeeping, guarded by one lock so "is a walk running?" and "queue this event"
/// are decided atomically (no event can slip between a walk's end and its queue drain).
struct State {
    status: IndexStatus,
    /// A walk (or its queue drain) runs, the first one or a later one.
    walking: bool,
    /// Events received while a walk (or its queue drain) runs; applied in order afterwards.
    pending: Vec<ProjectEvent>,
}

struct Shared {
    root: PathBuf,
    options: ProjectOptions,
    snapshot: RwLock<Arc<FileIndex>>,
    state: Mutex<State>,
    ready: Condvar,
    /// Bumped by every (re)build and when the last handle goes; a build stops when it is outdated.
    generation: AtomicU64,
    /// Serializes incremental updates of the snapshot (and owns the cached path filter).
    filter: Mutex<Option<PathFilter>>,
    notify: Box<dyn Fn(IndexStatus) + Send + Sync>,
}

impl Shared {
    fn current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }

    /// Updates the file count, keeping the status kind.
    fn set_files(&self, files: usize) {
        let status = {
            let mut state = self.state.lock();
            state.status = state.status.with_files(files);
            state.status
        };
        (self.notify)(status);
    }

    fn publish(&self, index: FileIndex) {
        *self.snapshot.write() = Arc::new(index);
    }
}

/// A file index maintained on background threads. Cheap to clone (shared handle).
///
/// Consistency: a build walks the disk while watcher events keep arriving. Events that arrive
/// during a build are queued and applied, in order, after its walk; events that arrived
/// before a (re)build started are already reflected by its walk and are dropped.
///
/// ```no_run
/// use glint_project::{ProjectIndex, ProjectOptions};
/// let index = ProjectIndex::spawn("/path/to/project", ProjectOptions::default(), |_status| {});
/// index.wait_ready(std::time::Duration::from_secs(5));
/// for m in index.query("edtrs", 20) {
///     println!("{} {} {:?}", m.score, m.path, m.highlight_ranges());
/// }
/// ```
#[derive(Clone)]
pub struct ProjectIndex {
    shared: Arc<Shared>,
    /// Dropped with the last handle clone: stops a running walk.
    _owner: Arc<Owner>,
}

/// Cancels background work when the last [`ProjectIndex`] handle goes away (the walker
/// threads keep `Shared` alive, so `Shared` itself cannot do this).
struct Owner {
    shared: Arc<Shared>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
    }
}

impl std::fmt::Debug for ProjectIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectIndex")
            .field("root", &self.shared.root)
            .field("status", &self.status())
            .finish()
    }
}

impl ProjectIndex {
    /// Starts indexing `root` on a background thread. `notify` is called (on a background
    /// thread, never while an internal lock is held) whenever the status or snapshot
    /// changes: use it to request a repaint.
    pub fn spawn(
        root: impl Into<PathBuf>,
        options: ProjectOptions,
        notify: impl Fn(IndexStatus) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            snapshot: RwLock::default(),
            root: root.into(),
            options,
            state: Mutex::new(State {
                status: IndexStatus::Indexing { files: 0 },
                walking: true,
                pending: Vec::new(),
            }),
            ready: Condvar::new(),
            generation: AtomicU64::new(0),
            filter: Mutex::new(None),
            notify: Box::new(notify),
        });
        let index = Self {
            _owner: Arc::new(Owner {
                shared: Arc::clone(&shared),
            }),
            shared,
        };
        index.rebuild();
        index
    }

    /// Re-walks the whole project in the background. Queued events are dropped: the new walk
    /// observes the disk after them. Until it ends the index answers from the list it has.
    pub fn rebuild(&self) {
        let shared = &self.shared;
        let generation = {
            let mut state = shared.state.lock();
            state.pending.clear();
            state.walking = true;
            shared.generation.fetch_add(1, Ordering::SeqCst) + 1
        };
        let thread_shared = Arc::clone(shared);
        let spawned = std::thread::Builder::new()
            .name("glint-index".into())
            .spawn(move || run_build(&thread_shared, generation));
        if let Err(err) = spawned {
            log::error!("cannot start the indexing thread: {err}");
            // Fall back to indexing on the calling thread rather than never becoming ready.
            run_build(shared, generation);
        }
    }

    /// The current snapshot (cheap: an `Arc` clone).
    fn snapshot(&self) -> Arc<FileIndex> {
        Arc::clone(&self.shared.snapshot.read())
    }

    /// Current progress.
    pub fn status(&self) -> IndexStatus {
        self.shared.state.lock().status
    }

    /// Blocks until no walk runs, not even a later one, or `timeout` elapsed; returns true when
    /// the index is up to date.
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.shared.state.lock();
        while state.walking {
            if self
                .shared
                .ready
                .wait_until(&mut state, deadline)
                .timed_out()
            {
                break;
            }
        }
        !state.walking
    }

    /// The best `limit` matches for `query` in the current snapshot (see [`crate::fuzzy`]
    /// for syntax and ranking); partial results while the first walk runs. Uses all cores for
    /// large projects. An empty query returns the first `limit` paths.
    pub fn query(&self, query: &str, limit: usize) -> Vec<FuzzyMatch> {
        self.query_with(query, limit, &NoBoost)
    }

    /// [`query`](Self::query) with a score boost (e.g. [`crate::RecentFiles`]).
    pub fn query_with(&self, query: &str, limit: usize, boost: &dyn ScoreBoost) -> Vec<FuzzyMatch> {
        top_matches(&self.snapshot().entries, &Query::parse(query), limit, boost)
    }

    /// Applies watcher events: adds created files (walking created directories), removes
    /// deleted ones, rescans directories whose ignore rules changed. Blocking (may walk new
    /// directories) — call off the UI thread. Events that arrive while a walk runs are queued
    /// and applied in order when it completes.
    pub fn apply_events(&self, events: &[ProjectEvent]) {
        if events.is_empty() {
            return;
        }
        {
            let mut state = self.shared.state.lock();
            if state.walking {
                state.pending.extend_from_slice(events);
                return;
            }
        }
        if apply_events(&self.shared, events) == Applied::NeedsRebuild {
            self.rebuild();
        }
    }
}

fn run_build(shared: &Shared, mut generation: u64) {
    loop {
        let stop = || !shared.current(generation);
        let mut paths: Vec<String> = Vec::new();
        // Only the first walk shows what it has so far. A later one would take files away from a
        // list that has them all.
        let first = matches!(shared.state.lock().status, IndexStatus::Indexing { .. });
        let mut last_publish = Instant::now();
        let result = walk_files(
            &shared.root,
            &shared.root,
            &shared.options,
            &stop,
            |batch| {
                paths.extend(batch);
                if first && last_publish.elapsed() >= PUBLISH_INTERVAL && shared.current(generation)
                {
                    last_publish = Instant::now();
                    shared.publish(FileIndex::from_paths(paths.iter().cloned()));
                    shared.set_files(paths.len());
                }
            },
        );
        if let Err(err) = result {
            log::error!("indexing {} failed: {err}", shared.root.display());
        }
        let status = {
            // Publish under the state lock so a concurrent `rebuild` either sees this build
            // as current (and supersedes it afterwards) or stops it first.
            let mut state = shared.state.lock();
            if !shared.current(generation) {
                return;
            }
            *shared.filter.lock() = None;
            let index = FileIndex::from_paths(paths);
            state.status = IndexStatus::Ready {
                files: index.entries.len(),
            };
            shared.publish(index);
            state.status
        };
        (shared.notify)(status);
        // Drain events queued during the walk, in order. The walk is not over until the queue
        // is empty, so newer events keep queueing behind older ones.
        loop {
            let batch = {
                let mut state = shared.state.lock();
                if !shared.current(generation) {
                    return;
                }
                if state.pending.is_empty() {
                    state.walking = false;
                    shared.ready.notify_all();
                    return;
                }
                std::mem::take(&mut state.pending)
            };
            if apply_events(shared, &batch) == Applied::NeedsRebuild {
                let mut state = shared.state.lock();
                if !shared.current(generation) {
                    return;
                }
                generation = shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
                state.pending.clear();
                break;
            }
        }
    }
}

/// Outcome of [`apply_events`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Applied {
    /// The snapshot is up to date.
    Done,
    /// Ignore rules of the root changed: the whole project must be walked again.
    NeedsRebuild,
}

fn apply_events(shared: &Shared, events: &[ProjectEvent]) -> Applied {
    let root = &shared.root;
    let mut filter_guard = shared.filter.lock();
    if filter_guard.is_none() {
        match PathFilter::new(root, &shared.options) {
            Ok(filter) => *filter_guard = Some(filter),
            Err(err) => {
                log::error!("index filter: {err}");
                return Applied::Done;
            }
        }
    }
    let Some(filter) = filter_guard.as_mut() else {
        return Applied::Done;
    };

    // Ignore-rule changes affect visibility of whole subtrees: rescan those directories.
    let mut rescans: BTreeSet<PathBuf> = BTreeSet::new();
    for event in events {
        match event {
            ProjectEvent::Rescan { path } => {
                rescans.insert(path.clone());
            }
            ProjectEvent::Renamed { from, to, .. } => {
                for path in [from, to] {
                    if is_ignore_file(path) {
                        rescans.extend(path.parent().map(Path::to_path_buf));
                    }
                }
            }
            ProjectEvent::Created { path, .. }
            | ProjectEvent::Modified { path }
            | ProjectEvent::Removed { path }
                if is_ignore_file(path) =>
            {
                rescans.extend(path.parent().map(Path::to_path_buf));
            }
            _ => {}
        }
    }
    if rescans.iter().any(|dir| root.starts_with(dir)) {
        return Applied::NeedsRebuild;
    }
    if !rescans.is_empty() {
        filter.reload();
    }

    // Changes in event order (`true` = add): a later event for the same path wins.
    let mut changes: Vec<(bool, String)> = Vec::new();
    let add_path =
        |changes: &mut Vec<(bool, String)>, filter: &mut PathFilter, path: &Path, is_dir: bool| {
            let Ok(rel) = path.strip_prefix(root) else {
                return;
            };
            if filter.classify(rel, is_dir) != Verdict::Visible {
                return;
            }
            if is_dir {
                let walked = walk_files(root, path, &shared.options, &|| false, |batch| {
                    changes.extend(batch.into_iter().map(|rel| (true, rel)));
                });
                if let Err(err) = walked {
                    log::debug!("walking {}: {err}", path.display());
                }
            } else if path.is_file() {
                changes.push((true, rel_string(rel)));
            }
        };
    let remove_path = |changes: &mut Vec<(bool, String)>, path: &Path| {
        if let Ok(rel) = path.strip_prefix(root) {
            changes.push((false, rel_string(rel)));
        }
    };
    for event in events {
        match event {
            ProjectEvent::Created { path, is_dir } => add_path(&mut changes, filter, path, *is_dir),
            ProjectEvent::Removed { path } => remove_path(&mut changes, path),
            ProjectEvent::Renamed { from, to, is_dir } => {
                remove_path(&mut changes, from);
                add_path(&mut changes, filter, to, *is_dir);
            }
            ProjectEvent::Rescan { .. }
            | ProjectEvent::Modified { .. }
            | ProjectEvent::GitStateChanged => {}
        }
    }
    for dir in &rescans {
        remove_path(&mut changes, dir);
        if dir.is_dir() {
            add_path(&mut changes, filter, dir, true);
        }
    }
    if changes.is_empty() {
        return Applied::Done;
    }
    let files = {
        let mut snapshot = shared.snapshot.write();
        let index = Arc::make_mut(&mut snapshot);
        for (add, rel) in &changes {
            if *add {
                index.insert(rel);
            } else {
                index.remove_path_or_dir(rel);
            }
        }
        index.entries.len()
    };
    drop(filter_guard);
    shared.set_files(files);
    Applied::Done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, events};
    use glint_platform::timing::HANG_GUARD;

    /// What `fixture` has for Go to File.
    const FILES: [&str; 5] = [
        ".gitignore",
        "Cargo.toml",
        "crates/glint-editor/src/editor.rs",
        "crates/glint-editor/src/lib.rs",
        "crates/glint-text/src/buffer.rs",
    ];

    fn fixture() -> TempDir {
        let tmp = TempDir::new("index");
        for file in &FILES[1..] {
            tmp.write(file, "");
        }
        tmp.write(".gitignore", "target/\n*.log\n");
        tmp.write("target/debug/editor.rs", "");
        tmp.write("server.log", "");
        tmp.write(".git/config", "");
        tmp
    }

    fn paths(index: &FileIndex) -> Vec<String> {
        let entries = index.entries.iter();
        entries.map(|entry| entry.path.to_string()).collect()
    }

    fn spawn(tmp: &TempDir, options: ProjectOptions) -> ProjectIndex {
        let index = ProjectIndex::spawn(tmp.path(), options, |_| {});
        assert!(index.wait_ready(HANG_GUARD));
        index
    }

    fn ready_index(tmp: &TempDir) -> ProjectIndex {
        spawn(tmp, ProjectOptions::default())
    }

    /// Never the files of `.git`, nor the worktrees of agents, whatever the settings say.
    #[test]
    fn build_respects_ignores_and_sorts() {
        let tmp = fixture();
        tmp.write(".glint/worktrees/fix-it/Cargo.toml", "");
        let build = |options| paths(&spawn(&tmp, options).snapshot());
        assert_eq!(build(ProjectOptions::default()), FILES);

        tmp.write(".glint/settings.json", "{}");
        let all = ProjectOptions {
            respect_gitignore: false,
            exclude: Vec::new(),
            ..ProjectOptions::default()
        };
        let mut want = FILES.to_vec();
        want.insert(1, ".glint/settings.json");
        want.extend(["server.log", "target/debug/editor.rs"]);
        assert_eq!(build(all), want);

        // More than two batches of the walk.
        for file in 0..1_100 {
            tmp.write(&format!("many/{file}.rs"), "");
        }
        let many = build(ProjectOptions::default());
        assert_eq!(many.len(), FILES.len() + 1 + 1_100);
    }

    #[test]
    fn insert_and_remove() {
        let mut index = FileIndex::from_paths(["b.rs", "a/x.rs", "a/y.rs", "ab.rs", "a.rs"]);
        assert!(index.insert("c.rs"));
        assert!(!index.insert("c.rs"));
        assert_eq!(index.remove_path_or_dir("a"), 2);
        assert_eq!(paths(&index), ["a.rs", "ab.rs", "b.rs", "c.rs"]);
        assert_eq!(index.remove_path_or_dir("b.rs"), 1);
        assert_eq!(index.remove_path_or_dir("zzz"), 0);
    }

    #[test]
    fn events_keep_the_index_true_to_the_disk() {
        let tmp = fixture();
        let index = ready_index(&tmp);
        assert_eq!(index.status(), IndexStatus::Ready { files: 5 });
        let mut had = paths(&index.snapshot());
        // What came and what went after these events.
        let mut after = |said: &[ProjectEvent]| {
            index.apply_events(said);
            assert!(index.wait_ready(HANG_GUARD));
            let has = paths(&index.snapshot());
            assert_eq!(index.status(), IndexStatus::Ready { files: has.len() });
            let came = has.iter().filter(|path| !had.contains(path));
            let went = had.iter().filter(|path| !has.contains(path));
            let came = came.map(|path| format!("+ {path}"));
            let changed: Vec<_> = came.chain(went.map(|path| format!("- {path}"))).collect();
            had = has;
            changed
        };
        let root = tmp.path();
        let rename = |from: &str, to: &str| std::fs::rename(root.join(from), root.join(to));

        tmp.write("crates/new/src/tree.rs", "");
        tmp.write("new.log", "");
        tmp.write("notes.md", "");
        assert_eq!(
            after(&events(root, "+ crates/new/, + new.log, + notes.md")),
            ["+ crates/new/src/tree.rs", "+ notes.md"]
        );
        // The last word about a file counts: one made and gone, one saved through another.
        tmp.write("flicker.rs", "");
        assert!(after(&events(root, "+ flicker.rs, - flicker.rs")).is_empty());
        assert_eq!(
            after(&events(root, "- flicker.rs, + flicker.rs")),
            ["+ flicker.rs"]
        );
        std::fs::remove_dir_all(root.join("crates/glint-editor")).unwrap();
        rename("notes.md", "NOTES.md").unwrap();
        assert_eq!(
            after(&events(root, "- crates/glint-editor, notes.md > NOTES.md")),
            [
                "+ NOTES.md",
                "- crates/glint-editor/src/editor.rs",
                "- crates/glint-editor/src/lib.rs",
                "- notes.md"
            ]
        );
        rename("crates", "packages").unwrap();
        assert_eq!(
            after(&events(root, "crates/ > packages/")),
            [
                "+ packages/glint-text/src/buffer.rs",
                "+ packages/new/src/tree.rs",
                "- crates/glint-text/src/buffer.rs",
                "- crates/new/src/tree.rs"
            ]
        );
        // Not about a file of the project.
        let elsewhere = ProjectEvent::Created {
            path: root.with_file_name("elsewhere.rs"),
            is_dir: false,
        };
        assert!(after(&[]).is_empty());
        assert!(after(&[ProjectEvent::GitStateChanged, elsewhere]).is_empty());

        // An ignore file changes what its folder has; the one at the top, everything.
        tmp.write("packages/new/.gitignore", "tree.rs\n");
        assert_eq!(
            after(&events(root, "+ packages/new/.gitignore")),
            ["+ packages/new/.gitignore", "- packages/new/src/tree.rs"]
        );
        let elsewhere = "packages/glint-text/.gitignore";
        rename("packages/new/.gitignore", elsewhere).unwrap();
        assert_eq!(
            after(&events(
                root,
                &format!("packages/new/.gitignore > {elsewhere}")
            )),
            [
                "+ packages/glint-text/.gitignore",
                "+ packages/new/src/tree.rs",
                "- packages/new/.gitignore"
            ]
        );
        tmp.write(".gitignore", "*.log\n");
        assert_eq!(
            after(&events(root, "~ .gitignore")),
            ["+ target/debug/editor.rs"]
        );
        // The system lost what happened: the folder is read again.
        tmp.write("packages/lost.rs", "");
        tmp.write("lost.rs", "");
        assert_eq!(after(&events(root, "! packages")), ["+ packages/lost.rs"]);
        assert_eq!(after(&events(root, "! .")), ["+ lost.rs"]);
    }

    #[test]
    fn events_queued_during_a_walk_apply_after_it_in_order() {
        let tmp = fixture();
        let index = ready_index(&tmp);
        let events = |said| events(tmp.path(), said);
        // As while a walk runs: events wait and leave the snapshot alone.
        index.shared.state.lock().walking = true;
        tmp.write("queued.rs", "");
        index.apply_events(&events("- Cargo.toml, + Cargo.toml"));
        index.apply_events(&events("+ queued.rs, - queued.rs"));
        assert_eq!(paths(&index.snapshot()), FILES);
        assert_eq!(index.shared.state.lock().pending.len(), 4);
        // The walk sees both files on the disk; what waited then takes `queued.rs` out again.
        let generation = index.shared.generation.load(Ordering::SeqCst);
        run_build(&index.shared, generation);
        assert_eq!(index.status(), IndexStatus::Ready { files: 5 });
        assert_eq!(paths(&index.snapshot()), FILES);
        assert!(index.shared.state.lock().pending.is_empty());

        // A new walk drops what waited before it: it sees the disk as it is now.
        index.shared.state.lock().walking = true;
        index.apply_events(&events("- Cargo.toml"));
        index.rebuild();
        assert!(index.wait_ready(HANG_GUARD));
        assert_eq!(index.query("Cargo.toml", 1).len(), 1);
    }

    /// A later walk is no news: the index stays ready with the list it had, never with a part of
    /// the new one, and has the new one when the walk ends.
    #[test]
    fn a_later_walk_leaves_the_list_whole_until_it_ends() {
        let tmp = fixture();
        // More than one batch of the walk, which is what the first one shows its progress by.
        for file in 0..BATCH * 4 {
            tmp.write(&format!("many/{file}.rs"), "");
        }
        let whole = FILES.len() + BATCH * 4;
        let said: Arc<Mutex<Vec<IndexStatus>>> = Arc::default();
        let heard = Arc::clone(&said);
        let index = ProjectIndex::spawn(tmp.path(), ProjectOptions::default(), move |status| {
            heard.lock().push(status);
        });
        assert!(index.wait_ready(HANG_GUARD));
        said.lock().clear();

        tmp.write("lost.rs", "");
        index.apply_events(&events(tmp.path(), "! ."));
        // Whether the walk still runs or has just ended.
        let (status, listed) = (index.status(), index.snapshot().entries.len());
        let expected = [whole, whole + 1];
        assert!(
            expected
                .map(|files| IndexStatus::Ready { files })
                .contains(&status),
            "{status:?}"
        );
        assert!(expected.contains(&listed), "{listed}");
        assert!(index.wait_ready(HANG_GUARD));
        assert_eq!(*said.lock(), [IndexStatus::Ready { files: whole + 1 }]);
        assert_eq!(index.query("lost.rs", 1).len(), 1);
    }

    #[test]
    fn notify_may_call_back_into_the_index() {
        let tmp = fixture();
        let slot: Arc<std::sync::OnceLock<ProjectIndex>> = Arc::default();
        let seen = Arc::new(AtomicU64::new(0));
        let (slot2, seen2) = (Arc::clone(&slot), Arc::clone(&seen));
        let index = ProjectIndex::spawn(tmp.path(), ProjectOptions::default(), move |_status| {
            if let Some(index) = slot2.get() {
                // Locks are released before `notify` runs: no deadlock.
                let _ = (index.status(), index.query("edtrs", 1));
            }
            seen2.fetch_add(1, Ordering::SeqCst);
        });
        // (The slot makes a reference cycle; acceptable in a test.)
        slot.set(index.clone()).ok();
        assert!(index.wait_ready(HANG_GUARD));
        index.rebuild();
        assert!(index.wait_ready(HANG_GUARD));
        assert!(seen.load(Ordering::SeqCst) >= 2);
    }

    #[test]
    fn the_last_handle_stops_the_walk() {
        let tmp = fixture();
        let index = ready_index(&tmp);
        let shared = Arc::clone(&index.shared);
        let generation = || shared.generation.load(Ordering::SeqCst);
        let before = generation();
        let clone = index.clone();
        drop(index);
        assert_eq!(generation(), before);
        assert_eq!(clone.query("buffer", 5).len(), 1);
        drop(clone);
        assert_ne!(generation(), before);
        // A walk that a newer one, or the end, has made old says nothing.
        tmp.write("late.rs", "");
        run_build(&shared, before);
        assert_eq!(paths(&shared.snapshot.read()), FILES);
    }
}
