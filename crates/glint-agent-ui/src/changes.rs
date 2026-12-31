//! Changes: what a branch changed since it left another — a pull request's
//! "Files changed", the Claude Code app's Changes pane — in a tool tab.
//!
//! The header names the two sides, `main → feature`, each a menu: the base
//! (any branch; the repository's default at first) and the newer side (the
//! current branch with what is not committed yet, or another branch as
//! committed). Beside them the branch's pull request when the GitHub CLI knows
//! one (a click opens it), the file list's toggle and a menu (Refresh, Open
//! File, the default base). Below: how many files and lines changed, the files,
//! and the diff of the one picked ([`DiffView`]). The comparison starts where
//! the newer side left the base, so what the base got since is not the
//! branch's change.
//!
//! ```ignore
//! use glint_agent_ui::changes::{ChangesEvent, ChangesTool};
//! let tool = cx.new(|cx| ChangesTool::new(window, cx));
//! tool.update(cx, |t, cx| t.set_repository(Some(repo), cx));
//! cx.subscribe(&tool, |_, _, event: &ChangesEvent, cx| match event {
//!     ChangesEvent::OpenFile { path } => { /* open the work-tree file */ }
//!     ChangesEvent::OpenUrl { url } => { /* the pull request */ }
//!     ChangesEvent::ModeChanged { side_by_side } => { /* persist the diff layout */ }
//! }).detach();
//! ```
//!
//! Keys (context [`KEY_CONTEXT`], the file list): ↑ ↓ choose the file, ↵ opens it.

use glint_l10n::{tr, trn};
use glint_platform::process::Spawn as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_kit::button::Button;
use glint_kit::context_menu::ContextMenuExt as _;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_project::git::{CommitFile, CommitFileKind, CompareTarget, Comparison, Repository};
use glint_theme::Platform;
use glint_ui::Says as _;
use glint_ui::{EmptyState, FileIcon, GitStatus, IconButton, IconMenuButton, IconName, icon};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyBinding, MouseButton,
    ParentElement, Pixels, Render, ScrollStrategy, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, TestSupportExt as _, UniformListScrollHandle, WeakEntity, Window,
    div, prelude::FluentBuilder as _, px, uniform_list,
};

use glint_git_ui::diff::comments::{self, ReviewComments};
use glint_git_ui::diff::findings::{self, Findings};
use glint_git_ui::diff::{CommentBar, DiffEvent, DiffView, HunkActions, send_target};
use glint_tools::common::parent_dir;
use glint_tools::list::{self, PAGE};
use glint_tools::ui::{selected_row, tool_root};

use crate::agent::WorkThere;

/// Key context of the changed-file list.
pub const KEY_CONTEXT: &str = "Changes";
const ROW: Pixels = px(28.);
/// The file list shows at most this many rows (it scrolls); the diff the rest.
const LIST_ROWS: usize = 8;
/// How long files must be still before the comparison is made again.
const SETTLE: Duration = Duration::from_millis(400);

/// Command ids the file list handles (the shared `list.*` navigation).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    list::command_actions()
}

/// Key bindings of the file list (the shared `list.*` navigation), and ⌥F8 and ⇧⌥F8 across the
/// tab's findings from anywhere in the tab.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    let mut bindings = list::key_bindings(KEY_CONTEXT, platform);
    bindings.push(KeyBinding::new(
        "alt-f8",
        glint_git_ui::diff::NextFinding,
        Some(TOOL_KEY_CONTEXT),
    ));
    bindings.push(KeyBinding::new(
        "shift-alt-f8",
        glint_git_ui::diff::PreviousFinding,
        Some(TOOL_KEY_CONTEXT),
    ));
    bindings
}

/// The key context of the whole tab: its header, its list and its diff.
const TOOL_KEY_CONTEXT: &str = "ChangesTool";

/// Events emitted by [`ChangesTool`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesEvent {
    /// Open a changed file from the work tree (↵, a double click). Absolute.
    OpenFile {
        /// The file.
        path: PathBuf,
    },
    /// Open a changed file of a chat on another machine, as it is there: to read only.
    OpenFileThere {
        /// The machine.
        machine: glint_platform::remote::Machine,
        /// Its name.
        name: String,
        /// The file there.
        path: String,
        /// The same file in the project here (its tab's path).
        shown: PathBuf,
    },
    /// Add a file to the agent chat's message.
    AddToChat {
        /// The file (absolute).
        path: PathBuf,
    },
    /// Open the branch's pull request in the browser.
    OpenUrl {
        /// Its address.
        url: String,
    },
    /// The diff layout changed (persist `diffEditor.renderSideBySide`).
    ModeChanged {
        /// Side by side now.
        side_by_side: bool,
    },
    /// Merge the agent chat's worktree this tab is bound to: the host brings the chat to the front
    /// with its merge card open.
    MergeWorktree {
        /// The worktree's folder.
        path: PathBuf,
    },
    /// The header's Pull Request place of a bound tab: the host brings the chat to the front and
    /// does what the chat's own place does.
    PullRequest {
        /// The worktree's folder.
        path: PathBuf,
    },
    /// Give the folder's comments on changed lines to the agent's chat (the bar's Send, ⌘↵ in the
    /// diff). The host picks the chat and makes the message.
    SendComments {
        /// The comments' folder: the repository's work tree.
        folder: PathBuf,
        /// The files in the order the list shows them, relative to `folder`: the message
        /// takes them in this order, and marks a file not among them as no longer changed.
        /// `None` while there is no comparison (no base yet): the files go by path, none
        /// marked.
        order: Option<Vec<PathBuf>>,
    },
    /// Find Issues in the header: the host asks the chat that Send would reach with the comments to
    /// review the folder's changes.
    FindIssues {
        /// The folder whose changes are reviewed: the repository's work tree.
        folder: PathBuf,
    },
    /// A finding card's Fix in the tab's diff: the host gives the findings to a chat.
    FixFindings {
        /// The findings' folder.
        folder: PathBuf,
        /// The findings, by id.
        ids: Vec<u64>,
    },
}

/// The chat a bound tab follows: the header redraws only when its place changes.
struct FollowedChat {
    chat: WeakEntity<crate::agent::AgentView>,
    id: gpui_kit::EntityId,
    place: Option<crate::agent::PullPlace>,
    _observed: Subscription,
}

/// The agent chat's worktree a Changes tab is bound to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundWorktree {
    /// The worktree's folder.
    pub path: PathBuf,
    /// Its name, for the tab ("Changes · fix-the-caret-blink").
    pub name: String,
    /// The branch its merge goes into, as shown ("main").
    pub base_label: String,
    /// The worktree is on another machine: what the chat did there, brought into the project's
    /// repository here, and `path` only names it.
    pub there: Option<WorkThere>,
}

/// A branch's pull request, as the GitHub CLI tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    /// Its number (`#12`).
    pub number: u64,
    /// Its page.
    pub url: String,
}

/// What one look at the repository found (made off the main thread).
struct Found {
    head: Option<String>,
    branches: Vec<String>,
    base: Option<String>,
    comparison: anyhow::Result<Option<Comparison>>,
}

/// The Changes tool. See the [module docs](self).
pub struct ChangesTool {
    focus_handle: FocusHandle,
    repo: Option<Arc<Repository>>,
    /// The base picked in the header (`None`: the repository's default).
    base_pick: Option<String>,
    /// The newer side picked in the header (`None`: the work tree).
    target_pick: Option<String>,
    /// The current branch (`None`: detached, or not known yet).
    head: Option<String>,
    branches: Vec<String>,
    /// The base the comparison uses.
    base: Option<String>,
    comparison: Option<Arc<Comparison>>,
    error: Option<SharedString>,
    /// A first comparison came back.
    found: bool,
    selected: Option<usize>,
    /// Files marked as viewed, as they were then (a later change unmarks one).
    viewed: std::collections::HashSet<(PathBuf, Option<(u32, u32)>)>,
    show_files: bool,
    /// The pull request of a branch, once asked (`None` inside: it has none).
    pull_request: Option<(String, Option<PullRequest>)>,
    diff: Entity<DiffView>,
    scroll: UniformListScrollHandle,
    /// Which file the diff shows (a newer selection wins over a slower load).
    generation: u64,
    _load: Option<Task<()>>,
    _file_load: Option<Task<()>>,
    _pull_request_load: Option<Task<()>>,
    _settle: Option<Task<()>>,
    _diff_subscription: Subscription,
    /// The agent chat's worktree this tab is bound to, if it is one's.
    worktree: Option<BoundWorktree>,
    /// The chat of that worktree, and its Pull Request place as the header shows it.
    chat: Option<FollowedChat>,
    /// The comments on the work tree's changed lines, while the newer side is the work tree; the
    /// bar under the header counts them.
    review: Option<(Entity<ReviewComments>, Subscription)>,
    /// The window it is drawn in: which chat a Send reaches depends on it.
    window: Option<AnyWindowHandle>,
    /// The folder's findings, with the comments: the summary counts the open ones, and ⌥F8 goes
    /// round them.
    findings: Option<(Entity<Findings>, Subscription)>,
    /// The file the diff has the texts of.
    loaded: Option<PathBuf>,
    /// A finding to show once its file's diff is made.
    pending_finding: Option<u64>,
    /// Show in Changes came before the comparison: the first finding shows once it is
    /// there.
    show_first: bool,
    /// A file to pick once the comparison is in (the task panel's Changes tab).
    pick_path: Option<PathBuf>,
}

impl EventEmitter<ChangesEvent> for ChangesTool {}

impl Focusable for ChangesTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ChangesTool {
    /// A Changes tool with no repository yet.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diff = cx.new(|cx| DiffView::new(window, cx));
        diff.update(cx, |d, cx| {
            d.set_hunk_actions(HunkActions::None, cx);
            // The list above names the file; the tab is often a narrow panel.
            d.set_compact(true, cx);
            // The tab draws the comments' bar under its header, for every file.
            d.set_comment_bar(false, cx);
        });
        let diff_subscription = cx.subscribe(&diff, |this, _, event: &DiffEvent, cx| match event {
            DiffEvent::ModeChanged { side_by_side } => cx.emit(ChangesEvent::ModeChanged {
                side_by_side: *side_by_side,
            }),
            DiffEvent::SendComments { .. } => this.send_comments(cx),
            DiffEvent::FixFindings { folder, ids } => cx.emit(ChangesEvent::FixFindings {
                folder: folder.clone(),
                ids: ids.clone(),
            }),
            _ => {}
        });
        Self {
            focus_handle: cx.focus_handle(),
            repo: None,
            base_pick: None,
            target_pick: None,
            head: None,
            branches: Vec::new(),
            base: None,
            comparison: None,
            error: None,
            found: false,
            selected: None,
            viewed: std::collections::HashSet::new(),
            show_files: true,
            pull_request: None,
            diff,
            scroll: UniformListScrollHandle::new(),
            generation: 0,
            _load: None,
            _file_load: None,
            _pull_request_load: None,
            _settle: None,
            _diff_subscription: diff_subscription,
            worktree: None,
            chat: None,
            review: None,
            window: None,
            findings: None,
            loaded: None,
            pending_finding: None,
            show_first: false,
            pick_path: None,
        }
    }

    /// Binds the tab to an agent chat's worktree: `repo` is the worktree's, compared with `base`
    /// (where the branch left it) with what is not committed yet, and the header has Merge into the
    /// base.
    pub fn bind_worktree(
        &mut self,
        repo: Arc<Repository>,
        base: String,
        worktree: BoundWorktree,
        cx: &mut Context<Self>,
    ) {
        self.set_repository(Some(repo), cx);
        self.base_pick = Some(base);
        self.target_pick = None;
        self.worktree = Some(worktree);
        self.refresh(cx);
    }

    /// Binds the tab to the work of an agent chat on another machine: `repo` is the project's here,
    /// where that work was brought. A later read of the chat's shows in its place.
    pub fn bind_there(&mut self, repo: Arc<Repository>, work: WorkThere, cx: &mut Context<Self>) {
        self.repo = Some(repo);
        self.base_pick = Some(work.since.clone());
        self.target_pick = Some(work.commit.clone());
        self.worktree = Some(BoundWorktree {
            path: work.key.clone(),
            name: work.name(),
            base_label: work.base_label.clone(),
            there: Some(work),
        });
        self.refresh(cx);
    }

    /// The work on another machine the tab is bound to.
    fn work_there(&self) -> Option<&WorkThere> {
        self.worktree.as_ref()?.there.as_ref()
    }

    /// The worktree the tab is bound to.
    pub fn bound_worktree(&self) -> Option<&BoundWorktree> {
        self.worktree.as_ref()
    }

    /// Follows the chat of the bound worktree: the header shows its Pull Request place, and
    /// changes with it.
    pub fn follow_chat(&mut self, chat: &Entity<crate::agent::AgentView>, cx: &mut Context<Self>) {
        // The chat notifies as every word of a reply streams in: the header redraws only
        // when what it shows changes.
        let observed = cx.observe(chat, |this, chat, cx| {
            this.take_work_there(&chat, cx);
            let place = chat.read(cx).pull_place();
            if let Some(followed) = &mut this.chat
                && followed.place != place
            {
                followed.place = place;
                cx.notify();
            }
        });
        self.chat = Some(FollowedChat {
            chat: chat.downgrade(),
            id: chat.entity_id(),
            place: chat.read(cx).pull_place(),
            _observed: observed,
        });
        self.take_work_there(chat, cx);
        cx.notify();
    }

    /// Shows what `chat` did on its machine as it was read last, if that is newer than what the tab
    /// shows. The tab keeps what it has once the work there is gone.
    fn take_work_there(&mut self, chat: &Entity<crate::agent::AgentView>, cx: &mut Context<Self>) {
        let Some(shown) = self.work_there() else {
            return;
        };
        if let (Some(repo), Some(work)) = (self.repo.clone(), chat.read(cx).work_there())
            && *shown != work
        {
            self.bind_there(repo, work, cx);
        }
    }

    /// The chat the header follows, while it is there.
    pub fn followed_chat(&self) -> Option<gpui_kit::EntityId> {
        let followed = self.chat.as_ref()?;
        followed.chat.upgrade().map(|_| followed.id)
    }

    /// What the header's Pull Request place shows: the bound chat's.
    pub fn pull_place(&self, _cx: &App) -> Option<crate::agent::PullPlace> {
        self.worktree.as_ref()?;
        let followed = self.chat.as_ref()?;
        followed.chat.upgrade()?;
        followed.place.clone()
    }

    /// The header's Pull Request place (a bound tab only).
    pub fn pull_request_place(&mut self, cx: &mut Context<Self>) {
        if let Some(worktree) = &self.worktree {
            cx.emit(ChangesEvent::PullRequest {
                path: worktree.path.clone(),
            });
        }
    }

    /// The header's Merge into the base (a bound tab only).
    pub fn merge_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(worktree) = &self.worktree {
            cx.emit(ChangesEvent::MergeWorktree {
                path: worktree.path.clone(),
            });
        }
    }

    /// Compares in `repo` (`None`: the folder has none).
    pub fn set_repository(&mut self, repo: Option<Arc<Repository>>, cx: &mut Context<Self>) {
        let same = match (&self.repo, &repo) {
            (Some(a), Some(b)) => a.work_dir() == b.work_dir(),
            (None, None) => true,
            _ => false,
        };
        self.repo = repo;
        if !same {
            self.base_pick = None;
            self.target_pick = None;
            self.pull_request = None;
            self.comparison = None;
            self.selected = None;
            self.found = false;
        }
        self.refresh(cx);
    }

    /// The repository it compares in.
    pub fn repository(&self) -> Option<&Arc<Repository>> {
        self.repo.as_ref()
    }

    /// Compares again now.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.sync_review(cx);
        let Some(repo) = self.repo.clone() else {
            self._load = None;
            self.comparison = None;
            self.error = None;
            self.found = true;
            cx.notify();
            return;
        };
        let base_pick = self.base_pick.clone();
        let target = self.target();
        let task = cx.background_spawn(async move {
            let head = repo
                .head()
                .ok()
                .and_then(|head| head.branch_name().map(str::to_owned));
            let branches = repo.branches().unwrap_or_default();
            let base = match base_pick {
                Some(base) => Some(base),
                None => repo.default_base().ok().flatten(),
            };
            let comparison = match &base {
                Some(base) => repo
                    .compare(base, &target)
                    .map(Some)
                    .map_err(anyhow::Error::from),
                None => Ok(None),
            };
            Found {
                head,
                branches,
                base,
                comparison,
            }
        });
        self._load = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            this.update(cx, |this, cx| this.show(found, cx)).ok();
        }));
    }

    /// Files changed on disk: compares again once they are still.
    pub fn files_changed(&mut self, cx: &mut Context<Self>) {
        if self.repo.is_none() {
            return;
        }
        self._settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| this.refresh(cx)).ok();
        }));
    }

    /// Takes the comments of the repository's work tree while the newer side is the work
    /// tree, or of a chat's work on another machine; a branch as committed takes none.
    fn sync_review(&mut self, cx: &mut Context<Self>) {
        let there = self.work_there().map(|work| work.key.clone());
        let folder = match (&self.repo, self.target()) {
            (Some(repo), CompareTarget::WorkTree) => Some(repo.work_dir().to_path_buf()),
            (Some(_), CompareTarget::Rev(_)) => there.clone(),
            (None, _) => None,
        };
        let now = self
            .review
            .as_ref()
            .map(|(store, _)| store.read(cx).folder().to_path_buf());
        let wanted = folder.as_deref().map(comments::tidy);
        if now == wanted {
            return;
        }
        // An agent on another machine cannot tell Glint its findings.
        self.findings = folder.as_ref().filter(|_| there.is_none()).map(|folder| {
            let store = findings::findings_of(folder, cx);
            let observe = cx.observe(&store, |_, _, cx| cx.notify());
            (store, observe)
        });
        self.review = folder.map(|folder| {
            let store = comments::comments_of(&folder, cx);
            let observe = cx.observe(&store, |_, _, cx| cx.notify());
            (store, observe)
        });
        if self.review.is_none() {
            self.diff.update(cx, |d, cx| d.set_review(None, cx));
        }
        cx.notify();
    }

    /// The comments on the work tree's changed lines this tab shows, if it shows any.
    pub fn review_comments(&self) -> Option<&Entity<ReviewComments>> {
        self.review.as_ref().map(|(store, _)| store)
    }

    /// The open findings of the files the tab lists, in the list's order and then by line:
    /// (the file's place in the list, the finding's id).
    fn open_findings(&self, cx: &App) -> Vec<(usize, u64)> {
        let (Some((store, _)), Some(comparison)) = (&self.findings, &self.comparison) else {
            return Vec::new();
        };
        let mut open: Vec<(usize, u32, u64)> = store
            .read(cx)
            .open()
            .into_iter()
            .filter_map(|finding| {
                let at = comparison
                    .files
                    .iter()
                    .position(|file| file.path == finding.path)?;
                Some((at, finding.row, finding.id))
            })
            .collect();
        open.sort();
        open.into_iter().map(|(at, _, id)| (at, id)).collect()
    }

    /// What the summary says of the open findings of the tab's files ("2 issues"); `None`
    /// when there are none.
    pub fn findings_count(&self, cx: &App) -> Option<String> {
        let open = self.open_findings(cx).len();
        (open > 0).then(|| trn!(glint_ui::locale(cx), open, "{n} issue", "{n} issues"))
    }

    /// What the header's Find Issues says, and whether it is dimmed while a chat finds
    /// issues in the folder; `None` where the tab takes no findings (its newer side is a
    /// branch as committed).
    pub fn find_issues_button(&self, cx: &App) -> Option<(String, bool)> {
        let (store, _) = self.findings.as_ref()?;
        let locale = glint_ui::locale(cx);
        Some(if store.read(cx).is_asking() {
            (tr!(locale, "Finding issues…").to_string(), true)
        } else {
            (tr!(locale, "Find Issues").to_string(), false)
        })
    }

    /// The header's Find Issues: the host asks a chat about the folder's changes.
    pub fn find_issues(&mut self, cx: &mut Context<Self>) {
        let Some((store, _)) = &self.findings else {
            return;
        };
        let store = store.read(cx);
        if store.is_asking() {
            return;
        }
        let folder = store.folder().to_path_buf();
        cx.emit(ChangesEvent::FindIssues { folder });
    }

    /// ⌥F8 and ⇧⌥F8: the next (or previous) open finding, by file in the list's order and
    /// then by line, round from the last to the first. `false`: there is none.
    pub fn go_to_finding(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let open = self.open_findings(cx);
        if open.is_empty() {
            return false;
        }
        let current = self.diff.read(cx).current_finding();
        let at = current.and_then(|id| open.iter().position(|(_, open)| *open == id));
        let selected = self.selected.unwrap_or(0);
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % open.len(),
            (Some(at), false) => (at + open.len() - 1) % open.len(),
            // None yet: from the file in sight.
            (None, true) => open
                .iter()
                .position(|(file, _)| *file >= selected)
                .unwrap_or(0),
            (None, false) => open
                .iter()
                .rposition(|(file, _)| *file <= selected)
                .unwrap_or(open.len() - 1),
        };
        self.show_finding(open[next].1, cx)
    }

    /// Shows the open finding `id`: its file is picked, and its diff goes to it once made.
    /// `false`: the tab does not list its file.
    pub fn show_finding(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some((file, _)) = self
            .open_findings(cx)
            .into_iter()
            .find(|(_, open)| *open == id)
        else {
            return false;
        };
        let path = self
            .comparison
            .as_ref()
            .and_then(|comparison| comparison.files.get(file))
            .map(|file| file.path.clone());
        if path.is_some() && self.loaded == path && self.selected == Some(file) {
            self.diff.update(cx, |d, cx| d.show_finding(id, cx));
        } else {
            self.pending_finding = Some(id);
            if self.selected != Some(file) {
                self.select(file, cx);
            }
        }
        cx.notify();
        true
    }

    /// Show in Changes of a chat's Issues card: the first open finding, once the tab has
    /// its comparison. `false`: none of the tab's files has one.
    pub fn show_first_finding(&mut self, cx: &mut Context<Self>) -> bool {
        if self.comparison.is_none() {
            self.show_first = true;
            return false;
        }
        match self.open_findings(cx).first() {
            Some(&(_, id)) => self.show_finding(id, cx),
            None => false,
        }
    }

    /// What the bar under the header says now, if it shows.
    pub fn comment_bar(&self, cx: &App) -> Option<CommentBar> {
        let store = self.review_comments()?.read(cx);
        let target = send_target(self.window, store.folder(), cx);
        CommentBar::of(store, target.as_deref(), cx)
    }

    /// Gives the comments to the agent's chat (the host does it), in the order of the list.
    pub fn send_comments(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.review_comments() else {
            return;
        };
        let store = store.read(cx);
        if store.is_empty() {
            return;
        }
        let folder = store.folder().to_path_buf();
        let order = self
            .comparison
            .as_ref()
            .map(|comparison| comparison.files.iter().map(|f| f.path.clone()).collect());
        cx.emit(ChangesEvent::SendComments { folder, order });
    }

    /// The bar of the comments, under the header.
    fn render_comment_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.comment_bar(cx)?;
        let store = self.review_comments()?.clone();
        let this = cx.entity().downgrade();
        Some(bar.render(
            &store,
            move |_, cx| {
                this.update(cx, |this, cx| this.send_comments(cx)).ok();
            },
            cx,
        ))
    }

    /// The newer side as picked.
    fn target(&self) -> CompareTarget {
        match &self.target_pick {
            Some(branch) => CompareTarget::Rev(branch.clone()),
            None => CompareTarget::WorkTree,
        }
    }

    fn show(&mut self, found: Found, cx: &mut Context<Self>) {
        let before = self.selected_file().map(|file| file.path.clone());
        self.found = true;
        self.head = found.head;
        self.branches = found.branches;
        self.base = found.base;
        match found.comparison {
            Ok(comparison) => {
                self.error = None;
                self.comparison = comparison.map(Arc::new);
            }
            Err(error) => {
                self.error = Some(error.to_string().into());
                self.comparison = None;
            }
        }
        // The same file stays picked (and is read again: it may have changed).
        let files = self.comparison.as_ref().map_or(0, |c| c.files.len());
        let wanted = self.pick_path.take().or(before);
        let keep = wanted.and_then(|path| {
            self.comparison
                .as_ref()?
                .files
                .iter()
                .position(|file| file.path == path)
        });
        self.selected = None;
        match keep.or((files > 0).then_some(0)) {
            Some(ix) => self.select(ix, cx),
            None => {
                self._file_load = None;
                self.diff.update(cx, |d, cx| {
                    d.set_review(None, cx);
                    d.set_texts("", "", None, cx)
                });
            }
        }
        if std::mem::take(&mut self.show_first) {
            self.show_first_finding(cx);
        }
        self.ask_pull_request(cx);
        cx.notify();
    }

    /// Asks the GitHub CLI for the newer side's pull request, once a branch.
    fn ask_pull_request(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let Some(branch) = self.target_branch() else {
            self.pull_request = None;
            return;
        };
        if self
            .pull_request
            .as_ref()
            .is_some_and(|(asked, _)| *asked == branch)
        {
            return;
        }
        self.pull_request = Some((branch.clone(), None));
        let asked = branch.clone();
        let task = cx.background_spawn(async move { pull_request(&repo, &asked) });
        self._pull_request_load = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            this.update(cx, |this, cx| {
                if this.target_branch().as_deref() == Some(branch.as_str()) {
                    this.pull_request = Some((branch, found));
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The newer side's branch name.
    fn target_branch(&self) -> Option<String> {
        if let Some(work) = self.work_there() {
            return Some(work.branch.clone());
        }
        self.target_pick.clone().or_else(|| self.head.clone())
    }

    /// The pull request shown in the header.
    pub fn pull_request(&self) -> Option<&PullRequest> {
        self.pull_request.as_ref()?.1.as_ref()
    }

    /// The comparison shown.
    pub fn comparison(&self) -> Option<&Comparison> {
        self.comparison.as_deref()
    }

    /// The base the comparison uses.
    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }

    /// The selected file.
    pub fn selected_file(&self) -> Option<&CommitFile> {
        self.comparison.as_ref()?.files.get(self.selected?)
    }

    /// The diff view.
    pub fn diff(&self) -> &Entity<DiffView> {
        &self.diff
    }

    /// Compares with `base` from now on. A worktree's tab keeps the base its merge goes
    /// into (its header says so).
    pub fn pick_base(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        if self.worktree.is_some() {
            return;
        }
        self.base_pick = base;
        self.refresh(cx);
    }

    /// Compares `branch` (`None`: the work tree) from now on. A worktree's tab keeps its
    /// worktree.
    pub fn pick_target(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        if self.worktree.is_some() {
            return;
        }
        self.target_pick = branch.filter(|branch| Some(branch) != self.head.as_ref());
        self.refresh(cx);
    }

    /// The header's two sides, as drawn: the base ("main", or "Pick a base") and what is
    /// compared with it (a branch, or "Working Tree").
    pub fn heading(&self) -> (String, String) {
        let base = match &self.worktree {
            Some(worktree) => worktree.base_label.clone(),
            None => self.base.clone().unwrap_or_else(|| "Pick a base".into()),
        };
        let target = self
            .target_branch()
            .unwrap_or_else(|| "Working Tree".to_string());
        (base, target)
    }

    /// Shows or hides the file list.
    pub fn toggle_files(&mut self, cx: &mut Context<Self>) {
        self.show_files = !self.show_files;
        cx.notify();
    }

    /// Selects file `ix` and loads both of its sides into the diff.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (Some(repo), Some(comparison)) = (self.repo.clone(), self.comparison.clone()) else {
            return;
        };
        let Some(file) = comparison.files.get(ix).cloned() else {
            return;
        };
        self.selected = Some(ix);
        self.loaded = None;
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
        if file.lines.is_none() && file.kind != CommitFileKind::Deleted {
            // A binary file: the view says so instead of a diff.
            self._file_load = None;
            return;
        }
        let (old_label, new_label) = match self.work_there() {
            // Its two sides are commits: the branches they are of say more.
            Some(work) => (work.base_label.clone(), work.branch.clone()),
            None => (
                comparison.base.clone(),
                match &comparison.target {
                    CompareTarget::WorkTree => "Working Tree".to_string(),
                    CompareTarget::Rev(rev) => rev.clone(),
                },
            ),
        };
        // The old side is where the work tree's branch left the base: comments on its
        // removed lines are this base's, not the index's (the Git tool's diff).
        let base = comments::Base::Rev(old_label.clone());
        self.generation += 1;
        let generation = self.generation;
        let load = cx.background_spawn(async move {
            let (old, new) = repo.compare_texts(&comparison, &file).unwrap_or_default();
            (file.path, old, new)
        });
        self._file_load = Some(cx.spawn(async move |this, cx| {
            let (path, old, new) = load.await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    // The work tree's comments on this file (none for a branch as
                    // committed).
                    let review = this
                        .review_comments()
                        .map(|store| (store.clone(), path.clone()));
                    let pending = this.pending_finding.take();
                    this.diff.update(cx, |d, cx| {
                        d.set_labels(old_label, new_label, cx);
                        d.set_review(review, cx);
                        d.set_review_base(Some(base), cx);
                        d.set_texts(&old, &new, Some(&path), cx);
                        if let Some(id) = pending {
                            d.show_finding(id, cx);
                        }
                    });
                    this.loaded = Some(path);
                }
            })
            .ok();
        }));
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.comparison.as_ref().map_or(0, |c| c.files.len());
        if let Some(ix) = list::step(self.selected, delta, len) {
            self.select(ix, cx);
        }
    }

    /// The selected file's absolute path.
    fn selected_path(&self) -> Option<PathBuf> {
        Some(
            self.repo
                .as_ref()?
                .work_dir()
                .join(&self.selected_file()?.path),
        )
    }

    /// Whether `file` is marked as viewed (and has not changed since).
    pub fn is_viewed(&self, file: &CommitFile) -> bool {
        self.viewed.contains(&(file.path.clone(), file.lines))
    }

    /// Marks the selected file as viewed, or not.
    pub fn toggle_viewed(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.selected_file() else {
            return;
        };
        let key = (file.path.clone(), file.lines);
        if !self.viewed.remove(&key) {
            self.viewed.insert(key);
        }
        cx.notify();
    }

    /// Copies the selected file's path: absolute, from the repository's
    /// folder, or its name alone.
    pub fn copy_path(&mut self, how: CopyPath, cx: &mut Context<Self>) {
        let (Some(repo), Some(file)) = (&self.repo, self.selected_file()) else {
            return;
        };
        let text = match how {
            CopyPath::Absolute => match self.file_there(cx) {
                Some((_, _, path)) => path,
                None => repo.work_dir().join(&file.path).display().to_string(),
            },
            CopyPath::Relative => file.path.display().to_string(),
            CopyPath::Name => file
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
    }

    /// Adds the selected file to the agent chat's message.
    pub fn add_selected_to_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.selected_path() {
            cx.emit(ChangesEvent::AddToChat { path });
        }
    }

    /// Picks the file at `path` (relative to the repository), now if the comparison has it,
    /// else once the comparison is in.
    pub fn pick_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        let found = self
            .comparison
            .as_ref()
            .and_then(|c| c.files.iter().position(|file| file.path == path));
        match found {
            Some(ix) => self.select(ix, cx),
            None => self.pick_path = Some(path.to_path_buf()),
        }
    }

    /// Opens the selected file from the work tree, here or on the chat's machine.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(repo), Some(file)) = (&self.repo, self.selected_file()) else {
            return;
        };
        if file.kind == CommitFileKind::Deleted {
            return;
        }
        if let Some((machine, name, path)) = self.file_there(cx) {
            let shown = repo.work_dir().join(&file.path);
            cx.emit(ChangesEvent::OpenFileThere {
                machine,
                name,
                path,
                shown,
            });
        } else if self.work_there().is_none() {
            let path = repo.work_dir().join(&file.path);
            cx.emit(ChangesEvent::OpenFile { path });
        }
    }

    /// The selected file on the machine of the chat the tab is bound to: the machine, its name and
    /// the file's path there.
    fn file_there(&self, cx: &App) -> Option<(glint_platform::remote::Machine, String, String)> {
        self.work_there()?;
        let chat = self.chat.as_ref()?.chat.upgrade()?;
        let session = chat.read(cx).session();
        let (there, machine) = (session.there()?, session.remote()?.machine.clone());
        let file = self.selected_file()?.path.to_string_lossy();
        let path = machine.join(&there.worktree, &[&file]);
        Some((machine, there.name.clone(), path))
    }

    // ----- rendering -----

    /// `main → feature`, the pull request, the list toggle and the menu.
    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let this = cx.entity().downgrade();
        let (base_label, target_label) = self.heading();
        let bound = self.worktree.clone();
        let pull_place = self.pull_place(cx);
        let branches = self.branches.clone();
        let base_menu = {
            let (this, branches, base) = (this.clone(), branches.clone(), self.base.clone());
            Button::new("changes-base")
                .ghost()
                .xsmall()
                .label(base_label.clone())
                .says("The branch to compare with")
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopLeft, move |mut menu, _, _| {
                    for branch in &branches {
                        let picked = Some(branch) == base.as_ref();
                        menu = menu.item(
                            PopupMenuItem::new(branch.clone())
                                .checked(picked)
                                .on_click(pick(this.clone(), Pick::Base(branch.clone()))),
                        );
                    }
                    menu.max_h(px(360.)).scrollable(true)
                })
        };
        let target_menu = {
            let this = this.clone();
            let head = self.head.clone();
            let target_pick = self.target_pick.clone();
            Button::new("changes-target")
                .ghost()
                .xsmall()
                .label(target_label.clone())
                .dropdown_caret(true)
                .says("The branch whose changes show")
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopLeft, move |mut menu, _, cx| {
                    if let Some(head) = &head {
                        let locale = glint_ui::locale(cx);
                        menu = menu.item(
                            PopupMenuItem::new(tr!(
                                locale,
                                "{branch} (with uncommitted changes)",
                                branch = head
                            ))
                            .checked(target_pick.is_none())
                            .on_click(pick(this.clone(), Pick::WorkTree)),
                        );
                        menu = menu.separator();
                    }
                    for branch in branches.iter().filter(|b| Some(*b) != head.as_ref()) {
                        let picked = target_pick.as_ref() == Some(branch);
                        menu = menu.item(
                            PopupMenuItem::new(branch.clone())
                                .checked(picked)
                                .on_click(pick(this.clone(), Pick::Target(branch.clone()))),
                        );
                    }
                    menu.max_h(px(360.)).scrollable(true)
                })
        };
        // A bound tab shows the chat's pull request in its own place, after Merge.
        let pull_request = self
            .pull_request()
            .cloned()
            .filter(|_| bound.is_none())
            .map(|pr| {
                let url = pr.url.clone();
                div()
                    .debug_selector(|| "changes-pull-request".into())
                    .flex_none()
                    .child(
                        Button::new("changes-pull-request")
                            .ghost()
                            .xsmall()
                            .says("Open the pull request")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ChangesEvent::OpenUrl { url: url.clone() })
                            }))
                            .child(icon(IconName::GitPullRequest, px(13.), t.accent.primary))
                            .child(format!("#{}", pr.number)),
                    )
            });
        // A worktree's tab compares the worktree with the branch its merge goes into, in plain
        // words: no menu offers another.
        let sides = match &bound {
            Some(_) => div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_none()
                        .text_color(t.text.primary)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(base_label),
                )
                .child(icon(IconName::ArrowRight, px(12.), t.text.faint))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.primary)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(target_label),
                ),
            None => div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(2.))
                // The menus' own padding lines their words up with a title.
                .ml(px(-6.))
                .child(base_menu)
                .child(icon(IconName::ArrowRight, px(12.), t.text.faint))
                .child(div().min_w_0().child(target_menu)),
        };
        let more = {
            let this = this;
            let picked_base = self.base_pick.is_some() && bound.is_none();
            IconMenuButton::new("changes-more", IconName::Ellipsis)
                .tooltip("More Actions")
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |menu, _, cx| {
                    let locale = glint_ui::locale(cx);
                    let menu = menu
                        .item(
                            PopupMenuItem::new(tr!(locale, "Refresh"))
                                .on_click(pick(this.clone(), Pick::Refresh)),
                        )
                        .item(
                            PopupMenuItem::new(tr!(locale, "Open File"))
                                .on_click(pick(this.clone(), Pick::OpenFile)),
                        );
                    if picked_base {
                        menu.separator().item(
                            PopupMenuItem::new(tr!(locale, "Compare with the Default Branch"))
                                .on_click(pick(this.clone(), Pick::DefaultBase)),
                        )
                    } else {
                        menu
                    }
                })
        };
        let header = glint_ui::ToolHeader::new("changes-header")
            .child(sides)
            .when_some(pull_request, |header, pr| header.child(pr))
            // A worktree's tab merges from its chat, in one place.
            .when_some(bound, |header, bound| {
                header.action(
                    div()
                        .debug_selector(|| "changes-merge-worktree".into())
                        .child(
                            Button::new("changes-merge-worktree")
                                .primary()
                                .xsmall()
                                .icon(IconName::GitMerge)
                                .label(format!("Merge into {}", bound.base_label))
                                .on_click(cx.listener(|this, _, _, cx| this.merge_worktree(cx))),
                        ),
                )
            })
            .when_some(pull_place, |header, place| {
                let glyph = match &place {
                    crate::agent::PullPlace::Open { .. } => IconName::GitPullRequest,
                    crate::agent::PullPlace::Push { .. } => IconName::ArrowUp,
                    _ => IconName::ExternalLink,
                };
                let label = match &place {
                    crate::agent::PullPlace::Merged { number } => format!("#{number} Merged"),
                    other => other.label(),
                };
                let mut button = Button::new("changes-pull-request-worktree")
                    .outline()
                    .xsmall()
                    .icon(glyph)
                    .label(label)
                    .on_click(cx.listener(|this, _, _, cx| this.pull_request_place(cx)));
                if let Some(reason) = place.dimmed() {
                    button = button.disabled(true).says(reason.to_owned());
                }
                header.action(
                    div()
                        .debug_selector(|| "changes-pull-request-worktree".into())
                        .child(button),
                )
            })
            .when_some(self.find_issues_button(cx), |header, (label, dimmed)| {
                header.action(
                    div().debug_selector(|| "changes-find-issues".into()).child(
                        Button::new("changes-find-issues")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Bug)
                            .label(label)
                            .disabled(dimmed)
                            .on_click(cx.listener(|this, _, _, cx| this.find_issues(cx))),
                    ),
                )
            })
            .action(
                IconButton::new("changes-files", IconName::List)
                    .toggled(self.show_files)
                    .tooltip(if self.show_files {
                        "Hide the File List"
                    } else {
                        "Show the File List"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_files(cx))),
            )
            .action(more)
            .divider(true)
            .into_any_element();
        // Found by tests and scenes: the comments' bar sits under it.
        div()
            .flex_none()
            .debug_selector(|| "changes-header".into())
            .child(header)
            .into_any_element()
    }

    fn render_file(&self, ix: usize, file: &CommitFile, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let selected = self.selected == Some(ix);
        let viewed = self.is_viewed(file);
        let status = match file.kind {
            CommitFileKind::Added | CommitFileKind::Copied => GitStatus::Added,
            CommitFileKind::Deleted => GitStatus::Deleted,
            CommitFileKind::Renamed => GitStatus::Renamed,
            CommitFileKind::Modified | CommitFileKind::TypeChanged => GitStatus::Modified,
        };
        let name = file
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = match &file.old_path {
            Some(old) if old.parent() != file.path.parent() => {
                format!("{} → {}", parent_dir(old), parent_dir(&file.path))
            }
            Some(old) => format!(
                "from {}",
                old.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            None => parent_dir(&file.path),
        };
        let hover = t.surface.hover;
        let stats = match file.lines {
            Some((added, removed)) => div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .when(added > 0, |d| {
                    d.child(div().text_color(t.git.added).child(format!("+{added}")))
                })
                .when(removed > 0, |d| {
                    d.child(div().text_color(t.git.deleted).child(format!("−{removed}")))
                }),
            None => div().flex_none().text_color(t.text.faint).child("binary"),
        };
        div()
            .id(("changes-file", ix))
            .debug_selector(move || format!("changes-file-{ix}"))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(ROW)
            .w_full()
            .px(px(8.))
            .rounded(t.radius.sm)
            .whitespace_nowrap()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    selected_row(this, &t).text_color(t.text.primary)
                } else {
                    this.text_color(t.text.secondary)
                        .hover(move |s| s.bg(hover))
                }
            })
            .test_support()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.select(ix, cx);
                if event.click_count() == 2 {
                    this.open_selected(cx);
                }
            }))
            // A right click picks the file its menu is for.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.selected != Some(ix) {
                        this.select(ix, cx);
                    }
                }),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(12.))
                    .text_size(t.font.ui_size_sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(status.color(&t))
                    .child(file.kind.letter()),
            )
            .child(FileIcon::for_path(&name))
            .child(
                div()
                    .flex_none()
                    .max_w(px(180.))
                    .truncate()
                    .when(file.kind == CommitFileKind::Deleted, |d| {
                        d.line_through().text_color(t.text.faint)
                    })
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
            )
            .child(div().text_size(t.font.ui_size_sm).child(stats))
            .when(viewed, |row| {
                row.text_color(t.text.faint).child(icon(
                    IconName::CircleCheck,
                    px(13.),
                    t.text.faint,
                ))
            })
            .into_any_element()
    }

    /// "3 files changed +12 −4", then the files ([`LIST_ROWS`] at most).
    fn render_files(&self, comparison: &Comparison, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let count = comparison.files.len();
        let (added, removed) = comparison.line_totals();
        let viewed = comparison
            .files
            .iter()
            .filter(|file| self.is_viewed(file))
            .count();
        let summary = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(14.))
            .text_size(t.font.ui_size_sm)
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text.faint)
            .child(if count == 1 {
                "1 file changed".to_string()
            } else {
                format!("{count} files changed")
            })
            .when(viewed > 0, |row| row.child(format!("· {viewed} viewed")))
            .when_some(self.findings_count(cx), |row, issues| {
                row.child(
                    div()
                        .debug_selector(|| "changes-findings-count".into())
                        .child(format!("· {issues}")),
                )
            })
            .child(div().flex_1())
            .child(div().text_color(t.git.added).child(format!("+{added}")))
            .child(div().text_color(t.git.deleted).child(format!("−{removed}")));
        let list = self.show_files.then(|| {
            let rows = uniform_list(
                "changes-files",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                    let Some(comparison) = this.comparison.clone() else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|ix| {
                            let file = comparison.files.get(ix)?;
                            Some(
                                div()
                                    .w_full()
                                    .px(px(6.))
                                    .child(this.render_file(ix, file, cx)),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full();
            div()
                .flex_none()
                .w_full()
                .h(ROW * count.min(LIST_ROWS) as f32 + px(8.))
                .pb(px(8.))
                .border_b_1()
                .border_color(t.border.divider)
                .child(rows)
        });
        div()
            .id("changes-file-list")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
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
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| this.open_selected(cx)))
            .child(summary)
            .children(list)
            .context_menu({
                let this = cx.entity().downgrade();
                move |menu, window, cx| file_menu(menu, this.clone(), window, cx)
            })
            .into_any_element()
    }

    fn render_diff(&self) -> AnyElement {
        let body = div().flex_1().min_h_0().w_full();
        match self.selected_file() {
            None => body.into_any_element(),
            Some(file) if file.lines.is_none() && file.kind != CommitFileKind::Deleted => body
                .child(
                    EmptyState::new("Binary file")
                        .icon(IconName::FileDiff)
                        .description(format!("{} is not shown as text.", file.path.display())),
                )
                .into_any_element(),
            Some(_) => body.child(self.diff.clone()).into_any_element(),
        }
    }

    /// What shows instead of files: no repository, no base, an error, nothing changed.
    fn render_empty(&self) -> Option<AnyElement> {
        let state = if self.repo.is_none() {
            EmptyState::new("No repository")
                .icon(IconName::GitCompare)
                .description(
                    "Changes between branches show here once the folder is a git repository.",
                )
        } else if let Some(error) = &self.error {
            EmptyState::new("Cannot compare")
                .icon(IconName::GitCompare)
                .description(error.clone())
        } else if !self.found {
            EmptyState::new("Comparing…").icon(IconName::GitCompare)
        } else if self.base.is_none() {
            EmptyState::new("Pick a base")
                .icon(IconName::GitCompare)
                .description("Pick the branch to compare with above.")
        } else if self.comparison.as_ref().is_none_or(|c| c.files.is_empty()) {
            EmptyState::new("No changes to show").icon(IconName::GitCompare)
        } else {
            return None;
        };
        Some(div().flex_1().min_h_0().child(state).into_any_element())
    }
}

/// What a header menu row does.
#[derive(Clone)]
enum Pick {
    Base(String),
    DefaultBase,
    Target(String),
    WorkTree,
    Refresh,
    OpenFile,
    AddToChat,
    Copy(CopyPath),
    ToggleViewed,
    OpenDefault,
    Reveal,
}

/// Which of a file's paths Copy takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyPath {
    /// The whole path.
    Absolute,
    /// From the repository's folder.
    Relative,
    /// The file's name alone.
    Name,
}

/// A file's menu (a right click on it in the list), as the Claude Code app's
/// Changes has it: add it to the chat, copy its path, mark it as viewed, open
/// it here or in its default app, show it in the file manager.
fn file_menu(
    menu: PopupMenu,
    tool: WeakEntity<ChangesTool>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some((viewed, deleted)) = tool.upgrade().and_then(|tool| {
        let tool = tool.read(cx);
        let file = tool.selected_file()?;
        Some((tool.is_viewed(file), file.kind == CommitFileKind::Deleted))
    }) else {
        return menu;
    };
    let platform = glint_theme::platform(cx);
    let locale = glint_ui::locale(cx);
    let copy = tool.clone();
    menu.item(
        PopupMenuItem::new(tr!(locale, "Add to Chat"))
            .on_click(pick(tool.clone(), Pick::AddToChat)),
    )
    .submenu(tr!(locale, "Copy"), window, cx, move |sub, _, _| {
        sub.item(
            PopupMenuItem::new(tr!(locale, "Absolute Path"))
                .on_click(pick(copy.clone(), Pick::Copy(CopyPath::Absolute))),
        )
        .item(
            PopupMenuItem::new(tr!(locale, "Relative Path"))
                .on_click(pick(copy.clone(), Pick::Copy(CopyPath::Relative))),
        )
        .item(
            PopupMenuItem::new(tr!(locale, "File Name"))
                .on_click(pick(copy, Pick::Copy(CopyPath::Name))),
        )
    })
    .separator()
    .item(
        PopupMenuItem::new(if viewed {
            tr!(locale, "Mark as Not Viewed")
        } else {
            tr!(locale, "Mark as Viewed")
        })
        .on_click(pick(tool.clone(), Pick::ToggleViewed)),
    )
    .separator()
    .item(
        PopupMenuItem::new(tr!(locale, "Open File"))
            .disabled(deleted)
            .on_click(pick(tool.clone(), Pick::OpenFile)),
    )
    .item(
        PopupMenuItem::new(tr!(locale, "Open in Default App"))
            .disabled(deleted)
            .on_click(pick(tool.clone(), Pick::OpenDefault)),
    )
    .item(
        PopupMenuItem::new(glint_l10n::platform_word(locale, platform.reveal_label()))
            .disabled(deleted)
            .on_click(pick(tool, Pick::Reveal)),
    )
}

/// A menu row's click: does `what` in the tool.
fn pick(
    tool: WeakEntity<ChangesTool>,
    what: Pick,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, _, cx| {
        let what = what.clone();
        tool.update(cx, |tool, cx| match what {
            Pick::Base(base) => tool.pick_base(Some(base), cx),
            Pick::DefaultBase => tool.pick_base(None, cx),
            Pick::Target(branch) => tool.pick_target(Some(branch), cx),
            Pick::WorkTree => tool.pick_target(None, cx),
            Pick::Refresh => tool.refresh(cx),
            Pick::OpenFile => tool.open_selected(cx),
            Pick::AddToChat => tool.add_selected_to_chat(cx),
            Pick::Copy(how) => tool.copy_path(how, cx),
            Pick::ToggleViewed => tool.toggle_viewed(cx),
            Pick::OpenDefault => {
                if let Some(path) = tool.selected_path() {
                    cx.open_with_system(&path);
                }
            }
            Pick::Reveal => {
                if let Some(path) = tool.selected_path() {
                    cx.reveal_path(&path);
                }
            }
        })
        .ok();
    }
}

/// Whether the GitHub CLI is asked for pull requests: by the app, not by
/// tests and screenshots, which start no CLI unasked (a `gh` running beside a
/// test's stand-in agent kept that agent from answering).
static ASK_GITHUB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets Changes ask the GitHub CLI for the branch's pull request (the app
/// does, at start).
pub fn ask_github(ask: bool) {
    ASK_GITHUB.store(ask, std::sync::atomic::Ordering::Relaxed);
}

/// The open pull request of `branch`, as `gh pr view` tells it (`None`: no
/// GitHub CLI, not signed in, no pull request, not a GitHub remote), when the
/// app lets Changes ask ([`ask_github`]).
fn pull_request(repo: &Repository, branch: &str) -> Option<PullRequest> {
    if !ASK_GITHUB.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    ask_gh(repo, branch)
}

/// Asks `gh pr view` for the open pull request of `branch`.
fn ask_gh(repo: &Repository, branch: &str) -> Option<PullRequest> {
    let output = gh_pr_view(repo, branch).output_alone().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_pull_request(&output.stdout)
}

/// `gh pr view` for `branch`, in the repository's folder.
fn gh_pr_view(repo: &Repository, branch: &str) -> std::process::Command {
    let mut command = glint_platform::command("gh");
    // Homebrew's `gh`, and the git it runs, are found as in a terminal: the login shell's
    // `PATH` in a trusted folder, set before `gh` is looked up. An untrusted folder keeps
    // this process's (see `GitOptions::program_path`).
    if let Some(path) = repo.options().program_path() {
        command.env("PATH", path);
    }
    command
        .args(["pr", "view", branch, "--json", "number,url,state"])
        .current_dir(repo.work_dir())
        .stdin(std::process::Stdio::null());
    command
}

/// Reads `gh pr view --json number,url,state`; a closed or merged one is not shown.
fn parse_pull_request(json: &[u8]) -> Option<PullRequest> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    if value["state"].as_str().is_some_and(|state| state != "OPEN") {
        return None;
    }
    Some(PullRequest {
        number: value["number"].as_u64()?,
        url: value["url"].as_str()?.to_string(),
    })
}

impl Render for ChangesTool {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        self.window = Some(window.window_handle());
        let root = tool_root(&t)
            .id("changes")
            .key_context(TOOL_KEY_CONTEXT)
            .flex()
            .flex_col()
            .size_full()
            .child(self.render_header(cx))
            .children(self.render_comment_bar(cx))
            // The comments' commands from the file list too (the diff takes its own).
            .on_action(
                cx.listener(|this, _: &glint_git_ui::diff::SendComments, _, cx| {
                    this.send_comments(cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_git_ui::diff::DiscardComments, _, cx| {
                    if let Some(store) = this.review_comments() {
                        store.update(cx, |store, cx| store.ask_discard(true, cx));
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_git_ui::diff::AddComment, window, cx| {
                    this.diff
                        .update(cx, |d, cx| d.comment_on_current_change(window, cx));
                }),
            )
            // Across the files, from the list or the diff.
            .on_action(
                cx.listener(|this, _: &glint_git_ui::diff::NextFinding, _, cx| {
                    this.go_to_finding(true, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_git_ui::diff::PreviousFinding, _, cx| {
                    this.go_to_finding(false, cx);
                }),
            );
        if let Some(empty) = self.render_empty() {
            return root
                .track_focus(&self.focus_handle)
                .child(empty)
                .into_any_element();
        }
        let comparison = self.comparison.clone().expect("files to show");
        root.child(self.render_files(&comparison, cx))
            .child(self.render_diff())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_pull_request_is_read_from_the_github_cli() {
        let open = br#"{"number":12,"url":"https://github.com/o/r/pull/12","state":"OPEN"}"#;
        assert_eq!(
            parse_pull_request(open),
            Some(PullRequest {
                number: 12,
                url: "https://github.com/o/r/pull/12".into()
            })
        );
        let merged = br#"{"number":3,"url":"https://github.com/o/r/pull/3","state":"MERGED"}"#;
        assert_eq!(parse_pull_request(merged), None, "only an open one shows");
        assert_eq!(parse_pull_request(b"no pull requests found"), None);
    }

    /// `gh` is found and runs as in a terminal: Homebrew's is on the login shell's `PATH`,
    /// which an app started from Finder or the Dock lacks, and a trusted folder's
    /// repository carries that `PATH` (`GitOptions::path`). A stand-in `gh` only on the
    /// test's "login" `PATH` answers.
    #[cfg(unix)]
    #[test]
    fn gh_is_found_on_the_login_path_of_a_trusted_folder() {
        use std::os::unix::fs::PermissionsExt as _;

        use glint_project::git::{GitOptions, GitPath};

        use glint_tools::test_support::{TempDir, git_options, init_repo};

        let tmp = TempDir::new("changes-gh").expect("temp");
        init_repo(tmp.path()).expect("init");
        let bin = TempDir::new("changes-gh-bin").expect("bin");
        let log = bin.path().join("asked");
        let gh = bin.path().join("gh");
        std::fs::write(
            &gh,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\nprintf '{{\"number\":7,\"url\":\"https://github.com/o/r/pull/7\",\"state\":\"OPEN\"}}'\n",
                log.display()
            ),
        )
        .expect("gh");
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let own = std::env::var_os("PATH").unwrap_or_default();
        let login = std::env::join_paths(
            std::iter::once(bin.path().to_path_buf()).chain(std::env::split_paths(&own)),
        )
        .expect("joins");
        let path = GitPath::new(move || login.clone());
        let repo = |untrusted: bool| {
            Repository::discover_with(
                tmp.path(),
                GitOptions {
                    path: Some(path.clone()),
                    untrusted,
                    ..git_options()
                },
            )
            .expect("discover")
            .expect("a repository")
        };

        // An untrusted folder's `gh` keeps this process's `PATH`. Looked at, not run: the
        // `gh` that `PATH` finds would be the machine's own.
        let untrusted = gh_pr_view(&repo(true), "main");
        assert!(
            untrusted.get_envs().all(|(name, _)| name != "PATH"),
            "an untrusted folder's gh was given a PATH"
        );

        assert_eq!(
            ask_gh(&repo(false), "main"),
            Some(PullRequest {
                number: 7,
                url: "https://github.com/o/r/pull/7".into()
            })
        );
        assert_eq!(
            std::fs::read_to_string(&log).unwrap_or_default(),
            "pr view main --json number,url,state\n"
        );
    }
}
