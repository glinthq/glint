//! Typed file-system events produced by the [watcher](crate::watcher) and consumed by the
//! [tree](crate::tree::FileTree) and the [index](crate::index::ProjectIndex).

use std::path::{Path, PathBuf};

/// One coalesced change in the project. Paths are absolute and spelled with the project root
/// exactly as it was passed in (even when the OS reports a canonical `/private/...` path).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ProjectEvent {
    /// A file or directory appeared.
    Created {
        /// The new entry.
        path: PathBuf,
        /// Whether it is a directory (symlinks to directories count as directories).
        is_dir: bool,
    },
    /// A file's contents or metadata changed.
    Modified {
        /// The modified file.
        path: PathBuf,
    },
    /// A file or directory disappeared.
    Removed {
        /// The removed entry.
        path: PathBuf,
    },
    /// An entry was renamed and the platform reported both names (inotify does; FSEvents
    /// reports a `Removed` + `Created` pair instead).
    Renamed {
        /// Old path.
        from: PathBuf,
        /// New path.
        to: PathBuf,
        /// Whether the entry is a directory.
        is_dir: bool,
    },
    /// Repository state changed: `HEAD`, the index, refs or merge/rebase state. Refresh git
    /// status, branch and gutter bases.
    GitStateChanged,
    /// Everything under `path` must be re-read: events were dropped, an ignore file changed, or
    /// the batch was too large to report path by path.
    Rescan {
        /// The directory to rescan (often the project root).
        path: PathBuf,
    },
}

impl ProjectEvent {
    /// The paths this event touches (empty for [`ProjectEvent::GitStateChanged`]).
    pub fn paths(&self) -> Vec<&Path> {
        match self {
            ProjectEvent::Created { path, .. }
            | ProjectEvent::Modified { path }
            | ProjectEvent::Removed { path }
            | ProjectEvent::Rescan { path } => vec![path.as_path()],
            ProjectEvent::Renamed { from, to, .. } => vec![from.as_path(), to.as_path()],
            ProjectEvent::GitStateChanged => Vec::new(),
        }
    }
}

/// File names whose change alters which paths are ignored.
pub(crate) fn is_ignore_file(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some(".gitignore" | ".ignore")
    )
}
