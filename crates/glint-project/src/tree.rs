//! Lazy project file tree with a flattened, virtualization-friendly list of visible rows.
//!
//! Directories are read only when expanded. Children are sorted directories first, then by
//! [`natural_cmp`](crate::natural_cmp). `.git`, excludes, dotfiles and `.gitignore` follow
//! [`ProjectOptions`]: hidden, or listed dimmed ([`ProjectOptions::tree_show_ignored`],
//! [`ProjectOptions::tree_show_excluded`]).
//!
//! The tree is plain data (`Send`), owned by one thread (the UI). Directory listings can be
//! produced anywhere with [`list_dir`] and applied with [`FileTree::set_children`].

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::events::{ProjectEvent, is_ignore_file};
use crate::fs_ops;
use crate::natural::entry_cmp;
use crate::options::{PathFilter, ProjectOptions, Verdict};

/// Kind of a tree entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// A regular file (or a symlink to one, or a dangling symlink).
    File,
    /// A directory (or a symlink to one).
    Dir,
}

/// Stable handle of a tree node. Stale handles (to removed nodes) are detected: lookups
/// return `None` instead of a different node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

/// One entry of a directory listing, already filtered and in display order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntryInfo {
    /// Display name (lossy UTF-8).
    pub name: Arc<str>,
    /// Exact file name.
    pub os_name: OsString,
    /// File or directory.
    pub kind: EntryKind,
    /// The entry is a symbolic link.
    pub is_symlink: bool,
    /// Git-ignored (only listed when [`ProjectOptions::tree_show_ignored`] is set), or hidden
    /// everywhere else (only listed when [`ProjectOptions::tree_show_excluded`] is set):
    /// drawn dimmed.
    pub ignored: bool,
}

/// A node of the [`FileTree`].
#[derive(Clone, Debug)]
pub struct Node {
    name: Arc<str>,
    os_name: OsString,
    kind: EntryKind,
    is_symlink: bool,
    ignored: bool,
    parent: Option<NodeId>,
    depth: u16,
    children: Option<Vec<NodeId>>,
    expanded: bool,
}

impl Node {
    /// Display name.
    pub fn name(&self) -> &Arc<str> {
        &self.name
    }
    /// True for directories.
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir
    }
    /// True for git-ignored entries shown dimmed.
    pub fn is_ignored(&self) -> bool {
        self.ignored
    }
    /// True when the directory is expanded.
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }
    /// True when the directory's children have been read.
    pub fn is_loaded(&self) -> bool {
        self.children.is_some()
    }
    /// The parent node (`None` for the root).
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }
    /// Loaded children in display order.
    pub fn children(&self) -> Option<&[NodeId]> {
        self.children.as_deref()
    }
}

/// One row of the flattened tree, ready for a virtualized list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleRow {
    /// The node shown on this row.
    pub id: NodeId,
    /// Indentation level: 0 for children of the root.
    pub depth: u16,
    /// Display name.
    pub name: Arc<str>,
    /// File or directory.
    pub kind: EntryKind,
    /// Directory is expanded (chevron down).
    pub is_expanded: bool,
    /// Directory children are loaded (expanded but not loaded = show a spinner).
    pub is_loaded: bool,
    /// Symbolic link.
    pub is_symlink: bool,
    /// Git-ignored, or hidden everywhere but the tree: draw dimmed.
    pub is_ignored: bool,
}

#[derive(Clone, Debug)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// Lazy file tree of one project root. See the [module docs](self).
pub struct FileTree {
    root: PathBuf,
    options: ProjectOptions,
    filter: PathFilter,
    slots: Vec<Slot>,
    free: Vec<u32>,
    root_id: NodeId,
    rows: Vec<VisibleRow>,
    /// Position of every visible node in `rows`.
    row_of: HashMap<NodeId, usize>,
}

impl std::fmt::Debug for FileTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileTree")
            .field("root", &self.root)
            .field("nodes", &(self.slots.len() - self.free.len()))
            .field("rows", &self.rows.len())
            .finish()
    }
}

/// Lists one directory of the project: filtered, classified and sorted (dirs first, natural).
///
/// Blocking; safe to call from any thread. `dir` must be `root` or inside it.
pub fn list_dir(root: &Path, dir: &Path, options: &ProjectOptions) -> Result<Vec<DirEntryInfo>> {
    let mut filter = PathFilter::new(root, options)?;
    read_dir_filtered(root, dir, options, &mut filter)
}

fn read_dir_filtered(
    root: &Path,
    dir: &Path,
    options: &ProjectOptions,
    filter: &mut PathFilter,
) -> Result<Vec<DirEntryInfo>> {
    let rel_dir = dir
        .strip_prefix(root)
        .map_err(|_| Error::OutsideRoot(dir.to_path_buf()))?;
    let reader = fs::read_dir(dir).map_err(|e| Error::io(dir, e))?;
    let mut entries = Vec::new();
    for entry in reader {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                log::debug!("skipping unreadable entry in {}: {err}", dir.display());
                continue;
            }
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let os_name = entry.file_name();
        let is_symlink = file_type.is_symlink();
        let is_dir = if is_symlink {
            fs::metadata(entry.path()).is_ok_and(|m| m.is_dir())
        } else {
            file_type.is_dir()
        };
        let ignored = match filter.classify(&rel_dir.join(&os_name), is_dir) {
            Verdict::Visible => false,
            Verdict::Ignored if options.tree_show_ignored => true,
            Verdict::Excluded if options.tree_show_excluded => true,
            Verdict::Ignored | Verdict::Excluded => continue,
        };
        entries.push(DirEntryInfo {
            name: Arc::from(os_name.to_string_lossy().as_ref()),
            os_name,
            kind: if is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            is_symlink,
            ignored,
        });
    }
    entries.sort_by(|a, b| {
        entry_cmp(
            a.kind == EntryKind::Dir,
            &a.name,
            b.kind == EntryKind::Dir,
            &b.name,
        )
        .then_with(|| a.os_name.cmp(&b.os_name))
    });
    Ok(entries)
}

impl FileTree {
    /// Creates a tree for `root` without reading anything yet. The root is expanded but not
    /// loaded: call [`expand`](Self::expand) on [`root_id`](Self::root_id) (or use
    /// [`open`](Self::open)), or load it in the background with [`list_dir`] +
    /// [`set_children`](Self::set_children).
    pub fn new(root: impl Into<PathBuf>, options: ProjectOptions) -> Result<Self> {
        let root = root.into();
        let meta = fs::metadata(&root).map_err(|e| Error::io(&root, e))?;
        if !meta.is_dir() {
            return Err(Error::Io {
                path: root,
                source: std::io::Error::other("not a directory"),
            });
        }
        let filter = PathFilter::new(&root, &options)?;
        let os_name = root
            .file_name()
            .map(OsStr::to_os_string)
            .unwrap_or_else(|| root.as_os_str().to_os_string());
        let root_node = Node {
            name: Arc::from(os_name.to_string_lossy().as_ref()),
            os_name,
            kind: EntryKind::Dir,
            is_symlink: false,
            ignored: false,
            parent: None,
            depth: 0,
            children: None,
            expanded: true,
        };
        Ok(Self {
            root,
            options,
            filter,
            slots: vec![Slot {
                generation: 0,
                node: Some(root_node),
            }],
            free: Vec::new(),
            root_id: NodeId {
                index: 0,
                generation: 0,
            },
            rows: Vec::new(),
            row_of: HashMap::new(),
        })
    }

    /// [`new`](Self::new) + synchronous load of the root directory.
    pub fn open(root: impl Into<PathBuf>, options: ProjectOptions) -> Result<Self> {
        let mut tree = Self::new(root, options)?;
        let root_id = tree.root_id;
        tree.expand(root_id)?;
        Ok(tree)
    }

    /// The project root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The options the tree filters with.
    pub fn options(&self) -> &ProjectOptions {
        &self.options
    }

    /// Replaces the filtering options and re-reads every loaded directory.
    pub fn set_options(&mut self, options: ProjectOptions) -> Result<()> {
        self.filter = PathFilter::new(&self.root, &options)?;
        self.options = options;
        self.refresh_all();
        Ok(())
    }

    /// The root node (not shown as a row).
    pub fn root_id(&self) -> NodeId {
        self.root_id
    }

    /// Looks a node up; `None` for stale ids.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.slots
            .get(id.index as usize)
            .filter(|slot| slot.generation == id.generation)
            .and_then(|slot| slot.node.as_ref())
    }

    fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|slot| slot.generation == id.generation)
            .and_then(|slot| slot.node.as_mut())
    }

    /// Path of `id` relative to the root (empty for the root).
    pub fn rel_path(&self, id: NodeId) -> Option<PathBuf> {
        let mut names = Vec::new();
        let mut current = self.node(id)?;
        while let Some(parent) = current.parent {
            names.push(current.os_name.as_os_str());
            current = self.node(parent)?;
        }
        Some(names.iter().rev().collect())
    }

    /// Absolute path of `id`.
    pub fn abs_path(&self, id: NodeId) -> Option<PathBuf> {
        self.rel_path(id).map(|rel| self.root.join(rel))
    }

    /// Finds a loaded node by absolute or root-relative path.
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        let rel = self.relativize(path)?;
        let mut id = self.root_id;
        for component in rel.components() {
            let Component::Normal(name) = component else {
                return None;
            };
            id = self.child_named(id, name)?;
        }
        Some(id)
    }

    /// `path` below the root: a relative path as it is, a full one with the
    /// root taken off. A path that starts at a root without being absolute
    /// (Windows' `\Users`, on the current drive) is not below the project
    /// either; on Unix the two are the same thing.
    fn relativize<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        if path.is_absolute() || path.has_root() {
            path.strip_prefix(&self.root).ok()
        } else {
            Some(path)
        }
    }

    fn child_named(&self, parent: NodeId, name: &OsStr) -> Option<NodeId> {
        self.node(parent)?
            .children
            .as_ref()?
            .iter()
            .copied()
            .find(|&child| self.node(child).is_some_and(|n| n.os_name == name))
    }

    /// The flattened visible rows (children of expanded directories, depth-first).
    pub fn visible_rows(&self) -> &[VisibleRow] {
        &self.rows
    }

    /// Index of `id` in [`visible_rows`](Self::visible_rows) (O(1)).
    pub fn row_index(&self, id: NodeId) -> Option<usize> {
        self.row_of.get(&id).copied()
    }

    /// Expands a directory, reading it synchronously if needed. No-op for files.
    pub fn expand(&mut self, id: NodeId) -> Result<()> {
        let node = self.node(id).ok_or(Error::StaleNode)?;
        if !node.is_dir() {
            return Ok(());
        }
        if !node.is_loaded() {
            let entries = self.read_children(id)?;
            self.merge_children(id, entries);
        }
        if let Some(node) = self.node_mut(id) {
            node.expanded = true;
        }
        self.rebuild_rows();
        Ok(())
    }

    /// Marks a directory expanded without reading it. Returns the absolute path to list (with
    /// [`list_dir`], e.g. on a background thread) when its children are not loaded yet; apply
    /// the result with [`set_children`](Self::set_children).
    pub fn begin_expand(&mut self, id: NodeId) -> Option<PathBuf> {
        let node = self.node_mut(id)?;
        if node.kind != EntryKind::Dir {
            return None;
        }
        node.expanded = true;
        let needs_load = node.children.is_none();
        self.rebuild_rows();
        if needs_load { self.abs_path(id) } else { None }
    }

    /// Collapses a directory (the root cannot be collapsed).
    pub fn collapse(&mut self, id: NodeId) {
        if id == self.root_id {
            return;
        }
        if let Some(node) = self.node_mut(id) {
            node.expanded = false;
            self.rebuild_rows();
        }
    }

    /// Collapses every directory (children stay loaded).
    pub fn collapse_all(&mut self) {
        let root = self.root_id;
        for slot in &mut self.slots {
            if let Some(node) = slot.node.as_mut() {
                node.expanded = false;
            }
        }
        if let Some(node) = self.node_mut(root) {
            node.expanded = true;
        }
        self.rebuild_rows();
    }

    /// Applies a directory listing (from [`list_dir`]) to `id`, keeping the identity, loaded
    /// children and expansion state of entries that still exist.
    pub fn set_children(&mut self, id: NodeId, entries: Vec<DirEntryInfo>) {
        self.merge_children(id, entries);
        self.rebuild_rows();
    }

    /// Re-reads a loaded directory from disk (keeps expansion state of surviving children).
    pub fn refresh(&mut self, id: NodeId) -> Result<()> {
        self.refresh_no_rows(id)?;
        self.rebuild_rows();
        Ok(())
    }

    /// Reloads ignore rules and re-reads every loaded directory.
    pub fn refresh_all(&mut self) {
        self.filter.reload();
        let root = self.root_id;
        self.refresh_subtree(root);
        self.rebuild_rows();
    }

    fn refresh_no_rows(&mut self, id: NodeId) -> Result<()> {
        match self.node(id) {
            Some(node) if node.is_loaded() => {}
            Some(_) => return Ok(()),
            None => return Err(Error::StaleNode),
        }
        match self.read_children(id) {
            Ok(entries) => self.merge_children(id, entries),
            // The directory vanished: drop its children; its parent's refresh removes it.
            Err(err) if err.is_not_found() => self.merge_children(id, Vec::new()),
            Err(err) => return Err(err),
        }
        Ok(())
    }

    /// Refreshes `id` and every loaded directory below it (parents before children).
    fn refresh_subtree(&mut self, id: NodeId) {
        let mut stack = vec![id];
        while let Some(dir) = stack.pop() {
            if let Err(err) = self.refresh_no_rows(dir) {
                log::debug!("refresh failed: {err}");
                continue;
            }
            if let Some(children) = self.node(dir).and_then(|n| n.children.clone()) {
                stack.extend(
                    children
                        .into_iter()
                        .filter(|&c| self.node(c).is_some_and(|n| n.is_loaded())),
                );
            }
        }
    }

    /// Expands every ancestor of `path` (absolute or root-relative) and returns its node.
    /// `Ok(None)` when the path is hidden by the filters or does not exist.
    pub fn reveal(&mut self, path: &Path) -> Result<Option<NodeId>> {
        let Some(rel) = self.relativize(path).map(Path::to_path_buf) else {
            return Err(Error::OutsideRoot(path.to_path_buf()));
        };
        let mut id = self.root_id;
        let components: Vec<_> = rel.components().collect();
        for (i, component) in components.iter().enumerate() {
            let Component::Normal(name) = component else {
                return Ok(None);
            };
            match self.node(id) {
                // A file cannot have children: the path does not exist in the tree.
                Some(node) if !node.is_dir() => {
                    self.rebuild_rows();
                    return Ok(None);
                }
                Some(node) if node.is_loaded() => {}
                _ => {
                    let entries = self.read_children(id)?;
                    self.merge_children(id, entries);
                }
            }
            let is_last = i + 1 == components.len();
            if let Some(node) = self.node_mut(id) {
                node.expanded = true;
            }
            match self.child_named(id, name) {
                Some(child) => id = child,
                None => {
                    self.rebuild_rows();
                    return Ok(None);
                }
            }
            if is_last {
                break;
            }
        }
        self.rebuild_rows();
        Ok(Some(id))
    }

    /// Updates loaded directories from watcher events. Returns true when rows changed.
    ///
    /// Only directories that are already loaded are re-read. A changed, created, removed or
    /// renamed `.gitignore`/`.ignore` reloads the ignore rules and re-filters the loaded
    /// subtree it governs. `Created` may also be reported for a path the tree already shows
    /// (FSEvents coalesces flags); that is harmless here.
    pub fn apply_events(&mut self, events: &[ProjectEvent]) -> bool {
        let mut dirs: HashSet<NodeId> = HashSet::new();
        let mut rescans: Vec<NodeId> = Vec::new();
        let mut reload = false;
        for event in events {
            for path in event.paths() {
                if is_ignore_file(path) {
                    reload = true;
                    rescans.extend(self.loaded_parent(path));
                }
            }
            match event {
                ProjectEvent::Created { path, .. } | ProjectEvent::Removed { path } => {
                    dirs.extend(self.loaded_parent(path));
                }
                ProjectEvent::Renamed { from, to, .. } => {
                    dirs.extend(self.loaded_parent(from));
                    dirs.extend(self.loaded_parent(to));
                }
                ProjectEvent::Modified { .. } | ProjectEvent::GitStateChanged => {}
                ProjectEvent::Rescan { path } => {
                    reload = true;
                    let target = if path.starts_with(&self.root) || !path.is_absolute() {
                        self.deepest_loaded(path)
                    } else if self.root.starts_with(path) {
                        Some(self.root_id)
                    } else {
                        None
                    };
                    rescans.extend(target);
                }
            }
        }
        if dirs.is_empty() && rescans.is_empty() && !reload {
            return false;
        }
        let before = std::mem::take(&mut self.rows);
        if reload {
            self.filter.reload();
        }
        for id in rescans {
            self.refresh_subtree(id);
        }
        // Parents first so a refreshed parent can drop a vanished child before we visit it.
        let mut dirs: Vec<NodeId> = dirs.into_iter().collect();
        dirs.sort_by_key(|&id| self.node(id).map_or(u16::MAX, |n| n.depth));
        for id in dirs {
            if self.node(id).is_some()
                && let Err(err) = self.refresh_no_rows(id)
            {
                log::debug!("refresh after event failed: {err}");
            }
        }
        self.rows = before.clone();
        self.rebuild_rows();
        self.rows != before
    }

    /// The loaded directory node containing `path`, if any.
    fn loaded_parent(&self, path: &Path) -> Option<NodeId> {
        let parent = self.relativize(path)?.parent()?;
        let id = self.find(parent)?;
        self.node(id).filter(|n| n.is_loaded()).map(|_| id)
    }

    /// The deepest loaded node on the way to `path`.
    fn deepest_loaded(&self, path: &Path) -> Option<NodeId> {
        let rel = self.relativize(path)?;
        let mut id = self.root_id;
        for component in rel.components() {
            let Component::Normal(name) = component else {
                break;
            };
            match self.child_named(id, name) {
                Some(child) if self.node(child).is_some_and(|n| n.is_loaded()) => id = child,
                _ => break,
            }
        }
        Some(id)
    }

    // ----- file operations that keep the tree in sync -----

    /// Creates an empty file `name` in directory `parent`, expands the parent and returns the
    /// new node (`None` if the filters hide it).
    pub fn create_file(&mut self, parent: NodeId, name: &str) -> Result<Option<NodeId>> {
        let path = self.child_path(parent, name)?;
        fs_ops::create_file(&path)?;
        self.after_create(parent, &path)
    }

    /// Creates directory `name` in `parent` (see [`create_file`](Self::create_file)).
    pub fn create_dir(&mut self, parent: NodeId, name: &str) -> Result<Option<NodeId>> {
        let path = self.child_path(parent, name)?;
        fs_ops::create_dir(&path)?;
        self.after_create(parent, &path)
    }

    /// Renames `id` in place, keeping its expansion state. Returns the (same) node id, or
    /// `None` if the new name is hidden by the filters.
    pub fn rename(&mut self, id: NodeId, new_name: &str) -> Result<Option<NodeId>> {
        fs_ops::validate_name(new_name)?;
        let (from, parent) = self.non_root(id)?;
        let to = from.with_file_name(new_name);
        fs_ops::rename(&from, &to)?;
        if let Some(node) = self.node_mut(id) {
            node.os_name = OsString::from(new_name);
            node.name = Arc::from(new_name);
        }
        self.refresh_no_rows(parent)?;
        self.rebuild_rows();
        Ok(self.child_named(parent, OsStr::new(new_name)))
    }

    /// Permanently deletes `id` from disk and from the tree.
    pub fn delete(&mut self, id: NodeId) -> Result<()> {
        let (path, parent) = self.non_root(id)?;
        fs_ops::delete(&path)?;
        self.refresh(parent)
    }

    /// Moves `id` to the Trash (see [`fs_ops::move_to_trash`]).
    pub fn trash(&mut self, id: NodeId) -> Result<()> {
        let (path, parent) = self.non_root(id)?;
        fs_ops::move_to_trash(&path)?;
        self.refresh(parent)
    }

    fn child_path(&self, parent: NodeId, name: &str) -> Result<PathBuf> {
        fs_ops::validate_name(name)?;
        Ok(self.dir_path(parent)?.join(name))
    }

    fn dir_path(&self, id: NodeId) -> Result<PathBuf> {
        match self.node(id) {
            Some(node) if node.is_dir() => self.abs_path(id).ok_or(Error::StaleNode),
            Some(_) => Err(Error::InvalidName {
                name: self
                    .abs_path(id)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                reason: "not a directory",
            }),
            None => Err(Error::StaleNode),
        }
    }

    /// Absolute path and parent of a non-root node.
    fn non_root(&self, id: NodeId) -> Result<(PathBuf, NodeId)> {
        let node = self.node(id).ok_or(Error::StaleNode)?;
        let parent = node
            .parent
            .ok_or_else(|| Error::OutsideRoot(self.root.clone()))?;
        let path = self.abs_path(id).ok_or(Error::StaleNode)?;
        Ok((path, parent))
    }

    fn after_create(&mut self, parent: NodeId, path: &Path) -> Result<Option<NodeId>> {
        if self.node(parent).is_some_and(|n| n.is_loaded()) {
            self.refresh_no_rows(parent)?;
        }
        self.reveal(path)
    }

    // ----- internals -----

    fn read_children(&mut self, id: NodeId) -> Result<Vec<DirEntryInfo>> {
        let path = self.abs_path(id).ok_or(Error::StaleNode)?;
        read_dir_filtered(&self.root, &path, &self.options, &mut self.filter)
    }

    fn alloc(&mut self, node: Node) -> NodeId {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.node = Some(node);
            NodeId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = u32::try_from(self.slots.len()).unwrap_or(u32::MAX);
            self.slots.push(Slot {
                generation: 0,
                node: Some(node),
            });
            NodeId {
                index,
                generation: 0,
            }
        }
    }

    fn free_subtree(&mut self, id: NodeId) {
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            let Some(slot) = self.slots.get_mut(id.index as usize) else {
                continue;
            };
            if slot.generation != id.generation {
                continue;
            }
            if let Some(node) = slot.node.take() {
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(id.index);
                stack.extend(node.children.unwrap_or_default());
            }
        }
    }

    fn merge_children(&mut self, id: NodeId, entries: Vec<DirEntryInfo>) {
        let Some(parent) = self.node_mut(id) else {
            return;
        };
        let depth = parent.depth.saturating_add(1);
        let old = parent.children.take().unwrap_or_default();
        let mut by_name: HashMap<(OsString, EntryKind), NodeId> = HashMap::with_capacity(old.len());
        for child in old {
            if let Some(node) = self.node(child) {
                by_name.insert((node.os_name.clone(), node.kind), child);
            }
        }
        let mut children = Vec::with_capacity(entries.len());
        for entry in entries {
            let key = (entry.os_name, entry.kind);
            if let Some(existing) = by_name.remove(&key) {
                if let Some(node) = self.node_mut(existing) {
                    node.ignored = entry.ignored;
                    node.is_symlink = entry.is_symlink;
                    node.name = entry.name;
                }
                children.push(existing);
            } else {
                let (os_name, kind) = key;
                children.push(self.alloc(Node {
                    name: entry.name,
                    os_name,
                    kind,
                    is_symlink: entry.is_symlink,
                    ignored: entry.ignored,
                    parent: Some(id),
                    depth,
                    children: None,
                    expanded: false,
                }));
            }
        }
        for (_, stale) in by_name {
            self.free_subtree(stale);
        }
        if let Some(parent) = self.node_mut(id) {
            parent.children = Some(children);
        }
    }

    fn rebuild_rows(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        let mut row_of = std::mem::take(&mut self.row_of);
        row_of.clear();
        let mut stack: Vec<NodeId> = Vec::new();
        if let Some(root) = self.node(self.root_id)
            && root.expanded
            && let Some(children) = &root.children
        {
            stack.extend(children.iter().rev().copied());
        }
        while let Some(id) = stack.pop() {
            let Some(node) = self.node(id) else {
                continue;
            };
            row_of.insert(id, rows.len());
            rows.push(VisibleRow {
                id,
                depth: node.depth.saturating_sub(1),
                name: node.name.clone(),
                kind: node.kind,
                is_expanded: node.expanded,
                is_loaded: node.children.is_some(),
                is_symlink: node.is_symlink,
                is_ignored: node.ignored,
            });
            if node.expanded
                && let Some(children) = &node.children
            {
                stack.extend(children.iter().rev().copied());
            }
        }
        self.rows = rows;
        self.row_of = row_of;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, events};

    fn open(tmp: &TempDir, options: ProjectOptions) -> FileTree {
        FileTree::open(tmp.path(), options).expect("open")
    }

    fn at(tree: &FileTree, rel: &str) -> NodeId {
        tree.find(Path::new(rel)).expect(rel)
    }

    /// The rows as they are drawn: two spaces for each level, `/` after a folder and ` ~` after what is
    /// dimmed. Every row also knows its own place.
    fn rows(tree: &FileTree) -> Vec<String> {
        let row = |(place, row): (usize, &VisibleRow)| {
            assert_eq!(tree.row_index(row.id), Some(place), "{}", row.name);
            let folder = if row.kind == EntryKind::Dir { "/" } else { "" };
            let dimmed = if row.is_ignored { " ~" } else { "" };
            let level = "  ".repeat(usize::from(row.depth));
            format!("{level}{}{folder}{dimmed}", row.name)
        };
        tree.visible_rows().iter().enumerate().map(row).collect()
    }

    /// A project's files in the order the tree lists them. For each set of options a file is listed
    /// (`x`), listed dimmed (`~`) or left out (`.`).
    const LISTED: &str = "
                       default  ignored  no-dotfiles  no-excludes  other-worktrees  everything
.git/                  .        .        .            .            .                ~
  HEAD                 .        .        .            .            .                ~
.glint/                x        x        .            x            x                ~
  worktrees/           .        .        .            .            x                ~
    fix-it/            .        .        .            .            x                ~
      a.rs             .        .        .            .            x                ~
  settings.json        x        x        .            x            x                ~
docs/                  x        x        .            x            x                ~
  guide.md             x        x        .            x            x                ~
src/                   x        x        x            x            x                x
  nested/              x        x        x            x            x                x
    .gitignore         x        x        .            x            x                ~
    deep.rs            x        x        x            x            x                x
    made.rs            .        ~        .            .            .                ~
    trace.log          .        ~        .            .            .                ~
  file2.rs             x        x        x            x            x                x
  file10.rs            x        x        x            x            x                x
target/                .        ~        .            .            .                ~
  out.bin              .        ~        .            .            .                ~
wt/                    x        x        x            x            .                x
  b.rs                 x        x        x            x            .                x
.DS_Store              .        .        .            x            .                ~
.gitignore             x        x        .            x            x                ~
build.rs               x        x        x            x            x                x
Cargo.toml             x        x        x            x            x                x
debug.log              .        ~        .            .            .                ~
README.md              x        x        .            x            x                x
";

    /// The product owner wants to be able to see everything in the tree: the last column hides nothing.
    #[test]
    fn the_tree_lists_what_its_options_say() {
        let tmp = TempDir::new("tree-options");
        let mut folders: Vec<&str> = Vec::new();
        for line in LISTED.lines().skip(2) {
            let name = line.split_whitespace().next().expect(line);
            folders.truncate((line.len() - line.trim_start().len()) / 2);
            if name.ends_with('/') {
                folders.push(name);
            } else {
                tmp.write(&format!("{}{name}", folders.concat()), "");
            }
        }
        tmp.write(".gitignore", "/target\n*.log\n");
        tmp.write("src/nested/.gitignore", "made.rs\n");

        let default = ProjectOptions::default;
        let globs = |globs: &[&str]| globs.iter().map(|glob| (*glob).to_owned()).collect();
        let options = [
            default(),
            ProjectOptions {
                tree_show_ignored: true,
                ..default()
            },
            ProjectOptions {
                show_hidden: false,
                exclude: globs(&["docs", "*.md"]),
                ..default()
            },
            ProjectOptions {
                exclude: Vec::new(),
                ..default()
            },
            ProjectOptions {
                left_out: vec![PathBuf::from("wt")],
                ..default()
            },
            ProjectOptions {
                tree_show_ignored: true,
                tree_show_excluded: true,
                show_hidden: false,
                exclude: globs(&["docs", ".DS_Store"]),
                ..default()
            },
        ];
        let names = LISTED.lines().nth(1).expect("names").split_whitespace();
        for (column, (name, options)) in names.zip(options).enumerate() {
            let expected: Vec<String> = LISTED
                .lines()
                .skip(2)
                .filter_map(|line| {
                    let marks: Vec<&str> = line.split_whitespace().collect();
                    let entry = &line[..line.find(marks[0])? + marks[0].len()];
                    match marks[column + 1] {
                        "x" => Some(entry.to_owned()),
                        "~" => Some(format!("{entry} ~")),
                        _ => None,
                    }
                })
                .collect();
            let mut tree = open(&tmp, options);
            let mut row = 0;
            while let Some(id) = tree.visible_rows().get(row).map(|row| row.id) {
                tree.expand(id).expect("a file stays as it is");
                row += 1;
            }
            assert_eq!(rows(&tree), expected, "{name}");
        }
    }

    #[test]
    fn rows_follow_expanding_collapsing_and_creating() {
        let tmp = TempDir::new("tree-rows");
        for file in ["src/nested/deep.rs", "src/lib.rs", "README.md"] {
            tmp.write(file, "");
        }
        let mut tree = open(&tmp, ProjectOptions::default());
        let src = at(&tree, "src");
        tree.expand(src).expect("expand");
        let nested = tree.find(&tmp.path().join("src/nested")).expect("nested");
        tree.expand(nested).expect("expand");
        let all = ["src/", "  nested/", "    deep.rs", "  lib.rs", "README.md"];
        assert_eq!(rows(&tree), all);
        tree.collapse(src);
        assert_eq!(rows(&tree), ["src/", "README.md"]);
        tree.expand(src).expect("expand");
        assert_eq!(rows(&tree), all, "the folder inside is still open");
        tree.collapse(tree.root_id());
        assert_eq!(rows(&tree), all, "the root never closes");
        tree.collapse_all();
        tree.expand(src).expect("expand");
        let closed = ["src/", "  nested/", "  lib.rs", "README.md"];
        assert_eq!(rows(&tree), closed, "Collapse All closed it too");
        tree.collapse(src);

        let empty = tree.create_dir(tree.root_id(), "empty");
        let empty = empty.expect("mkdir").expect("visible");
        tree.expand(empty).expect("expand");
        assert_eq!(tree.node(empty).and_then(Node::children), Some(&[][..]));
        for (name, inside) in [
            ("b", vec!["  b"]),
            ("a", vec!["  a", "  b"]),
            ("c", vec!["  a", "  b", "  c"]),
        ] {
            tree.create_file(empty, name).expect(name).expect("visible");
            let expected = [vec!["empty/"], inside, vec!["src/", "README.md"]].concat();
            assert_eq!(rows(&tree), expected);
        }
    }

    /// What a watcher says, whether that changed the rows, and the rows then.
    #[test]
    fn events_refresh_loaded_folders_and_ignore_rules() {
        let tmp = TempDir::new("tree-events");
        for file in ["closed/d.txt", "sub/c.log", "a.log", "b.txt"] {
            tmp.write(file, "");
        }
        let mut tree = open(&tmp, ProjectOptions::default());
        tree.expand(at(&tree, "sub")).expect("expand");
        let mut check = |said: &[ProjectEvent], changed: bool, expected: &[&str]| {
            assert_eq!(tree.apply_events(said), changed, "{said:?}");
            assert_eq!(rows(&tree), expected, "{said:?}");
        };
        let said = |text: &str| events(tmp.path(), text);
        let first = ["closed/", "sub/", "  c.log", "a.log", "b.txt"];
        check(&[ProjectEvent::GitStateChanged], false, &first);
        check(&said("~ b.txt"), false, &first);

        tmp.write("n.txt", "");
        tmp.write("sub/n.txt", "");
        tmp.write("closed/n.txt", "");
        check(
            &said("+ n.txt, + sub/n.txt, + closed/n.txt"),
            true,
            &[
                "closed/", "sub/", "  c.log", "  n.txt", "a.log", "b.txt", "n.txt",
            ],
        );
        fs::rename(tmp.path().join("n.txt"), tmp.path().join("closed/m.txt")).expect("move");
        fs::rename(tmp.path().join("sub/n.txt"), tmp.path().join("m.txt")).expect("move");
        fs::remove_file(tmp.path().join("b.txt")).expect("remove");
        let moved = ["closed/", "sub/", "  c.log", "a.log", "m.txt"];
        check(
            &said("n.txt > closed/m.txt, sub/n.txt > m.txt, - b.txt"),
            true,
            &moved,
        );

        // An ignore file that comes, changes, goes or is renamed into its place counts at once, in the
        // folders below it too.
        tmp.write(".gitignore", "*.log\n");
        check(
            &said("+ .gitignore"),
            true,
            &["closed/", "sub/", ".gitignore", "m.txt"],
        );
        tmp.write(".gitignore", "*.txt\n");
        let no_text = ["closed/", "sub/", "  c.log", ".gitignore", "a.log"];
        check(&said("~ .gitignore"), true, &no_text);
        fs::remove_file(tmp.path().join(".gitignore")).expect("remove");
        check(&said("- .gitignore"), true, &moved);
        tmp.write("sub/.ignore", "c.log\n");
        let ignored = ["closed/", "sub/", "  .ignore", "a.log", "m.txt"];
        check(&said("sub/half-written > sub/.ignore"), true, &ignored);

        // Events were lost: what is under the folder that was named is read again.
        tmp.write("sub/k.txt", "");
        tmp.write("k.txt", "");
        check(
            &said("! sub"),
            true,
            &["closed/", "sub/", "  .ignore", "  k.txt", "a.log", "m.txt"],
        );
        let all = [
            "closed/",
            "sub/",
            "  .ignore",
            "  k.txt",
            "a.log",
            "k.txt",
            "m.txt",
        ];
        check(&said("! ."), true, &all);
        assert!(!tree.node(at(&tree, "closed")).expect("closed").is_loaded());
    }

    #[test]
    fn a_stale_id_or_a_refused_operation_changes_nothing() {
        let tmp = TempDir::new("tree-ids");
        for file in ["docs/guide.md", "a.txt", "b.txt"] {
            tmp.write(file, "");
        }
        // The folders are read in the background, as the Files tool does it.
        let mut tree = FileTree::new(tmp.path(), ProjectOptions::default()).expect("new");
        let root = tree.root_id();
        assert!(tree.visible_rows().is_empty());
        let folder = tree.begin_expand(root).expect("not read yet");
        let entries = list_dir(tmp.path(), &folder, tree.options()).expect("list");
        tree.set_children(root, entries);
        assert_eq!(tree.begin_expand(root), None, "read already");
        let (docs, file) = (at(&tree, "docs"), at(&tree, "a.txt"));
        assert_eq!(tree.begin_expand(file), None, "not a folder");
        assert_eq!(tree.begin_expand(docs), Some(tmp.path().join("docs")));
        let row = &tree.visible_rows()[0];
        assert!(row.is_expanded && !row.is_loaded, "open and not read yet");

        let before = tree.visible_rows().to_vec();
        let taken = tree.rename(file, "b.txt").unwrap_err();
        assert!(matches!(taken, Error::AlreadyExists(_)), "{taken}");
        let taken = tree.create_file(root, "b.txt").unwrap_err();
        assert!(matches!(taken, Error::AlreadyExists(_)), "{taken}");
        for refused in [
            tree.rename(file, "x/y").unwrap_err(),
            tree.create_file(root, "x/y").unwrap_err(),
            tree.create_file(file, "x").unwrap_err(),
        ] {
            assert!(matches!(refused, Error::InvalidName { .. }), "{refused}");
        }
        let root_stays = tree.delete(root).unwrap_err();
        assert!(matches!(root_stays, Error::OutsideRoot(_)), "{root_stays}");
        assert_eq!(tree.visible_rows(), before);
        assert!(tmp.path().join("a.txt").is_file());

        // The folder goes and a new file takes its place in the tree: the old id is not the file's.
        fs::remove_dir_all(tmp.path().join("docs")).expect("remove");
        tree.refresh(root).expect("refresh");
        tmp.write("c.txt", "");
        tree.refresh(root).expect("refresh");
        let left = ["a.txt", "b.txt", "c.txt"];
        assert_eq!(rows(&tree), left);
        assert!(tree.node(docs).is_none());
        assert_eq!(tree.abs_path(docs), None);
        assert_eq!(tree.row_index(docs), None);
        assert_eq!(tree.begin_expand(docs), None);
        tree.collapse(docs);
        tree.set_children(docs, Vec::new());
        for refused in [
            tree.expand(docs).unwrap_err(),
            tree.delete(docs).unwrap_err(),
            tree.create_file(docs, "x").unwrap_err(),
        ] {
            assert!(matches!(refused, Error::StaleNode), "{refused}");
        }
        assert_eq!(rows(&tree), left);
    }

    #[test]
    fn reveal_answers_nothing_for_what_is_not_there() {
        let tmp = TempDir::new("tree-reveal");
        for file in [
            "src/nested/deep.rs",
            "target/out.bin",
            ".glint/worktrees/fix-it/a.rs",
            "build.rs",
        ] {
            tmp.write(file, "");
        }
        tmp.write(".gitignore", "/target\n");
        for (path, found) in [
            ("src/nested/deep.rs", Some("src/nested/deep.rs")),
            ("", Some("")),
            ("src/nope.rs", None),
            ("target/out.bin", None),
            (".glint/worktrees/fix-it/a.rs", None),
            ("build.rs/inner", None),
            ("../escape", None),
        ] {
            for path in [PathBuf::from(path), tmp.path().join(path)] {
                let mut tree = open(&tmp, ProjectOptions::default());
                let node = tree.reveal(&path).expect("no error");
                let rel = node.and_then(|id| tree.rel_path(id));
                assert_eq!(rel, found.map(PathBuf::from), "{path:?}");
            }
        }
        let mut tree = open(&tmp, ProjectOptions::default());
        tree.reveal(Path::new("src/nested/deep.rs"))
            .expect("reveal");
        let shown = [
            ".glint/",
            "src/",
            "  nested/",
            "    deep.rs",
            ".gitignore",
            "build.rs",
        ];
        assert_eq!(rows(&tree), shown, "the folders on the way are open");
        let elsewhere = tree.reveal(Path::new("/definitely/elsewhere")).unwrap_err();
        assert!(matches!(elsewhere, Error::OutsideRoot(_)), "{elsewhere}");
    }

    #[test]
    fn file_operations_keep_tree_in_sync() {
        let tmp = TempDir::new("tree-operations");
        for file in ["src/lib.rs", "README.md"] {
            tmp.write(file, "");
        }
        let mut tree = open(&tmp, ProjectOptions::default());
        let src = at(&tree, "src");
        let visible = |made: Result<Option<NodeId>>| made.expect("done").expect("visible");
        let new = visible(tree.create_file(src, "new.rs"));
        assert_eq!(tree.rel_path(new), Some(PathBuf::from("src/new.rs")));
        let module = visible(tree.create_dir(src, "module"));
        let inner = visible(tree.create_file(module, "inner.rs"));
        assert_eq!(
            rows(&tree),
            [
                "src/",
                "  module/",
                "    inner.rs",
                "  lib.rs",
                "  new.rs",
                "README.md",
            ],
            "the folder is open around what was made in it"
        );

        // A renamed folder is the same row, still open, with the same files in it.
        assert_eq!(visible(tree.rename(module, "a")), module);
        assert_eq!(
            tree.abs_path(inner),
            Some(tmp.path().join("src/a/inner.rs"))
        );
        assert!(tmp.path().join("src/a/inner.rs").is_file());
        tree.delete(new).expect("delete");
        assert!(!tmp.path().join("src/new.rs").exists());
        assert!(tree.node(new).is_none());
        assert_eq!(
            rows(&tree),
            ["src/", "  a/", "    inner.rs", "  lib.rs", "README.md"]
        );
    }

    #[test]
    fn case_only_and_unicode_renames() {
        let tmp = TempDir::new("tree-unicode");
        for file in ["readme.md", "Ärger.txt", "zeta.txt", "alpha.txt"] {
            tmp.write(file, "");
        }
        let mut tree = open(&tmp, ProjectOptions::default());
        let first = ["alpha.txt", "Ärger.txt", "readme.md", "zeta.txt"];
        assert_eq!(rows(&tree), first);
        let (readme, umlaut) = (at(&tree, "readme.md"), at(&tree, "Ärger.txt"));
        let renamed = tree.rename(readme, "README.md").expect("only the case");
        assert_eq!(renamed, Some(readme), "the same row");
        let renamed = tree.rename(umlaut, "émigré 文件.txt").expect("rename");
        assert_eq!(renamed, Some(umlaut));
        let then = ["alpha.txt", "émigré 文件.txt", "README.md", "zeta.txt"];
        assert_eq!(rows(&tree), then);
        let on_disk = fs::read_dir(tmp.path()).expect("read").flatten();
        let mut on_disk: Vec<_> = on_disk.map(|entry| entry.file_name()).collect();
        on_disk.sort();
        assert_eq!(
            on_disk,
            ["README.md", "alpha.txt", "zeta.txt", "émigré 文件.txt"]
        );
    }
}
