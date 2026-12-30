//! The Files tool: a virtualized project tree with git decorations, keyboard
//! navigation, type-to-select, inline create/rename and a context menu.
//!
//! ```ignore
//! use glint_tools::files::{FilesEvent, FilesTool};
//! let files = cx.new(|cx| FilesTool::new(window, cx));
//! files.update(cx, |files, cx| files.set_project(Some(project), cx));
//! cx.subscribe(&files, |_, _, event: &FilesEvent, cx| match event {
//!     FilesEvent::OpenFile { path, preview } => { /* open a (preview) tab */ }
//!     _ => {}
//! }).detach();
//! // Forward watcher batches:
//! files.update(cx, |files, cx| files.apply_events(&batch, cx));
//! ```
//!
//! Clicks: a single click on a file opens a preview tab, a double click (or ↵) opens it pinned;
//! directories toggle. As in VS Code and Cursor, ⌘-click adds or removes an entry from the
//! selection and ⇧-click selects the range from the anchor (⌘⇧-click adds the range), without
//! opening anything; trash, delete and copy path then act on every selected entry. Keys (context
//! [`KEY_CONTEXT`]): ↑ ↓ move, ⇧↑ ⇧↓ extend the selection, ⌘A selects all, esc keeps only the
//! focused entry, → expand / step in, ← collapse / step out, ↵ open, space preview, F2 rename, ⌘⌫
//! (Delete off macOS) move to the Trash, typing jumps to the next entry with that prefix. ⌘X, ⌘C,
//! ⌘V (Ctrl off macOS) cut, copy and paste files and folders, through one clipboard for the whole
//! app: copy in one project window, paste in another.
//!
//! The workspace row stays at the top (it does not scroll away) and carries New
//! File, New Folder, Refresh and Collapse Folders, shown while the pointer is over
//! the tool or it has focus.

use glint_l10n::tr;
use glint_theme::Platform;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::menu::PopupMenuItem;
use glint_project::git::{ChangeKind, StatusMap, StatusOptions};
use glint_project::paste::{self, Mode as PasteMode, Resolution, Step};
use glint_project::{EntryKind, FileTree, NodeId, Project, ProjectEvent, list_dir};
use glint_ui::menu::{action_row, dimmed_row};
use glint_ui::{FileIcon, GitStatus, IconName, TreeRow, icon};
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::{
    Action, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, TestSupportExt as _,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::dialog::ConfirmDialog;
use crate::list::{self, PAGE};
use crate::ui::{EmptyActions, ErrorBanner, row_action, soon_button, tool_root, wide_button};

/// Key context of the Files tool.
pub const KEY_CONTEXT: &str = "Files";
/// GPUI key-context predicate the default bindings use (not inside a text field).
pub const BINDING_CONTEXT: &str = "Files && !Input";

gpui_kit::actions!(
    glint_files,
    [
        /// Create a file in the selected directory (`explorer.newFile`).
        NewFile,
        /// Create a folder in the selected directory (`explorer.newFolder`).
        NewFolder,
        /// Rename the selected entry inline (`renameFile`).
        Rename,
        /// Move the selected entry to the Trash, after confirmation (`moveFileToTrash`).
        MoveToTrash,
        /// Delete the selected entry permanently, after confirmation (`deleteFile`).
        DeletePermanently,
        /// Show the selected entry in the system's file manager (`revealFileInOS`).
        RevealInFinder,
        /// Copy the absolute path of the selection (`copyFilePath`).
        CopyPath,
        /// Copy the project-relative path of the selection (`copyRelativeFilePath`).
        CopyRelativePath,
        /// Collapse every folder (`workbench.files.action.collapseExplorerFolders`).
        CollapseAll,
        /// Re-read the tree and git status (`workbench.files.action.refreshFilesExplorer`).
        Refresh,
        /// Extend the selection one row down (`list.expandSelectionDown`).
        ExpandSelectionDown,
        /// Extend the selection one row up (`list.expandSelectionUp`).
        ExpandSelectionUp,
        /// Select every visible entry (`list.selectAll`).
        SelectAll,
        /// Cut the selection, for a paste to move it (`filesExplorer.cut`).
        CutFiles,
        /// Copy the selection, for a paste to copy it (`filesExplorer.copy`).
        CopyFiles,
        /// Paste what was cut or copied into the selected folder (`filesExplorer.paste`).
        PasteFiles,
        /// Forget a cut: its rows look normal again (`filesExplorer.cancelCut`).
        CancelCut,
    ]
);

/// VS Code command ids handled by the Files tool (plus the shared `list.*` ids).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let mut out: Vec<(&'static str, Box<dyn Action>)> = vec![
        ("explorer.newFile", Box::new(NewFile)),
        ("explorer.newFolder", Box::new(NewFolder)),
        ("renameFile", Box::new(Rename)),
        ("moveFileToTrash", Box::new(MoveToTrash)),
        ("deleteFile", Box::new(DeletePermanently)),
        ("revealFileInOS", Box::new(RevealInFinder)),
        ("copyFilePath", Box::new(CopyPath)),
        ("copyRelativeFilePath", Box::new(CopyRelativePath)),
        (
            "workbench.files.action.collapseExplorerFolders",
            Box::new(CollapseAll),
        ),
        (
            "workbench.files.action.refreshFilesExplorer",
            Box::new(Refresh),
        ),
        ("list.expandSelectionDown", Box::new(ExpandSelectionDown)),
        ("list.expandSelectionUp", Box::new(ExpandSelectionUp)),
        ("list.selectAll", Box::new(SelectAll)),
        ("filesExplorer.cut", Box::new(CutFiles)),
        ("filesExplorer.copy", Box::new(CopyFiles)),
        ("filesExplorer.paste", Box::new(PasteFiles)),
        ("filesExplorer.cancelCut", Box::new(CancelCut)),
    ];
    out.extend(list::command_actions());
    out
}

/// Default key bindings, on `platform`, of the Files tool.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let ctx = Some(BINDING_CONTEXT);
    let mut out = list::key_bindings(BINDING_CONTEXT, platform);
    out.extend([
        KeyBinding::new("f2", Rename, ctx),
        KeyBinding::new(platform.pick("cmd-backspace", "delete"), MoveToTrash, ctx),
        KeyBinding::new(
            platform.pick("alt-cmd-backspace", "shift-delete"),
            DeletePermanently,
            ctx,
        ),
        KeyBinding::new(
            platform.pick3("alt-cmd-r", "shift-alt-r", "ctrl-alt-r"),
            RevealInFinder,
            ctx,
        ),
        KeyBinding::new(
            platform.pick3("alt-cmd-c", "shift-alt-c", "ctrl-alt-c"),
            CopyPath,
            ctx,
        ),
        KeyBinding::new(
            platform.pick3("alt-shift-cmd-c", "ctrl-k ctrl-shift-c", "ctrl-shift-alt-c"),
            CopyRelativePath,
            ctx,
        ),
        KeyBinding::new("shift-down", ExpandSelectionDown, ctx),
        KeyBinding::new("shift-up", ExpandSelectionUp, ctx),
        KeyBinding::new(platform.pick("cmd-a", "ctrl-a"), SelectAll, ctx),
        KeyBinding::new(platform.pick("cmd-x", "ctrl-x"), CutFiles, ctx),
        KeyBinding::new(platform.pick("cmd-c", "ctrl-c"), CopyFiles, ctx),
        KeyBinding::new(platform.pick("cmd-v", "ctrl-v"), PasteFiles, ctx),
    ]);
    out
}

/// Behavior switches (VS Code `files.enableTrash`, `explorer.confirmDelete`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesOptions {
    /// Delete moves entries to the Trash; otherwise it deletes permanently.
    pub enable_trash: bool,
    /// Ask before deleting.
    pub confirm_delete: bool,
}

impl Default for FilesOptions {
    fn default() -> Self {
        Self {
            enable_trash: true,
            confirm_delete: true,
        }
    }
}

/// Events emitted by [`FilesTool`]. Paths are absolute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesEvent {
    /// Open a file: `preview` for a single click (replaceable italic tab),
    /// `false` for a double click, ↵ or a new file.
    OpenFile {
        /// The file.
        path: PathBuf,
        /// Open as a preview tab.
        preview: bool,
    },
    /// An entry was created from the tool.
    Created {
        /// The new entry.
        path: PathBuf,
        /// Whether it is a folder.
        is_dir: bool,
    },
    /// An entry was renamed from the tool (update open tabs).
    Renamed {
        /// Old path.
        from: PathBuf,
        /// New path.
        to: PathBuf,
    },
    /// An entry was deleted or moved to the Trash (close its tabs).
    Deleted {
        /// The removed entry.
        path: PathBuf,
    },
    /// The empty state's "Open…" button.
    OpenFolder,
    /// The empty state's "Clone from Git…" button.
    CloneRepository,
    /// An operation failed (also shown in the tool).
    Error {
        /// What went wrong.
        message: String,
    },
    /// The menu's "Open File History": the Git tool's History filtered to the file.
    OpenFileHistory {
        /// The file.
        path: PathBuf,
    },
    /// "Don't ask again" was ticked when moving to the Trash: stop asking from now on
    /// (the app writes `"explorer.confirmDelete": false` to the user's settings).
    StopConfirmingTrash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Rename(NodeId),
    NewFile { parent: NodeId },
    NewFolder { parent: NodeId },
}

struct EditState {
    kind: EditKind,
    input: Entity<InputState>,
    _subscription: Subscription,
}

#[derive(Clone, Debug)]
struct PendingDelete {
    /// What goes, in display order (never a folder and something inside it).
    ids: Vec<NodeId>,
    /// Names for the question (a trailing `/` marks folders).
    names: Vec<String>,
    /// The single entry is a folder.
    is_dir: bool,
    permanent: bool,
}

/// Glint's file clipboard: what was cut or copied, one for the whole app so a paste in another
/// project window finds it. The system clipboard gets the paths as text besides; the platform layer
/// carries no file lists.
#[derive(Clone, Debug, Default)]
struct FileClipboard {
    paths: Vec<PathBuf>,
    mode: Option<PasteMode>,
}

impl gpui_kit::Global for FileClipboard {}

/// What is on Glint's file clipboard: the entries and whether a paste moves them (after
/// Cut) or copies them. `None` when nothing is.
pub fn file_clipboard(cx: &App) -> Option<(Vec<PathBuf>, bool)> {
    let clip = cx.try_global::<FileClipboard>()?;
    let mode = clip.mode?;
    Some((clip.paths.clone(), mode == PasteMode::Move))
}

/// A paste waiting for the answer to "Replace?" (a cut entry's name is taken in the target).
#[derive(Clone, Debug)]
struct PendingPaste {
    steps: Vec<Step>,
    dest: NodeId,
    mode: PasteMode,
}

/// What the n-th list row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowRef {
    /// The workspace root header.
    Root,
    /// `visible_rows()[i]`.
    Entry(usize),
    /// The inline input of a new file or folder.
    Phantom,
}

struct Loaded {
    project: Project,
    tree: FileTree,
    root_name: SharedString,
    status: StatusMap,
    /// The project root relative to the repository work tree (`None` without a repository).
    repo_prefix: Option<PathBuf>,
}

#[derive(Default)]
struct TypeSelect {
    buffer: String,
    last: Option<Instant>,
}

const TYPE_SELECT_RESET: Duration = Duration::from_millis(900);
const GIT_REFRESH_DEBOUNCE: Duration = Duration::from_millis(120);

/// The Files tool view. See the [module docs](self).
pub struct FilesTool {
    focus_handle: FocusHandle,
    options: FilesOptions,
    loaded: Option<Loaded>,
    /// Bumped on every `set_project`, so late background results are dropped.
    generation: u64,
    /// The focused entry: the keyboard's target, and the selection unless `multi`
    /// says otherwise.
    selected: Option<NodeId>,
    /// An explicit selection (⌘-click, ⇧-click, ⇧↑↓, ⌘A); it may leave out the
    /// focused entry. Never holds the workspace root.
    multi: Option<HashSet<NodeId>>,
    /// Where ⇧-click and ⇧↑↓ ranges start.
    anchor: Option<NodeId>,
    scroll: UniformListScrollHandle,
    edit: Option<EditState>,
    confirm: Option<PendingDelete>,
    /// The confirmation's "Don't ask again" box (Trash only).
    dont_ask_again: bool,
    /// A paste asking whether to replace what has its names.
    paste_confirm: Option<PendingPaste>,
    /// Pastes still copying or moving on the background executor.
    pastes_running: usize,
    error: Option<SharedString>,
    type_select: TypeSelect,
    loading: HashSet<NodeId>,
    git_task: Option<Task<()>>,
    /// How many times git was asked for the status (see [`FilesTool::git_refreshes`]).
    git_refreshes: u64,
    /// Whether "Clone from Git…" is built (see [`FilesTool::set_clone_available`]).
    clone_available: bool,
}

impl EventEmitter<FilesEvent> for FilesTool {}

impl Focusable for FilesTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FilesTool {
    /// An empty Files tool (shows the "Open…" empty state).
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        // A cut or a paste in another window changes which rows look cut here.
        cx.observe_global::<FileClipboard>(|_, cx| cx.notify())
            .detach();
        Self {
            focus_handle: cx.focus_handle(),
            options: FilesOptions::default(),
            loaded: None,
            generation: 0,
            selected: None,
            multi: None,
            anchor: None,
            scroll: UniformListScrollHandle::new(),
            edit: None,
            confirm: None,
            dont_ask_again: false,
            paste_confirm: None,
            pastes_running: 0,
            error: None,
            type_select: TypeSelect::default(),
            loading: HashSet::new(),
            git_task: None,
            git_refreshes: 0,
            clone_available: true,
        }
    }

    /// Whether cloning is built: when it is not, the empty state's "Clone
    /// from Git…" reads faint, tagged "Soon".
    pub fn set_clone_available(&mut self, available: bool, cx: &mut Context<Self>) {
        self.clone_available = available;
        cx.notify();
    }

    /// Replaces the behavior switches.
    pub fn set_options(&mut self, options: FilesOptions, cx: &mut Context<Self>) {
        self.options = options;
        cx.notify();
    }

    /// Shows `project` (or the empty state for `None`) and loads its git status in
    /// the background.
    pub fn set_project(&mut self, project: Option<Project>, cx: &mut Context<Self>) {
        self.generation += 1;
        self.selected = None;
        self.multi = None;
        self.anchor = None;
        self.edit = None;
        self.confirm = None;
        self.error = None;
        self.loading.clear();
        self.git_task = None;
        self.loaded = None;
        if let Some(project) = project {
            match project.file_tree() {
                Ok(tree) => {
                    let root_name = project
                        .root()
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| project.root().display().to_string());
                    let repo_prefix = project
                        .repository()
                        .and_then(|repo| repo.relative_path(project.root()).ok());
                    self.loaded = Some(Loaded {
                        project,
                        tree,
                        root_name: root_name.into(),
                        status: StatusMap::default(),
                        repo_prefix,
                    });
                    self.refresh_git(cx);
                }
                Err(err) => self.report(format!("Cannot open folder: {err}"), cx),
            }
        }
        cx.notify();
    }

    /// Swaps the project handle of the same folder and keeps the tree, selection and
    /// expanded folders. A repository created or re-opened has its status read again; new
    /// filters (`explorer.excludeGitIgnore`, `files.exclude`) have the tree read its open
    /// folders again with them, and ask git nothing.
    pub fn replace_project(&mut self, project: Project, cx: &mut Context<Self>) {
        let Some(loaded) = self
            .loaded
            .as_mut()
            .filter(|l| l.project.root() == project.root())
        else {
            self.set_project(Some(project), cx);
            return;
        };
        let same_repository = match (loaded.project.repository(), project.repository()) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        let refiltered = if loaded.tree.options() == project.options() {
            Ok(false)
        } else {
            loaded
                .tree
                .set_options(project.options().clone())
                .map(|()| true)
        };
        if !same_repository {
            loaded.repo_prefix = project
                .repository()
                .and_then(|repo| repo.relative_path(project.root()).ok());
            loaded.status = StatusMap::default();
        }
        loaded.project = project;
        match refiltered {
            Ok(true) => self.forget_gone_nodes(),
            Ok(false) => {}
            Err(err) => self.report(format!("Cannot apply the new file filters: {err}"), cx),
        }
        if !same_repository {
            self.generation += 1;
            self.refresh_git(cx);
        }
        cx.notify();
    }

    /// The open project, if any.
    pub fn project(&self) -> Option<&Project> {
        self.loaded.as_ref().map(|l| &l.project)
    }

    /// The tree model, if a project is open.
    pub fn tree(&self) -> Option<&FileTree> {
        self.loaded.as_ref().map(|l| &l.tree)
    }

    /// Replaces the git decorations (repository-relative paths, as produced by
    /// `StatusMap::new(&repo.status(..))`).
    pub fn set_git_status(&mut self, status: StatusMap, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.status = status;
            cx.notify();
        }
    }

    /// How many times this tool asked git for the status since it was made (tests: a
    /// change to what git ignores asks nothing).
    pub fn git_refreshes(&self) -> u64 {
        self.git_refreshes
    }

    /// Reloads git status on a background thread.
    pub fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self
            .loaded
            .as_ref()
            .and_then(|l| l.project.repository().cloned())
        else {
            return;
        };
        self.git_refreshes += 1;
        let generation = self.generation;
        self.git_task = Some(cx.spawn(async move |this, cx| {
            let status = cx
                .background_spawn(async move {
                    repo.status(StatusOptions::default())
                        .map(|report| StatusMap::new(&report))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match status {
                    Ok(status) => this.set_git_status(status, cx),
                    Err(err) => log::debug!("git status failed: {err}"),
                }
            })
            .ok();
        }));
    }

    /// Applies a batch of watcher events: re-reads affected folders and schedules a
    /// git status refresh.
    pub fn apply_events(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        self.apply_to_tree(events, cx);
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if loaded.project.repository().is_some() && !events.is_empty() {
            let generation = self.generation;
            self.git_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(GIT_REFRESH_DEBOUNCE).await;
                this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.refresh_git(cx);
                    }
                })
                .ok();
            }));
        }
    }

    /// Applies a batch of watcher events about what git ignores, which the tree lists
    /// dimmed: it re-reads the folders they touch and asks git nothing, since git's status
    /// leaves ignored files out. A growing log or a build writing `target/` runs no
    /// `git status`.
    pub fn apply_ignored_events(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        self.apply_to_tree(events, cx);
    }

    /// The tree takes `events`; the selection lets go of entries that are gone.
    fn apply_to_tree(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        if loaded.tree.apply_events(events) {
            self.forget_gone_nodes();
            cx.notify();
        }
    }

    /// Lets the focus, the selection and the range anchor go of entries the tree no
    /// longer has.
    fn forget_gone_nodes(&mut self) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if let Some(id) = self.selected
            && loaded.tree.node(id).is_none()
        {
            self.selected = None;
        }
        if let Some(multi) = self.multi.as_mut() {
            multi.retain(|id| loaded.tree.node(*id).is_some());
        }
        if self.anchor.is_some_and(|id| loaded.tree.node(id).is_none()) {
            self.anchor = None;
        }
    }

    /// Expands the ancestors of `path` (absolute or project-relative), selects it
    /// and scrolls it into view. Returns whether the entry was found.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(loaded) = self.loaded.as_mut() else {
            return false;
        };
        match loaded.tree.reveal(path) {
            Ok(Some(id)) => {
                self.select(Some(id), cx);
                true
            }
            Ok(None) => false,
            Err(err) => {
                log::debug!("reveal {}: {err}", path.display());
                false
            }
        }
    }

    /// Absolute path of the focused entry.
    pub fn selected_path(&self) -> Option<PathBuf> {
        let loaded = self.loaded.as_ref()?;
        loaded.tree.abs_path(self.selected?)
    }

    /// Adds the visible entry at `path` (absolute or project-relative) to the
    /// selection, or takes it out, as a ⌘-click does.
    pub fn toggle_in_selection(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let rel = path.strip_prefix(loaded.tree.root()).unwrap_or(path);
        if let Some(id) = loaded.tree.find(rel) {
            self.click_with_modifiers(id, true, false, cx);
        }
    }

    /// Absolute paths of every selected entry, in display order.
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        let Some(loaded) = self.loaded.as_ref() else {
            return Vec::new();
        };
        self.selected_ids()
            .into_iter()
            .filter_map(|id| loaded.tree.abs_path(id))
            .collect()
    }

    /// The file a menu's "Open File History" is for: the one selected file, and whether
    /// git tracks it (dimmed, "Not in git", when it does not).
    pub fn file_history_target(&self) -> Option<(PathBuf, bool)> {
        let loaded = self.loaded.as_ref()?;
        let [id] = self.selected_ids()[..] else {
            return None;
        };
        let node = loaded.tree.node(id)?;
        if node.is_dir() {
            return None;
        }
        let path = loaded.tree.abs_path(id)?;
        let tracked = loaded.repo_prefix.is_some()
            && !matches!(
                Self::git_status_of(loaded, id, node.is_ignored()),
                Some(GitStatus::Untracked | GitStatus::Ignored)
            );
        Some((path, tracked))
    }

    /// The menu's "Open File History": History filtered to the selected file, when git
    /// tracks it.
    pub fn open_file_history(&mut self, cx: &mut Context<Self>) {
        if let Some((path, true)) = self.file_history_target() {
            cx.emit(FilesEvent::OpenFileHistory { path });
        }
    }

    /// The rows as (depth, name) pairs, root header excluded (tests, debugging).
    pub fn row_labels(&self) -> Vec<(u16, String)> {
        self.loaded
            .as_ref()
            .map(|l| {
                l.tree
                    .visible_rows()
                    .iter()
                    .map(|r| (r.depth, r.name.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Every list row as drawn: the root header first, entries indented by depth,
    /// and the inline new-entry input as `+` (tests and screenshots).
    pub fn shown_rows(&self) -> Vec<String> {
        let Some(loaded) = self.loaded.as_ref() else {
            return Vec::new();
        };
        let rows = loaded.tree.visible_rows();
        (0..self.row_count())
            .map(|ix| match self.row_ref(ix) {
                RowRef::Root => loaded.root_name.to_string(),
                RowRef::Entry(i) => rows
                    .get(i)
                    .map(|r| format!("{}{}", "  ".repeat(r.depth as usize + 1), r.name))
                    .unwrap_or_default(),
                RowRef::Phantom => "+".to_string(),
            })
            .collect()
    }

    /// The git decoration of a visible entry (path absolute or project-relative).
    pub fn decoration(&self, path: &Path) -> Option<GitStatus> {
        let loaded = self.loaded.as_ref()?;
        let rel = path.strip_prefix(loaded.tree.root()).unwrap_or(path);
        let id = loaded.tree.find(rel)?;
        let ignored = loaded.tree.node(id).is_some_and(|n| n.is_ignored());
        Self::git_status_of(loaded, id, ignored)
    }

    /// Whether a delete confirmation is showing.
    pub fn is_confirming(&self) -> bool {
        self.confirm.is_some()
    }

    /// Whether a paste is still copying or moving in the background.
    pub fn is_pasting(&self) -> bool {
        self.pastes_running > 0
    }

    /// The error shown at the top of the tool, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    // ----- rows and selection -----

    fn row_count(&self) -> usize {
        let Some(loaded) = &self.loaded else { return 0 };
        let phantom = self.phantom_parent().is_some() as usize;
        1 + loaded.tree.visible_rows().len() + phantom
    }

    fn phantom_parent(&self) -> Option<NodeId> {
        match self.edit.as_ref()?.kind {
            EditKind::NewFile { parent } | EditKind::NewFolder { parent } => Some(parent),
            EditKind::Rename(_) => None,
        }
    }

    /// The list index of a new entry's input: after `parent`'s subfolders (and
    /// whatever is open inside them), before its first file. Folders sort first, so
    /// that is where a new folder lands, and new files start below the folders.
    fn phantom_index(&self) -> Option<usize> {
        let parent = self.phantom_parent()?;
        let loaded = self.loaded.as_ref()?;
        let rows = loaded.tree.visible_rows();
        let (mut at, child_depth) = if parent == loaded.tree.root_id() {
            (0, 0)
        } else {
            let ix = loaded.tree.row_index(parent)?;
            (ix + 1, rows[ix].depth + 1)
        };
        while let Some(row) = rows.get(at) {
            let left_parent = row.depth < child_depth;
            let first_file = row.depth == child_depth && row.kind != EntryKind::Dir;
            if left_parent || first_file {
                break;
            }
            at += 1;
        }
        // + 1: the root header row comes before the entries.
        Some(at + 1)
    }

    fn row_ref(&self, ix: usize) -> RowRef {
        if ix == 0 {
            return RowRef::Root;
        }
        match self.phantom_index() {
            Some(p) if ix == p => RowRef::Phantom,
            Some(p) if ix > p => RowRef::Entry(ix - 2),
            _ => RowRef::Entry(ix - 1),
        }
    }

    fn row_node(&self, ix: usize) -> Option<NodeId> {
        let loaded = self.loaded.as_ref()?;
        match self.row_ref(ix) {
            RowRef::Root => Some(loaded.tree.root_id()),
            RowRef::Entry(i) => loaded.tree.visible_rows().get(i).map(|r| r.id),
            RowRef::Phantom => None,
        }
    }

    fn index_of(&self, id: NodeId) -> Option<usize> {
        let loaded = self.loaded.as_ref()?;
        if id == loaded.tree.root_id() {
            return Some(0);
        }
        let entry = loaded.tree.row_index(id)?;
        let ix = entry + 1;
        Some(match self.phantom_index() {
            Some(p) if ix >= p => ix + 1,
            _ => ix,
        })
    }

    /// Selects `id` alone (a plain click, the arrows, a reveal…).
    fn select(&mut self, id: Option<NodeId>, cx: &mut Context<Self>) {
        self.multi = None;
        self.anchor = id;
        self.focus_entry(id, cx);
    }

    /// Moves the focus to `id`, keeping the selection.
    fn focus_entry(&mut self, id: Option<NodeId>, cx: &mut Context<Self>) {
        self.selected = id;
        if let Some(ix) = id.and_then(|id| self.index_of(id)) {
            self.scroll_to_row(ix);
        }
        cx.notify();
    }

    /// Scrolls list row `ix` into view (row 0, the workspace, is pinned above the list).
    fn scroll_to_row(&self, ix: usize) {
        if let Some(entry) = ix.checked_sub(1) {
            self.scroll.scroll_to_item(entry, ScrollStrategy::Nearest);
        }
    }

    fn root_id(&self) -> Option<NodeId> {
        self.loaded.as_ref().map(|l| l.tree.root_id())
    }

    /// The selected entries in display order: the explicit selection, or the
    /// focused entry.
    fn selected_ids(&self) -> Vec<NodeId> {
        match (&self.multi, self.loaded.as_ref()) {
            (Some(multi), Some(loaded)) => loaded
                .tree
                .visible_rows()
                .iter()
                .map(|row| row.id)
                .filter(|id| multi.contains(id))
                .collect(),
            _ => self.selected.into_iter().collect(),
        }
    }

    fn is_selected(&self, id: NodeId) -> bool {
        match &self.multi {
            Some(multi) => multi.contains(&id),
            None => self.selected == Some(id),
        }
    }

    /// The entries between list rows `a` and `b` (inclusive), workspace row left out.
    fn entries_between(&self, a: usize, b: usize) -> HashSet<NodeId> {
        let root = self.root_id();
        (a.min(b)..=a.max(b))
            .filter_map(|ix| self.row_node(ix))
            .filter(|id| Some(*id) != root)
            .collect()
    }

    /// ⌘-click / ⇧-click on `id`, as in VS Code: ⌘ toggles it in the selection, ⇧
    /// selects the range from the anchor (⌘⇧ adds that range). Nothing opens.
    fn click_with_modifiers(
        &mut self,
        id: NodeId,
        toggle: bool,
        range: bool,
        cx: &mut Context<Self>,
    ) {
        let root = self.root_id();
        if Some(id) == root {
            self.select(Some(id), cx);
            return;
        }
        let current: HashSet<NodeId> = self
            .selected_ids()
            .into_iter()
            .filter(|id| Some(*id) != root)
            .collect();
        if range {
            let anchor = self.anchor.or(self.selected).unwrap_or(id);
            let (Some(from), Some(to)) = (self.index_of(anchor), self.index_of(id)) else {
                return;
            };
            let mut set = self.entries_between(from, to);
            if toggle {
                set.extend(current);
            }
            self.anchor = Some(anchor);
            self.multi = Some(set);
        } else {
            let mut set = current;
            if !set.remove(&id) {
                set.insert(id);
            }
            self.anchor = Some(id);
            self.multi = Some(set);
        }
        self.focus_entry(Some(id), cx);
    }

    /// ⇧↑ / ⇧↓: moves the focus and selects from the anchor to it.
    fn extend_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let anchor = self.anchor.or(self.selected);
        let len = self.row_count();
        let current = self.selected.and_then(|id| self.index_of(id));
        let mut next = list::step(current, delta, len);
        if let Some(ix) = next
            && self.row_ref(ix) == RowRef::Phantom
        {
            next = list::step(Some(ix), delta.signum(), len).filter(|&n| n != ix);
        }
        let Some(next) = next else { return };
        let Some(id) = self.row_node(next) else {
            return;
        };
        let from = anchor.and_then(|a| self.index_of(a)).unwrap_or(next);
        self.anchor = anchor.or(Some(id));
        self.multi = Some(self.entries_between(from, next));
        self.focus_entry(Some(id), cx);
    }

    /// ⌘A: every visible entry.
    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let all: HashSet<NodeId> = loaded.tree.visible_rows().iter().map(|r| r.id).collect();
        if self.selected.is_none() {
            self.selected = loaded.tree.visible_rows().first().map(|r| r.id);
        }
        self.multi = Some(all);
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.row_count();
        let current = self.selected.and_then(|id| self.index_of(id));
        let mut next = list::step(current, delta, len);
        // Never land on the phantom input row.
        if let Some(ix) = next
            && self.row_ref(ix) == RowRef::Phantom
        {
            next = list::step(Some(ix), delta.signum(), len).filter(|&n| n != ix);
        }
        if let Some(id) = next.and_then(|ix| self.row_node(ix)) {
            self.select(Some(id), cx);
        }
    }

    fn selected_dir(&self) -> Option<NodeId> {
        let loaded = self.loaded.as_ref()?;
        let id = self.selected.unwrap_or(loaded.tree.root_id());
        let node = loaded.tree.node(id)?;
        if node.is_dir() {
            Some(id)
        } else {
            node.parent()
        }
    }

    fn is_dir(&self, id: NodeId) -> bool {
        self.loaded
            .as_ref()
            .and_then(|l| l.tree.node(id))
            .is_some_and(|n| n.is_dir())
    }

    // ----- expand / collapse / open -----

    fn expand(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let generation = self.generation;
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let Some(dir) = loaded.tree.begin_expand(id) else {
            cx.notify();
            return;
        };
        let root = loaded.tree.root().to_path_buf();
        let options = loaded.tree.options().clone();
        let read_with = options.clone();
        self.loading.insert(id);
        cx.spawn(async move |this, cx| {
            let entries = cx
                .background_spawn(async move { list_dir(&root, &dir, &read_with) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading.remove(&id);
                let Some(loaded) = this.loaded.as_mut() else {
                    return;
                };
                match entries {
                    Ok(entries) => {
                        loaded.tree.set_children(id, entries);
                        // The filters changed while the folder was read: read it again
                        // with the new ones.
                        if loaded.tree.options() != &options
                            && let Err(err) = loaded.tree.refresh(id)
                        {
                            log::debug!("re-reading a folder with new filters: {err}");
                        }
                    }
                    Err(err) => {
                        loaded.tree.collapse(id);
                        this.report(format!("Cannot read folder: {err}"), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn collapse(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.tree.collapse(id);
            cx.notify();
        }
    }

    fn toggle(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let expanded = self
            .loaded
            .as_ref()
            .and_then(|l| l.tree.node(id))
            .is_some_and(|n| n.is_expanded());
        if expanded {
            self.collapse(id, cx);
        } else {
            self.expand(id, cx);
        }
    }

    /// Opens a file (or toggles a directory).
    fn activate(&mut self, id: NodeId, preview: bool, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if id == loaded.tree.root_id() {
            return;
        }
        if self.is_dir(id) {
            self.toggle(id, cx);
        } else if let Some(path) = loaded.tree.abs_path(id) {
            cx.emit(FilesEvent::OpenFile { path, preview });
        }
    }

    fn click_row(&mut self, ix: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let Some(id) = self.row_node(ix) else { return };
        let modifiers = event.modifiers();
        // ⌘-click toggles a row on macOS, Ctrl-click elsewhere.
        let toggle = glint_ui::primary_modifier(&modifiers, cx);
        if toggle || modifiers.shift {
            self.click_with_modifiers(id, toggle, modifiers.shift, cx);
            return;
        }
        self.select(Some(id), cx);
        let double = event.click_count() >= 2;
        if self.is_dir(id) {
            // Every click toggles a folder, as in VS Code. A quick second click is a
            // double-click to the system; skipping it left a folder open (or closed)
            // until the double-click time had passed.
            self.toggle(id, cx);
        } else {
            self.activate(id, !double, cx);
        }
    }

    // ----- inline editing -----

    /// Opens the inline "new file" input in the selected folder (or the
    /// selected file's folder).
    pub fn start_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.selected_dir() {
            self.start_edit(EditKind::NewFile { parent }, window, cx);
        }
    }

    /// Opens the inline "new folder" input (see [`Self::start_new_file`]).
    pub fn start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.selected_dir() {
            self.start_edit(EditKind::NewFolder { parent }, window, cx);
        }
    }

    /// Opens the inline rename input on the selected entry.
    pub fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.loaded.as_ref().map(|l| l.tree.root_id());
        if let Some(id) = self.selected.filter(|id| Some(*id) != root) {
            self.start_edit(EditKind::Rename(id), window, cx);
        }
    }

    fn start_edit(&mut self, kind: EditKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        self.confirm = None;
        self.error = None;
        let initial = match kind {
            EditKind::Rename(id) => match loaded.tree.node(id) {
                Some(node) => node.name().to_string(),
                None => return,
            },
            EditKind::NewFile { parent } | EditKind::NewFolder { parent } => {
                if parent != loaded.tree.root_id()
                    && let Err(err) = loaded.tree.expand(parent)
                {
                    self.report(format!("Cannot read folder: {err}"), cx);
                    return;
                }
                String::new()
            }
        };
        let locale = glint_ui::locale(cx);
        let placeholder = match kind {
            EditKind::Rename(_) => tr!(locale, "New name"),
            EditKind::NewFile { .. } => tr!(locale, "File name"),
            EditKind::NewFolder { .. } => tr!(locale, "Folder name"),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(initial.clone())
        });
        // Select the stem like Finder / VS Code ("main" of "main.rs").
        let stem_end = match initial.rfind('.') {
            Some(0) | None => initial.len(),
            Some(dot) => dot,
        };
        input.update(cx, |state, cx| {
            state.set_selected_range(0..stem_end, cx);
            state.focus(window, cx);
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_edit(window, cx),
                InputEvent::Blur if this.edit.is_some() => this.commit_edit(window, cx),
                _ => {}
            },
        );
        self.edit = Some(EditState {
            kind,
            input,
            _subscription: subscription,
        });
        if let Some(ix) = self.phantom_index() {
            self.scroll_to_row(ix);
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take() else { return };
        let name = edit.input.read(cx).value().trim().to_string();
        window.focus(&self.focus_handle, cx);
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let original = match edit.kind {
            EditKind::Rename(id) => loaded.tree.node(id).map(|n| n.name().to_string()),
            _ => None,
        };
        if name.is_empty() || original.as_deref() == Some(name.as_str()) {
            cx.notify();
            return;
        }
        let result = match edit.kind {
            EditKind::Rename(id) => {
                let from = loaded.tree.abs_path(id);
                loaded.tree.rename(id, &name).inspect(|new_id| {
                    let to = new_id.and_then(|n| loaded.tree.abs_path(n));
                    if let (Some(from), Some(to)) = (from, to) {
                        cx.emit(FilesEvent::Renamed { from, to });
                    }
                })
            }
            EditKind::NewFile { parent } => loaded.tree.create_file(parent, &name).inspect(|id| {
                if let Some(path) = id.and_then(|id| loaded.tree.abs_path(id)) {
                    cx.emit(FilesEvent::Created {
                        path: path.clone(),
                        is_dir: false,
                    });
                    cx.emit(FilesEvent::OpenFile {
                        path,
                        preview: false,
                    });
                }
            }),
            EditKind::NewFolder { parent } => loaded.tree.create_dir(parent, &name).inspect(|id| {
                if let Some(path) = id.and_then(|id| loaded.tree.abs_path(id)) {
                    cx.emit(FilesEvent::Created { path, is_dir: true });
                }
            }),
        };
        match result {
            Ok(Some(id)) => {
                self.error = None;
                self.select(Some(id), cx);
            }
            Ok(None) => {}
            Err(err) => self.report(err.to_string(), cx),
        }
        cx.notify();
    }

    // ----- delete -----

    /// The selected entries to delete: the workspace and anything inside another
    /// selected folder left out.
    fn delete_targets(&self) -> Vec<NodeId> {
        let Some(loaded) = self.loaded.as_ref() else {
            return Vec::new();
        };
        let root = loaded.tree.root_id();
        let ids: Vec<NodeId> = self
            .selected_ids()
            .into_iter()
            .filter(|&id| id != root)
            .collect();
        let chosen: HashSet<NodeId> = ids.iter().copied().collect();
        let inside_chosen = |id: NodeId| {
            let mut parent = loaded.tree.node(id).and_then(|n| n.parent());
            while let Some(p) = parent {
                if chosen.contains(&p) {
                    return true;
                }
                parent = loaded.tree.node(p).and_then(|n| n.parent());
            }
            false
        };
        ids.into_iter().filter(|&id| !inside_chosen(id)).collect()
    }

    /// Deletes the selected entries (Trash unless `permanent` or trash is disabled).
    /// A permanent delete always asks first; the Trash asks while `confirm_delete`
    /// is on (VS Code's `explorer.confirmDelete` covers the Trash only).
    pub fn delete_selected(&mut self, permanent: bool, cx: &mut Context<Self>) {
        let ids = self.delete_targets();
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        let names: Vec<String> = ids
            .iter()
            .filter_map(|&id| loaded.tree.node(id))
            .map(|node| {
                let slash = if node.is_dir() { "/" } else { "" };
                format!("{}{slash}", node.name())
            })
            .collect();
        let is_dir = ids.len() == 1 && loaded.tree.node(ids[0]).is_some_and(|n| n.is_dir());
        let pending = PendingDelete {
            ids,
            names,
            is_dir,
            permanent: permanent || !self.options.enable_trash,
        };
        self.edit = None;
        if pending.permanent || self.options.confirm_delete {
            self.confirm = Some(pending);
            self.dont_ask_again = false;
            cx.notify();
        } else {
            self.perform_delete(pending, cx);
        }
    }

    /// Answers the confirmation with its confirm button (or ↵).
    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.confirm.take() {
            if self.dont_ask_again && !pending.permanent {
                self.options.confirm_delete = false;
                cx.emit(FilesEvent::StopConfirmingTrash);
            }
            self.dont_ask_again = false;
            self.perform_delete(pending, cx);
        }
    }

    /// Ticks or clears the confirmation's "Don't ask again" box.
    pub fn set_dont_ask_again(&mut self, on: bool, cx: &mut Context<Self>) {
        self.dont_ask_again = on;
        cx.notify();
    }

    fn perform_delete(&mut self, pending: PendingDelete, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        // Select a neighbour so the keyboard keeps a target: the first row after
        // the last deleted entry (and what it holds) at its level, else the row
        // before the first one.
        let neighbour = {
            let rows = loaded.tree.visible_rows();
            let doomed = |ix: usize| {
                let mut id = Some(rows[ix].id);
                while let Some(current) = id {
                    if pending.ids.contains(&current) {
                        return true;
                    }
                    id = loaded.tree.node(current).and_then(|n| n.parent());
                }
                false
            };
            let indices: Vec<usize> = pending
                .ids
                .iter()
                .filter_map(|&id| loaded.tree.row_index(id))
                .collect();
            let last = pending.ids.last().copied();
            let after = indices.iter().max().and_then(|&max| {
                (max + 1..rows.len()).find(|&ix| !doomed(ix)).filter(|&ix| {
                    loaded.tree.node(rows[ix].id).and_then(|n| n.parent())
                        == last
                            .and_then(|l| loaded.tree.node(l))
                            .and_then(|n| n.parent())
                })
            });
            let before = indices
                .iter()
                .min()
                .and_then(|&min| (0..min).rev().find(|&ix| !doomed(ix)));
            after.or(before).map(|ix| rows[ix].id)
        };
        let mut deleted = Vec::new();
        let mut failure = None;
        for (n, &id) in pending.ids.iter().enumerate() {
            let path = loaded.tree.abs_path(id);
            let result = if pending.permanent {
                loaded.tree.delete(id)
            } else {
                loaded.tree.trash(id)
            };
            match result {
                Ok(()) => deleted.extend(path),
                Err(err) => {
                    failure = Some((n, err));
                    break;
                }
            }
        }
        for path in deleted {
            cx.emit(FilesEvent::Deleted { path });
        }
        match failure {
            None => {
                self.error = None;
                self.select(neighbour.filter(|id| self.index_of(*id).is_some()), cx);
            }
            Some((n, glint_project::Error::Unsupported(_))) if !pending.permanent => {
                // No Trash on this system: offer a permanent delete of what is left.
                self.confirm = Some(PendingDelete {
                    ids: pending.ids[n..].to_vec(),
                    names: pending.names[n.min(pending.names.len())..].to_vec(),
                    permanent: true,
                    ..pending
                });
            }
            Some((_, err)) => self.report(err.to_string(), cx),
        }
        cx.notify();
    }

    // ----- cut, copy, paste -----

    /// Cuts the selection: a paste moves it, and its rows look cut until then.
    pub fn cut_selected(&mut self, cx: &mut Context<Self>) {
        self.put_on_clipboard(PasteMode::Move, cx);
    }

    /// Copies the selection: a paste copies it.
    pub fn copy_selected(&mut self, cx: &mut Context<Self>) {
        self.put_on_clipboard(PasteMode::Copy, cx);
    }

    fn put_on_clipboard(&mut self, mode: PasteMode, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        // The workspace and anything inside another selected folder are left out, as
        // for delete.
        let paths: Vec<PathBuf> = self
            .delete_targets()
            .into_iter()
            .filter_map(|id| loaded.tree.abs_path(id))
            .collect();
        if paths.is_empty() {
            return;
        }
        let text = paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.set_global(FileClipboard {
            paths,
            mode: Some(mode),
        });
        cx.notify();
    }

    /// Forgets a cut (Esc). Returns whether something was cut.
    pub fn cancel_cut(&mut self, cx: &mut Context<Self>) -> bool {
        let cut = cx
            .try_global::<FileClipboard>()
            .is_some_and(|clip| clip.mode == Some(PasteMode::Move));
        if cut {
            cx.set_global(FileClipboard::default());
        }
        cut
    }

    /// Whether the entry at `path` is cut (its row is drawn faint).
    fn is_cut(path: &Path, cx: &App) -> bool {
        cx.try_global::<FileClipboard>().is_some_and(|clip| {
            clip.mode == Some(PasteMode::Move) && clip.paths.iter().any(|p| p == path)
        })
    }

    /// The folder a paste goes into: the selected folder, a selected file's folder, the
    /// workspace with nothing selected. A folder that is itself on the clipboard is pasted
    /// beside, so copy and paste on a folder duplicates it, as in VS Code.
    fn paste_target(&self, clipboard: &[PathBuf]) -> Option<NodeId> {
        let loaded = self.loaded.as_ref()?;
        let root = loaded.tree.root_id();
        let id = self.selected.unwrap_or(root);
        let node = loaded.tree.node(id)?;
        let on_clipboard = || {
            loaded
                .tree
                .abs_path(id)
                .is_some_and(|path| clipboard.contains(&path))
        };
        if id == root || (node.is_dir() && !on_clipboard()) {
            Some(id)
        } else {
            node.parent().or(Some(root))
        }
    }

    /// Pastes what was cut or copied into [the target folder](Self::paste_target). A moved
    /// entry whose name is taken there asks "Replace?" first.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = cx.try_global::<FileClipboard>().cloned() else {
            return;
        };
        let Some(mode) = clip.mode else {
            return;
        };
        if self.edit.is_some() || self.confirm.is_some() || self.paste_confirm.is_some() {
            return;
        }
        let Some(dest) = self.paste_target(&clip.paths) else {
            return;
        };
        let Some(dest_path) = self.loaded.as_ref().and_then(|l| l.tree.abs_path(dest)) else {
            return;
        };
        let locale = glint_ui::locale(cx);
        match paste::plan(&clip.paths, &dest_path, mode) {
            Err(glint_project::Error::InvalidName { name, reason })
                if reason == paste::INTO_ITSELF =>
            {
                let message = tr!(locale, "Can't paste “{name}” into itself.", name = name);
                self.report(message, cx);
            }
            Err(err) => self.report(err.to_string(), cx),
            Ok(steps) if steps.is_empty() => {
                let message = tr!(
                    locale,
                    "Nothing to paste: the copied files no longer exist."
                )
                .to_string();
                self.report(message, cx);
            }
            Ok(steps) if paste::has_clash(&steps) => {
                self.paste_confirm = Some(PendingPaste { steps, dest, mode });
                cx.notify();
            }
            Ok(steps) => self.run_paste(steps, dest, mode, Resolution::Skip, cx),
        }
    }

    /// Answers "Replace?": `replace` moves the old entries to the Trash (or deletes them
    /// when the Trash is off) and moves the new ones in; otherwise the clashing ones stay
    /// where they are and the rest is pasted.
    pub fn answer_replace(&mut self, replace: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.paste_confirm.take() else {
            return;
        };
        let resolution = if replace {
            Resolution::Replace {
                permanently: !self.options.enable_trash,
            }
        } else {
            Resolution::Skip
        };
        self.run_paste(pending.steps, pending.dest, pending.mode, resolution, cx);
    }

    /// Copies or moves on the background executor, so a big folder does not stop the UI;
    /// the target folder shows its loading spinner meanwhile.
    fn run_paste(
        &mut self,
        steps: Vec<Step>,
        dest: NodeId,
        mode: PasteMode,
        resolution: Resolution,
        cx: &mut Context<Self>,
    ) {
        // After a cut the clipboard empties at the paste, as in VS Code: a second paste
        // has nothing left to move.
        if mode == PasteMode::Move {
            cx.set_global(FileClipboard::default());
        }
        let generation = self.generation;
        self.loading.insert(dest);
        self.pastes_running += 1;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { paste::run(&steps, |_| resolution) })
                .await;
            this.update(cx, |this, cx| {
                this.finish_paste(generation, dest, outcome, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish_paste(
        &mut self,
        generation: u64,
        dest: NodeId,
        outcome: paste::Outcome,
        cx: &mut Context<Self>,
    ) {
        self.pastes_running = self.pastes_running.saturating_sub(1);
        self.loading.remove(&dest);
        // Open tabs follow what moved, even if this window has opened another folder since.
        for (from, to) in &outcome.moved {
            cx.emit(FilesEvent::Renamed {
                from: from.clone(),
                to: to.clone(),
            });
        }
        if generation != self.generation {
            return;
        }
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        // The folders entries left, then the one they came to; the watcher would get there
        // too, a moment later.
        let mut folders: Vec<NodeId> = outcome
            .moved
            .iter()
            .filter_map(|(from, _)| from.parent())
            .filter_map(|parent| loaded.tree.find(parent))
            .collect();
        folders.push(dest);
        for folder in folders {
            if let Err(err) = loaded.tree.refresh(folder) {
                log::debug!("refreshing a folder after a paste: {err}");
            }
        }
        let pasted: Vec<NodeId> = outcome
            .pasted
            .iter()
            .filter_map(|path| loaded.tree.reveal(path).ok().flatten())
            .collect();
        self.forget_gone_nodes();
        if let Some(&first) = pasted.first() {
            // `select` keeps only the one entry; the whole paste is the selection.
            self.select(Some(first), cx);
            self.multi = (pasted.len() > 1).then(|| pasted.iter().copied().collect());
            self.anchor = Some(first);
        }
        if let Some(err) = outcome.error {
            self.report(err.to_string(), cx);
        }
        cx.notify();
    }

    // ----- clipboard / OS -----

    /// Copies the selected paths, one per line (VS Code joins them the same way).
    fn copy_path(&mut self, relative: bool, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let mut ids = self.selected_ids();
        if ids.is_empty() {
            ids.push(loaded.tree.root_id());
        }
        let paths: Vec<String> = ids
            .into_iter()
            .filter_map(|id| {
                if relative {
                    loaded.tree.rel_path(id)
                } else {
                    loaded.tree.abs_path(id)
                }
            })
            .map(|p| p.display().to_string())
            .collect();
        if !paths.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\n")));
        }
    }

    fn reveal_in_finder(&mut self, cx: &mut Context<Self>) {
        let mut paths = self.selected_paths();
        if paths.is_empty() {
            paths.extend(self.project().map(|p| p.root().to_path_buf()));
        }
        for path in paths {
            cx.reveal_path(&path);
        }
    }

    /// Collapses every folder (`workbench.files.action.collapseExplorerFolders`).
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.tree.collapse_all();
            // Entries inside the closed folders are no longer shown or selected.
            if let Some(multi) = self.multi.as_mut() {
                multi.retain(|id| loaded.tree.row_index(*id).is_some());
            }
            if self.selected.is_some_and(|id| {
                id != loaded.tree.root_id() && loaded.tree.row_index(id).is_none()
            }) {
                self.selected = None;
            }
            cx.notify();
        }
    }

    /// Re-reads the tree and the git status (`workbench.files.action.refreshFilesExplorer`).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.tree.refresh_all();
        }
        self.refresh_git(cx);
        cx.notify();
    }

    fn report(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message.clone().into());
        cx.emit(FilesEvent::Error { message });
        cx.notify();
    }

    // ----- type to select -----

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.edit.is_some() || self.confirm.is_some() || self.paste_confirm.is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let Some(text) = keystroke.key_char.as_deref() else {
            return;
        };
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            return;
        };
        if ch.is_whitespace() || ch.is_control() {
            return;
        }
        let now = Instant::now();
        if self
            .type_select
            .last
            .is_none_or(|last| now.duration_since(last) > TYPE_SELECT_RESET)
        {
            self.type_select.buffer.clear();
        }
        self.type_select.last = Some(now);
        self.type_select.buffer.extend(ch.to_lowercase());
        let prefix = self.type_select.buffer.clone();
        if let Some(id) = self.find_prefix(&prefix) {
            self.select(Some(id), cx);
        }
        cx.stop_propagation();
    }

    /// The next visible entry (starting at the selection, wrapping) whose name
    /// starts with `prefix` (case-insensitive). A repeated single letter cycles.
    fn find_prefix(&self, prefix: &str) -> Option<NodeId> {
        let loaded = self.loaded.as_ref()?;
        let rows = loaded.tree.visible_rows();
        if rows.is_empty() {
            return None;
        }
        let current = self
            .selected
            .and_then(|id| loaded.tree.row_index(id))
            .unwrap_or(rows.len() - 1);
        let first: String = prefix.chars().take(1).collect();
        let cycling = prefix.chars().count() > 1 && prefix.chars().all(|c| first.starts_with(c));
        let (needle, start) = if cycling || prefix.chars().count() == 1 {
            (if cycling { first.as_str() } else { prefix }, current + 1)
        } else {
            (prefix, current)
        };
        (0..rows.len())
            .map(|k| (start + k) % rows.len())
            .find(|&ix| rows[ix].name.to_lowercase().starts_with(needle))
            .map(|ix| rows[ix].id)
    }

    // ----- rendering -----

    fn git_status_of(loaded: &Loaded, id: NodeId, ignored: bool) -> Option<GitStatus> {
        if ignored {
            return Some(GitStatus::Ignored);
        }
        let prefix = loaded.repo_prefix.as_ref()?;
        let rel = loaded.tree.rel_path(id)?;
        let kind = loaded.status.kind_for(&prefix.join(rel))?;
        Some(git_status(kind))
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(loaded) = self.loaded.as_ref() else {
            return div().into_any_element();
        };
        let row_ref = self.row_ref(ix);
        let selected = |id: NodeId| self.is_selected(id) && self.edit.is_none();
        let on_click = cx.listener(move |this, event: &ClickEvent, _, cx| {
            // A row's click is its own: the empty-space click below does not see it.
            cx.stop_propagation();
            this.click_row(ix, event, cx);
        });
        // A right click keeps a selection it lands in (the menu acts on all of it).
        let on_right = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            if let Some(id) = this.row_node(ix)
                && !this.is_selected(id)
            {
                this.select(Some(id), cx);
            }
        });
        let row = match row_ref {
            RowRef::Root => {
                let id = loaded.tree.root_id();
                TreeRow::header(("files-row", ix), loaded.root_name.clone())
                    .selected(selected(id))
                    .on_click(on_click)
                    .into_any_element()
            }
            RowRef::Phantom => {
                let parent = self.phantom_parent();
                let depth = parent
                    .and_then(|p| {
                        if p == loaded.tree.root_id() {
                            Some(0)
                        } else {
                            loaded
                                .tree
                                .row_index(p)
                                .map(|i| loaded.tree.visible_rows()[i].depth as usize + 1)
                        }
                    })
                    .unwrap_or(0);
                let is_dir = matches!(
                    self.edit.as_ref().map(|e| e.kind),
                    Some(EditKind::NewFolder { .. })
                );
                self.render_edit_row(ix, depth, is_dir, "", cx)
            }
            RowRef::Entry(i) => {
                let Some(row) = loaded.tree.visible_rows().get(i) else {
                    return div().into_any_element();
                };
                let renaming = matches!(
                    self.edit.as_ref().map(|e| e.kind),
                    Some(EditKind::Rename(id)) if id == row.id
                );
                if renaming {
                    self.render_edit_row(
                        ix,
                        row.depth as usize,
                        row.kind == glint_project::EntryKind::Dir,
                        &row.name,
                        cx,
                    )
                } else {
                    let git = Self::git_status_of(loaded, row.id, row.is_ignored);
                    let base = match row.kind {
                        glint_project::EntryKind::Dir => {
                            TreeRow::dir(("files-row", ix), row.name.clone(), row.depth as usize)
                                .expanded(row.is_expanded)
                                .icon(FileIcon::folder_named(&row.name, row.is_expanded))
                        }
                        glint_project::EntryKind::File => {
                            TreeRow::file(("files-row", ix), row.name.clone(), row.depth as usize)
                        }
                    };
                    // The selection when the row is in it, else the row.
                    let paths = if self.is_selected(row.id) {
                        self.selected_paths()
                    } else {
                        loaded.tree.abs_path(row.id).into_iter().collect()
                    };
                    let name = row.name.clone();
                    let cut = loaded
                        .tree
                        .abs_path(row.id)
                        .is_some_and(|path| Self::is_cut(&path, cx));
                    div()
                        .id(("files-drag", ix))
                        // A cut entry is faint until it is pasted, as in VS Code.
                        .when(cut, |row| row.opacity(0.5))
                        .debug_selector(move || format!("files-row-{name}"))
                        .on_drag(DraggedFiles { paths }, |dragged, grab, _, cx| {
                            cx.new(|_| DraggedFilesChip {
                                first_is_dir: dragged
                                    .paths
                                    .first()
                                    .is_some_and(|path| path.is_dir()),
                                paths: dragged.paths.clone(),
                                grab,
                            })
                        })
                        .child(
                            base.when_some(git, |r, git| r.git(git))
                                .selected(selected(row.id))
                                .on_click(on_click),
                        )
                        .into_any_element()
                }
            }
        };
        div()
            .w_full()
            .on_mouse_down(MouseButton::Right, on_right)
            .child(row)
            .into_any_element()
    }

    fn render_edit_row(
        &self,
        ix: usize,
        depth: usize,
        is_dir: bool,
        name: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let t = glint_theme::theme(cx);
        let Some(edit) = self.edit.as_ref() else {
            return div().into_any_element();
        };
        let leading = if is_dir {
            FileIcon::folder_named(name, false).into_any_element()
        } else {
            FileIcon::for_path(if name.is_empty() { "untitled" } else { name }).into_any_element()
        };
        div()
            .id(("files-edit", ix))
            .flex()
            .items_center()
            .gap(px(6.))
            .h(t.metrics.row_height)
            .mx(px(6.))
            .pl(TreeRow::indent(depth))
            .pr(px(6.))
            .child(
                div()
                    .flex_none()
                    .w(glint_ui::style::sizes::TREE_CHEVRON)
                    .when(is_dir, |this| {
                        this.child(icon(IconName::ChevronRight, px(12.), t.text.faint))
                    }),
            )
            .child(leading)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .capture_action(cx.listener(|this, _: &kit_input::Escape, window, cx| {
                        this.cancel_edit(window, cx);
                        cx.stop_propagation();
                    }))
                    .child(glint_ui::row_field(&edit.input, cx)),
            )
            .into_any_element()
    }
}

/// Maps a git change kind onto the tree row decoration.
pub fn git_status(kind: ChangeKind) -> GitStatus {
    match kind {
        ChangeKind::Ignored => GitStatus::Ignored,
        ChangeKind::Untracked => GitStatus::Untracked,
        ChangeKind::Added => GitStatus::Added,
        ChangeKind::Renamed => GitStatus::Renamed,
        ChangeKind::TypeChanged | ChangeKind::Modified => GitStatus::Modified,
        ChangeKind::Deleted => GitStatus::Deleted,
        ChangeKind::Conflicted => GitStatus::Conflict,
    }
}

/// "a.rs, b.rs, src/ and 2 more" for the delete question.
fn name_list(names: &[String]) -> String {
    const SHOWN: usize = 4;
    let shown = names
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// A title action of the workspace row (tests find it by `id`).
fn header_button(
    id: &'static str,
    name: IconName,
    tooltip: &'static str,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div().id(id).test_support().child(row_action(
        SharedString::from(format!("{id}-button")),
        name,
        tooltip,
        handler,
    ))
}

/// Hover group of the tool body (the header buttons show while the pointer is in it).
const FILES_GROUP: &str = "glint-files";

/// Entries of the tree being dragged (absolute paths): the agent chat attaches
/// them, an editor island opens the files. A row in the selection drags the
/// whole selection; any other row drags itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedFiles {
    /// What is dragged, in the tree's order.
    pub paths: Vec<PathBuf>,
}

/// What follows the pointer while entries are dragged: the entry's icon and
/// name, or how many there are.
struct DraggedFilesChip {
    paths: Vec<PathBuf>,
    /// Whether the first entry is a folder, looked up once when the drag starts: the chip
    /// renders every frame the pointer moves, and a disk lookup there would block each one.
    first_is_dir: bool,
    /// Where the row was taken, from its corner: GPUI draws the drag there, so
    /// the chip is moved by as much to sit at the pointer (a row is wide).
    grab: gpui_kit::Point<gpui_kit::Pixels>,
}

impl Render for DraggedFilesChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let first = self.paths.first();
        let name = first
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let glyph = match first {
            Some(_) if self.first_is_dir => FileIcon::folder_named(&name, false),
            _ => FileIcon::for_path(&name),
        };
        let label = match self.paths.len() {
            1 => name,
            count => format!("{count} items"),
        };
        // Just right of and below the pointer, as Finder drags.
        div()
            .pl(self.grab.x + px(10.))
            .pt(self.grab.y + px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(t.radius.md)
                    .border_1()
                    .border_color(t.border.strong)
                    .bg(t.surface.elevated)
                    .shadow_md()
                    .font_family(t.font.ui_family.clone())
                    .text_size(t.font.ui_size)
                    .text_color(t.text.primary)
                    .child(glyph)
                    .child(SharedString::from(label)),
            )
    }
}

impl Render for FilesTool {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let root = tool_root(&t)
            .id("files-tool")
            .group(FILES_GROUP)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.on_key_down(event, cx);
            }));

        if self.loaded.is_none() {
            return root
                .child(
                    EmptyActions::new("No folder open")
                        .icon(IconName::FolderOpen)
                        .description("Open a folder to browse and edit its files.")
                        .button(wide_button(
                            "files-open",
                            "Open…",
                            crate::ui::command_keys("workbench.action.files.openFileFolder", cx)
                                .as_deref(),
                            true,
                            cx.listener(|_, _, _, cx| cx.emit(FilesEvent::OpenFolder)),
                        ))
                        .button(if self.clone_available {
                            wide_button(
                                "files-clone",
                                "Clone from Git…",
                                None,
                                false,
                                cx.listener(|_, _, _, cx| cx.emit(FilesEvent::CloneRepository)),
                            )
                        } else {
                            soon_button(
                                "files-clone",
                                "Clone from Git…",
                                glint_theme::theme(cx),
                                glint_ui::locale(cx),
                                cx.listener(|_, _, _, cx| cx.emit(FilesEvent::CloneRepository)),
                            )
                        }),
                )
                .into_any_element();
        }

        let focused = self.focus_handle.contains_focused(window, cx);
        // Row 0 (the workspace) is pinned above the list; the list holds the rest.
        let count = self.row_count().saturating_sub(1);
        let list = uniform_list(
            "files-rows",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| this.render_row(ix + 1, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .pb(px(8.))
        .size_full();
        // VS Code's explorer title actions, on the workspace row: shown while the
        // pointer is over the tool or it has focus.
        let header_actions = glint_ui::action_group()
            .pr(glint_ui::style::sizes::HEADER_PADDING_RIGHT)
            .when(!focused, |this| {
                this.invisible().group_hover(FILES_GROUP, |s| s.visible())
            })
            .child(header_button(
                "files-header-new-file",
                IconName::FilePlus,
                "New File…",
                cx.listener(|this, _: &ClickEvent, window, cx| this.start_new_file(window, cx)),
            ))
            .child(header_button(
                "files-header-new-folder",
                IconName::FolderPlus,
                "New Folder…",
                cx.listener(|this, _: &ClickEvent, window, cx| this.start_new_folder(window, cx)),
            ))
            .child(header_button(
                "files-header-refresh",
                IconName::RefreshCw,
                "Refresh Explorer",
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.refresh(cx);
                }),
            ))
            .child(header_button(
                "files-header-collapse",
                IconName::ChevronsDownUp,
                "Collapse Folders",
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.collapse_all(cx);
                }),
            ));
        // As tall as every tool's header row.
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(t.metrics.island_header_height)
            .child(div().flex_1().min_w_0().child(self.render_row(0, cx)))
            .child(header_actions);

        // An empty folder keeps its root row and says so below it.
        let empty_folder = self.edit.is_none()
            && self
                .loaded
                .as_ref()
                .is_some_and(|l| l.tree.visible_rows().is_empty());
        let empty_state = empty_folder.then(|| {
            EmptyActions::new("This folder is empty")
                .icon(IconName::FolderOpen)
                .description("Create the first file, or open another folder.")
                .button(wide_button(
                    "files-empty-new",
                    "New File",
                    crate::ui::command_keys("workbench.action.files.newUntitledFile", cx)
                        .as_deref(),
                    true,
                    cx.listener(|this, _, window, cx| {
                        if let Some(root) = this.loaded.as_ref().map(|l| l.tree.root_id()) {
                            this.start_edit(EditKind::NewFile { parent: root }, window, cx);
                        }
                    }),
                ))
                .button(wide_button(
                    "files-empty-open",
                    "Open…",
                    crate::ui::command_keys("workbench.action.files.openFileFolder", cx).as_deref(),
                    false,
                    cx.listener(|_, _, _, cx| cx.emit(FilesEvent::OpenFolder)),
                ))
        });
        let menu_focus = self.focus_handle.clone();
        let this = cx.entity().downgrade();
        // The file manager and the trash go by each system's names.
        let platform = glint_theme::platform(cx);
        let list = div()
            .id("files-list")
            .when(empty_folder, |this| {
                this.flex_none().h(t.metrics.row_height + px(10.))
            })
            .when(!empty_folder, |this| this.flex_1().min_h_0())
            // A click on empty space (below the rows) selects the workspace root, so
            // New File / New Folder create at the top level.
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.edit.is_none()
                    && let Some(root) = this.loaded.as_ref().map(|l| l.tree.root_id())
                {
                    this.select(Some(root), cx);
                }
            }))
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().child(list))
            .context_menu(move |menu, window, cx| {
                let history = this
                    .upgrade()
                    .and_then(|entity| entity.read(cx).file_history_target())
                    .map(|(_, tracked)| tracked);
                let history_tool = this.clone();
                let can_paste = cx
                    .try_global::<FileClipboard>()
                    .is_some_and(|clip| clip.mode.is_some());
                let (is_root, has_project, several) = this
                    .upgrade()
                    .map(|entity| {
                        let tool = entity.read(cx);
                        let root = tool.loaded.as_ref().map(|l| l.tree.root_id());
                        let ids = tool.selected_ids();
                        (
                            ids.is_empty() || ids == root.into_iter().collect::<Vec<_>>(),
                            root.is_some(),
                            ids.len() > 1,
                        )
                    })
                    .unwrap_or((true, false, false));
                if !has_project {
                    return menu;
                }
                let locale = glint_ui::locale(cx);
                let row = |label: SharedString, action: Box<dyn Action>| {
                    action_row(label, action, &menu_focus, window, cx)
                };
                menu.returns_focus_to(menu_focus.clone())
                    .item(
                        row(tr!(locale, "New File…").into(), Box::new(NewFile))
                            .icon(IconName::FilePlus),
                    )
                    .item(
                        row(tr!(locale, "New Folder…").into(), Box::new(NewFolder))
                            .icon(IconName::FolderPlus),
                    )
                    .separator()
                    .item(row(tr!(locale, "Cut").into(), Box::new(CutFiles)).disabled(is_root))
                    .item(row(tr!(locale, "Copy").into(), Box::new(CopyFiles)).disabled(is_root))
                    .item(
                        row(tr!(locale, "Paste").into(), Box::new(PasteFiles)).disabled(!can_paste),
                    )
                    .separator()
                    .item(
                        row(tr!(locale, "Rename…").into(), Box::new(Rename))
                            .disabled(is_root || several),
                    )
                    .item(
                        row(
                            glint_l10n::platform_word(locale, platform.move_to_trash_label())
                                .into(),
                            Box::new(MoveToTrash),
                        )
                        .icon(IconName::Trash)
                        .disabled(is_root),
                    )
                    .separator()
                    .item(row(
                        glint_l10n::platform_word(locale, platform.reveal_label()).into(),
                        Box::new(RevealInFinder),
                    ))
                    .item(row(tr!(locale, "Copy Path").into(), Box::new(CopyPath)))
                    .item(row(
                        tr!(locale, "Copy Relative Path").into(),
                        Box::new(CopyRelativePath),
                    ))
                    .when_some(history, |menu, tracked| {
                        let label: SharedString = tr!(locale, "Open File History").into();
                        let item = if tracked {
                            let tool = history_tool.clone();
                            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                tool.update(cx, |tool, cx| tool.open_file_history(cx)).ok();
                            })
                        } else {
                            // Dimmed, and why on hover.
                            let why: SharedString = tr!(locale, "Not in git").into();
                            dimmed_row("files-history-not-in-git", label, why)
                        };
                        menu.separator().item(item)
                    })
            });

        let keyboard = crate::dialog::keyboard_while_asking(
            self.confirm.is_some() || self.paste_confirm.is_some(),
            &self.focus_handle,
            window,
            cx,
        );
        let confirm = self.confirm.as_ref().map(|pending| {
            let what = if pending.is_dir { "folder" } else { "file" };
            let trash = platform.trash();
            let count = pending.ids.len();
            let single = pending
                .names
                .first()
                .map(|n| n.trim_end_matches('/').to_string())
                .unwrap_or_default();
            let (title, detail, label) = match (pending.permanent, count) {
                (true, 1) => (
                    format!("Delete '{single}' permanently?"),
                    format!("This {what} will be deleted. This cannot be undone."),
                    "Delete",
                ),
                (false, 1) => (
                    format!("Move '{single}' to the {trash}?"),
                    format!("You can restore this {what} from the {trash}."),
                    platform.move_to_trash_label(),
                ),
                (true, n) => (
                    format!("Delete {n} items permanently?"),
                    format!(
                        "{}. They will be deleted. This cannot be undone.",
                        name_list(&pending.names)
                    ),
                    "Delete",
                ),
                (false, n) => (
                    format!("Move {n} items to the {trash}?"),
                    format!(
                        "{}. You can restore them from the {trash}.",
                        name_list(&pending.names)
                    ),
                    platform.move_to_trash_label(),
                ),
            };
            ConfirmDialog::new(&keyboard, title, label)
                .detail(detail)
                // Like VS Code: only the Trash (recoverable) can stop asking.
                .when(!pending.permanent, |dialog| {
                    dialog.dont_ask_again(
                        self.dont_ask_again,
                        cx.listener(|this, checked: &bool, _, cx| {
                            this.set_dont_ask_again(*checked, cx)
                        }),
                    )
                })
                .on_confirm(cx.listener(|this, _, _, cx| this.confirm_delete(cx)))
                .on_cancel(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                }))
        });
        let replace = self.paste_confirm.as_ref().map(|pending| {
            let locale = glint_ui::locale(cx);
            let clashes: Vec<String> = pending
                .steps
                .iter()
                .filter_map(|step| match step {
                    Step::Clash { to, .. } => to.file_name(),
                    _ => None,
                })
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            let folder = self
                .loaded
                .as_ref()
                .and_then(|l| l.tree.node(pending.dest))
                .map(|n| n.name().to_string())
                .unwrap_or_default();
            let (title, detail) = match clashes.as_slice() {
                [one] => (
                    tr!(locale, "Replace “{name}”?", name = one),
                    tr!(
                        locale,
                        "An item with this name already exists in “{folder}”.",
                        folder = folder
                    ),
                ),
                many => (
                    glint_l10n::trn!(
                        locale,
                        many.len(),
                        "Replace {n} item?",
                        "Replace {n} items?"
                    ),
                    tr!(
                        locale,
                        "Items with these names already exist in “{folder}”: {names}.",
                        folder = folder,
                        names = name_list(many),
                    ),
                ),
            };
            ConfirmDialog::new(&keyboard, title, tr!(locale, "Replace"))
                .detail(detail)
                .cancel_label(tr!(locale, "Skip"))
                .on_confirm(cx.listener(|this, _, _, cx| this.answer_replace(true, cx)))
                .on_cancel(cx.listener(|this, _, _, cx| this.answer_replace(false, cx)))
        });

        root.on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageDown, _, cx| this.move_selection(PAGE, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageUp, _, cx| this.move_selection(-PAGE, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectFirst, _, cx| {
                let first = this.row_node(0);
                this.select(first, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectLast, _, cx| {
                let last = this
                    .row_count()
                    .checked_sub(1)
                    .and_then(|ix| this.row_node(ix));
                this.select(last, cx)
            }))
            .on_action(cx.listener(|this, _: &list::ExpandSelected, _, cx| {
                let Some(id) = this.selected else { return };
                let Some(node) = this.loaded.as_ref().and_then(|l| l.tree.node(id)) else {
                    return;
                };
                if !node.is_dir() {
                    return;
                }
                if node.is_expanded() {
                    let first_child = node.children().and_then(|c| c.first().copied());
                    if first_child.is_some() {
                        this.select(first_child, cx);
                    }
                } else {
                    this.expand(id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::CollapseSelected, _, cx| {
                let Some(id) = this.selected else { return };
                let Some(loaded) = this.loaded.as_ref() else {
                    return;
                };
                let Some(node) = loaded.tree.node(id) else {
                    return;
                };
                if node.is_dir() && node.is_expanded() && id != loaded.tree.root_id() {
                    this.collapse(id, cx);
                } else if let Some(parent) = node.parent() {
                    this.select(Some(parent), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                if let Some(id) = this.selected {
                    this.activate(id, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, _, cx| {
                if let Some(id) = this.selected {
                    this.activate(id, true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::Cancel, window, cx| {
                if this.confirm.take().is_some() {
                    cx.notify();
                } else if this.paste_confirm.is_some() {
                    this.answer_replace(false, cx);
                } else if this.edit.is_some() {
                    this.cancel_edit(window, cx);
                } else if this.cancel_cut(cx) {
                    cx.notify();
                } else if this.multi.take().is_some() {
                    // Esc keeps only the focused entry (`list.clear`).
                    this.anchor = this.selected;
                    cx.notify();
                } else if !this.type_select.buffer.is_empty() || this.error.is_some() {
                    this.type_select.buffer.clear();
                    this.error = None;
                    cx.notify();
                } else {
                    // Nothing to cancel: Esc goes on to the shell (back to the editor).
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &NewFile, window, cx| {
                if let Some(parent) = this.selected_dir() {
                    this.start_edit(EditKind::NewFile { parent }, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewFolder, window, cx| {
                if let Some(parent) = this.selected_dir() {
                    this.start_edit(EditKind::NewFolder { parent }, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Rename, window, cx| {
                let root = this.loaded.as_ref().map(|l| l.tree.root_id());
                if let Some(id) = this.selected.filter(|id| Some(*id) != root) {
                    this.start_edit(EditKind::Rename(id), window, cx);
                }
            }))
            // The question takes the keyboard (↵ / esc), also when it came from the
            // context menu.
            .on_action(cx.listener(|this, _: &MoveToTrash, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.delete_selected(false, cx)
            }))
            .on_action(cx.listener(|this, _: &DeletePermanently, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.delete_selected(true, cx)
            }))
            .on_action(cx.listener(|this, _: &RevealInFinder, _, cx| this.reveal_in_finder(cx)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| this.copy_path(false, cx)))
            .on_action(cx.listener(|this, _: &CopyRelativePath, _, cx| this.copy_path(true, cx)))
            .on_action(cx.listener(|this, _: &CollapseAll, _, cx| this.collapse_all(cx)))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.refresh(cx)))
            .on_action(
                cx.listener(|this, _: &ExpandSelectionDown, _, cx| this.extend_selection(1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ExpandSelectionUp, _, cx| this.extend_selection(-1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &CutFiles, _, cx| this.cut_selected(cx)))
            .on_action(cx.listener(|this, _: &CopyFiles, _, cx| this.copy_selected(cx)))
            // "Replace?" takes the keyboard (↵ / esc), also when the menu pasted.
            .on_action(cx.listener(|this, _: &PasteFiles, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.paste(cx)
            }))
            .on_action(cx.listener(|this, _: &CancelCut, _, cx| {
                if this.cancel_cut(cx) {
                    cx.notify();
                }
            }))
            // ↵ / esc answer the confirmation card while it shows.
            .when(self.confirm.is_some(), |this| {
                this.capture_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                    this.confirm_delete(cx);
                    cx.stop_propagation();
                }))
            })
            .when(self.paste_confirm.is_some(), |this| {
                this.capture_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                    this.answer_replace(true, cx);
                    cx.stop_propagation();
                }))
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    ErrorBanner::new(error).on_dismiss(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })),
                )
            })
            .child(list)
            .children(empty_state)
            .children(confirm)
            .children(replace)
            .into_any_element()
    }
}
