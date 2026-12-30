//! # glint-project
//!
//! The UI-independent project layer of Glint: everything about the files of an open folder.
//! No GPUI dependency; blocking work runs on std threads and reports through
//! `crossbeam-channel` or callbacks, so the UI only ever applies cheap results.
//!
//! | Module | What it gives you |
//! |---|---|
//! | [`tree`] | Lazy [`FileTree`]: dirs first, natural case-insensitive order, `.gitignore` and excludes respected, `.git` hidden; expand/collapse; flattened [`FileTree::visible_rows`] for a virtualized list; create/rename/delete that keep the tree in sync |
//! | [`index`] | [`ProjectIndex`]: background parallel walk of all non-ignored files, partial snapshots while walking, kept fresh from watcher events |
//! | [`fuzzy`] | nucleo-matcher based ranking with file-name awareness and match indices for highlighting; [`RecentFiles`] recency boost |
//! | [`search`](mod@search) | Streaming project text search (literal/regex, case, whole word, include/exclude globs, unsaved buffers) with cancellation |
//! | [`watcher`] | Debounced watcher (FSEvents, inotify, `ReadDirectoryChangesW`) producing typed [`ProjectEvent`]s |
//! | [`git`] | git CLI: discovery, HEAD/branch, upstream ahead/behind, porcelain v2 status, HEAD/index text via a persistent `cat-file`, [`git::diff_hunks`] for the gutter, stage/unstage/commit, log; linked worktrees for agent chats ([`git::worktree`]) and merging them back ([`git::merge`]) |
//! | [`glint_folder`] | The project's `.glint` folder and its `.gitignore` |
//! | [`fs_ops`] | File operations (no-overwrite rename/copy, the system's trash, each system's rules for file names) |
//!
//! ## Contracts worth knowing
//!
//! - Paths: the tree, index, search and watcher speak root-relative (or absolute, in the
//!   caller's spelling of the root) paths; [`git::StatusMap`] is keyed by *repository*-relative
//!   paths — convert with [`git::Repository::relative_path`] when the root is a subfolder.
//! - [`ProjectIndex::apply_events`] is blocking (it may walk new directories): call it off the
//!   UI thread. [`FileTree::apply_events`] only re-reads loaded directories and is meant for
//!   the UI thread. A watcher `Created` can arrive for a path you already know (FSEvents
//!   coalesces flags); treat it as a modification.
//! - Git never follows `GIT_DIR`/`GIT_INDEX_FILE`/... inherited from the environment, and
//!   [`git::GitOptions::untrusted`] disables hooks, fsmonitor, filter drivers and signing
//!   programs for folders the user has not trusted. [`git::GitOptions::path`] is the `PATH`
//!   git and its hooks get in a trusted folder (the app passes the login shell's).
//! - macOS, Windows and Linux: what differs by convention (the characters of a file name,
//!   when there is no trash) is decided on a [`glint_platform::Platform`] value, so it is
//!   tested for all three on any of them. Programs are started through
//!   [`glint_platform::command`], which opens no console window on Windows.
//!
//! ## How to use
//!
//! ```no_run
//! use std::time::Duration;
//! use glint_project::git::GitOptions;
//! use glint_project::{Project, ProjectOptions, SearchEvent, SearchQuery, WatcherOptions};
//! # fn main() -> Result<(), glint_project::Error> {
//! let project = Project::open_with_git(
//!     "/path/to/folder",
//!     ProjectOptions::default(),
//!     GitOptions::default(),
//! )?;
//! // Files island: lazy tree, render `visible_rows()` with a virtualized list.
//! let mut tree = project.file_tree()?;
//! if let Some(src) = tree.find("src".as_ref()) {
//!     tree.expand(src)?;
//! }
//! for row in tree.visible_rows() {
//!     println!("{}{}", "  ".repeat(row.depth as usize), row.name);
//! }
//! // ⌘K "Go to file": background index + fuzzy query with highlight ranges.
//! let index = project.spawn_index(|_status| { /* request a repaint */ });
//! index.wait_ready(Duration::from_secs(2));
//! for hit in index.query("edtrs", 20) {
//!     println!("{} {:?}", hit.path, hit.highlight_ranges());
//! }
//! // Text search, streamed.
//! let search = project.search(SearchQuery::new("TODO"))?;
//! for event in search.events() {
//!     if let SearchEvent::File(file) = event {
//!         println!("{}: {} lines", file.path.display(), file.lines.len());
//!     }
//! }
//! // Watch: apply each batch to the tree (UI thread) and the index (background).
//! let (_watcher, events) = project.watch_channel(WatcherOptions::default())?;
//! if let Ok(batch) = events.recv_timeout(Duration::from_secs(1)) {
//!     tree.apply_events(&batch.events);
//!     index.apply_events(&batch.events);
//! }
//! // Git: status for decorations, HEAD text + hunks for the gutter.
//! if let Some(repo) = project.repository() {
//!     let status = repo.status(Default::default())?;
//!     let decorations = glint_project::git::StatusMap::new(&status);
//!     let base = repo.head_text("src/main.rs")?.unwrap_or_default();
//!     let hunks = glint_project::git::diff_hunks(&base, "fn main() {}\n");
//!     # let _ = (decorations, hunks);
//! }
//! # Ok(()) }
//! ```

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod error;
pub mod events;
pub mod fs_ops;
pub mod fuzzy;
pub mod git;
pub mod glint_folder;
pub mod index;
mod natural;
pub mod options;
pub mod paste;
pub mod search;
pub mod tree;
pub mod watcher;

#[cfg(test)]
pub(crate) mod test_support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use error::{Error, Result};
pub use events::ProjectEvent;
pub use fuzzy::{
    FuzzyMatch, RecentFiles, ScoreBoost, char_indices_to_byte_ranges, fuzzy_match_paths,
};
pub use index::{IndexStatus, ProjectIndex};
pub use natural::{entry_cmp, natural_cmp};
pub use options::{DEFAULT_EXCLUDES, ProjectOptions};
pub use search::{
    FileMatches, LineMatch, SearchEvent, SearchHandle, SearchQuery, SearchSummary, search,
};
pub use tree::{DirEntryInfo, EntryKind, FileTree, Node, NodeId, VisibleRow, list_dir};
pub use watcher::{ProjectWatcher, WatchBatch, WatcherOptions};

/// An open folder: its root, filtering options and (if any) git repository. A convenience
/// entry point that hands out the individual components with consistent settings.
#[derive(Debug, Clone)]
pub struct Project {
    root: PathBuf,
    options: ProjectOptions,
    repository: Option<Arc<git::Repository>>,
}

impl Project {
    /// Opens `root` (must be a directory) and discovers its git repository (file-based, no
    /// process is spawned), which is read with `git_options`: the program, its environment,
    /// whether the folder is trusted.
    pub fn open_with_git(
        root: impl AsRef<Path>,
        options: ProjectOptions,
        git_options: git::GitOptions,
    ) -> Result<Self> {
        let root = std::path::absolute(root.as_ref()).map_err(|e| Error::io(root.as_ref(), e))?;
        let meta = std::fs::metadata(&root).map_err(|e| Error::io(&root, e))?;
        if !meta.is_dir() {
            return Err(Error::Io {
                path: root,
                source: std::io::Error::other("not a directory"),
            });
        }
        let repository = git::Repository::discover_with(&root, git_options)?.map(Arc::new);
        Ok(Self {
            root,
            options,
            repository,
        })
    }

    /// The (absolute) project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Filtering options.
    pub fn options(&self) -> &ProjectOptions {
        &self.options
    }

    /// The same folder and repository filtered with `options` (the settings changed). Trees,
    /// indexes and watchers made before keep the options they were made with.
    pub fn with_options(&self, options: ProjectOptions) -> Self {
        Self {
            options,
            ..self.clone()
        }
    }

    /// The git repository containing the root, if any.
    pub fn repository(&self) -> Option<&Arc<git::Repository>> {
        self.repository.as_ref()
    }

    /// A file tree with the root directory loaded.
    pub fn file_tree(&self) -> Result<FileTree> {
        FileTree::open(&self.root, self.options.clone())
    }

    /// Starts the background file index; `notify` runs on a background thread whenever a
    /// new snapshot is published.
    pub fn spawn_index(
        &self,
        notify: impl Fn(IndexStatus) + Send + Sync + 'static,
    ) -> ProjectIndex {
        ProjectIndex::spawn(&self.root, self.options.clone(), notify)
    }

    /// Starts a streaming text search.
    pub fn search(&self, query: SearchQuery) -> Result<SearchHandle> {
        search::search(&self.root, &self.options, query)
    }

    fn watcher_options(&self, mut options: WatcherOptions) -> WatcherOptions {
        if let Some(repo) = &self.repository {
            for dir in [repo.git_dir(), repo.common_dir()] {
                if !options.git_dirs.iter().any(|d| d == dir) {
                    options.git_dirs.push(dir.to_path_buf());
                }
            }
        }
        if self.options.tree_show_ignored {
            options.filter_ignored = false;
        }
        if self.options.tree_show_excluded {
            options.report_excluded = true;
        }
        options
    }

    /// Watches the project (and its git directory) and delivers event batches through a
    /// channel. What git ignores is reported apart ([`WatchBatch::ignored`]) when the tree
    /// lists it ([`ProjectOptions::tree_show_ignored`]), and dropped otherwise.
    pub fn watch_channel(
        &self,
        options: WatcherOptions,
    ) -> Result<(ProjectWatcher, crossbeam_channel::Receiver<WatchBatch>)> {
        ProjectWatcher::with_channel(&self.root, &self.options, self.watcher_options(options))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{git_options, init_repo};
    use glint_platform::timing::HANG_GUARD;

    #[test]
    fn project_wires_components_together() {
        let tmp = init_repo("project");
        tmp.write("src/main.rs", "fn main() { todo!() }\n");
        tmp.write("README.md", "# Demo\n");
        let project = Project::open_with_git(tmp.path(), ProjectOptions::default(), git_options())
            .expect("open");
        assert_eq!(project.root(), tmp.path());
        let repo = project.repository().expect("repository");
        assert_eq!(repo.work_dir(), tmp.path());

        let tree = project.file_tree().expect("tree");
        let names: Vec<&str> = tree.visible_rows().iter().map(|r| &*r.name).collect();
        assert_eq!(names, ["src", "README.md"]);

        let index = project.spawn_index(|_| {});
        assert!(index.wait_ready(HANG_GUARD));
        assert_eq!(index.query("main", 1)[0].path.as_ref(), "src/main.rs");

        let search = project.search(SearchQuery::new("todo!")).expect("search");
        let found: Vec<SearchEvent> = search.events().iter().collect();
        assert!(
            matches!(&found[..], [SearchEvent::File(file), SearchEvent::Finished(end)]
                if file.path == Path::new("src/main.rs") && end.matches == 1),
            "{found:?}"
        );

        // The watcher knows the repository, and reports apart what only the tree lists.
        for (ignored, hidden) in [(false, false), (true, false), (false, true)] {
            let project = project.with_options(ProjectOptions {
                tree_show_ignored: ignored,
                tree_show_excluded: hidden,
                ..ProjectOptions::default()
            });
            let options = project.watcher_options(WatcherOptions::default());
            assert_eq!(options.git_dirs, [tmp.path().join(".git")]);
            assert_eq!(options.filter_ignored, !ignored);
            assert_eq!(options.report_excluded, hidden);
        }

        for no_folder in ["README.md", "missing"] {
            let path = tmp.path().join(no_folder);
            Project::open_with_git(path, ProjectOptions::default(), git_options()).unwrap_err();
        }
    }
}
