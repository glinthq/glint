//! The open files, one [`Document`] and one [`GitGutter`] for each, shared by every tab that shows
//! the file. A folder's host keeps them ([`crate::project_host`]); the editor tabs draw them
//! (`glint_tabs::items::editor`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use glint_editor::{Document, DocumentEvent, GutterHunk, HunkKind};
use glint_project::git::Repository;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Task, WeakEntity};

use glint_base::config;

/// Whether the editors draw the change bars of git (`scm.diffDecorations`).
pub fn gutter_enabled(cx: &App) -> bool {
    !matches!(
        config::settings(cx).explorer.diff_decorations,
        glint_settings::settings::DiffDecorations::None
            | glint_settings::settings::DiffDecorations::Overview
    )
}

/// Rows of a git hunk computation are skipped above this size (no gutter for huge
/// files).
const GUTTER_SIZE_LIMIT: usize = 8 * 1024 * 1024;

/// Delay between the last edit and the gutter refresh.
const GUTTER_DEBOUNCE: Duration = Duration::from_millis(250);

// ----- documents -----

/// What makes two spellings of a path the same file: the resolved path (symlinks,
/// `..`) and, for files that exist, the device and inode (hard links, case variants on
/// case-insensitive volumes).
#[derive(Clone, Debug, PartialEq, Eq)]
struct FileIdentity {
    canonical: PathBuf,
    inode: Option<(u64, u64)>,
}

impl FileIdentity {
    fn of(path: &Path) -> Self {
        // A file that does not exist yet (Save As target) resolves through its folder.
        let canonical = std::fs::canonicalize(path)
            .or_else(|_| {
                let name = path.file_name().ok_or(std::io::ErrorKind::NotFound)?;
                let parent = path.parent().ok_or(std::io::ErrorKind::NotFound)?;
                std::fs::canonicalize(parent).map(|p| p.join(name))
            })
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.to_path_buf());
        Self {
            inode: inode(&canonical),
            canonical,
        }
    }

    /// Whether `other`, looked at now, is this file: the same resolved path, or the same
    /// inode while the file at this path still has it. An inode a file left (saved over by
    /// another program, or deleted) goes to another file, on Linux at once, and that one
    /// is not this document.
    fn same_file(&self, other: &FileIdentity) -> bool {
        self.canonical == other.canonical
            || (self.inode.is_some()
                && self.inode == other.inode
                && inode(&self.canonical) == self.inode)
    }
}

#[cfg(unix)]
fn inode(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn inode(_: &Path) -> Option<(u64, u64)> {
    None
}

#[derive(Clone)]
struct DocEntry {
    /// The document's path (the spelling it was opened or saved with); `None` while
    /// untitled.
    path: Option<PathBuf>,
    identity: Option<FileIdentity>,
    document: WeakEntity<Document>,
    gutter: Option<WeakEntity<GitGutter>>,
}

/// One [`Document`] (and [`GitGutter`]) per file, shared by every editor tab that
/// shows it: a symlink, a `..` spelling, a hard link or a case variant of an open file
/// finds the open document. Entries follow Save As and renames ([`Documents::repath`])
/// and die with their last tab.
///
/// A handle: its clones are one list. A folder's host has it, and so has every window that shows
/// the folder, so a file open in two windows is one document. No borrow of the list is held while a
/// document or a gutter is made or told something.
#[derive(Clone, Default)]
pub struct Documents {
    entries: Rc<RefCell<Vec<DocEntry>>>,
}

impl Documents {
    /// The entry of `path` (any spelling of the same file) whose document lives: its
    /// index.
    fn find(&self, path: &Path) -> Option<usize> {
        let entries = self.entries.borrow();
        entries
            .iter()
            .position(|e| e.path.as_deref() == Some(path) && e.document.upgrade().is_some())
            .or_else(|| {
                let identity = FileIdentity::of(path);
                entries.iter().position(|e| {
                    e.document.upgrade().is_some()
                        && e.identity.as_ref().is_some_and(|i| i.same_file(&identity))
                })
            })
    }

    /// The open document of `path` (any spelling of the same file), if a tab shows it.
    pub fn get(&self, path: &Path) -> Option<(Entity<Document>, Option<Entity<GitGutter>>)> {
        let ix = self.find(path)?;
        let entries = self.entries.borrow();
        let entry = &entries[ix];
        Some((
            entry.document.upgrade()?,
            entry.gutter.as_ref().and_then(WeakEntity::upgrade),
        ))
    }

    /// The document of `path`, opening it (asynchronously) when no tab shows it.
    /// Returns whether it was newly opened.
    pub fn open(
        &self,
        path: &Path,
        repo: Option<Arc<Repository>>,
        gutter: bool,
        cx: &mut App,
    ) -> (Entity<Document>, Option<Entity<GitGutter>>, bool) {
        self.entries
            .borrow_mut()
            .retain(|e| e.document.upgrade().is_some());
        if let Some((document, gutter)) = self.get(path) {
            return (document, gutter, false);
        }
        let owned = path.to_path_buf();
        let document = cx.new(|cx| Document::open(owned, cx));
        // Every file has its git companion: the change bars when `gutter` holds, and its blame
        // either way.
        let gutter = {
            let path = path.to_path_buf();
            Some(cx.new(|cx| GitGutter::new(&document, repo, path, gutter, cx)))
        };
        self.entries.borrow_mut().push(DocEntry {
            path: Some(path.to_path_buf()),
            identity: Some(FileIdentity::of(path)),
            document: document.downgrade(),
            gutter: gutter.as_ref().map(Entity::downgrade),
        });
        (document, gutter, true)
    }

    /// Takes `other`'s entry of `path` into this list: a file another window holds
    /// already is the same document here.
    pub fn join(&self, other: &Documents, path: &Path) {
        if self.get(path).is_some() {
            return;
        }
        let entry = other
            .find(path)
            .map(|ix| other.entries.borrow()[ix].clone());
        if let Some(entry) = entry {
            self.entries.borrow_mut().push(entry);
        }
    }

    /// Tracks a document created elsewhere (⌘N untitled): it gets its entry (and a
    /// gutter, once it has a path) through [`Documents::repath`].
    pub fn adopt(&self, document: &Entity<Document>, cx: &App) {
        let path = document.read(cx).path().map(Path::to_path_buf);
        let mut entries = self.entries.borrow_mut();
        if entries
            .iter()
            .any(|e| e.document.entity_id() == document.entity_id())
        {
            return;
        }
        entries.push(DocEntry {
            identity: path.as_deref().map(FileIdentity::of),
            path,
            document: document.downgrade(),
            gutter: None,
        });
    }

    /// The document's path changed (Save As, a rename in Files or on disk): re-keys its
    /// entry and points its gutter at the new file. Returns the gutter when one had to
    /// be created (an untitled file got its first path).
    pub fn repath(
        &self,
        document: &Entity<Document>,
        repo: Option<Arc<Repository>>,
        gutter: bool,
        cx: &mut App,
    ) -> Option<Entity<GitGutter>> {
        let path = document.read(cx).path().map(Path::to_path_buf)?;
        self.adopt(document, cx);
        let id = document.entity_id();
        let existing = {
            let mut entries = self.entries.borrow_mut();
            let entry = entries.iter_mut().find(|e| e.document.entity_id() == id)?;
            entry.identity = Some(FileIdentity::of(&path));
            entry.path = Some(path.clone());
            entry.gutter.as_ref().and_then(WeakEntity::upgrade)
        };
        match existing {
            Some(existing) => {
                existing.update(cx, |g, cx| g.set_path(path, repo, cx));
                None
            }
            None => {
                let created = cx.new(|cx| GitGutter::new(document, repo, path, gutter, cx));
                if let Some(entry) = self
                    .entries
                    .borrow_mut()
                    .iter_mut()
                    .find(|e| e.document.entity_id() == id)
                {
                    entry.gutter = Some(created.downgrade());
                }
                Some(created)
            }
        }
    }

    /// Re-reads the file identity of `document` (a save replaces the inode).
    pub fn refresh_identity(&self, document: &Entity<Document>) {
        let id = document.entity_id();
        if let Some(entry) = self
            .entries
            .borrow_mut()
            .iter_mut()
            .find(|e| e.document.entity_id() == id)
            && let Some(path) = &entry.path
        {
            entry.identity = Some(FileIdentity::of(path));
        }
    }

    /// Every open document with a path.
    pub fn all(&self) -> Vec<(PathBuf, Entity<Document>)> {
        self.entries
            .borrow()
            .iter()
            .filter_map(|e| Some((e.path.clone()?, e.document.upgrade()?)))
            .collect()
    }

    /// Every live git gutter.
    pub fn gutters(&self) -> Vec<Entity<GitGutter>> {
        self.entries
            .borrow()
            .iter()
            .filter_map(|e| e.gutter.as_ref()?.upgrade())
            .collect()
    }

    /// Open documents at `from` or below it, with the path they move to when `from`
    /// is renamed to `to` (Files tool, watcher).
    pub fn renamed(&self, from: &Path, to: &Path) -> Vec<(Entity<Document>, PathBuf)> {
        self.entries
            .borrow()
            .iter()
            .filter_map(|e| {
                let path = e.path.as_deref()?;
                let rest = path.strip_prefix(from).ok()?;
                let new = if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                Some((e.document.upgrade()?, new))
            })
            .collect()
    }
}

// ----- git gutter -----

/// The git change bars of one document: its `HEAD` text, diffed against the buffer after every edit
/// (debounced, off the main thread); and its blame.
pub struct GitGutter {
    document: WeakEntity<Document>,
    repo: Option<Arc<Repository>>,
    path: PathBuf,
    /// Whether the change bars are drawn (`scm.diffDecorations`).
    bars: bool,
    blame: crate::blame::BlameState,
    base: Option<Arc<String>>,
    base_task: Option<Task<()>>,
    diff_task: Option<Task<()>>,
    _subscription: Subscription,
}

impl GitGutter {
    /// A gutter for `document` (at `path` in `repo`); loads the base right away when
    /// `bars` (the change bars are drawn).
    pub fn new(
        document: &Entity<Document>,
        repo: Option<Arc<Repository>>,
        path: PathBuf,
        bars: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription =
            cx.subscribe(document, |this, _, event: &DocumentEvent, cx| match event {
                DocumentEvent::Edited { changes, .. } => {
                    this.blame.edited(changes);
                    this.schedule(GUTTER_DEBOUNCE, cx)
                }
                DocumentEvent::Loaded | DocumentEvent::Reloaded | DocumentEvent::Saved => {
                    this.schedule(Duration::ZERO, cx);
                    // A save or a change on disk: blame again (never per keystroke).
                    this.refresh_blame(cx);
                }
                _ => {}
            });
        let mut gutter = Self {
            document: document.downgrade(),
            repo,
            path,
            bars,
            blame: crate::blame::BlameState::default(),
            base: None,
            base_task: None,
            diff_task: None,
            _subscription: subscription,
        };
        gutter.refresh_base(cx);
        gutter
    }

    /// Follows the document to a new path (Save As, rename) and re-reads its base.
    pub fn set_path(
        &mut self,
        path: PathBuf,
        repo: Option<Arc<Repository>>,
        cx: &mut Context<Self>,
    ) {
        self.path = path;
        self.set_repository(repo, cx);
    }

    /// Re-reads the `HEAD` text (git state changed: commit, checkout, stage), and the
    /// blame when it is shown and that text changed.
    ///
    /// Any change in the project's git state lands here for every open file, so blame
    /// runs again only when this file's own `HEAD` text moved (a commit, checkout or
    /// pull that touched it); saves and changes on disk ask from the document's events.
    pub fn refresh_base(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let path = self.path.clone();
        let load = cx.background_spawn(async move { repo.head_text(&path).ok().flatten() });
        self.base_task = Some(cx.spawn(async move |this, cx| {
            let base = load.await;
            this.update(cx, |this, cx| {
                let moved = this.base.as_deref() != base.as_ref();
                // The first `HEAD` text of a file whose blame is already asked for is no
                // change: the blame started on `Loaded` already reads `HEAD`. Which of the
                // two comes first is up to the executor.
                let first = this.base.is_none() && this.blame.asked();
                this.base = base.map(Arc::new);
                this.base_task = None;
                this.schedule(Duration::ZERO, cx);
                if moved && !first {
                    this.refresh_blame(cx);
                }
            })
            .ok();
        }));
    }

    /// Follows a new repository handle (`git init`, trust changed) and re-reads the
    /// base.
    pub fn set_repository(&mut self, repo: Option<Arc<Repository>>, cx: &mut Context<Self>) {
        self.repo = repo.filter(|r| self.path.starts_with(r.work_dir()));
        self.base = None;
        self.base_task = None;
        self.blame.clear();
        cx.notify();
        if self.repo.is_some() {
            self.refresh_base(cx);
        } else {
            self.schedule(Duration::ZERO, cx);
        }
    }

    /// The text the bars compare against (`None`: untracked or no repository).
    pub fn base(&self) -> Option<&Arc<String>> {
        self.base.as_ref()
    }

    /// The repository the file is in.
    pub fn repository(&self) -> Option<&Arc<Repository>> {
        self.repo.as_ref()
    }

    /// The document's blame.
    pub fn blame(&self) -> &crate::blame::BlameState {
        &self.blame
    }

    /// Asks git for the blame the first time it is needed; from then on it is kept
    /// up to date.
    pub fn want_blame(&mut self, cx: &mut Context<Self>) {
        if self.blame.want() {
            self.refresh_blame(cx);
        }
    }

    /// Asks git for the blame again, when it is wanted and the file is read.
    fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        if !self.blame.wanted() {
            return;
        }
        let (Some(repo), Some(document)) = (self.repo.clone(), self.document.upgrade()) else {
            return;
        };
        let (rope, line_ending, bom) = {
            let doc = document.read(cx);
            if doc.is_loading() {
                // `Loaded` asks again.
                return;
            }
            (doc.text().clone(), doc.line_ending(), doc.has_bom())
        };
        let read = self
            .blame
            .begin(repo, self.path.clone(), rope, line_ending, bom, cx);
        self.blame.set_task(cx.spawn(async move |this, cx| {
            let blame = read.await;
            this.update(cx, |this, cx| {
                this.blame.finish(blame);
                cx.notify();
            })
            .ok();
        }));
    }

    fn schedule(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(document) = self.document.upgrade() else {
            return;
        };
        if self.base_task.is_some() {
            // The base arrives later and schedules again.
            return;
        }
        let base = self.base.clone();
        let bars = self.bars;
        self.diff_task = Some(cx.spawn(async move |_, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Some(rope) = cx.update(|cx| {
                let doc = document.read(cx);
                (!doc.is_loading() && doc.len() <= GUTTER_SIZE_LIMIT).then(|| doc.text().clone())
            }) else {
                return;
            };
            let hunks = cx
                .background_spawn(async move {
                    let Some(base) = base.filter(|_| bars) else {
                        return Vec::new();
                    };
                    gutter_hunks(&base, &rope.to_string())
                })
                .await;
            document.update(cx, |doc, cx| {
                if doc.diff_hunks().as_ref() != hunks.as_slice() {
                    doc.set_diff_hunks(hunks, cx);
                }
            });
        }));
    }
}

/// glint-project's line diff as editor gutter hunks (rows map 1:1).
pub fn gutter_hunks(base: &str, current: &str) -> Vec<GutterHunk> {
    use glint_project::git::HunkKind as P;
    glint_project::git::diff_hunks(base, current)
        .into_iter()
        .map(|hunk| {
            let kind = match hunk.kind {
                P::Added => HunkKind::Added,
                P::Modified => HunkKind::Modified,
                P::Deleted => HunkKind::Deleted,
            };
            GutterHunk::new(kind, hunk.rows.start as usize..hunk.rows.end as usize)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_hunks_map_to_gutter_rows() {
        let hunks = gutter_hunks("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(
            hunks,
            [
                GutterHunk::new(HunkKind::Modified, 1..2),
                GutterHunk::new(HunkKind::Added, 3..4),
            ]
        );
        let deleted = gutter_hunks("a\nb\nc\n", "a\nc\n");
        assert_eq!(deleted, [GutterHunk::new(HunkKind::Deleted, 1..1)]);
    }
}
