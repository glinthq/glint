//! The Git tool: branch header with one contextual sync button, commit message
//! and Commit button (+ amend), Staged / Unstaged sections with checkboxes on the
//! left and hover actions, Stashes and History: the commit graph, as VS Code's
//! source control graph (the lines of history beside each commit, the branches
//! and tags on it, a card under the pointer; its header picks which branches to
//! show, goes to the checked-out commit, fetches, pulls, pushes and refreshes).
//!
//! Every git call runs on the background executor through
//! `glint_project::git::Repository` (and the helpers in [`ops`]). Operations run
//! one at a time: what is requested while one runs (rapid checkbox clicks, a
//! commit right after staging) waits in a queue and runs in order; the status
//! reloads once the queue is empty.
//!
//! ```ignore
//! use glint_git_ui::git::{GitEvent, GitTool};
//! let git = cx.new(|cx| GitTool::new(window, cx));
//! git.update(cx, |git, cx| git.set_repository(project.repository().cloned(), cx));
//! cx.subscribe(&git, |_, _, event: &GitEvent, cx| match event {
//!     GitEvent::OpenDiff { path, staged } => { /* open a diff tab */ }
//!     GitEvent::RepositoryChanged => { /* refresh file decorations and gutters */ }
//!     _ => {}
//! }).detach();
//! ```
//!
//! Keys (context [`KEY_CONTEXT`]): ↑ ↓ move between rows, space stages or
//! unstages the selected file, ↵ opens its diff, ⌘↵ in the message commits.

mod card;
pub mod commit;
mod file_history;
pub mod graph;
mod history;
pub mod menu;
pub mod ops;
pub mod write_message;

use glint_theme::Platform;
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use glint_kit::button::Button;
use glint_kit::checkbox::Checkbox;
use glint_kit::textarea::Textarea;
use glint_project::ProjectEvent;
use glint_project::git::{
    CommitInfo, CommitOptions, CommitRef, FileState, GitError, Head, LogReader, LogScope, RefKind,
    Repository, StatusEntry,
};
use glint_ui::Says as _;
use glint_ui::{GitStatus, IconName, icon};
use gpui_kit::base::input::{InputEvent, TextareaState};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Pixels, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Task, TestSupportExt as _, UniformListScrollHandle, Window, canvas, div,
    prelude::FluentBuilder as _, px, uniform_list,
};

pub use card::{CommitCardFrame, lines_shown};
pub use file_history::{FileHistoryRow, TimelineDate, TimelineOptions};
pub use history::{CommitStats, ago, long_date, stats_parts};
pub use ops::{GitSnapshot, StashEntry, SyncAction};

use graph::{GraphRow, LaneColor, Layout};
use history::{CommitCard, GraphColors, StatsCache};

use glint_kit::context_menu::ContextMenuExt as _;
use glint_l10n::tr;
use glint_tools::common::{format_since_unix, parent_dir};
use glint_tools::dialog::ConfirmDialog;
use glint_tools::list::{self, PAGE};
use glint_tools::ui::{
    EmptyActions, ErrorBanner, SectionHeader, row_action, tool_root, wide_button,
};

/// Key context of the Git tool.
pub const KEY_CONTEXT: &str = "Git";
/// GPUI key-context predicate the default bindings use (not inside a text field).
pub const BINDING_CONTEXT: &str = "Git && !Input";
const ROW: gpui_kit::Pixels = px(28.);
/// A Git panel narrower than this drops words before names: Push keeps its arrow and count without
/// "Push", History's branch filter its icon without "Auto".
const NARROW: Pixels = px(280.);

/// Whether a panel `width` wide is narrow (a width not known yet is not).
fn narrow_width(width: Pixels) -> bool {
    width > px(0.) && width < NARROW
}

/// The least room a History row's `subject` keeps in text `size`: all of a
/// short one, six characters and "…" of a longer one.
fn subject_min(subject: &str, size: Pixels) -> f32 {
    let chars = subject.chars().count().min(7) as f32;
    chars * 0.6 * f32::from(size)
}

/// History commits loaded at first and per step when the list is scrolled to its end
/// (VS Code's source control graph pages by 50).
pub const LOG_PAGE: usize = 100;
/// How long History keeps the `git log` it reads from waiting for the next page. The next page
/// after that starts one again, past the commits shown.
pub const LOG_READER_IDLE: Duration = Duration::from_secs(30);
/// Rows from the end of the list at which the next page starts loading.
const LOG_PREFETCH_ROWS: usize = 10;
const REFRESH_DEBOUNCE: Duration = Duration::from_millis(150);
/// How long the pointer rests on a commit before its card shows (VS Code's
/// hover delay).
pub const CARD_OPEN: Duration = Duration::from_millis(500);
/// How long a card stays after the pointer left the commit and the card: time
/// to move onto it.
pub const CARD_CLOSE: Duration = Duration::from_millis(250);
/// How long a card that opened at once (the pointer moved on from an open card) waits before it
/// reads what its commit changed: a pointer sweeping the rows with a card open reads nothing for
/// the rows it passes.
pub const CARD_SWITCH_READ: Duration = Duration::from_millis(150);
/// Room between the panel's rows and a card beside them.
const CARD_GAP: f32 = 14.;

gpui_kit::actions!(
    glint_git,
    [
        /// Commit the staged changes (`git.commit`).
        Commit,
        /// Stage the selected file (`git.stage`).
        StageSelected,
        /// Unstage the selected file (`git.unstage`).
        UnstageSelected,
        /// Stage every change (`git.stageAll`).
        StageAll,
        /// Unstage everything (`git.unstageAll`).
        UnstageAll,
        /// Discard the selected file's unstaged changes, after confirmation (`git.clean`).
        DiscardSelected,
        /// Push, pull, sync or publish: the header's contextual action (`git.sync`).
        SyncBranch,
        /// `git push` (`git.push`).
        Push,
        /// `git pull` (`git.pull`).
        Pull,
        /// `git fetch` (`git.fetch`).
        Fetch,
        /// Pick which branches History shows
        /// (`workbench.scm.action.graph.pickHistoryItemRefs`).
        PickHistoryRefs,
        /// Go to the checked-out commit in History
        /// (`workbench.scm.action.graph.revealCurrentHistoryItem`).
        RevealCurrentCommit,
        /// Stash all changes (`git.stash`).
        Stash,
        /// Pop the newest stash (`git.stashPop`).
        StashPop,
        /// Reload the repository state (`git.refresh`).
        RefreshGit,
        /// Stage everything, then commit with the message (`git.commitAll`).
        CommitAll,
        /// Undo the last commit, keeping its changes staged (`git.undoCommit`).
        UndoCommit,
        /// Discard every unstaged change, after confirmation (`git.cleanAll`).
        DiscardAll,
        /// Apply the newest stash and keep it (`git.stashApplyLatest`).
        StashApplyLatest,
        /// Toggle "amend last commit".
        ToggleAmend,
        /// Have the agent write the message from the diff, or stop it while it writes
        /// (`glint.git.generateCommitMessage`).
        WriteCommitMessage,
    ]
);

/// VS Code command ids handled by the Git tool (plus the shared `list.*` ids).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let mut out: Vec<(&'static str, Box<dyn Action>)> = vec![
        ("git.commit", Box::new(Commit)),
        (
            "glint.git.generateCommitMessage",
            Box::new(WriteCommitMessage),
        ),
        ("git.stage", Box::new(StageSelected)),
        ("git.unstage", Box::new(UnstageSelected)),
        ("git.stageAll", Box::new(StageAll)),
        ("git.unstageAll", Box::new(UnstageAll)),
        ("git.clean", Box::new(DiscardSelected)),
        ("git.sync", Box::new(SyncBranch)),
        ("git.push", Box::new(Push)),
        ("git.pull", Box::new(Pull)),
        ("git.fetch", Box::new(Fetch)),
        (
            "workbench.scm.action.graph.pickHistoryItemRefs",
            Box::new(PickHistoryRefs),
        ),
        (
            "workbench.scm.action.graph.revealCurrentHistoryItem",
            Box::new(RevealCurrentCommit),
        ),
        ("git.stash", Box::new(Stash)),
        ("git.stashPop", Box::new(StashPop)),
        ("git.refresh", Box::new(RefreshGit)),
        ("git.commitAmendToggle", Box::new(ToggleAmend)),
        ("git.commitAll", Box::new(CommitAll)),
        ("git.undoCommit", Box::new(UndoCommit)),
        ("git.cleanAll", Box::new(DiscardAll)),
        ("git.stashApplyLatest", Box::new(StashApplyLatest)),
    ];
    out.extend(list::command_actions());
    out
}

/// Default key bindings, on `platform`, of the Git tool.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let ctx = Some(BINDING_CONTEXT);
    let mut out = list::key_bindings(BINDING_CONTEXT, platform);
    out.extend([
        KeyBinding::new(
            platform.pick("cmd-enter", "ctrl-enter"),
            Commit,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(
            platform.pick("alt-cmd-g", "ctrl-alt-g"),
            WriteCommitMessage,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new(
            platform.pick("cmd-backspace", "delete"),
            DiscardSelected,
            ctx,
        ),
        KeyBinding::new(platform.pick("cmd-r", "ctrl-r"), RefreshGit, ctx),
    ]);
    out
}

/// Events emitted by [`GitTool`]. Paths are absolute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitEvent {
    /// Show the diff of a file: index vs work tree (`staged == false`) or HEAD vs
    /// index (`staged == true`).
    OpenDiff {
        /// The file.
        path: PathBuf,
        /// Which side.
        staged: bool,
        /// A click: the diff takes the replaceable preview tab, as in VS Code and
        /// Cursor. A double click or ↵ opens it as a kept tab.
        preview: bool,
    },
    /// Open the file itself.
    OpenFile {
        /// The file.
        path: PathBuf,
    },
    /// A history row was activated: show the commit's details.
    ShowCommit {
        /// Full commit id.
        oid: String,
        /// A click: the details take the replaceable preview tab. A double click or
        /// ↵ keeps the tab.
        preview: bool,
    },
    /// A row of a file's history: what the commit did to the file, as a diff of its text before and
    /// after the commit.
    OpenCommitFileDiff {
        /// Full commit id.
        oid: String,
        /// Abbreviated id, for the tab's title.
        short_oid: String,
        /// The file's path in the commit, relative to the work tree, with `/`.
        path: String,
        /// Its path in the commit's first parent (another one on the commit that
        /// renamed it).
        previous_path: String,
        /// A click: the replaceable preview tab.
        preview: bool,
    },
    /// "Open File at This Commit": the file as the commit left it, read-only.
    OpenFileAtCommit {
        /// Full commit id.
        oid: String,
        /// Abbreviated id, for the tab's title.
        short_oid: String,
        /// The file's path in the commit, relative to the work tree, with `/`.
        path: String,
    },
    /// A commit was created (or amended).
    Committed {
        /// The new commit id.
        oid: String,
    },
    /// The tool changed the repository (stage, commit, discard, stash, pull…):
    /// refresh file decorations and gutters.
    RepositoryChanged,
    /// The "Initialize Repository" button of the no-repository state.
    InitRepository,
    /// History's branch button: let the person pick which branches it shows (the
    /// host shows the picker and answers with [`GitTool::set_history_scope`]).
    PickHistoryScope,
    /// An operation failed (also shown in the tool).
    Error {
        /// What went wrong.
        message: String,
    },
    /// A row of the "…" menu: run this command as its key would (the host owns
    /// some of them: Checkout to…, Create Branch…).
    RunCommand(&'static str),
    /// The agent (or the person's command) could not write the commit message: a toast with the
    /// reason, and Sign In when that is it. The field keeps what it held.
    MessageFailed {
        /// Who was asked.
        author: write_message::Author,
        /// Its reason ("not signed in", "took too long").
        reason: String,
        /// Signing in helps.
        sign_in: bool,
    },
}

/// The two change sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// HEAD vs index.
    Staged,
    /// Index vs work tree (and untracked files).
    Unstaged,
    /// Stash entries.
    Stashes,
    /// Recent commits.
    History,
}

/// One row of the flattened list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Header(Section),
    /// Index into `snapshot.status.entries`.
    Change(Section, usize),
    Clean,
    Stash(usize),
    Commit(usize),
    /// History filtered to a file: its uncommitted changes.
    FileUncommitted,
    /// The `n`th commit of the file's history.
    FileCommit(usize),
    /// More of the file's history is being read.
    FileLoading,
    /// git failed to read the file's history.
    FileError,
    /// No commit has the file yet.
    FileEmpty,
}

impl Row {
    fn selectable(self) -> bool {
        matches!(
            self,
            Row::Change(..)
                | Row::Stash(_)
                | Row::Commit(_)
                | Row::FileUncommitted
                | Row::FileCommit(_)
        )
    }
}

/// What a row shows, whatever its place in the list: the selection finds it again by this.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowKey {
    Change(Section, PathBuf),
    /// The stash's message.
    Stash(String),
    /// The commit's id.
    Commit(String),
    FileUncommitted,
    /// The id of a commit of the file's history.
    FileCommit(String),
}

/// An operation waiting for the running one to finish.
type QueuedOp = Box<dyn FnOnce(&mut GitTool, &mut Context<GitTool>)>;

#[derive(Clone, Debug)]
enum Confirm {
    Discard(Vec<StatusEntry>),
    DropStash(StashEntry),
}

/// The card of the commit under the pointer.
struct CommitHover {
    /// The commit, as an index into the log, and its id.
    at: usize,
    oid: String,
    /// Made when the card opens, not when the pointer comes: a pointer passing over the rows reads
    /// nothing.
    card: Option<Entity<CommitCard>>,
    /// Whether the card shows yet.
    open: bool,
    /// The pointer is on the commit's row, on the card.
    on_row: bool,
    on_card: bool,
    /// What waits: the card's opening, or its closing.
    timer: Option<Task<()>>,
}

/// The Git tool view. See the [module docs](self).
pub struct GitTool {
    focus_handle: FocusHandle,
    repo: Option<Arc<Repository>>,
    snapshot: Option<GitSnapshot>,
    loading: bool,
    message: Entity<TextareaState>,
    /// The agent writing the message from the diff, while it does.
    writer: write_message::Writer,
    amend: bool,
    busy: Option<SharedString>,
    error: Option<SharedString>,
    confirm: Option<Confirm>,
    collapsed: HashSet<Section>,
    rows: Vec<Row>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    generation: u64,
    refresh_task: Option<Task<()>>,
    op_task: Option<Task<()>>,
    /// Commits History asks for (grows by [`LOG_PAGE`] as it is scrolled to the end).
    log_limit: usize,
    /// The limit the shown history was read with.
    log_loaded: usize,
    more_task: Option<Task<()>>,
    /// Which commits History shows.
    scope: LogScope,
    /// The graph of the shown history: a row for each commit of the log.
    graph: Layout,
    /// The `git log` the shown history is read from, where it stopped: the next page continues it.
    log_reader: Option<Arc<std::sync::Mutex<LogReader>>>,
    /// Lets the reader go once History has asked for no page for a while
    /// ([`LOG_READER_IDLE`]): a waiting `git log` holds the repository's pack files
    /// open, which keeps a `git gc` on Windows from removing them.
    log_idle: Option<Task<()>>,
    /// The last page could not be read: History asks for no more until a refresh
    /// reads it anew.
    log_failed: bool,
    /// What the commits whose cards were shown changed.
    stats: StatsCache,
    /// The commit under the pointer, with its card.
    hover: Option<CommitHover>,
    /// Where the tool is in the window and how wide the window is, as last
    /// painted: a card goes to the side with room for it.
    place: Rc<Cell<(Bounds<Pixels>, Pixels)>>,
    /// Operations requested while another one runs (rapid clicks): run in order.
    queue: VecDeque<QueuedOp>,
    /// The file History is filtered to.
    file: Option<file_history::FileFilter>,
    /// How a file's history reads (`git.timeline.*`).
    timeline: TimelineOptions,
    /// The file-history commit last right-clicked: its menu's commit.
    menu_commit: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GitEvent> for GitTool {}

impl Focusable for GitTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl GitTool {
    /// A Git tool without a repository (shows the "No repository" state).
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = format!(
            "Commit message, {} to commit",
            glint_ui::key_text("secondary-enter", cx)
        );
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .auto_grow(3, 8)
        });
        let subscription = cx.subscribe_in(
            &message,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                // The person's text wins over the message being written.
                InputEvent::Change if this.writer.stop() => cx.notify(),
                // ⌘↵ is `git.commit`, which the field passes on, so the field's own ⌘↵ is
                // left alone: a second commit would follow the first and fail.
                _ => {}
            },
        );
        let mut collapsed = HashSet::new();
        collapsed.insert(Section::Stashes);
        Self {
            focus_handle: cx.focus_handle(),
            repo: None,
            snapshot: None,
            loading: false,
            message,
            writer: write_message::Writer::default(),
            amend: false,
            busy: None,
            error: None,
            confirm: None,
            collapsed,
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            generation: 0,
            refresh_task: None,
            op_task: None,
            log_limit: LOG_PAGE,
            log_loaded: 0,
            more_task: None,
            scope: LogScope::default(),
            graph: Layout::default(),
            log_reader: None,
            log_idle: None,
            log_failed: false,
            stats: StatsCache::default(),
            hover: None,
            place: Rc::default(),
            queue: VecDeque::new(),
            file: None,
            timeline: TimelineOptions::default(),
            menu_commit: None,
            _subscriptions: vec![subscription],
        }
    }

    /// Shows `repo` (or the "No repository" state) and loads it in the background.
    pub fn set_repository(&mut self, repo: Option<Arc<Repository>>, cx: &mut Context<Self>) {
        self.generation += 1;
        self.repo = repo;
        self.snapshot = None;
        self.log_limit = LOG_PAGE;
        self.log_loaded = 0;
        self.more_task = None;
        self.scope = LogScope::default();
        self.graph = Layout::default();
        self.log_reader = None;
        self.log_idle = None;
        self.log_failed = false;
        self.stats.borrow_mut().clear();
        self.hover = None;
        self.selected = None;
        self.confirm = None;
        self.error = None;
        self.busy = None;
        self.op_task = None;
        self.queue.clear();
        self.file = None;
        self.writer.stop();
        self.rebuild_rows();
        self.refresh(cx);
        cx.notify();
    }

    /// The repository, if any.
    pub fn repository(&self) -> Option<&Arc<Repository>> {
        self.repo.as_ref()
    }

    /// The last loaded state.
    pub fn snapshot(&self) -> Option<&GitSnapshot> {
        self.snapshot.as_ref()
    }

    /// Whether a load or an operation is running.
    pub fn is_busy(&self) -> bool {
        self.loading || self.busy.is_some() || !self.queue.is_empty()
    }

    /// The error shown at the top of the tool, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether "amend last commit" is on.
    pub fn amend(&self) -> bool {
        self.amend
    }

    /// Sets "amend last commit".
    pub fn set_amend(&mut self, amend: bool, cx: &mut Context<Self>) {
        self.amend = amend;
        cx.notify();
    }

    /// The commit message.
    pub fn message(&self, cx: &App) -> String {
        self.message.read(cx).value().to_string()
    }

    /// The commit message field (its caret, its undo history).
    pub fn message_field(&self) -> &Entity<TextareaState> {
        &self.message
    }

    /// Replaces the commit message.
    pub fn set_message(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.message
            .update(cx, |state, cx| state.set_value(text, window, cx));
    }

    /// Focuses the commit message (the "commit tool" shortcut).
    pub fn focus_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.message.update(cx, |state, cx| state.focus(window, cx));
    }

    /// What the message field's sparkle offers.
    pub fn message_offer(&self, cx: &App) -> write_message::Offer {
        let Some(repo) = &self.repo else {
            return write_message::Offer::Dimmed(write_message::Why::NoChanges);
        };
        let trusted = !repo.options().untrusted;
        write_message::offer(repo.work_dir(), self.change_count() > 0, trusted, cx)
    }

    /// Whether the agent is writing the message.
    pub fn is_writing_message(&self) -> bool {
        self.writer.is_writing()
    }

    /// The sparkle: has the agent write the message for what is staged (or for every
    /// change, with nothing staged); while it writes, stops it and leaves the field as it
    /// was (`glint.git.generateCommitMessage`).
    pub fn write_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writer.stop() {
            cx.notify();
            return;
        }
        let write_message::Offer::Ready(author) = self.message_offer(cx) else {
            return;
        };
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let folder = repo.work_dir().to_path_buf();
        self.writer.start(
            author,
            folder,
            move || Ok(repo),
            write_message::Scope::StagedFirst,
            |this: &mut Self| &mut this.writer,
            |this, author, outcome, window, cx| match outcome {
                Ok(text) => {
                    write_message::fill_field!(this.message, text, false, window, cx);
                }
                Err(failure) => cx.emit(GitEvent::MessageFailed {
                    author,
                    reason: failure.reason,
                    sign_in: failure.sign_in,
                }),
            },
            window,
            cx,
        );
    }

    /// Stops the agent writing the message, if it is (Esc in the field). Whether it was.
    pub fn stop_writing_message(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped = self.writer.stop();
        if stopped {
            cx.notify();
        }
        stopped
    }

    /// Reloads the repository state on a background thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            self.loading = false;
            return;
        };
        let generation = self.generation;
        self.loading = true;
        let limit = self.log_limit;
        let scope = self.scope.clone();
        // While nothing moved the tool keeps the history it has (and where its read
        // stopped), so none is passed along: a hit comes back with no commits.
        // After a page failed the history is read anew.
        let cached = self
            .snapshot
            .as_ref()
            .filter(|_| !self.log_failed)
            .and_then(|s| {
                Some(ops::CachedLog {
                    head: s.head.oid()?.to_owned(),
                    refs_stamp: s.refs_stamp,
                    scope: s.scope.clone(),
                    limit: self.log_loaded,
                    commits: Vec::new(),
                })
            });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_spawn(async move {
                    ops::load_snapshot_reading(&repo, &scope, limit, cached)
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match snapshot {
                    Ok((snapshot, reader)) => {
                        this.log_loaded = limit;
                        // A branch that is gone falls back to Auto.
                        this.scope = snapshot.scope.clone();
                        this.set_snapshot(snapshot, reader, cx)
                    }
                    Err(err) => this.report(err.to_string(), cx),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Watcher events: refreshes (debounced) when files or git state changed.
    pub fn apply_events(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        if self.repo.is_none() || events.is_empty() {
            return;
        }
        let generation = self.generation;
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DEBOUNCE).await;
            this.update(cx, |this, cx| {
                if this.generation == generation && this.busy.is_none() {
                    this.refresh(cx);
                }
            })
            .ok();
        }));
    }

    /// Shows a new snapshot. `reader` is where its history was read anew; `None`:
    /// nothing moved, and the history already shown stays, with its graph.
    fn set_snapshot(
        &mut self,
        mut snapshot: GitSnapshot,
        reader: Option<LogReader>,
        cx: &mut Context<Self>,
    ) {
        let selected_key = self.selected.and_then(|ix| self.row_key(ix));
        // A commit, a checkout or a pull moved HEAD or a branch: a file's history is read again, so
        // it never lists what is no longer there.
        let moved = self.snapshot.as_ref().is_some_and(|old| {
            old.head.oid() != snapshot.head.oid() || old.refs_stamp != snapshot.refs_stamp
        });
        let kept = match (reader, self.snapshot.as_mut()) {
            (None, Some(old)) => {
                snapshot.log = std::mem::take(&mut old.log);
                true
            }
            (reader, _) => {
                self.log_reader = reader.map(|reader| Arc::new(std::sync::Mutex::new(reader)));
                self.log_failed = false;
                self.let_reader_go_soon(cx);
                // A page on its way belongs to the history read before.
                self.more_task = None;
                false
            }
        };
        self.snapshot = Some(snapshot);
        if moved && self.file.is_some() {
            self.read_file_history(cx);
        }
        if !kept {
            self.rebuild_graph();
        }
        self.rebuild_rows();
        self.selected = selected_key.and_then(|key| self.follow_row(&key));
        self.keep_card();
        cx.notify();
    }

    /// Drops the card when its commit is no longer where it was in the log.
    fn keep_card(&mut self) {
        let stays = match (&self.hover, &self.snapshot) {
            (Some(hover), Some(snapshot)) => snapshot
                .log
                .get(hover.at)
                .is_some_and(|commit| commit.oid == hover.oid),
            _ => false,
        };
        if !stays {
            self.hover = None;
        }
    }

    /// The pointer came onto the row of the `at`th commit of History, or left
    /// it. Its card shows once the pointer has rested there ([`CARD_OPEN`]) —
    /// at once while another commit's card is open — and goes a moment after
    /// the pointer left both the row and the card ([`CARD_CLOSE`]).
    pub fn hover_commit(&mut self, at: usize, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if let Some(hover) = self.hover.as_mut().filter(|hover| hover.at == at) {
                hover.on_row = false;
                self.close_card_soon(cx);
            }
            return;
        }
        if let Some(hover) = self.hover.as_mut().filter(|hover| hover.at == at) {
            hover.on_row = true;
            if hover.open {
                // Back before it closed.
                hover.timer = None;
            }
            return;
        }
        let Some(oid) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.log.get(at))
            .map(|commit| commit.oid.clone())
        else {
            return;
        };
        // While a card is open the next row's opens at once; otherwise once the
        // pointer has rested. Only then is the card made and the commit read.
        let open = self.hover.as_ref().is_some_and(|hover| hover.open);
        let card = open
            .then(|| self.make_card(at, CARD_SWITCH_READ, cx))
            .flatten();
        let timer = (!open).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CARD_OPEN).await;
                this.update(cx, |this, cx| {
                    if this.hover.as_ref().is_some_and(|hover| hover.at == at) {
                        let card = this.make_card(at, Duration::ZERO, cx);
                        if let Some(hover) = this.hover.as_mut() {
                            hover.card = card;
                            hover.open = hover.card.is_some();
                            hover.timer = None;
                        }
                        cx.notify();
                    }
                })
                .ok();
            })
        });
        self.hover = Some(CommitHover {
            at,
            oid,
            card,
            open,
            on_row: true,
            on_card: false,
            timer,
        });
        cx.notify();
    }

    /// The card of the `at`th commit of History. What the commit changed is read
    /// `after` a moment (none: at once) unless it was read before; a card dropped
    /// sooner reads nothing.
    fn make_card(
        &self,
        at: usize,
        after: Duration,
        cx: &mut Context<Self>,
    ) -> Option<Entity<CommitCard>> {
        let repo = self.repo.clone()?;
        let snapshot = self.snapshot.as_ref()?;
        let commit = snapshot.log.get(at)?;
        let colors = GraphColors::new(glint_theme::theme(cx));
        let refs = self.commit_refs(commit, self.graph.rows().get(at), snapshot, &colors);
        let (commit, stats) = (commit.clone(), self.stats.clone());
        Some(cx.new(|cx| CommitCard::new(repo, commit, refs, stats, after, cx)))
    }

    /// The pointer came onto the open card, or left it.
    pub fn hover_card(&mut self, hovered: bool, cx: &mut Context<Self>) {
        let Some(hover) = &mut self.hover else {
            return;
        };
        hover.on_card = hovered;
        if hovered {
            hover.timer = None;
        } else {
            self.close_card_soon(cx);
        }
    }

    /// Closes the card unless the pointer is back on its row or on it in a
    /// moment; a card that has not shown yet is forgotten at once.
    fn close_card_soon(&mut self, cx: &mut Context<Self>) {
        let Some(hover) = &mut self.hover else {
            return;
        };
        if !hover.open {
            self.hover = None;
            return;
        }
        hover.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CARD_CLOSE).await;
            this.update(cx, |this, cx| {
                if this
                    .hover
                    .as_ref()
                    .is_some_and(|hover| !hover.on_row && !hover.on_card)
                {
                    this.hover = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Takes the card away (a click, a scroll).
    fn hide_card(&mut self, cx: &mut Context<Self>) {
        if self.hover.take().is_some() {
            cx.notify();
        }
    }

    /// The id of the commit whose card shows (tests).
    pub fn commit_card(&self) -> Option<&str> {
        self.hover
            .as_ref()
            .filter(|hover| hover.open)
            .map(|hover| hover.oid.as_str())
    }

    /// A commit's branches and tags with the color of the ones of note, those
    /// first, then the others as git lists them. A branch that is not one of
    /// them takes the color of the commit's line when History was asked for
    /// that very branch.
    fn commit_refs(
        &self,
        commit: &CommitInfo,
        lanes: Option<&GraphRow>,
        snapshot: &GitSnapshot,
        colors: &GraphColors,
    ) -> Vec<(CommitRef, Option<gpui_kit::Hsla>)> {
        let line = lanes.map(|lanes| colors.of(lanes.color));
        let mut refs: Vec<(CommitRef, Option<gpui_kit::Hsla>)> = commit
            .refs
            .iter()
            .map(|r| {
                let color = match ref_mark(snapshot, r) {
                    Some(mark) => Some(colors.of(mark)),
                    None if self.scope == LogScope::Ref(r.full_name()) => line,
                    None => None,
                };
                (r.clone(), color)
            })
            .collect();
        refs.sort_by_key(|(_, color)| color.is_none());
        refs
    }

    /// Lays the graph out for the shown history from its start.
    fn rebuild_graph(&mut self) {
        self.graph = match &self.snapshot {
            Some(snapshot) => {
                let mut graph = Layout::new(snapshot.head.oid(), snapshot.lane_marks.clone());
                graph.extend(&snapshot.log);
                graph
            }
            None => Layout::default(),
        };
    }

    /// Which commits History shows.
    pub fn history_scope(&self) -> &LogScope {
        &self.scope
    }

    /// Shows the commits of `scope` in History, from the newest.
    pub fn set_history_scope(&mut self, scope: LogScope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.log_limit = LOG_PAGE;
        self.more_task = None;
        self.refresh(cx);
        cx.notify();
    }

    /// The graph: a row for each commit of History (tests, debugging).
    pub fn graph(&self) -> &[GraphRow] {
        self.graph.rows()
    }

    /// Selects the checked-out commit in History and brings it into view
    /// (nothing while History does not show it).
    pub fn reveal_head(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(at) = snapshot
            .head
            .oid()
            .and_then(|head| snapshot.log.iter().position(|commit| commit.oid == head))
        else {
            return;
        };
        if self.collapsed.remove(&Section::History) {
            self.rebuild_rows();
        }
        if let Some(ix) = self.rows.iter().position(|row| *row == Row::Commit(at)) {
            self.selected = Some(ix);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
            cx.notify();
        }
    }

    /// The selected History commit's id (tests).
    pub fn selected_commit(&self) -> Option<&str> {
        let snapshot = self.snapshot.as_ref()?;
        match *self.rows.get(self.selected?)? {
            Row::Commit(i) => snapshot.log.get(i).map(|commit| commit.oid.as_str()),
            _ => None,
        }
    }

    /// `git fetch`: what the remote has now.
    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        self.run_op("Fetching…", ops::fetch, |_, _, _, _| {}, cx);
    }

    /// `git pull`.
    pub fn pull(&mut self, cx: &mut Context<Self>) {
        self.run_op("Pulling…", ops::pull, |_, _, _, _| {}, cx);
    }

    /// `git push`; a branch with no upstream yet is published.
    pub fn push(&mut self, cx: &mut Context<Self>) {
        let publish =
            self.snapshot.as_ref().and_then(GitSnapshot::sync_action) == Some(SyncAction::Publish);
        if publish {
            self.run_op("Publishing…", ops::publish, |_, _, _, _| {}, cx);
        } else {
            self.run_op("Pushing…", ops::push, |_, _, _, _| {}, cx);
        }
    }

    /// Changes as VS Code's Source Control badge counts them: each staged and each
    /// unstaged (or untracked, or conflicted) entry; a file changed in both counts twice.
    pub fn change_count(&self) -> usize {
        self.snapshot
            .as_ref()
            .map_or(0, |s| s.staged().count() + s.unstaged().count())
    }

    /// Commits shown in History.
    pub fn history_len(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |s| s.log.len())
    }

    /// Whether History shows the whole history (the last read returned fewer commits
    /// than it asked for).
    pub fn history_complete(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| s.log.len() < self.log_loaded)
    }

    /// Loads the next [`LOG_PAGE`] commits of History (the list reached its end): the `git log` it
    /// was read from goes on where it stopped, and the graph is extended by the new commits alone.
    /// A reader let go while History sat idle is started again past the commits shown.
    pub fn load_more_history(&mut self, cx: &mut Context<Self>) {
        if self.more_task.is_some() || self.loading || self.log_failed || self.history_complete() {
            return;
        }
        let (Some(repo), Some(snapshot)) = (self.repo.clone(), self.snapshot.as_ref()) else {
            return;
        };
        let generation = self.generation;
        let shown = snapshot.log.len();
        let scope = snapshot.scope.clone();
        let asked = self.log_reader.clone();
        let reader = asked.clone();
        self.more_task = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let reader = match reader {
                        Some(reader) => reader,
                        None => {
                            Arc::new(std::sync::Mutex::new(repo.log_graph_reader(&scope, shown)?))
                        }
                    };
                    let page = {
                        // A read that panicked left the reader as it was: go on with it.
                        let mut reading =
                            reader.lock().unwrap_or_else(|poison| poison.into_inner());
                        reading.read(LOG_PAGE)?
                    };
                    Ok::<_, GitError>((reader, page))
                })
                .await;
            this.update(cx, |this, cx| {
                this.more_task = None;
                // A refresh read the history anew in the meantime: the page is of the
                // one before.
                let same_reader = match (&this.log_reader, &asked) {
                    (Some(now), Some(asked)) => Arc::ptr_eq(now, asked),
                    (None, None) => true,
                    _ => false,
                };
                let same_log = this
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.log.len() == shown);
                if this.generation != generation || !same_reader || !same_log {
                    return;
                }
                let (reader, page) = match read {
                    Ok(read) => read,
                    Err(err) => {
                        // Said, not hidden: History stops here until a refresh reads it
                        // anew.
                        this.log_reader = None;
                        this.log_failed = true;
                        this.report(format!("History could not be read further: {err}"), cx);
                        return;
                    }
                };
                this.log_reader = Some(reader);
                this.let_reader_go_soon(cx);
                if let Some(snapshot) = this.snapshot.as_mut() {
                    this.graph.extend(&page);
                    snapshot.log.extend(page);
                    this.log_loaded += LOG_PAGE;
                    this.log_limit = this.log_loaded;
                    let selected_key = this.selected.and_then(|ix| this.row_key(ix));
                    this.rebuild_rows();
                    this.selected = selected_key.and_then(|key| this.find_row(&key));
                    this.keep_card();
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Lets the `git log` History reads from go after [`LOG_READER_IDLE`] with no
    /// page asked for; the next page starts one again.
    fn let_reader_go_soon(&mut self, cx: &mut Context<Self>) {
        self.log_idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOG_READER_IDLE).await;
            this.update(cx, |this, _| {
                if this.more_task.is_none() {
                    this.log_reader = None;
                }
            })
            .ok();
        }));
    }

    // ----- rows -----

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let staged: Vec<usize> = (0..snapshot.status.entries.len())
            .filter(|&i| snapshot.status.entries[i].is_staged())
            .collect();
        let unstaged: Vec<usize> = (0..snapshot.status.entries.len())
            .filter(|&i| snapshot.status.entries[i].has_unstaged())
            .collect();
        if staged.is_empty() && unstaged.is_empty() {
            self.rows.push(Row::Clean);
        }
        for (section, entries) in [(Section::Staged, &staged), (Section::Unstaged, &unstaged)] {
            if entries.is_empty() {
                continue;
            }
            self.rows.push(Row::Header(section));
            if !self.collapsed.contains(&section) {
                self.rows
                    .extend(entries.iter().map(|&i| Row::Change(section, i)));
            }
        }
        if !snapshot.stashes.is_empty() {
            self.rows.push(Row::Header(Section::Stashes));
            if !self.collapsed.contains(&Section::Stashes) {
                self.rows
                    .extend((0..snapshot.stashes.len()).map(Row::Stash));
            }
        }
        if self.file.is_some() {
            // Filtered to a file, History is there even before its commits are read.
            let collapsed = self.collapsed.contains(&Section::History);
            let rows = if collapsed {
                Vec::new()
            } else {
                self.file_rows()
            };
            self.rows.push(Row::Header(Section::History));
            self.rows.extend(rows);
        } else if !snapshot.log.is_empty() {
            self.rows.push(Row::Header(Section::History));
            if !self.collapsed.contains(&Section::History) {
                self.rows.extend((0..snapshot.log.len()).map(Row::Commit));
            }
        }
    }

    /// What the row at `ix` is, across a reload.
    fn row_key(&self, ix: usize) -> Option<RowKey> {
        let snapshot = self.snapshot.as_ref()?;
        Some(match *self.rows.get(ix)? {
            Row::Change(section, i) => {
                RowKey::Change(section, snapshot.status.entries.get(i)?.path.clone())
            }
            Row::Stash(i) => RowKey::Stash(snapshot.stashes.get(i)?.message.clone()),
            Row::Commit(i) => RowKey::Commit(snapshot.log.get(i)?.oid.clone()),
            Row::FileCommit(i) => {
                RowKey::FileCommit(self.file.as_ref()?.commits.get(i)?.commit.oid.clone())
            }
            Row::FileUncommitted => RowKey::FileUncommitted,
            _ => return None,
        })
    }

    /// Where the row `key` is now.
    fn find_row(&self, key: &RowKey) -> Option<usize> {
        (0..self.rows.len()).find(|&ix| self.row_key(ix).as_ref() == Some(key))
    }

    /// Where the row `key` is in a snapshot that was just read. A change that was staged or
    /// unstaged is in another section, and the selection follows it there.
    fn follow_row(&self, key: &RowKey) -> Option<usize> {
        self.find_row(key).or_else(|| {
            let RowKey::Change(_, path) = key else {
                return None;
            };
            (0..self.rows.len()).find(
                |&ix| matches!(self.row_key(ix), Some(RowKey::Change(_, other)) if other == *path),
            )
        })
    }

    /// The row index of the newest History commit (its element id is
    /// `("git-commit-row", index)`), while History is shown.
    pub fn history_row(&self) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, Row::Commit(_)))
    }

    /// Paths and sections of the change rows, in display order (tests, debugging).
    pub fn change_rows(&self) -> Vec<(Section, PathBuf)> {
        let Some(snapshot) = &self.snapshot else {
            return Vec::new();
        };
        self.rows
            .iter()
            .filter_map(|row| match *row {
                Row::Change(section, i) => snapshot
                    .status
                    .entries
                    .get(i)
                    .map(|e| (section, e.path.clone())),
                _ => None,
            })
            .collect()
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let selectable: Vec<usize> = (0..self.rows.len())
            .filter(|&ix| self.rows[ix].selectable())
            .collect();
        let current = self
            .selected
            .and_then(|sel| selectable.iter().position(|&ix| ix == sel));
        if let Some(next) = list::step(current, delta, selectable.len()) {
            self.select_row(Some(selectable[next]), cx);
        }
    }

    fn select_row(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix;
        if let Some(ix) = ix {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn selected_change(&self) -> Option<(Section, StatusEntry)> {
        let snapshot = self.snapshot.as_ref()?;
        match *self.rows.get(self.selected?)? {
            Row::Change(section, i) => Some((section, snapshot.status.entries.get(i)?.clone())),
            _ => None,
        }
    }

    fn abs_path(&self, rel: &Path) -> Option<PathBuf> {
        self.repo.as_ref().map(|r| r.work_dir().join(rel))
    }

    // ----- operations -----

    fn report(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message.clone().into());
        cx.emit(GitEvent::Error { message });
        cx.notify();
    }

    /// Runs `op` on the background executor with a progress label, then reloads.
    /// While another operation runs, `op` waits in a queue (operations run one
    /// at a time, in the order they were requested; none is dropped).
    fn run_op<T: Send + 'static>(
        &mut self,
        label: &'static str,
        op: impl FnOnce(&Repository) -> Result<T, GitError> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.repo.is_none() {
            return;
        }
        if self.busy.is_some() {
            self.queue
                .push_back(Box::new(move |this, cx| this.start_op(label, op, done, cx)));
            return;
        }
        // A new batch: the previous batch's error goes away.
        self.error = None;
        self.start_op(label, op, done, cx);
    }

    fn start_op<T: Send + 'static>(
        &mut self,
        label: &'static str,
        op: impl FnOnce(&Repository) -> Result<T, GitError> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.repo.clone() else {
            self.queue.clear();
            return;
        };
        let generation = self.generation;
        self.busy = Some(label.into());
        cx.notify();
        self.op_task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { op(&repo) }).await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.busy = None;
                match result {
                    Ok(value) => done(this, value, window, cx),
                    Err(err) => this.report(git_error_message(&err), cx),
                }
                cx.emit(GitEvent::RepositoryChanged);
                match this.queue.pop_front() {
                    Some(next) => next(this, cx),
                    // Reload once the queue is drained.
                    None => this.refresh(cx),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Stages `paths` (repository-relative).
    pub fn stage(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.run_op(
            "Staging…",
            move |repo| repo.stage(&paths),
            |_, _, _, _| {},
            cx,
        );
    }

    /// Unstages `paths` (repository-relative).
    pub fn unstage(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.run_op(
            "Unstaging…",
            move |repo| repo.unstage(&paths),
            |_, _, _, _| {},
            cx,
        );
    }

    /// Stages every change.
    pub fn stage_all(&mut self, cx: &mut Context<Self>) {
        self.run_op("Staging…", |repo| repo.stage_all(), |_, _, _, _| {}, cx);
    }

    /// Unstages everything.
    pub fn unstage_all(&mut self, cx: &mut Context<Self>) {
        self.run_op("Unstaging…", |repo| repo.unstage_all(), |_, _, _, _| {}, cx);
    }

    /// Asks to discard the unstaged changes of `entries` (shows a confirmation).
    pub fn request_discard(&mut self, entries: Vec<StatusEntry>, cx: &mut Context<Self>) {
        if !entries.is_empty() {
            self.confirm = Some(Confirm::Discard(entries));
            cx.notify();
        }
    }

    /// Whether a confirmation (discard, drop stash) is showing.
    pub fn is_confirming(&self) -> bool {
        self.confirm.is_some()
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        match self.confirm.take() {
            Some(Confirm::Discard(entries)) => self.run_op(
                "Discarding…",
                move |repo| ops::discard_changes(repo, &entries),
                |_, _, _, _| {},
                cx,
            ),
            Some(Confirm::DropStash(stash)) => self.run_op(
                "Dropping stash…",
                move |repo| ops::stash_drop(repo, stash.index),
                |_, _, _, _| {},
                cx,
            ),
            None => {}
        }
        cx.notify();
    }

    /// Commits the staged changes with the message (⌘↵).
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message(cx);
        let amend = self.amend;
        let staged = self.snapshot.as_ref().map_or(0, |s| s.staged().count());
        if !amend && message.trim().is_empty() {
            self.report("Enter a commit message.".to_string(), cx);
            return;
        }
        // With stage operations still running the snapshot is stale; git checks.
        if !amend && staged == 0 && self.busy.is_none() {
            self.report(
                "Nothing is staged. Check the files to commit first.".to_string(),
                cx,
            );
            return;
        }
        let _ = window;
        self.run_op(
            if amend {
                "Amending…"
            } else {
                "Committing…"
            },
            move |repo| {
                repo.commit(
                    &message,
                    CommitOptions {
                        amend,
                        ..Default::default()
                    },
                )
            },
            move |this, oid, window, cx| {
                this.amend = false;
                this.message
                    .update(cx, |state, cx| state.set_value("", window, cx));
                cx.emit(GitEvent::Committed { oid });
            },
            cx,
        );
    }

    /// Stages every change, then commits with the message ("Commit All").
    pub fn commit_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.message(cx).trim().is_empty() {
            self.report("Enter a commit message.".to_string(), cx);
            return;
        }
        self.stage_all(cx);
        // Queued after the staging, which it then commits.
        self.commit(window, cx);
    }

    /// Undoes the last commit: its changes stay staged and its message comes
    /// back to the message box, as in VS Code.
    pub fn undo_last_commit(&mut self, cx: &mut Context<Self>) {
        self.run_op(
            "Undoing commit…",
            ops::undo_last_commit,
            |this, message, window, cx| {
                if this.message(cx).trim().is_empty() {
                    this.set_message(&message, window, cx);
                }
            },
            cx,
        );
    }

    /// Asks to discard every unstaged change (shows a confirmation).
    pub fn request_discard_all(&mut self, cx: &mut Context<Self>) {
        let entries: Vec<StatusEntry> = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.unstaged().cloned().collect())
            .unwrap_or_default();
        if entries.is_empty() {
            self.report("There are no changes to discard.".to_string(), cx);
            return;
        }
        self.request_discard(entries, cx);
    }

    /// Applies the newest stash and keeps it.
    pub fn stash_apply_latest(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.as_ref().is_some_and(|s| s.stashes.is_empty()) {
            self.report("There are no stashes.".to_string(), cx);
            return;
        }
        self.stash_apply(0, cx);
    }

    /// Runs the header's contextual action (push / pull / sync / publish).
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.snapshot.as_ref().and_then(GitSnapshot::sync_action) else {
            return;
        };
        self.run_op(
            action.busy_label(),
            move |repo| ops::run_sync_action(repo, action),
            |_, _, _, _| {},
            cx,
        );
    }

    /// Stashes all changes; the commit message (if any) becomes the stash message.
    pub fn stash(&mut self, cx: &mut Context<Self>) {
        let message = self.message(cx);
        self.run_op(
            "Stashing…",
            move |repo| ops::stash_push(repo, Some(&message)),
            |_, _, _, _| {},
            cx,
        );
    }

    /// Pops stash `index`.
    pub fn stash_pop(&mut self, index: usize, cx: &mut Context<Self>) {
        self.run_op(
            "Popping stash…",
            move |repo| ops::stash_pop(repo, index),
            |_, _, _, _| {},
            cx,
        );
    }

    /// Applies stash `index` (keeps it).
    pub fn stash_apply(&mut self, index: usize, cx: &mut Context<Self>) {
        self.run_op(
            "Applying stash…",
            move |repo| ops::stash_apply(repo, index),
            |_, _, _, _| {},
            cx,
        );
    }

    /// Expands or collapses `section` (Stashes starts collapsed).
    pub fn toggle_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&section) {
            self.collapsed.insert(section);
        }
        let key = self.selected.and_then(|ix| self.row_key(ix));
        self.rebuild_rows();
        self.selected = key.and_then(|k| self.find_row(&k));
        cx.notify();
    }

    fn toggle_stage(&mut self, section: Section, entry: StatusEntry, cx: &mut Context<Self>) {
        match section {
            Section::Staged => self.unstage(vec![entry.path], cx),
            _ => self.stage(vec![entry.path], cx),
        }
    }

    fn activate_row(&mut self, ix: usize, preview: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        match self.rows.get(ix).copied() {
            Some(Row::Change(section, i)) => {
                if let Some(path) = snapshot
                    .status
                    .entries
                    .get(i)
                    .and_then(|e| self.abs_path(&e.path))
                {
                    cx.emit(GitEvent::OpenDiff {
                        path,
                        staged: section == Section::Staged,
                        preview,
                    });
                }
            }
            Some(Row::Commit(i)) => {
                if let Some(commit) = snapshot.log.get(i) {
                    cx.emit(GitEvent::ShowCommit {
                        oid: commit.oid.clone(),
                        preview,
                    });
                }
            }
            Some(Row::FileCommit(i)) => self.open_file_commit_diff(i, preview, cx),
            Some(Row::FileUncommitted) => self.open_file_uncommitted(preview, cx),
            Some(Row::FileError) => self.retry_file_history(cx),
            Some(Row::Header(section)) => self.toggle_section(section, cx),
            _ => {}
        }
    }

    // ----- rendering -----

    /// Whether the panel is narrower than [`NARROW`] (as drawn last).
    fn is_narrow(&self) -> bool {
        narrow_width(self.place.get().0.size.width)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(snapshot) = &self.snapshot else {
            return div().h(t.metrics.island_header_height).into_any_element();
        };
        let (branch_icon, branch) = match &snapshot.head {
            Head::Branch { name, .. } | Head::Unborn { name } => {
                (IconName::GitBranch, name.clone())
            }
            Head::Detached { oid } => (
                IconName::GitCommitHorizontal,
                oid.chars().take(8).collect::<String>(),
            ),
        };
        let b = &snapshot.status.branch;
        let counts = (b.ahead > 0 || b.behind > 0).then(|| {
            let mut parts = Vec::new();
            if b.ahead > 0 {
                parts.push(format!("↑{}", b.ahead));
            }
            if b.behind > 0 {
                parts.push(format!("↓{}", b.behind));
            }
            parts.join(" ")
        });
        let action = snapshot.sync_action();
        let busy = self.busy.clone();
        // Narrow: the branch's name keeps the room. The sync button keeps its
        // arrow and count without its word, so the count beside the name, the
        // same numbers, goes.
        let narrow = self.is_narrow();
        let counts = counts.filter(|_| !(narrow && action.is_some() && busy.is_none()));
        glint_ui::ToolHeader::top("git-header")
            .child(icon(branch_icon, px(14.), t.text.muted))
            .title(branch)
            .when_some(counts, |this, counts| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(counts),
                )
            })
            .when_some(busy.clone(), |this, label| {
                this.trailing(
                    div()
                        .flex_none()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(label),
                )
            })
            .when_some(action.filter(|_| busy.is_none()), |this, action| {
                let icon_name = match action {
                    SyncAction::Publish => IconName::CloudUpload,
                    SyncAction::Push { .. } => IconName::ArrowUp,
                    SyncAction::Pull { .. } => IconName::ArrowDown,
                    SyncAction::Sync { .. } => IconName::RefreshCw,
                };
                let label = if narrow {
                    action.counts()
                } else {
                    Some(action.label())
                };
                this.trailing(
                    Button::new("git-sync")
                        .xsmall()
                        .outline()
                        .icon(icon_name)
                        .when_some(label, |button, label| button.label(label))
                        .says(action.label())
                        .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                )
            })
            .action(
                glint_ui::IconButton::new("git-refresh", IconName::RefreshCw)
                    .tooltip("Refresh")
                    .disabled(self.is_busy())
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .action({
                use glint_kit::dropdown_menu::DropdownMenu as _;
                let tool = cx.entity().downgrade();
                glint_ui::IconMenuButton::new("git-more", IconName::Ellipsis)
                    .tooltip("More Actions")
                    .dropdown_menu_with_anchor(
                        gpui_kit::Anchor::TopRight,
                        move |menu, window, cx| {
                            menu::build(menu, menu::MORE_ACTIONS, tool.clone(), window, cx)
                        },
                    )
            })
            .into_any_element()
    }

    fn render_commit_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let staged = self.snapshot.as_ref().map_or(0, |s| s.staged().count());
        let can_commit = self.busy.is_none() && (staged > 0 || self.amend);
        let label = match (self.amend, staged) {
            (true, _) => "Amend Commit".to_string(),
            (false, 0) => "Commit".to_string(),
            (false, n) => format!("Commit {n}"),
        };
        let amend = self.amend;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .px(px(12.))
            .pt(px(10.))
            .pb(px(6.))
            .child(self.render_message_field(cx))
            .child(
                Button::new("git-commit")
                    .primary()
                    .w_full()
                    .icon(IconName::Check)
                    .label(label)
                    .disabled(!can_commit)
                    .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx))),
            )
            .child(
                div().px(px(2.)).child(
                    Checkbox::new("git-amend")
                        .checked(amend)
                        .label("Amend last commit")
                        .on_change(
                            cx.listener(|this, checked: &bool, _, cx| this.set_amend(*checked, cx)),
                        ),
                ),
            )
            .child(glint_ui::separator().mx(px(-12.)).mt(px(4.)))
            .into_any_element()
    }

    /// The message field, with the sparkle at its right end.
    fn render_message_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let writing = self.writer.is_writing();
        let tool = cx.entity().downgrade();
        let sparkle = write_message::sparkle(
            "git-write-message",
            &self.message_offer(cx),
            writing,
            move |window, cx| {
                tool.update(cx, |tool, cx| tool.write_message(window, cx))
                    .ok();
            },
            cx,
        );
        div()
            .id("git-message")
            .relative()
            .child(Textarea::new(&self.message))
            // Esc while it writes stops it; otherwise Esc is the field's.
            .capture_action(
                cx.listener(|this, _: &gpui_kit::base::input::Escape, _, cx| {
                    if this.stop_writing_message(cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .when_some(sparkle, |field, sparkle| {
                field.child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(writing, |row| row.child(write_message::writing_label(cx)))
                        .child(sparkle),
                )
            })
            .into_any_element()
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let Some(snapshot) = &self.snapshot else {
            return div().into_any_element();
        };
        let Some(row) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let selected = self.selected == Some(ix);
        match row {
            Row::Header(section) => {
                let collapsed = self.collapsed.contains(&section);
                let (label, count) = match section {
                    Section::Staged => ("Staged", snapshot.staged().count()),
                    Section::Unstaged => ("Unstaged", snapshot.unstaged().count()),
                    Section::Stashes => ("Stashes", snapshot.stashes.len()),
                    Section::History => ("History", snapshot.log.len()),
                };
                let file_title = (section == Section::History)
                    .then(|| self.file_name())
                    .flatten()
                    .map(|name| tr!(glint_ui::locale(cx), "History of {name}", name = name));
                let count = match (&file_title, &self.file) {
                    (Some(_), Some(file)) => file.commits.len(),
                    _ => count,
                };
                let label: SharedString = match file_title {
                    Some(title) => title.into(),
                    None => label.into(),
                };
                let mut header = SectionHeader::new(("git-section", ix), label)
                    .count(count)
                    .collapsed(collapsed)
                    .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx)));
                header = match section {
                    Section::Staged => header
                        .leading(all_box(
                            "Unstage all",
                            Checkbox::new(("git-all", ix))
                                .checked(true)
                                // Not a click on the header too (it would collapse).
                                .on_change(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.unstage_all(cx)
                                })),
                        ))
                        .action(row_action(
                            "git-unstage-all",
                            IconName::Minus,
                            "Unstage All",
                            cx.listener(|this, _, _, cx| this.unstage_all(cx)),
                        )),
                    Section::Unstaged => header
                        .leading(all_box(
                            "Stage all",
                            Checkbox::new(("git-all", ix))
                                .checked(false)
                                .on_change(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stage_all(cx)
                                })),
                        ))
                        .action(row_action(
                            "git-discard-all",
                            IconName::Undo2,
                            "Discard All Changes",
                            cx.listener(|this, _, _, cx| {
                                let entries: Vec<StatusEntry> = this
                                    .snapshot
                                    .as_ref()
                                    .map(|s| s.unstaged().cloned().collect())
                                    .unwrap_or_default();
                                this.request_discard(entries, cx);
                            }),
                        ))
                        .action(row_action(
                            "git-stash-all",
                            IconName::Archive,
                            "Stash Changes",
                            cx.listener(|this, _, _, cx| this.stash(cx)),
                        ))
                        .action(row_action(
                            "git-stage-all",
                            IconName::Plus,
                            "Stage All",
                            cx.listener(|this, _, _, cx| this.stage_all(cx)),
                        )),
                    Section::Stashes => header.action(row_action(
                        "git-stash-new",
                        IconName::Archive,
                        "Stash Changes",
                        cx.listener(|this, _, _, cx| this.stash(cx)),
                    )),
                    Section::History if self.file.is_some() => header
                        .label_tooltip(self.file_rel().unwrap_or_default().to_owned())
                        .actions_in_sight()
                        .action(row_action(
                            "git-file-history-close",
                            IconName::X,
                            tr!(glint_ui::locale(cx), "Show All History"),
                            cx.listener(|this, _, _, cx| this.close_file_history(cx)),
                        )),
                    Section::History => self.history_actions(header, snapshot, &t, cx),
                };
                div()
                    .h(ROW)
                    .w_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(header)
                    .into_any_element()
            }
            Row::Clean => div()
                .h(ROW)
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .text_color(t.text.faint)
                .child(icon(IconName::CircleCheck, px(14.), t.accent.primary))
                .child("Working tree clean")
                .into_any_element(),
            Row::Change(section, i) => {
                let Some(entry) = snapshot.status.entries.get(i) else {
                    return div().into_any_element();
                };
                self.render_change(ix, section, entry, selected, cx)
            }
            Row::Stash(i) => {
                let Some(stash) = snapshot.stashes.get(i) else {
                    return div().into_any_element();
                };
                let index = stash.index;
                let stash_clone = stash.clone();
                list_row(&t, ("git-stash", ix), selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_row(Some(ix), cx)))
                    .test_support()
                    .child(icon(IconName::Archive, px(13.), t.text.faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(stash.message.clone()),
                    )
                    .child(age_label(&t, stash.time))
                    // Last, so the buttons paint over the age (they are absolute and take
                    // no room in the row).
                    .child(hover_actions(
                        &t,
                        selected,
                        div()
                            .child(row_action(
                                ("stash-apply", ix),
                                IconName::ArchiveRestore,
                                "Apply Stash",
                                cx.listener(move |this, _, _, cx| this.stash_apply(index, cx)),
                            ))
                            .child(row_action(
                                ("stash-pop", ix),
                                IconName::ArrowUpFromLine,
                                "Pop Stash",
                                cx.listener(move |this, _, _, cx| this.stash_pop(index, cx)),
                            ))
                            .child(row_action(
                                ("stash-drop", ix),
                                IconName::Trash,
                                "Drop Stash…",
                                cx.listener(move |this, _, _, cx| {
                                    this.confirm = Some(Confirm::DropStash(stash_clone.clone()));
                                    cx.notify();
                                }),
                            )),
                    ))
                    .into_any_element()
            }
            Row::Commit(i) => {
                let Some(commit) = snapshot.log.get(i) else {
                    return div().into_any_element();
                };
                self.render_commit(ix, i, commit, snapshot, selected, &t, cx)
            }
            Row::FileUncommitted
            | Row::FileCommit(_)
            | Row::FileLoading
            | Row::FileError
            | Row::FileEmpty => self.render_file_row(ix, row, selected, &t, cx),
        }
    }

    /// A row of History filtered to a file: History's row without the graph.
    fn render_file_row(
        &self,
        ix: usize,
        row: Row,
        selected: bool,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let Some(view) = self.file_row(row) else {
            return div().into_any_element();
        };
        let faint = |text: SharedString| {
            div()
                .flex_none()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(text)
        };
        let clickable = |row: gpui_kit::Stateful<gpui_kit::Div>| {
            row.on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.select_row(Some(ix), cx);
                this.activate_row(ix, event.click_count() < 2, cx);
            }))
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.menu_commit = this.file_commit_at(ix);
                    this.select_row(Some(ix), cx)
                }),
            )
        };
        match view {
            FileHistoryRow::Uncommitted => {
                clickable(list_row(t, ("git-file-uncommitted", ix), selected))
                    .test_support()
                    .child(icon(IconName::Pencil, px(13.), t.text.faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(tr!(locale, "Uncommitted changes")),
                    )
                    .into_any_element()
            }
            FileHistoryRow::Commit {
                summary,
                author,
                age,
                renamed_from,
                ..
            } => clickable(list_row(t, ("git-file-commit", ix), selected))
                .test_support()
                .gap(px(6.))
                .child(icon(IconName::GitCommitHorizontal, px(13.), t.text.faint))
                .child(
                    div()
                        .flex_shrink(1.)
                        .min_w(px(subject_min(&summary, t.font.ui_size)))
                        .truncate()
                        .child(SharedString::from(summary)),
                )
                // The note gives way before the age does: a longer language's words
                // would push the age out of the row.
                .when_some(renamed_from, |row, from| {
                    row.child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(SharedString::from(tr!(
                                locale,
                                "renamed from {name}",
                                name = from
                            ))),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .children(author.map(SharedString::from)),
                )
                .child(faint(age.into()))
                .into_any_element(),
            FileHistoryRow::Loading => list_row(t, ("git-file-loading", ix), false)
                .cursor_default()
                .text_color(t.text.faint)
                .child(tr!(locale, "Loading…"))
                .into_any_element(),
            FileHistoryRow::Empty => list_row(t, ("git-file-empty", ix), false)
                .cursor_default()
                .text_color(t.text.faint)
                .child(tr!(locale, "No commits of this file yet"))
                .into_any_element(),
            FileHistoryRow::Error(message) => list_row(t, ("git-file-error", ix), false)
                .cursor_default()
                .child(icon(IconName::CircleAlert, px(13.), t.git.deleted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.secondary)
                        .child(SharedString::from(message)),
                )
                .child(
                    Button::new(("git-file-history-retry", ix))
                        .ghost()
                        .xsmall()
                        .label(tr!(locale, "Retry"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.retry_file_history(cx)
                        })),
                )
                .into_any_element(),
        }
    }

    /// A commit of History (the `at`th of the log, in row `ix`): the graph, the
    /// summary, who wrote it and the branches and tags on it; its card shows
    /// beside the row once the pointer has rested on it.
    #[allow(clippy::too_many_arguments)]
    fn render_commit(
        &self,
        ix: usize,
        at: usize,
        commit: &CommitInfo,
        snapshot: &GitSnapshot,
        selected: bool,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lanes = self.graph.rows().get(at);
        let colors = GraphColors::new(t);
        let ground = if selected {
            glint_ui::style::layer(t.surface.panel, t.surface.selected)
        } else {
            t.surface.panel
        };
        // Two branches or tags at most, those of note first, and how many more there are: the card
        // lists them all (as VS Code's graph and Fork).
        let refs = self.commit_refs(commit, lanes, snapshot, &colors);
        let more = refs.len().saturating_sub(history::ROW_REFS);
        let badges: Vec<AnyElement> = refs
            .iter()
            .take(history::ROW_REFS)
            .map(|(r, color)| history::ref_badge(t, r, *color).into_any_element())
            .chain((more > 0).then(|| history::more_refs_badge(more).into_any_element()))
            .collect();
        let card = self
            .hover
            .as_ref()
            .filter(|hover| hover.open && hover.at == at)
            .and_then(|hover| hover.card.as_ref())
            .map(|card| self.card_beside_row(card, cx));
        // The author takes what the summary leaves (nothing, in a narrow
        // panel), and pushes the branches to the right edge.
        let author = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.faint)
            .child(SharedString::from(commit.author_name.clone()));
        list_row(t, ("git-commit-row", ix), selected)
            .test_support()
            .gap(px(6.))
            .pl(px(2.))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // The commit opens in a tab: its card is in the way.
                this.hide_card(cx);
                this.select_row(Some(ix), cx);
                this.activate_row(ix, event.click_count() < 2, cx);
            }))
            .on_hover(
                cx.listener(move |this, hovered: &bool, _, cx| this.hover_commit(at, *hovered, cx)),
            )
            .when_some(lanes, |row, lanes| {
                row.child(history::graph_cell(lanes, &colors, ground, ROW))
            })
            // The subject gives way after the branches and tags: it keeps a
            // readable start (six characters and "…") while they shrink to
            // their icons. The width is JetBrains Mono's; a proportional font
            // shows a character or two more in it.
            .child(
                div()
                    .debug_selector(move || format!("git-commit-subject-{at}"))
                    .min_w(px(subject_min(&commit.summary, t.font.ui_size)))
                    .flex_shrink(1.)
                    .truncate()
                    .child(SharedString::from(commit.summary.clone())),
            )
            .child(author)
            .children(badges)
            .children(card)
            .into_any_element()
    }

    /// The open card as a child of its commit's row: beside the row, level
    /// with it — right of the panel where the window has room, else left of
    /// it — and over everything else. Tied to the row, it stays put while the
    /// pointer moves along the row or onto it.
    fn card_beside_row(&self, card: &Entity<CommitCard>, cx: &mut Context<Self>) -> AnyElement {
        let (tool, window_width) = self.place.get();
        let room_right = window_width - tool.right();
        let on_right =
            room_right >= px(history::CARD_WIDTH + CARD_GAP + 8.) || room_right >= tool.left();
        let holder = div()
            .id("git-commit-card")
            .test_support()
            .occlude()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.hover_card(*hovered, cx)))
            .child(card.clone());
        let (corner, gap) = if on_right {
            (gpui_kit::Anchor::TopLeft, CARD_GAP)
        } else {
            (gpui_kit::Anchor::TopRight, -CARD_GAP)
        };
        let beside = gpui_kit::anchored()
            .anchor(corner)
            .offset(gpui_kit::point(px(gap), px(0.)))
            .snap_to_window_with_margin(px(8.))
            .child(holder);
        div()
            .absolute()
            .top_0()
            .map(|at| if on_right { at.right_0() } else { at.left_0() })
            .child(gpui_kit::deferred(beside).with_priority(1))
            .into_any_element()
    }

    /// History's header: which branches it shows, go to the checked-out commit,
    /// fetch, pull, push (or publish) and refresh. Always in sight, as the
    /// graph's are in VS Code.
    fn history_actions(
        &self,
        header: SectionHeader,
        snapshot: &GitSnapshot,
        t: &glint_theme::Theme,
        cx: &mut Context<Self>,
    ) -> SectionHeader {
        let scope: SharedString = match &self.scope {
            LogScope::Auto => "Auto".into(),
            LogScope::All => "All".into(),
            LogScope::Ref(name) => short_ref(name).to_string().into(),
        };
        let branch = &snapshot.status.branch;
        let busy = self.busy.is_some();
        let has_remote = !snapshot.remotes.is_empty();
        let publish = snapshot.sync_action() == Some(SyncAction::Publish);
        let pick = Button::new("git-history-scope")
            .ghost()
            // Its padding is tighter: the section's count keeps its room beside it.
            .xsmall()
            // As tall as the icon buttons beside it.
            .h(t.metrics.icon_button)
            .icon(IconName::GitBranch)
            .says("Branches Shown in History")
            // Narrow: the icon alone, so every action stays in sight.
            .when(!self.is_narrow(), |pick| {
                pick.child(div().max_w(px(96.)).truncate().child(scope))
            })
            .on_click(cx.listener(|_, _, _, cx| {
                // Not a click on the header too (it would collapse).
                cx.stop_propagation();
                cx.emit(GitEvent::PickHistoryScope);
            }));
        header
            .actions_in_sight()
            .action(pick)
            .action(row_action(
                "git-history-head",
                IconName::Target,
                "Go to Current Commit",
                cx.listener(|this, _, _, cx| this.reveal_head(cx)),
            ))
            .action(
                row_action(
                    "git-history-fetch",
                    IconName::ArrowDownToDot,
                    "Fetch",
                    cx.listener(|this, _, _, cx| this.fetch(cx)),
                )
                .disabled(busy || !has_remote),
            )
            .action(
                row_action(
                    "git-history-pull",
                    IconName::ArrowDownToLine,
                    match branch.behind {
                        0 => "Pull".to_string(),
                        behind => format!("Pull ↓{behind}"),
                    },
                    cx.listener(|this, _, _, cx| this.pull(cx)),
                )
                .disabled(busy || branch.upstream.is_none() || branch.behind == 0),
            )
            .action(
                row_action(
                    "git-history-push",
                    if publish {
                        IconName::CloudUpload
                    } else {
                        IconName::ArrowUpFromLine
                    },
                    match (publish, branch.ahead) {
                        (true, _) => "Publish Branch".to_string(),
                        (false, 0) => "Push".to_string(),
                        (false, ahead) => format!("Push ↑{ahead}"),
                    },
                    cx.listener(|this, _, _, cx| this.push(cx)),
                )
                .disabled(busy || !(publish || (branch.upstream.is_some() && branch.ahead > 0))),
            )
            // Narrow: the panel's own Refresh, in its header above, does the
            // same, and the room goes to History's other actions.
            .when(!self.is_narrow(), |header| {
                header.action(
                    row_action(
                        "git-history-refresh",
                        IconName::RefreshCw,
                        "Refresh",
                        cx.listener(|this, _, _, cx| this.refresh(cx)),
                    )
                    .disabled(self.is_busy()),
                )
            })
    }

    fn render_change(
        &self,
        ix: usize,
        section: Section,
        entry: &StatusEntry,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let state = match section {
            Section::Staged => entry.index,
            _ if entry.conflict.is_some() => FileState::Conflicted,
            _ => entry.worktree,
        };
        let (letter, status) = state_letter(state);
        let name = entry
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = parent_dir(&entry.path);
        let staged = section == Section::Staged;
        let entry_for_check = entry.clone();
        let entry_for_discard = entry.clone();
        let path_for_open = entry.path.clone();
        let deleted = state == FileState::Deleted;
        list_row(&t, ("git-change", ix), selected)
            // A click previews the diff; a double click keeps its tab.
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.select_row(Some(ix), cx);
                this.activate_row(ix, event.click_count() < 2, cx);
            }))
            .test_support()
            .child(
                Checkbox::new(("git-check", ix))
                    .checked(staged)
                    // Staging is not a click on the row too: that would open the
                    // file's diff for a moment, until the file moved sections.
                    .on_change(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_stage(section, entry_for_check.clone(), cx)
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(12.))
                    .text_size(t.font.ui_size_sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(status.color(&t))
                    .child(letter),
            )
            // The name, then its folder, which gives way first; a name wider
            // than the row ends in "…" inside it.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .debug_selector(|| "git-change-name".into())
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .text_color(t.text.primary)
                            .when(deleted, |this| this.line_through())
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(dir),
                    ),
            )
            .child(hover_actions(
                &t,
                selected,
                div()
                    .when(!deleted, |this| {
                        this.child(row_action(
                            ("git-open", ix),
                            IconName::File,
                            "Open File",
                            cx.listener(move |this, _, _, cx| {
                                if let Some(path) = this.abs_path(&path_for_open) {
                                    cx.emit(GitEvent::OpenFile { path });
                                }
                            }),
                        ))
                    })
                    .when(!staged && entry.conflict.is_none(), |this| {
                        this.child(row_action(
                            ("git-discard", ix),
                            IconName::Undo2,
                            "Discard Changes…",
                            cx.listener(move |this, _, _, cx| {
                                this.request_discard(vec![entry_for_discard.clone()], cx)
                            }),
                        ))
                    })
                    .child({
                        let entry = entry.clone();
                        row_action(
                            ("git-toggle", ix),
                            if staged {
                                IconName::Minus
                            } else {
                                IconName::Plus
                            },
                            if staged { "Unstage" } else { "Stage" },
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_stage(section, entry.clone(), cx)
                            }),
                        )
                    }),
            ))
            .into_any_element()
    }
}

/// The menu of a commit of a file's history: open the file at the commit, open the
/// commit, copy its hash.
fn file_commit_menu(
    menu: glint_kit::menu::PopupMenu,
    tool: gpui_kit::WeakEntity<GitTool>,
    cx: &mut Context<glint_kit::menu::PopupMenu>,
) -> glint_kit::menu::PopupMenu {
    use glint_kit::menu::PopupMenuItem;
    let Some(at) = tool.upgrade().and_then(|tool| tool.read(cx).menu_commit) else {
        return menu;
    };
    let locale = glint_ui::locale(cx);
    let act = move |run: fn(&mut GitTool, usize, &mut Context<GitTool>)| {
        let tool = tool.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            tool.update(cx, |tool, cx| run(tool, at, cx)).ok();
        }
    };
    menu.item(
        PopupMenuItem::new(tr!(locale, "Open File at This Commit"))
            .on_click(act(GitTool::open_file_at_commit)),
    )
    .item(PopupMenuItem::new(tr!(locale, "Open Commit")).on_click(act(GitTool::open_file_commit)))
    .separator()
    .item(
        PopupMenuItem::new(tr!(locale, "Copy Commit Hash"))
            .on_click(act(GitTool::copy_file_commit_hash)),
    )
}

const ROW_GROUP: &str = "glint-git-row";

fn list_row(
    t: &glint_theme::Theme,
    id: impl Into<gpui_kit::ElementId>,
    selected: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let hover = t.surface.hover;
    div()
        .id(id.into())
        .group(ROW_GROUP)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(ROW)
        .w_full()
        .relative()
        .px(px(8.))
        .rounded(t.radius.sm)
        .whitespace_nowrap()
        .cursor_pointer()
        .map(|this| {
            if selected {
                glint_tools::ui::selected_row(this, t).text_color(t.text.primary)
            } else {
                this.text_color(t.text.secondary)
                    .hover(move |s| s.bg(hover))
            }
        })
}

/// Row actions that appear over the right end of a row on hover, on an opaque
/// fill matching the row so they never shift or squeeze the label.
/// Pass the result as a row's **last** child: it is drawn over the row, and a child
/// after it (an age label) would paint on top of the buttons.
///
/// The fill under a row's hover actions: the row under the pointer as one opaque color
/// (the panel, the selection, the hover layer), so the label never shows through the
/// buttons.
fn hover_actions_fill(t: &glint_theme::Theme, selected: bool) -> gpui_kit::Hsla {
    use glint_ui::style::{layer, selected_hover};
    let row = if selected {
        selected_hover(t, t.surface.selected)
    } else {
        t.surface.hover
    };
    layer(t.surface.panel, row)
}

fn hover_actions(t: &glint_theme::Theme, selected: bool, actions: gpui_kit::Div) -> gpui_kit::Div {
    let fill = hover_actions_fill(t, selected);
    actions
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(4.))
        .pl(px(4.))
        .flex()
        .items_center()
        .gap(px(1.))
        .bg(fill)
        .rounded(t.radius.sm)
        .invisible()
        .group_hover(ROW_GROUP, |s| s.visible())
}

/// A ref's short name: `refs/remotes/origin/main` → `origin/main`.
pub fn short_ref(full: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .find_map(|prefix| full.strip_prefix(prefix))
        .unwrap_or(full)
}

/// What makes `r` a branch of note: it is checked out, it is the upstream of
/// what is, or it is the remote's default branch.
fn ref_mark(snapshot: &GitSnapshot, r: &CommitRef) -> Option<LaneColor> {
    if r.is_head {
        return Some(LaneColor::Head);
    }
    if r.kind != RefKind::Remote {
        return None;
    }
    if snapshot.status.branch.upstream.as_deref() == Some(r.name.as_str()) {
        Some(LaneColor::Upstream)
    } else if snapshot.base.as_deref() == Some(r.name.as_str()) {
        Some(LaneColor::Base)
    } else {
        None
    }
}

fn age_label(t: &glint_theme::Theme, unix: i64) -> gpui_kit::Div {
    div()
        .flex_none()
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.faint)
        .child(format_since_unix(SystemTime::now(), unix))
}

/// The status letter and decoration of one side of an entry.
fn state_letter(state: FileState) -> (&'static str, GitStatus) {
    match state {
        FileState::Added => ("A", GitStatus::Added),
        FileState::Deleted => ("D", GitStatus::Deleted),
        FileState::Renamed => ("R", GitStatus::Renamed),
        FileState::Copied => ("C", GitStatus::Added),
        FileState::TypeChanged => ("T", GitStatus::Modified),
        FileState::Untracked => ("U", GitStatus::Untracked),
        FileState::Conflicted => ("!", GitStatus::Conflict),
        FileState::Ignored => ("I", GitStatus::Ignored),
        FileState::Modified | FileState::Unmodified => ("M", GitStatus::Modified),
    }
}

/// A short, user-facing message for a git failure (git's own stderr when there is one).
fn git_error_message(err: &GitError) -> String {
    match err {
        GitError::Command { stderr, args, .. } => {
            let first = stderr
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let first = first
                .strip_prefix("error: ")
                .or_else(|| first.strip_prefix("fatal: "))
                .unwrap_or(first);
            if first.is_empty() {
                format!("git {args} failed")
            } else {
                first.to_string()
            }
        }
        other => other.to_string(),
    }
}

impl Render for GitTool {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let root = tool_root(&t)
            .id("git-tool")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle);

        if self.repo.is_none() {
            return root
                .child(
                    EmptyActions::new("No repository")
                        .icon(IconName::GitBranch)
                        .description("This folder is not under git version control.")
                        .button(wide_button(
                            "git-init",
                            "Initialize Repository",
                            None,
                            true,
                            cx.listener(|_, _, _, cx| cx.emit(GitEvent::InitRepository)),
                        )),
                )
                .into_any_element();
        }

        let count = self.rows.len();
        let list = uniform_list(
            "git-rows",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                // History near its end in view: the next page loads (as in VS Code).
                if range.end + LOG_PREFETCH_ROWS >= this.rows.len() {
                    match this.rows.last() {
                        Some(Row::Commit(_)) => this.load_more_history(cx),
                        Some(Row::FileCommit(_)) => this.load_more_file_history(cx),
                        _ => {}
                    }
                }
                range
                    .map(|ix| div().w_full().px(px(6.)).child(this.render_row(ix, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .pb(px(8.))
        .size_full();
        // A file's history: a commit's menu, for the row right-clicked.
        let list = if self.file.is_some() {
            let tool = cx.entity().downgrade();
            div()
                .size_full()
                // Before the row under the pointer takes it: a right click elsewhere
                // (a header, a change, the empty space) has no commit's menu.
                .capture_any_mouse_down(cx.listener(
                    |this, event: &gpui_kit::MouseDownEvent, _, _| {
                        if event.button == gpui_kit::MouseButton::Right {
                            this.menu_commit = None;
                        }
                    },
                ))
                .child(list)
                .context_menu(move |menu, _, cx| file_commit_menu(menu, tool.clone(), cx))
                .into_any_element()
        } else {
            list.into_any_element()
        };

        let keyboard = glint_tools::dialog::keyboard_while_asking(
            self.confirm.is_some(),
            &self.focus_handle,
            window,
            cx,
        );
        let confirm = self.confirm.as_ref().map(|confirm| {
            let (title, detail, label) = match confirm {
                Confirm::Discard(entries) if entries.len() == 1 => {
                    let name = entries[0]
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let untracked = entries[0].worktree == FileState::Untracked;
                    (
                        format!("Discard changes in '{name}'?"),
                        if untracked {
                            "The untracked file will be deleted. This cannot be undone.".to_string()
                        } else {
                            "Unstaged changes will be lost. This cannot be undone.".to_string()
                        },
                        "Discard",
                    )
                }
                Confirm::Discard(entries) => (
                    format!("Discard changes in {} files?", entries.len()),
                    "Unstaged changes will be lost and untracked files deleted. This cannot be undone.".to_string(),
                    "Discard All",
                ),
                Confirm::DropStash(stash) => (
                    format!("Drop {}?", stash.refname()),
                    format!("'{}' will be deleted.", stash.message),
                    "Drop",
                ),
            };
            ConfirmDialog::new(&keyboard, title, label)
                .detail(detail)
                .on_confirm(cx.listener(|this, _, _, cx| this.confirm(cx)))
                .on_cancel(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                }))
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
                this.selected = None;
                this.move_selection(1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectLast, _, cx| {
                this.selected = None;
                this.move_selection(-1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                if this.confirm.is_some() {
                    this.confirm(cx);
                } else if let Some(ix) = this.selected {
                    this.activate_row(ix, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, _, cx| {
                if let Some((section, entry)) = this.selected_change() {
                    this.toggle_stage(section, entry, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &list::Cancel, _, cx| {
                if this.confirm.take().is_some() || this.error.take().is_some() {
                    cx.notify();
                } else {
                    // Nothing to cancel: Esc goes on to the shell (back to the editor).
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Commit, window, cx| this.commit(window, cx)))
            .on_action(cx.listener(|this, _: &WriteCommitMessage, window, cx| {
                this.write_message(window, cx)
            }))
            .on_action(cx.listener(|this, _: &StageSelected, _, cx| {
                if let Some((_, entry)) = this.selected_change() {
                    this.stage(vec![entry.path], cx);
                }
            }))
            .on_action(cx.listener(|this, _: &UnstageSelected, _, cx| {
                if let Some((_, entry)) = this.selected_change() {
                    this.unstage(vec![entry.path], cx);
                }
            }))
            .on_action(cx.listener(|this, _: &StageAll, _, cx| this.stage_all(cx)))
            .on_action(cx.listener(|this, _: &UnstageAll, _, cx| this.unstage_all(cx)))
            .on_action(cx.listener(|this, _: &DiscardSelected, _, cx| {
                if let Some((Section::Unstaged, entry)) = this.selected_change() {
                    this.request_discard(vec![entry], cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SyncBranch, _, cx| this.sync(cx)))
            .on_action(cx.listener(|this, _: &Push, _, cx| {
                this.run_op("Pushing…", ops::push, |_, _, _, _| {}, cx)
            }))
            .on_action(cx.listener(|this, _: &Pull, _, cx| this.pull(cx)))
            .on_action(cx.listener(|this, _: &Fetch, _, cx| this.fetch(cx)))
            .on_action(
                cx.listener(|_, _: &PickHistoryRefs, _, cx| cx.emit(GitEvent::PickHistoryScope)),
            )
            .on_action(cx.listener(|this, _: &RevealCurrentCommit, _, cx| this.reveal_head(cx)))
            .on_action(cx.listener(|this, _: &Stash, _, cx| this.stash(cx)))
            .on_action(cx.listener(|this, _: &StashPop, _, cx| this.stash_pop(0, cx)))
            .on_action(cx.listener(|this, _: &RefreshGit, _, cx| this.refresh(cx)))
            .on_action(cx.listener(|this, _: &CommitAll, window, cx| this.commit_all(window, cx)))
            .on_action(cx.listener(|this, _: &UndoCommit, _, cx| this.undo_last_commit(cx)))
            .on_action(cx.listener(|this, _: &DiscardAll, _, cx| this.request_discard_all(cx)))
            .on_action(cx.listener(|this, _: &StashApplyLatest, _, cx| this.stash_apply_latest(cx)))
            // The rows move under a card: it goes.
            .on_scroll(cx.listener(|this, _, _, cx| this.hide_card(cx)))
            // Where the tool is, for the card's side.
            .child({
                let place = self.place.clone();
                let view = cx.entity_id();
                canvas(
                    move |bounds, window, cx| {
                        let was = place.replace((bounds, window.viewport_size().width)).0;
                        // Narrower or wider than NARROW now: drawn again for it.
                        if narrow_width(was.size.width) != narrow_width(bounds.size.width) {
                            cx.notify(view);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .on_action(cx.listener(|this, _: &ToggleAmend, _, cx| {
                let amend = !this.amend;
                this.set_amend(amend, cx)
            }))
            .child(self.render_header(cx))
            .child(self.render_commit_box(cx))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    ErrorBanner::new(error).on_dismiss(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })),
                )
            })
            .when(self.snapshot.is_none() && self.loading, |this| {
                this.child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .text_color(t.text.faint)
                        .child("Loading…"),
                )
            })
            .child(div().flex_1().min_h_0().pt(px(2.)).child(list))
            .children(confirm)
            .into_any_element()
    }
}

/// The box of a section's header, which takes every file in it, and what that does.
fn all_box(says: &'static str, box_: Checkbox) -> impl IntoElement {
    div()
        .id(says)
        .relative()
        .flex_none()
        .says(says)
        .child(box_.accessibility_label(says))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The buttons over a hovered row sit on the color of that row: a selected row
    /// under the pointer is one step brighter than the selection, and the old fill
    /// (the plain selection) showed as a darker, see-through-looking box.
    #[test]
    fn hover_actions_match_the_hovered_row() {
        use glint_ui::style::{layer, selected_hover};
        for t in [glint_theme::Theme::dark(), glint_theme::Theme::light()] {
            for selected in [false, true] {
                let fill = hover_actions_fill(&t, selected);
                assert!((fill.a - 1.).abs() < 1e-4, "opaque: {fill:?}");
            }
            let hovered_selected_row =
                layer(t.surface.panel, selected_hover(&t, t.surface.selected));
            assert_eq!(hover_actions_fill(&t, true), hovered_selected_row);
            assert_ne!(
                hover_actions_fill(&t, true),
                t.surface.selected,
                "the old fill"
            );
            assert_eq!(
                hover_actions_fill(&t, false),
                layer(t.surface.panel, t.surface.hover)
            );
        }
    }
}
