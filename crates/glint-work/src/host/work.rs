//! The workspace's side of the Work tool and the task panel.
//!
//! - **Reading.** The project's tasks are read off the main thread ([`glint_work_ui::read_snapshot`]):
//!   `glint_tasks::Index` for every copy of every task, then git for each task's branch
//!   (its changes against the base, how far behind it is). A read that comes while one is
//!   on runs once that one is in; the list keeps what it shows until then.
//! - **Following the disk.** A file under the task folder in the main checkout, a task's
//!   `task.md` in a worktree (followed by the watcher), a moved branch, a chat's new state
//!   and a new link each refresh the list.
//! - **The panel follows the tab** in front of the focused island, as Structure follows the
//!   editor: a chat linked to a task, a file in a task's folder or in its branch's worktree.
//! - **Writes** go through `glint_tasks::Index::write`, so they land in the task's live copy
//!   only; links go to the machine's `glint_tasks::Links`.
//! - **The window's own folder.** Work shows the tasks of the window's own folder, whatever tab is
//!   in front. What comes back later runs through [`WorkTasksParts::with_work`], which checks it is
//!   still for this host.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use glint_agent_ui::agent::FolderChats;
use glint_agent_ui::agent::chats_list::{self, Item, Row};
use glint_agent_ui::agent::places;
use glint_project::ProjectEvent;
use glint_settings::Settings;
use glint_settings::settings::GlintSettings;
use glint_tasks::Stage;
use glint_tasks::format::FieldValue;
use glint_tasks::{Change, Config, Index, Links, Place, SectionKind};
use glint_work_ui::new_task::{NewTaskDialog, NewTaskEvent, NewTaskOptions};
use glint_work_ui::{
    BoardFilter, BoardView, BoardViewMode, ChatKey, ChatLinks, Loading, NewTask, SPINNER_DELAY,
    Snapshot, TaskChecks, TaskEntry, WorkEvent, chat_key, read_snapshot,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, FocusHandle, Focusable as _,
    IntoElement as _, Subscription, Task, Window,
};

use super::work_asks::*;
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use glint_base::persistence::SavedBoard;
use glint_base::tools::ToolId;
use glint_tabs::items::markdown_preview::MarkdownPreview;
use glint_tabs::items::tools::AgentItem;
use glint_tabs::items::work::{BoardItem, TaskItem, WorkItem};

/// What the window knows of its folder's tasks.
#[derive(Default)]
pub struct WorkHost {
    /// A read-only snapshot for extensions in a layout with no Work tool.
    panel: Option<PanelSnapshot>,
    /// Which host this is, so work that comes back later finds it ([`WorkTasksParts::with_work`]).
    pub(super) id: u64,
    /// The tasks as last read.
    pub(super) snapshot: Snapshot,
    /// The read in progress.
    pub(super) reading: Option<Task<()>>,
    /// Something changed while reading: read again once it is in.
    pub(super) again: bool,
    /// The first read has come in.
    pub(super) read_once: bool,
    /// The last read found the tasks only in the old default folder `tasks/`, so every command uses
    /// that folder until they are moved.
    pub(super) legacy: bool,
    /// Move Tasks to the New Format was offered, and nothing was moved since.
    old_format: bool,
    /// Started: the window has a Work tool or a task panel.
    pub(super) started: bool,
    /// The machine's links of the project's repository.
    pub(super) links: Option<Links>,
    pub(super) task_sessions: Vec<glint_agent::history::SessionSummary>,
    pub(super) link_write: Option<Task<()>>,
    pub(super) links_revision: u64,
    /// The project's past chats.
    pub(super) past: Option<Entity<FolderChats>>,
    /// The project's open chats that have a session, as last seen: one that goes is a past
    /// chat now, and the past chats are read again so it stays under its task.
    pub(super) live: HashSet<ChatKey>,
    /// The task to select and show once the next read is in (Make Task from Chat, New Task).
    pub(super) show: Option<u32>,
    /// The task picked in the list, shown by the panel until another tab comes in front
    /// (the tab that was in front then).
    pub(super) picked: Option<(u32, Option<EntityId>)>,
    /// The task the panel shows now. A tab that is part of no task (Git, the board, a terminal,
    /// a plain file) keeps it, so the panel does not go blank while the person looks elsewhere.
    pub(super) shown: Option<u32>,
    /// The Research or Spec tab's preview.
    pub(super) preview: Option<(PathBuf, Entity<MarkdownPreview>)>,
    /// How many reads came in (tests).
    pub(super) reads: usize,
    /// The branch tips as last seen (`for-each-ref`), so a git refresh that moved no branch
    /// reads nothing.
    pub(super) refs: Option<String>,
    /// Reading the branch tips.
    pub(super) reading_refs: Option<Task<()>>,
    /// The command that stands in for the agent assembling New Task's form (tests).
    pub(super) assemble_command: Option<String>,
    /// The checks of the tasks' branches, by branch, as last read.
    pub(super) checks: HashMap<String, TaskChecks>,
    /// When the checks were last asked for.
    pub(super) checks_read_at: Option<Instant>,
    /// Reading the checks.
    pub(super) reading_checks: Option<Task<()>>,
    /// The board's view and filter, as the layout keeps them per project.
    pub(super) board: Option<SavedBoard>,
    /// The open New Task dialog.
    pub(super) new_task: Option<NewTaskState>,
    /// The task runner: agents taking tasks.
    pub(super) runner: super::work_runner::Runner,
    /// The templates' schedules.
    pub(super) schedules: super::work_schedule::Schedules,
    /// The window this workspace is in, for chats the runner opens.
    pub(super) window: Option<gpui_kit::AnyWindowHandle>,
    /// The tasks' activity.
    pub(super) activity: super::work_activity::Watch,
    /// The YouTrack issues of the tasks.
    pub(super) issues: super::work_youtrack::Issues,
    pub(super) _subscriptions: Vec<Subscription>,
}

/// The open New Task dialog.
pub(super) struct NewTaskState {
    pub(super) dialog: Entity<NewTaskDialog>,
    /// Whether it was opened from a column (its stage is not remembered then).
    from_column: bool,
    return_focus: Option<FocusHandle>,
    /// Make Task from Chat: the chat linked to the task on Create.
    from_chat: Option<ChatKey>,
    /// The agent assembling the task now; dropping it ends the CLI.
    pub(super) assembling: Option<gpui_kit::Task<()>>,
    /// The issue the task is made from.
    pub(super) issue: Option<super::work_youtrack::ReadIssue>,
    _subscription: Subscription,
}

/// The project's choice of agent for each role: `glint.work.planAgent`, `buildAgent`,
/// `reviewAgent`, and `glint.agent.defaultAgent` behind them.
pub(super) fn role_defaults(
    settings: &glint_settings::settings::GlintSettings,
) -> glint_tasks::roles::RoleDefaults {
    glint_tasks::roles::RoleDefaults {
        plan: settings.work_plan_agent.trim().to_owned(),
        build: settings.work_build_agent.trim().to_owned(),
        review: settings.work_review_agent.trim().to_owned(),
        default: settings.default_agent().as_str().to_owned(),
    }
}

/// The tasks as an extension's panel reads them while Work has not started.
struct PanelSnapshot {
    /// Where a change makes the tasks worth another read. Only a read tells which of the two
    /// places has them, so while it runs both do: a change it may have missed is not lost.
    folders: Vec<PathBuf>,
    /// The last read. It stays until the next one is in, so a panel never goes blank between.
    result: Option<Snapshot>,
    links: ChatLinks,
    /// Something changed since the last read began.
    stale: bool,
    reading: Option<Task<()>>,
}

impl PanelSnapshot {
    /// Whether a change at `path` can change the tasks.
    fn follows(&self, path: &Path) -> bool {
        self.folders
            .iter()
            .any(|folder| path.starts_with(folder) || folder.starts_with(path))
    }
}

/// The tips of the branches, one per line. `None` when git cannot tell.
fn branch_tips(repo: &glint_project::git::Repository) -> Option<String> {
    repo.run([
        "for-each-ref",
        "--format=%(refname) %(objectname)",
        "refs/heads",
    ])
    .ok()
    .map(|out| String::from_utf8_lossy(&out).into_owned())
}

fn read_document_links(links: &mut Links, root: &Path, snapshot: &Snapshot) {
    links.use_documents(
        root.join(&snapshot.folder),
        snapshot
            .tasks
            .iter()
            .filter_map(|e| Some((e.number(), e.task.file.document.clone()?))),
    );
}

fn chat_links(links: Option<&Links>) -> ChatLinks {
    ChatLinks::new(
        links
            .into_iter()
            .flat_map(Links::all)
            .map(|l| (l.agent.clone(), l.session.clone(), l.task)),
    )
}

impl WorkHost {
    /// A panel can use Work's current snapshot or a read made without
    /// starting its runner, history reader or schedule.
    pub fn panel_snapshot(&self) -> Option<&Snapshot> {
        self.tasks_read()
            .or_else(|| self.panel.as_ref()?.result.as_ref())
    }

    /// The links belonging to the same read as the panel's tasks. A
    /// passive read must never take the place of the runner's writable links.
    pub fn panel_chat_links(&self) -> ChatLinks {
        match &self.panel {
            Some(panel) if !self.read_once => panel.links.clone(),
            _ => chat_links(self.links.as_ref()),
        }
    }

    /// Stop an outstanding passive read and forget its result.
    pub fn clear_panel_snapshot(&mut self) {
        self.panel = None;
    }

    /// The tasks may have changed: a panel reads them again, and shows the last ones until then.
    /// Whether there was a passive read to repeat.
    pub fn expire_panel_snapshot(&mut self) -> bool {
        let Some(panel) = &mut self.panel else {
            return false;
        };
        panel.stale = true;
        true
    }

    /// Whether a panel's tasks changed since they were read.
    pub fn panel_snapshot_expired(&self) -> bool {
        !self.started && self.panel.as_ref().is_some_and(|panel| panel.stale)
    }

    /// The tasks of a new window, `window`.
    pub fn new(window: gpui_kit::AnyWindowHandle) -> Self {
        Self {
            id: next_work_id(),
            window: Some(window),
            ..Self::default()
        }
    }

    /// Which host this is: a notification of a task names it, so its click finds the window.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The window the host is in.
    pub fn window(&self) -> Option<gpui_kit::AnyWindowHandle> {
        self.window
    }

    /// The tasks as last read; `None` before the first read is in.
    pub fn tasks_read(&self) -> Option<&Snapshot> {
        self.read_once.then_some(&self.snapshot)
    }

    /// Whether the tasks changed while they were being read, so that the next read is the one
    /// that knows them.
    pub fn reads_again(&self) -> bool {
        self.again
    }
}

/// A new Work host's id.
fn next_work_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What the window asks of Work about the tasks as the window reads, shows and writes them.
pub trait WorkTasks: WorkWindow {
    /// Whether the project's tasks are still in the old default folder `tasks/`, and nobody chose
    /// to keep them there.
    fn has_tasks_to_move(&self) -> bool {
        self.work().legacy
    }

    /// Whether Move Tasks to the New Format, once offered, still has tasks to move.
    fn has_tasks_in_the_old_format(&self) -> bool {
        self.work().old_format
    }

    /// Load the index for an authorized task panel, including in a
    /// workspace which has never shown Work. No agent starts here.
    fn read_panel_tasks(&mut self, cx: &mut Context<Self>) {
        if self.work().started
            || self
                .work()
                .panel
                .as_ref()
                .is_some_and(|panel| panel.reading.is_some() || !panel.stale)
        {
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let repo = self
            .project()
            .and_then(|p| p.read(cx).project().repository().cloned());
        let id = self.work().id;
        let config = self.work_config_unplaced(&self.work_settings(cx).glint, cx);
        let legacy = glint_tasks::place::legacy(config.clone()).folder;
        let folders = vec![root.join(&config.folder), root.join(legacy)];
        let read = cx.background_spawn(async move {
            // Before the tasks: a branch that moves while they are read is seen as moved after.
            let refs = repo.as_ref().and_then(|repo| branch_tips(repo));
            let (config, _) = glint_tasks::place::resolve(&root, config);
            let mut snapshot = read_snapshot(&root, config);
            let mut links =
                glint_settings::paths::data_dir().map(|data| Links::legacy(&data, &root));
            if let Some(links) = &mut links {
                read_document_links(links, &root, &snapshot);
            }
            for task in &snapshot.tasks {
                if let Some(pull) = super::work_runner::saved_pull_request(task) {
                    snapshot
                        .reviews
                        .entry(task.number())
                        .or_default()
                        .pull_request = Some(pull);
                }
            }
            (refs, snapshot, chat_links(links.as_ref()))
        });
        let task = cx.spawn(async move |this, cx| {
            let (refs, snapshot, links) = read.await;
            this.update(cx, |this, cx| {
                let work = this.work_mut();
                if work.id == id
                    && !work.started
                    && let Some(panel) = work.panel.as_mut()
                {
                    if let Some(project) = &snapshot.project {
                        panel.folders = vec![project.join(&snapshot.folder)];
                    }
                    match &mut panel.result {
                        // A failed read keeps the tasks last read, as in Work.
                        Some(last)
                            if snapshot.problem.is_some()
                                && snapshot.tasks.is_empty()
                                && snapshot.folder == last.folder =>
                        {
                            last.problem = snapshot.problem;
                        }
                        _ => {
                            panel.result = Some(snapshot);
                            panel.links = links;
                        }
                    }
                    panel.reading = None;
                    // Tips that moved meanwhile are the ones the next read is about.
                    if !panel.stale {
                        work.refs = refs;
                    }
                    glint_base::panel::sources_changed(cx);
                }
            })
            .ok();
        });
        let (result, links) = self
            .work_mut()
            .panel
            .take()
            .map(|panel| (panel.result, panel.links))
            .unwrap_or_default();
        self.work_mut().panel = Some(PanelSnapshot {
            folders,
            result,
            links,
            stale: false,
            reading: Some(task),
        });
    }

    /// The settings of the window's own folder: the project opened last can belong to another
    /// window. Read once per action so the next one sees edits to a folder whose settings the
    /// app is not watching.
    fn work_settings(&self, cx: &App) -> Arc<Settings> {
        match self.work_root(cx) {
            Some(root) => glint_base::config::settings_for_project(&root, cx),
            None => glint_base::config::settings(cx),
        }
    }

    /// The settings' config before [`glint_tasks::place::resolve`] chose between `.glint/tasks`
    /// and the old `tasks/`.
    fn work_config_unplaced(&self, settings: &GlintSettings, cx: &App) -> Config {
        let mut config = Config::new(&settings.work_folder, &settings.work_also_numbered)
            .with_lessons(&settings.work_lessons);
        if let Some(repo) = self
            .project()
            .and_then(|p| p.read(cx).project().repository().cloned())
        {
            config.git = repo.options().clone();
        }
        // The tasks on other machines, found where the index is read.
        if let Some(root) = self.work_root(cx) {
            config.machine_source = Self::machine_source(settings, &root);
        }
        config
    }

    /// Starts reading the tasks the first time the window has a Work tool or a task panel,
    /// and feeds new ones what is known.
    fn feed_work(&mut self, cx: &mut Context<Self>) {
        if !self.has_work_tools(cx) {
            return;
        }
        let settings = &self.work_settings(cx).glint;
        if self.start_work_with(settings, cx) {
            self.push_work_snapshot(settings, cx);
            self.push_work_chats_with(settings, cx);
        }
    }

    /// Starts following the project's tasks, chats and links, once: for the tools, and for
    /// the Work commands, which work without them. Whether there is a project to follow.
    fn start_work(&mut self, cx: &mut Context<Self>) -> bool {
        if self.work().started {
            return self.work_root(cx).is_some();
        }
        self.start_work_with(&self.work_settings(cx).glint, cx)
    }

    /// The settings changed: the loose chats show or go at once; the folder and the
    /// numbering are read again.
    fn work_settings_changed(&mut self, cx: &mut Context<Self>) {
        if self.work_mut().expire_panel_snapshot() {
            glint_base::panel::sources_changed(cx);
        }
        if !self.work().started {
            return;
        }
        let settings = &self.work_settings(cx).glint;
        let loose = settings.work_loose_chats;
        for item in self.items_of::<WorkItem>(cx) {
            let list = item.read(cx).list().clone();
            list.update(cx, |list, cx| list.set_loose_chats(loose, cx));
        }
        self.read_work_with(settings, cx);
        self.run_queue(cx);
    }

    /// git was read again: the tasks are read again only if a branch moved, which one
    /// `for-each-ref` tells (a saved file changes git's status, not the tasks' branches).
    fn work_git_changed(&mut self, cx: &mut Context<Self>) {
        if (!self.work().started && self.work().panel.is_none())
            || self.work().reading_refs.is_some()
        {
            return;
        }
        let Some(repo) = self
            .project()
            .and_then(|p| p.read(cx).project().repository().cloned())
        else {
            return;
        };
        let read = cx.background_spawn(async move { branch_tips(&repo) });
        let work_id = self.work().id;
        self.work_mut().reading_refs = Some(cx.spawn(async move |this, cx| {
            let refs = read.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().reading_refs = None;
                    if refs.is_some() && refs != this.work().refs {
                        let first = this.work().refs.is_none();
                        this.work_mut().refs = refs;
                        // The first answer only records the tips: the tasks were just read.
                        if this.work().started {
                            if !first {
                                this.read_work(cx);
                            }
                        } else if let Some(panel) = &mut this.work_mut().panel
                            // A panel's read records the tips itself, once it is in.
                            && (!first || panel.reading.is_some())
                        {
                            panel.stale = true;
                            glint_base::panel::sources_changed(cx);
                        }
                    }
                })
            })
            .ok();
        }));
    }

    /// Forgets the previous project's tasks (another folder was opened).
    fn work_project_changed(&mut self, cx: &mut Context<Self>) {
        // The window stays the same; the runner's chats of the old project keep working
        // where they are and are no longer the runner's.
        let window = self.work().window;
        glint_agent_ui::agent::chats_list::set_task_gates(cx.entity_id().as_u64(), 0, cx);
        places::set_task_places(cx.entity_id().as_u64(), HashMap::new(), cx);
        *self.work_mut() = WorkHost {
            id: next_work_id(),
            window,
            ..WorkHost::default()
        };
        self.feed_work(cx);
    }

    /// Reads the tasks again, off the main thread; a read in progress reads again once in.
    fn read_work(&mut self, cx: &mut Context<Self>) {
        self.read_work_with(&self.work_settings(cx).glint, cx);
    }

    /// How many reads of the tasks came in (tests wait for the next one).
    fn work_reads(&self) -> usize {
        self.work().reads
    }

    /// The tasks as last read.
    fn work_snapshot(&self) -> &Snapshot {
        &self.work().snapshot
    }

    /// A change on disk: one under a task folder, or a followed `task.md`, reads the tasks
    /// again.
    fn work_files_changed(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        if let Some(panel) = self.work().panel.as_ref()
            && events.iter().any(|e| {
                e.paths().iter().any(|path| panel.follows(path))
                    || matches!(e, ProjectEvent::GitStateChanged)
            })
        {
            self.work_mut().expire_panel_snapshot();
            glint_base::panel::sources_changed(cx);
        }
        if !self.work().started {
            return;
        }
        let settings = &self.work_settings(cx).glint;
        let folder = self.work_config_with(settings, cx).folder;
        let marker: Vec<std::ffi::OsString> = folder
            .components()
            .map(|c| c.as_os_str().to_owned())
            .collect();
        let touches = |path: &Path| {
            let parts: Vec<std::ffi::OsString> = path
                .components()
                .map(|c| c.as_os_str().to_owned())
                .collect();
            !marker.is_empty() && parts.windows(marker.len()).any(|w| w == marker.as_slice())
        };
        let any = events.iter().any(|event| match event {
            ProjectEvent::Created { path, .. }
            | ProjectEvent::Modified { path }
            | ProjectEvent::Removed { path, .. } => touches(path),
            ProjectEvent::Renamed { from, to, .. } => touches(from) || touches(to),
            _ => true,
        });
        if any {
            self.read_work_with(settings, cx);
        }
    }

    /// The chats of the project, as the Work tool lists them: open and past alike by when the
    /// person last wrote in each, as Chats does ([`chats_list::in_place`]).
    fn work_chats(&self, cx: &App) -> Vec<Row> {
        let Some(root) = self.work_root(cx) else {
            return Vec::new();
        };
        let registry = chats_list::chats_read(cx);
        let past_row = |summary: &glint_agent::history::SessionSummary| match registry {
            Some(chats) => chats.past_row(summary, &root),
            None => Row::past(summary, &root),
        };
        let mut live = Vec::new();
        let mut snapshots = Vec::new();
        if let Some(chats) = registry {
            for chat in chats.live() {
                let Some(snapshot) = chats.snapshot(&chat) else {
                    continue;
                };
                // The main chat hands work out and is no task's.
                if snapshot.blank
                    || snapshot.main.is_some()
                    || snapshot.project.as_deref() != Some(root.as_path())
                {
                    continue;
                }
                live.push(chats.row(&chat, snapshot));
                snapshots.push(snapshot.clone());
            }
        }
        let mut past: Vec<Row> = self
            .work()
            .past
            .as_ref()
            .map(|past| past.read(cx).sessions().iter().map(past_row).collect())
            .unwrap_or_default();
        for summary in &self.work().task_sessions {
            if !past.iter().any(|r| {
                r.agent == summary.agent && r.session.as_deref() == Some(summary.id.as_str())
            }) {
                past.push(past_row(summary));
            }
        }
        let open: Vec<&chats_list::Snapshot> = snapshots.iter().collect();
        live.extend(chats_list::not_open(past, &open));
        chats_list::in_place(live)
            .into_iter()
            .filter_map(|row| detached(row, &root))
            .collect()
    }

    /// Which chat belongs to which task.
    fn chat_links(&self) -> ChatLinks {
        chat_links(self.work().links.as_ref())
    }

    /// Hands the lists the project's chats and the links, and the panel its task again.
    fn push_work_chats(&mut self, cx: &mut Context<Self>) {
        if !self.work().started {
            return;
        }
        self.push_work_chats_with(&self.work_settings(cx).glint, cx);
    }

    /// The task of the tab in front: a chat linked to a task, a file in a task's folder or
    /// in its branch's worktree.
    fn task_in_front(&self, cx: &App) -> Option<u32> {
        let item = self.front_item(cx)?;
        // The board in front: its selected card.
        if let Ok(board) = item.to_any_entity().downcast::<BoardItem>() {
            return board.read(cx).board().read(cx).selected();
        }
        if let Ok(agent) = item.to_any_entity().downcast::<AgentItem>() {
            let view = agent.read(cx).tool().read(cx);
            let key: ChatKey = (
                view.agent().as_str().to_owned(),
                view.known_session()?.to_owned(),
            );
            return self.chat_links().task_of(&key);
        }
        let path = item.project_path(cx).or_else(|| item.status_path(cx))?;
        self.work().snapshot.task_of_path(&path)
    }

    /// Shows the task of the tab in front in every panel, and selects its row in the lists. A
    /// tab that is part of no task keeps the task shown before.
    fn sync_task(&mut self, cx: &mut Context<Self>) {
        if !self.work().started {
            return;
        }
        self.sync_task_with(&self.work_settings(cx).glint, cx);
    }

    /// Does what the person asked for in the Work tool or the panel.
    fn on_work_event(&mut self, event: WorkEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            WorkEvent::OpenChat(row) => {
                if let Item::Live(chat) = &row.item
                    && let Some(number) = self
                        .work()
                        .runner
                        .machines
                        .chat_sessions
                        .get(&chat.entity_id())
                        .map(|session| session.number)
                {
                    self.away_seen(number, cx);
                }
                self.open_work_chat(&row, window, cx)
            }
            WorkEvent::TakeFromYouTrack => self.take_from_youtrack(window, cx),
            WorkEvent::UpdateIssue(number) => self.update_issue(number, cx),
            WorkEvent::Worktree(number, action) => self.worktree_action(number, action, cx),
            WorkEvent::SetMachine(number, value) => self.set_task_machine(number, value, cx),
            WorkEvent::MoveTask(number, to) => self.set_task_machine(number, to, cx),
            WorkEvent::RetryMove(number) => self.retry_move(number, cx),
            WorkEvent::FixTask(number) => self.fix_task(number, cx),
            WorkEvent::OpenFixer(number) => self.open_fixer(number, window, cx),
            WorkEvent::RetryStep(number) => self.retry_step(number, cx),
            WorkEvent::KeepHere(number) => self.keep_here(number, cx),
            WorkEvent::OpenFile(path) => {
                self.open_path(&path, OpenMode::Permanent, None, window, cx)
            }
            WorkEvent::OpenTaskFile(number) => self.open_task_file(number, window, cx),
            WorkEvent::Move(number, stage) => {
                if self.refuse_template_move(number, Some(stage), cx) {
                    return;
                }
                // As the drag does: Review to Done merges, Plan to In Progress approves.
                if !self.gate_move(number, stage, cx) {
                    self.write_task(number, Change::Stage(stage), cx)
                }
            }
            // Autostart of a loop is its Stop and Continue.
            WorkEvent::SetAutostart(number, on)
                if self
                    .work()
                    .snapshot
                    .task(number)
                    .is_some_and(glint_work_ui::rounds::decides) =>
            {
                if on {
                    self.start_task(number, cx)
                } else {
                    self.stop_task(number, cx)
                }
            }
            WorkEvent::SetAutostart(number, on) => self.write_task(
                number,
                Change::Field("autostart".into(), FieldValue::Bool(on)),
                cx,
            ),
            WorkEvent::Add(number, kind, text) => {
                let change = match kind {
                    SectionKind::Decisions => Change::Decision(text),
                    SectionKind::PainPoints => Change::PainPoint(text),
                    SectionKind::OpenQuestions => Change::OpenQuestion(text),
                };
                self.write_task(number, change, cx)
            }
            WorkEvent::Link { chat, task } => self.link_chat(&chat, Some(task), cx),
            WorkEvent::Unlink(chat) => self.link_chat(&chat, None, cx),
            WorkEvent::MakeTask(row) => self.make_task_from_chat(&row, window, cx),
            WorkEvent::PickChat(task) => {
                self.open_work_picker(super::work_picker::Pick::ChatFor(task), window, cx)
            }
            WorkEvent::PickTask(row) => {
                if let Some(key) = chat_key(&row) {
                    self.open_work_picker(super::work_picker::Pick::TaskFor(key), window, cx)
                }
            }
            WorkEvent::NewTask => self.open_new_task(None, window, cx),
            WorkEvent::NewTaskIn(stage) => self.open_new_task(stage, window, cx),
            WorkEvent::OpenTask(number) => self.open_task(number, window, cx),
            WorkEvent::Arrange {
                task,
                stage,
                column,
                places,
            } => {
                if self.refuse_template_move(task, stage, cx) {
                    return;
                }
                self.arrange(task, stage, column, places, cx)
            }
            WorkEvent::CannotMove(why) => self.notify(Notification::info(why), cx),
            WorkEvent::OpenBoard => self.open_board(window, cx),
            WorkEvent::PickLooseChat => {
                self.open_work_picker(super::work_picker::Pick::LooseChat, window, cx)
            }
            WorkEvent::BoardChanged => {
                self.remember_board(cx);
                self.schedule_save(cx);
            }
            WorkEvent::Reveal(path) => self.reveal_in_files(&path, window, cx),
            WorkEvent::CopyPath(path) => cx.write_to_clipboard(
                gpui_kit::ClipboardItem::new_string(path.display().to_string()),
            ),
            WorkEvent::OpenDiff { task, path } => self.open_task_diff(task, &path, window, cx),
            WorkEvent::OpenAllChanges(worktree) => {
                self.open_worktree_changes(&worktree, None, window, cx)
            }
            WorkEvent::FindIssues(worktree) => {
                self.find_issues(&worktree.clone(), Some(worktree), window, cx)
            }
            WorkEvent::OpenWork => self.focus_tool(ToolId::Work, window, cx),
            WorkEvent::GroupsChanged => self.schedule_save(cx),
            WorkEvent::Selected(number) => {
                self.work_mut().picked = Some((number, self.front_item_id(cx)));
                self.sync_task(cx);
            }
            WorkEvent::ShowTask(number, focus) => self.show_task_panel(number, focus, window, cx),
            WorkEvent::SetRole(number, role, agent) => {
                let changes = self.role_changes(number, role, agent);
                self.write_task_changes(number, changes, cx)
            }
            WorkEvent::ShowDocument(path) => self.show_task_document(path, window, cx),
            WorkEvent::ApprovePlan(number) => self.approve_plan(number, cx),
            WorkEvent::BackToResearch(number, text) => self.back_to_research(number, &text, cx),
            WorkEvent::MergeTask(number) => self.merge_task(number, cx),
            WorkEvent::SendBack(number, text) => self.send_back(number, &text, cx),
            WorkEvent::SetEvery(number, every) => self.set_every(number, every, cx),
            WorkEvent::SetGate(number, gate) => self.set_gate(number, gate, cx),
            WorkEvent::RunNow(number) => self.run_template_now(number, cx),
            WorkEvent::PauseSchedule(number, pause) => self.pause_schedule(number, pause, cx),
            WorkEvent::OpenSetting(key) => self.open_settings_json(false, Some(key), window, cx),
            WorkEvent::SetRoleSetting(key, agent) => self.set_role_setting(key, agent, cx),
            WorkEvent::StartLoop(number, check, rounds) => {
                self.start_loop(number, check, rounds, cx)
            }
            WorkEvent::SetLoopRounds(number, rounds) => self.set_loop_rounds(number, rounds, cx),
            WorkEvent::TurnLoopOff(number) => self.turn_loop_off(number, cx),
            WorkEvent::CheckNow(number) => self.check_loop_now(number, cx),
            WorkEvent::StartTask(number) => self.start_task(number, cx),
            WorkEvent::StopTask(number) => self.stop_task(number, cx),
            WorkEvent::KeepLesson(number, line) => self.settle_lesson(number, line, true, cx),
            WorkEvent::SkipLesson(number, line) => self.settle_lesson(number, line, false, cx),
            WorkEvent::FindingToTask(number, finding) => self.finding_to_task(number, finding, cx),
        }
    }

    /// A click on a task: it is picked and the panel shows it. `focus` (a double click, Enter)
    /// gives the panel the keyboard; else the keyboard stays where it is.
    fn show_task_panel(
        &mut self,
        number: u32,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if focus {
            self.focus_tool(ToolId::Task, window, cx);
        } else {
            self.reveal_tool(ToolId::Task, window, cx);
        }
        self.work_mut().picked = Some((number, self.front_item_id(cx)));
        self.sync_task(cx);
    }

    /// The command ids of the Work category.
    fn run_work_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !id.starts_with("glint.work.") {
            return false;
        }
        // New Task starts Work with the same settings it uses for the dialog.
        if id == "glint.work.newTask" {
            self.open_new_task(None, window, cx);
            return true;
        }
        // The commands work without the tools: the tasks are followed from the first one.
        self.start_work(cx);
        if self.run_youtrack_command(id, window, cx) {
            return true;
        }
        let needs_tasks = matches!(id, "glint.work.openTaskFile" | "glint.work.linkChat");
        if needs_tasks && !self.work().read_once {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Reading the project's tasks. Run the command again in a moment."
                )),
                cx,
            );
            return true;
        }
        match id {
            "glint.work.focus" => self.focus_tool(ToolId::Work, window, cx),
            "glint.work.showTask" => {
                self.focus_tool(ToolId::Task, window, cx);
                self.sync_task(cx);
            }
            "glint.work.openBoard" => self.open_board(window, cx),
            "glint.work.moveToNextStage"
            | "glint.work.moveToPreviousStage"
            | "glint.work.moveUp"
            | "glint.work.moveDown" => {
                let Some(board) = self.board_in_front(window, cx) else {
                    self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "Open the board first."
                        )),
                        cx,
                    );
                    return true;
                };
                board.update(cx, |board, cx| match id {
                    "glint.work.moveToNextStage" => board.move_selected_stage(false, cx),
                    "glint.work.moveToPreviousStage" => board.move_selected_stage(true, cx),
                    "glint.work.moveUp" => board.move_selected_place(true, cx),
                    _ => board.move_selected_place(false, cx),
                });
            }
            "glint.work.filterWaiting" | "glint.work.groupBy" => {
                let Some(board) = self.board_in_front(window, cx) else {
                    self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "Open the board first."
                        )),
                        cx,
                    );
                    return true;
                };
                board.update(cx, |board, cx| {
                    if id == "glint.work.filterWaiting" {
                        board.toggle_waiting(cx);
                    } else {
                        use glint_work_ui::board::{BoardViewMode, GroupBy};
                        let next = match board.group_by() {
                            GroupBy::Turn => GroupBy::Stage,
                            GroupBy::Stage => GroupBy::Turn,
                        };
                        board.set_group_by(next, cx);
                        board.set_mode(BoardViewMode::List, cx);
                    }
                });
            }
            "glint.work.setStage" => {
                if let Some(n) = self
                    .board_in_front(window, cx)
                    .and_then(|b| b.read(cx).selected())
                    .or(self.work().shown)
                    .or_else(|| self.task_in_front(cx))
                {
                    self.open_work_picker(super::work_picker::Pick::StageFor(n), window, cx);
                }
            }
            "glint.work.convertTasks" | "glint.work.restoreTasks" => {
                let Some(root) = self.work_root(cx) else {
                    return true;
                };
                let Some(data) = glint_settings::paths::data_dir() else {
                    return true;
                };
                let config = self.work_config(cx);
                let restore = id == "glint.work.restoreTasks";
                let work_id = self.work().id;
                let job = cx.background_spawn(async move {
                    if restore {
                        glint_tasks::json::restore(&root.join(config.folder))
                    } else {
                        glint_tasks::json::convert_project(
                            &root,
                            &config,
                            &Links::open(&data, &root),
                        )
                        .map(Some)
                    }
                });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    this.update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| {
                            let locale = glint_ui::locale(cx);
                            if result.is_ok() && !restore {
                                this.work_mut().old_format = false;
                            }
                            let said = match (result, restore) {
                                (Ok(count), true) => restored(count, locale),
                                (Ok(count), false) => converted(count.unwrap_or(0), locale),
                                (Err(error), _) => Notification::error(error.to_string()),
                            };
                            this.notify(said, cx);
                            this.read_work(cx);
                        })
                    })
                    .ok();
                })
                .detach();
            }
            // Old tasks found in `tasks/`: moved into `.glint`, or kept there.
            "glint.work.moveTasksIntoGlint" => {
                let Some(root) = self.work_root(cx) else {
                    return true;
                };
                let config = self.work_config_unplaced(&self.work_settings(cx).glint, cx);
                let git = config.git.clone();
                let work_id = self.work().id;
                let job = cx.background_spawn(async move {
                    // Said after the move only when git had the old tasks: then it shows them
                    // as deleted until that is committed.
                    let tracked = glint_project::git::Repository::discover_with(&root, git.clone())
                        .ok()
                        .flatten()
                        .and_then(|repo| {
                            repo.run(["ls-files", "--", glint_tasks::LEGACY_FOLDER])
                                .ok()
                        })
                        .is_some_and(|out| !out.is_empty());
                    let moved = glint_tasks::place::move_into_glint(&root)?;
                    let old_format = glint_tasks::place::old_format_left(&root, &config);
                    Ok::<_, glint_tasks::Error>((moved, tracked, old_format))
                });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    this.update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| {
                            match result {
                                Ok((_, tracked, old_format)) => {
                                    let locale = glint_ui::locale(cx);
                                    let mut done = Notification::success(glint_l10n::tr!(
                                        locale,
                                        "Moved the tasks to .glint/tasks."
                                    ));
                                    if tracked {
                                        done = done.message(glint_l10n::tr!(
                                            locale,
                                            "Nothing was committed: git shows the old tasks/ files as deleted until you commit that."
                                        ));
                                    }
                                    this.notify(done, cx);
                                    // The old-format notice waited for the move.
                                    if old_format {
                                        this.notify_old_format(cx);
                                    }
                                }
                                Err(error) => {
                                    this.notify(Notification::error(error.to_string()), cx);
                                }
                            }
                            this.read_work(cx);
                        })
                    })
                    .ok();
                })
                .detach();
            }
            "glint.work.keepTasksFolder" => {
                let Some(root) = self.work_root(cx) else {
                    return true;
                };
                // The lessons stay beside the kept tasks too, or they would move to a file in
                // `.glint` that nobody has written.
                let lessons = self.work_settings(cx).glint.work_lessons.clone();
                let mut keys = vec![("glint.work.folder", glint_tasks::LEGACY_FOLDER)];
                if lessons.trim() == glint_tasks::roles::DEFAULT_LESSONS {
                    keys.push(("glint.work.lessons", glint_tasks::roles::LEGACY_LESSONS));
                }
                for (key, value) in keys {
                    if let Err(error) = glint_base::config::write_project_setting(
                        &root,
                        key,
                        serde_json::json!(value),
                        cx,
                    ) {
                        self.notify(Notification::error(error.to_string()), cx);
                        break;
                    }
                }
                self.read_work(cx);
            }
            "glint.work.importSpecs" => self.import_specs(cx),
            "glint.work.removeDoneWorktrees" => self.remove_done_worktrees(cx),
            // Where a task runs: the task in front, else the one shown.
            "glint.work.chooseMachine" | "glint.work.moveTask" => {
                let Some(number) = self.task_in_front(cx).or(self.work().shown) else {
                    self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "This tab is not part of a task."
                        )),
                        cx,
                    );
                    return true;
                };
                if self.work_settings(cx).glint.machines.is_empty() {
                    let why = glint_l10n::tr!(
                        glint_ui::locale(cx),
                        "No other machine is set up: add one in Machines."
                    );
                    self.notify(Notification::info(why), cx);
                    return true;
                }
                let moving = id == "glint.work.moveTask" || self.task_started(number);
                if moving && let Some(why) = self.move_refused(number, cx) {
                    self.notify(Notification::info(why), cx);
                    return true;
                }
                self.open_work_picker(
                    super::work_picker::Pick::MachineFor(number, moving),
                    window,
                    cx,
                );
            }
            "glint.work.runNow"
            | "glint.work.pauseSchedule"
            | "glint.work.resumeSchedule"
            | "glint.work.makeRecurring" => self.schedule_command(id, window, cx),
            "glint.work.openLessons" => self.open_lessons(window, cx),
            // The open task's review: the panel knows its lessons and findings.
            "glint.work.keepAllLessons" | "glint.work.moveFindingToTask" => {
                self.sync_task(cx);
                let keep = id == "glint.work.keepAllLessons";
                let mut done = false;
                for item in self.items_of::<TaskItem>(cx) {
                    let panel = item.read(cx).panel().clone();
                    done |= panel.update(cx, |panel, cx| {
                        if keep {
                            panel.keep_all_lessons(cx)
                        } else {
                            panel.move_owner_finding(cx)
                        }
                    });
                }
                if !done {
                    let why = if keep {
                        glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "The task has no lessons waiting for you."
                        )
                    } else {
                        glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "The task has no finding only you can close."
                        )
                    };
                    self.notify(Notification::info(why), cx);
                }
            }
            "glint.work.approvePlan"
            | "glint.work.backToResearch"
            | "glint.work.mergeTask"
            | "glint.work.sendBack"
            | "glint.work.startTask"
            | "glint.work.stopTask"
            | "glint.work.fixTask"
            | "glint.work.retryStep"
            | "glint.work.openFixer"
            | "glint.work.startLoop"
            | "glint.work.checkNow"
            | "glint.work.turnLoopOff" => {
                let Some(number) = self.task_in_front(cx).or(self.work().shown) else {
                    self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "This tab is not part of a task."
                        )),
                        cx,
                    );
                    return true;
                };
                match id {
                    "glint.work.approvePlan" => self.approve_plan(number, cx),
                    "glint.work.mergeTask" => self.merge_task(number, cx),
                    "glint.work.startTask" => self.start_task(number, cx),
                    "glint.work.stopTask" => self.stop_task(number, cx),
                    "glint.work.fixTask" => self.fix_task(number, cx),
                    "glint.work.retryStep" => self.retry_step(number, cx),
                    "glint.work.openFixer" => self.open_fixer(number, window, cx),
                    "glint.work.startLoop" => self.start_loop_command(number, window, cx),
                    "glint.work.checkNow" => self.check_loop_command(number, window, cx),
                    "glint.work.turnLoopOff" => self.turn_loop_off(number, cx),
                    // Both ask for words: the panel's field under the gate card.
                    _ => {
                        self.focus_tool(ToolId::Task, window, cx);
                        self.sync_task(cx);
                        let field = if id == "glint.work.sendBack" {
                            glint_work_ui::GateField::SendBack
                        } else {
                            glint_work_ui::GateField::BackToResearch
                        };
                        for item in self.items_of::<TaskItem>(cx) {
                            let panel = item.read(cx).panel().clone();
                            panel.update(cx, |panel, cx| panel.open_gate_field(field, window, cx));
                        }
                    }
                }
            }
            "glint.work.openTaskFile" => match self.task_in_front(cx) {
                Some(number) => self.open_task_file(number, window, cx),
                None => self.notify(
                    Notification::info(glint_l10n::tr!(
                        glint_ui::locale(cx),
                        "This tab is not part of a task."
                    )),
                    cx,
                ),
            },
            "glint.work.makeTaskFromChat" | "glint.work.linkChat" | "glint.work.unlinkChat" => {
                let Some(row) = self.chat_in_front_row(cx) else {
                    self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "Bring a chat to the front first."
                        )),
                        cx,
                    );
                    return true;
                };
                let Some(key) = chat_key(&row) else {
                    self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "The chat has no session yet: send it a message first."
                        )),
                        cx,
                    );
                    return true;
                };
                let task = self.chat_links().task_of(&key);
                match id {
                    "glint.work.makeTaskFromChat" if task.is_none() => {
                        self.make_task_from_chat(&row, window, cx)
                    }
                    "glint.work.makeTaskFromChat" => self.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "The chat already belongs to a task."
                        )),
                        cx,
                    ),
                    "glint.work.linkChat" => {
                        self.open_work_picker(super::work_picker::Pick::TaskFor(key), window, cx)
                    }
                    _ => self.link_chat(&key, None, cx),
                }
            }
            _ => return false,
        }
        true
    }

    /// "Work: Open Board": the window's board in the centre, brought to the front when it is open
    /// already.
    fn open_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing) = self.items_of::<BoardItem>(cx).into_iter().next() {
            self.focus_item(existing.entity_id(), window, cx);
            return;
        }
        let item = self.new_board_item(window, cx);
        self.add_board(item, window, cx);
    }

    /// A board with the project's remembered view and filter, fed what is known.
    fn new_board_item(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<BoardItem> {
        let item = cx.new(|cx| BoardItem::new(window, cx));
        let board = item.read(cx).board().clone();
        if let Some(saved) = self.work().board.clone() {
            board.update(cx, |board, cx| {
                board.set_mode(BoardViewMode::from_id(&saved.view), cx);
                let filter = BoardFilter {
                    text: saved.filter.clone(),
                    agent: saved.agent.clone(),
                    stage: saved.stage.as_deref().and_then(Stage::parse),
                    waiting: saved.waiting,
                    machine: None,
                };
                board.set_filter(filter, window, cx);
                board.set_group_by(glint_work_ui::board::GroupBy::from_id(&saved.group_by), cx);
            });
        }
        if self.start_work(cx) {
            let places = self.work_places();
            let chats = self.work_chats(cx);
            let links = self.chat_links();
            let snapshot = self.work().read_once.then(|| self.work().snapshot.clone());
            board.update(cx, |board, cx| {
                board.set_places(places, cx);
                board.set_chats(chats, links, cx);
                if let Some(snapshot) = snapshot {
                    board.set_snapshot(snapshot, cx);
                }
            });
        }
        item
    }

    /// The board's view and filter, as the layout keeps them.
    fn saved_board(&self) -> Option<SavedBoard> {
        self.work().board.clone()
    }

    /// The board's view and filter from a saved layout.
    fn restore_saved_board(&mut self, saved: Option<SavedBoard>) {
        self.work_mut().board = saved;
    }

    /// New Task: the dialog, on `stage` when it came from a column's "+", else on the stage chosen
    /// last. The number the task will get is read off the main thread.
    fn open_new_task(&mut self, stage: Option<Stage>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Open a folder to make tasks in."
                )),
                cx,
            );
            return;
        };
        let settings = self.work_settings(cx);
        self.start_work_with(&settings.glint, cx);
        self.close_new_task(window, cx);
        self.close_popup(window, cx);
        let config = self.work_config_with(&settings.glint, cx);
        let roles = role_defaults(&settings.glint);
        let assembler = self.assembler(&settings.glint, cx).0.name();
        let machines = if settings.glint.machines.is_empty() {
            Vec::new()
        } else {
            self.machine_choices(None, false, cx)
        };
        let locale = glint_ui::locale(cx);
        let options = NewTaskOptions {
            stage: stage.or(self.last_new_task_stage()).unwrap_or(Stage::Inbox),
            stage_chosen: stage.is_some(),
            agents: agent_choices(&settings.glint),
            roles,
            autostart: settings.glint.work_autostart,
            config: config.clone(),
            assembler,
            auto: self.auto_for_a_new_task(&settings.glint),
            roles_config: Self::roles_config(&settings.glint),
            machines: machines.into_iter().map(|row| row.pick(locale)).collect(),
        };
        let youtrack = crate::youtrack::address_of(&settings.glint);
        let dialog = cx.new(|cx| {
            let mut dialog = NewTaskDialog::new(options, window, cx);
            dialog.set_youtrack(youtrack);
            dialog
        });
        let return_focus = window.focused(cx);
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            |this, _, event: &NewTaskEvent, window, cx| match event {
                NewTaskEvent::Assemble(prompt) => this.assemble_task(prompt.clone(), window, cx),
                NewTaskEvent::StopAssembling => {
                    if let Some(state) = this.work_mut().new_task.as_mut() {
                        state.assembling = None;
                    }
                }
                NewTaskEvent::ReadIssue(id) => this.read_new_task_issue(id.clone(), window, cx),
                NewTaskEvent::TakeFromYouTrack => this.take_from_youtrack(window, cx),
                NewTaskEvent::Create(new) => this.create_task(new.clone(), window, cx),
                NewTaskEvent::Cancel => this.close_new_task(window, cx),
            },
        );
        dialog.update(cx, |dialog, cx| dialog.focus_first(window, cx));
        self.work_mut().new_task = Some(NewTaskState {
            dialog: dialog.clone(),
            from_column: stage.is_some(),
            return_focus,
            from_chat: None,
            assembling: None,
            issue: None,
            _subscription: subscription,
        });
        let next = cx.background_spawn(async move { glint_tasks::next_number(&root, &config) });
        cx.spawn(async move |_, cx| {
            if let Ok(next) = next.await {
                dialog.update(cx, |dialog, cx| dialog.set_next(next, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// Stands `command` in for the agent that assembles New Task's form (tests): run by the
    /// shell with the question on stdin, its output the answer.
    #[doc(hidden)]
    fn set_assemble_command(&mut self, command: Option<String>) {
        self.work_mut().assemble_command = command;
    }

    /// The open New Task dialog (tests).
    fn new_task_dialog(&self) -> Option<&Entity<NewTaskDialog>> {
        self.work().new_task.as_ref().map(|s| &s.dialog)
    }

    /// The open New Task dialog, unless the picker of issues opened from it is in its place.
    fn render_new_task(&self) -> Option<AnyElement> {
        // Take from YouTrack…, opened from it, is in its place.
        if self.youtrack_picker().is_some() {
            return None;
        }
        let state = self.work().new_task.as_ref()?;
        Some(state.dialog.clone().into_any_element())
    }
}

impl<W: WorkWindow> WorkTasks for W {}

/// What Work's own files share of the tasks as the window reads, shows and writes them.
pub(super) trait WorkTasksParts: WorkWindow {
    /// The settings' task folder and numbering, with the project's git options.
    fn work_config(&self, cx: &App) -> Config {
        self.work_config_with(&self.work_settings(cx).glint, cx)
    }

    fn work_config_with(&self, settings: &GlintSettings, cx: &App) -> Config {
        let config = self.work_config_unplaced(settings, cx);
        // Where the last read found the tasks: the disk is read off this thread.
        if self.work().legacy {
            glint_tasks::place::legacy(config)
        } else {
            config
        }
    }

    /// The folder whose tasks Work shows: the window's own.
    fn work_root(&self, cx: &App) -> Option<PathBuf> {
        self.root(cx)
    }

    /// Runs `f` when Work is still that of host `id`: what comes back later (a read, a runner's
    /// step, a chat that changed) is dropped once the window shows another folder.
    fn with_work<R>(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> Option<R> {
        (self.work().id == id).then(|| f(self, cx))
    }

    /// Whether the window shows a Work tool or a task panel.
    fn has_work_tools(&self, cx: &App) -> bool {
        !self.items_of::<WorkItem>(cx).is_empty()
            || !self.items_of::<TaskItem>(cx).is_empty()
            || !self.items_of::<BoardItem>(cx).is_empty()
    }

    /// The machine's order of the board's cards.
    fn work_places(&self) -> Vec<u32> {
        self.work()
            .links
            .as_ref()
            .map(|links| links.places().to_vec())
            .unwrap_or_default()
    }

    fn start_work_with(&mut self, glint: &GlintSettings, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.work_root(cx) else {
            return false;
        };
        if !self.work().started {
            // A panel shows the tasks it has until Work's own first read is in.
            self.work_mut().started = true;
            let registry = chats_list::chats(cx);
            let owner = cx.entity_id().as_u64();
            let codex = Some(glint.agent_codex_path.clone().unwrap_or_default());
            let cursor = Some(glint.agent_cursor_path.clone().unwrap_or_default());
            let past = cx.new(|cx| FolderChats::new(root.clone(), codex, cursor, cx));
            let id = self.work().id;
            let subscriptions = vec![
                cx.observe(&registry, move |this, _, cx| {
                    this.with_work(id, cx, |this, cx| {
                        this.read_ended_chats(cx);
                        this.push_work_chats(cx);
                    });
                }),
                cx.observe(&past, move |this, _, cx| {
                    this.with_work(id, cx, |this, cx| this.push_work_chats(cx));
                }),
                // A closed window's gates no longer count in the title bar and the badge.
                // Nor do its tasks take places on another machine that anyone counts.
                cx.on_release(move |_, cx| {
                    chats_list::set_task_gates(owner, 0, cx);
                    places::set_task_places(owner, HashMap::new(), cx);
                }),
            ];
            self.work_mut()._subscriptions = subscriptions;
            self.work_mut().past = Some(past);
            let data = glint_settings::paths::data_dir();
            self.work_mut().links = data.map(|data| Links::legacy(&data, &root));
            self.read_work_with(glint, cx);
        }
        true
    }

    /// An edit to the task folder can leave old cards on screen until the next action.
    /// Refresh instead of applying an old card's number to a different set of tasks.
    fn work_folder_changed(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) -> bool {
        let mut wanted = Config::new(&settings.work_folder, &[]);
        if self.work().legacy {
            wanted = glint_tasks::place::legacy(wanted);
        }
        if self.work().read_once && self.work().snapshot.folder != wanted.folder {
            self.read_work_with(settings, cx);
            return true;
        }
        false
    }

    /// Offers Move Tasks to the New Format when it would move something. Asked apart from the
    /// read of the tasks, which it would hold up: it looks through every folder and branch.
    fn offer_new_format(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let config = self.work_config_unplaced(&self.work_settings(cx).glint, cx);
        let work_id = self.work().id;
        let left =
            cx.background_spawn(async move { glint_tasks::place::old_format_left(&root, &config) });
        cx.spawn(async move |this, cx| {
            if left.await {
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| this.notify_old_format(cx))
                })
                .ok();
            }
        })
        .detach();
    }

    fn notify_old_format(&mut self, cx: &mut Context<Self>) {
        self.work_mut().old_format = true;
        let locale = glint_ui::locale(cx);
        self.notify(
            Notification::info(glint_l10n::tr!(
                locale,
                "This project has tasks in the old format."
            ))
            .action(
                glint_l10n::tr!(locale, "Move Tasks to the New Format"),
                "glint.work.convertTasks",
            ),
            cx,
        );
    }

    fn read_work_with(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        if !self.work().started {
            return;
        }
        if self.work().reading.is_some() {
            self.work_mut().again = true;
            return;
        }
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let config = self.work_config_unplaced(settings, cx);
        if !self.work().read_once {
            for list in self.items_of::<WorkItem>(cx) {
                let list = list.read(cx).list().clone();
                list.update(cx, |list, cx| list.set_loading(Loading::Quiet, cx));
            }
            // The first read shows nothing for a moment, then a spinner.
            let work_id = self.work().id;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SPINNER_DELAY).await;
                this.update(cx, |this, cx| {
                    this.with_work(work_id, cx, |this, cx| {
                        if !this.work().read_once {
                            for list in this.items_of::<WorkItem>(cx) {
                                let list = list.read(cx).list().clone();
                                list.update(cx, |list, cx| list.set_loading(Loading::Spinner, cx));
                            }
                        }
                    })
                })
                .ok();
            })
            .detach();
        }
        let first = !self.work().read_once;
        let links_revision = self.work().links_revision;
        let links_path = self.work().links.as_ref().map(|l| l.path().to_owned());
        let profiles = glint_base::accounts::profiles(settings);
        let read = cx.background_spawn(async move {
            let (config, legacy) = glint_tasks::place::resolve(&root, config);
            let snapshot = read_snapshot(&root, config);
            // An agent in a sandbox writes its task but not Glint's own folder, where the
            // backups are.
            for entry in snapshot.tasks.iter().filter(|entry| entry.is_json()) {
                if let Some(dir) = &entry.folder
                    && let Err(e) = glint_tasks::json::catch_up_backup(dir)
                {
                    log::warn!("work: could not back up {}: {e}", dir.display());
                }
            }
            // Most projects have no Markdown task at all, and are asked nothing more.
            let markdown = first
                && !legacy
                && (snapshot.tasks.iter().any(|entry| !entry.is_json())
                    || glint_tasks::place::has_markdown_tasks(&root));
            let mut links = links_path.map(Links::at);
            let mut sessions = Vec::new();
            if let Some(links) = &mut links {
                read_document_links(links, &root, &snapshot);
                let legacy = snapshot
                    .tasks
                    .iter()
                    .filter(|t| !t.is_json())
                    .map(|t| {
                        (
                            t.number(),
                            t.task.name.as_str(),
                            t.task.file.fields.branch.as_deref(),
                        )
                    })
                    .collect::<Vec<_>>();
                if let Err(e) = links.follow_renumbered(&legacy) {
                    log::warn!("{e}");
                }
                for (number, v) in links.documents() {
                    let tree = snapshot
                        .task(*number)
                        .and_then(|e| e.branch.as_ref()?.worktree.as_ref());
                    for c in v["chats"].as_array().into_iter().flatten() {
                        let (Some(id), Some(agent)) = (
                            c["session"].as_str(),
                            c["agent"].as_str().and_then(glint_agent::Agent::from_name),
                        ) else {
                            continue;
                        };
                        if id.contains(['/', '\\']) {
                            continue;
                        }
                        let profile = c["profile"].as_str();
                        let account = profiles.iter().find(|p| Some(p.id.as_str()) == profile);
                        let mut folder = c["folder"]
                            .as_str()
                            .map_or_else(|| root.clone(), |p| root.join(p));
                        let mut path = PathBuf::new();
                        if agent == glint_agent::Agent::Claude {
                            for candidate in std::iter::once(folder.clone())
                                .chain(tree.cloned())
                                .chain([root.clone()])
                            {
                                if let Some(dir) =
                                    glint_agent::history::project_dir_of(account, &candidate)
                                {
                                    let transcript = dir.join(format!("{id}.jsonl"));
                                    if transcript.is_file() {
                                        path = transcript;
                                        folder = candidate;
                                        break;
                                    }
                                }
                            }
                        }
                        let modified =
                            path.metadata()
                                .and_then(|m| m.modified())
                                .unwrap_or_else(|_| {
                                    glint_tasks::json::chat_time(c).unwrap_or_else(SystemTime::now)
                                });
                        sessions.push(glint_agent::history::SessionSummary {
                            id: id.into(),
                            agent,
                            title: c["title"].as_str().unwrap_or(id).into(),
                            modified,
                            path,
                            folder,
                            branch: v["branch"].as_str().map(String::from),
                            profile: profile.map(String::from),
                            machine: None,
                        });
                    }
                }
            }
            (snapshot, markdown, legacy, links, sessions)
        });
        let work_id = self.work().id;
        self.work_mut().reading = Some(cx.spawn(async move |this, cx| {
            let (snapshot, markdown, legacy, links, sessions) = read.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().reading = None;
                    // A completed write supersedes the entire board read, including chat rows.
                    if this.work().links_revision != links_revision {
                        this.work_mut().again = false;
                        this.read_work(cx);
                        return;
                    }
                    if this.work().read_once && snapshot.folder != this.work().snapshot.folder {
                        // A task number only identifies a card within its task directory.
                        // Leave open chats alone, but forget queued merges, feedback and moves.
                        this.work_mut().runner = this.work().runner.emptied();
                        this.work_mut().picked = None;
                        for board in this.boards(cx) {
                            board.update(cx, |board, cx| {
                                for entry in &this.work().snapshot.tasks {
                                    board.drop_pending(entry.number(), cx);
                                }
                            });
                        }
                    }
                    this.work_mut().legacy = legacy;
                    if first && legacy {
                        let locale = glint_ui::locale(cx);
                        this.notify(
                            Notification::info(glint_l10n::tr!(
                                locale,
                                "This project keeps its tasks in tasks/. Glint now keeps them in .glint/tasks."
                            ))
                            .action(
                                glint_l10n::tr!(locale, "Move to .glint/tasks"),
                                "glint.work.moveTasksIntoGlint",
                            )
                            .secondary(
                                glint_l10n::tr!(locale, "Keep in tasks/"),
                                "glint.work.keepTasksFolder",
                            ),
                            cx,
                        );
                    }
                    // Old tasks are moved into `.glint` first; the old format is offered after.
                    if markdown {
                        this.offer_new_format(cx);
                    }
                    this.work_mut().read_once = true;
                    this.work_mut().reads += 1;
                    let mut snapshot = snapshot;
                    // A failed read keeps the tasks last read, and says why above them.
                    if snapshot.problem.is_some()
                        && snapshot.tasks.is_empty()
                        && snapshot.folder == this.work().snapshot.folder
                    {
                        snapshot.tasks = std::mem::take(&mut this.work_mut().snapshot.tasks);
                    }
                    this.work_mut().snapshot = snapshot;
                    this.work_mut().clear_panel_snapshot();
                    this.work_mut().links = links;
                    this.work_mut().task_sessions = sessions;
                    this.apply_work_checks();
                    let settings = &this.work_settings(cx).glint;
                    this.read_work_checks(settings, cx);
                    this.mark_issues_in_work(cx);
                    this.follow_task_files(cx);
                    this.push_work_snapshot(settings, cx);
                    if let Some(number) = this.work_mut().show.take() {
                        this.work_mut().picked = Some((number, this.front_item_id(cx)));
                        for board in this.boards(cx) {
                            board.update(cx, |board, cx| board.show(number, cx));
                        }
                    }
                    this.push_work_chats_with(settings, cx);
                    this.tell_main_chat(true, cx);
                    this.schedule_pass(cx);
                    if std::mem::take(&mut this.work_mut().again) {
                        this.read_work_with(settings, cx);
                    }
                })
            })
            .ok();
        }));
    }

    /// The worktree copies of `task.md` are outside what the watcher reports: it is told to
    /// follow them.
    fn follow_task_files(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self
            .work()
            .snapshot
            .tasks
            .iter()
            .filter(|t| t.is_json() || matches!(t.task.live, Place::Worktree { .. }))
            .flat_map(|t| {
                // Its task.md and its other files: an agent writing research there shows.
                let folder = t.folder.clone();
                t.task_file().into_iter().chain(
                    t.task
                        .artifacts
                        .iter()
                        .filter_map(move |a| folder.as_ref().map(|f| f.join(&a.path))),
                )
            })
            .collect();
        self.host()
            .clone()
            .update(cx, |host, cx| host.follow_task_files(files, cx));
    }

    /// Reads the past chats again when an open chat of the project went (closed, or the
    /// runner moved its task on): it is a past chat now, and was not on the disk when the
    /// past chats were first read, so without this its task would lose it until a restart.
    fn read_ended_chats(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let live: HashSet<ChatKey> = chats_list::chats_read(cx)
            .map(|chats| {
                chats
                    .live()
                    .iter()
                    .filter_map(|chat| chats.snapshot(chat))
                    .filter(|s| s.project.as_deref() == Some(root.as_path()))
                    .filter_map(|s| Some((s.agent.as_str().to_owned(), s.session.clone()?)))
                    .collect()
            })
            .unwrap_or_default();
        let ended = live_ended(&self.work().live, &live);
        self.work_mut().live = live;
        let Some(past) = self.work().past.clone() else {
            return;
        };
        if ended.is_empty() {
            return;
        }
        let others = ended
            .iter()
            .any(|(agent, _)| agent != glint_agent::Agent::Claude.as_str());
        let (codex, cursor) = {
            let glint = &self.work_settings(cx).glint;
            (
                Some(glint.agent_codex_path.clone().unwrap_or_default()),
                Some(glint.agent_cursor_path.clone().unwrap_or_default()),
            )
        };
        past.update(cx, |past, cx| {
            past.read_again(cx);
            if others {
                past.ask_agents(codex, cursor, cx);
            }
        });
    }

    fn push_work_snapshot(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        if !self.work().read_once {
            return;
        }
        glint_base::panel::sources_changed(cx);
        let snapshot = self.work().snapshot.clone();
        let loose = settings.work_loose_chats;
        for item in self.items_of::<WorkItem>(cx) {
            let list = item.read(cx).list().clone();
            let snapshot = snapshot.clone();
            list.update(cx, |list, cx| {
                list.set_loose_chats(loose, cx);
                list.set_snapshot(snapshot, cx)
            });
        }
        let places = self.work_places();
        for board in self.boards(cx) {
            let (snapshot, places) = (snapshot.clone(), places.clone());
            board.update(cx, |board, cx| {
                board.set_places(places, cx);
                board.set_snapshot(snapshot, cx)
            });
        }
        self.sync_finished_chats(cx);
        self.observe_activity(cx);
    }

    fn push_work_chats_with(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        glint_base::panel::sources_changed(cx);
        let chats = self.work_chats(cx);
        let links = self.chat_links();
        for item in self.items_of::<WorkItem>(cx) {
            let list = item.read(cx).list().clone();
            let (chats, links) = (chats.clone(), links.clone());
            list.update(cx, |list, cx| list.set_chats(chats, links, cx));
        }
        for board in self.boards(cx) {
            let (chats, links) = (chats.clone(), links.clone());
            board.update(cx, |board, cx| board.set_chats(chats, links, cx));
        }
        self.sync_task_with(settings, cx);
        self.sync_finished_chats(cx);
        self.tell_main_chat(false, cx);
        self.run_queue(cx);
    }

    /// Puts the finished line on the build chat of each task whose builder finished, and takes it
    /// off this project's other chats.
    fn sync_finished_chats(&mut self, cx: &mut Context<Self>) {
        if !self.work().started || !self.work().read_once {
            return;
        }
        let all = self.work_chats(cx);
        let links = self.chat_links();
        let snapshot = &self.work().snapshot;
        let mut finished: HashSet<ChatKey> = HashSet::new();
        for entry in &snapshot.tasks {
            let number = entry.number();
            let chats = glint_work_ui::list::chats_of(number, &all, &links);
            let known = snapshot.roles.get(&number);
            if glint_work_ui::agent_finished(entry, &chats, known)
                && let Some(key) = glint_work_ui::build_chat(&chats, known).and_then(chat_key)
            {
                finished.insert(key);
            }
        }
        // Only this project's chats: another project's host keeps its own cards.
        let ours: HashSet<ChatKey> = all.iter().filter_map(chat_key).collect();
        let Some(registry) = chats_list::chats_read(cx) else {
            return;
        };
        let live = registry.live();
        for view in live {
            let key = {
                let chat = view.read(cx);
                chat.known_session()
                    .map(|session| (chat.agent().as_str().to_owned(), session.to_owned()))
            };
            let Some(key) = key.filter(|key| ours.contains(key)) else {
                continue;
            };
            let finished = finished.contains(&key);
            view.update(cx, |view, cx| view.set_task_finished(finished, cx));
        }
    }

    fn front_item_id(&self, cx: &App) -> Option<EntityId> {
        self.front_item(cx).map(|item| item.item_id())
    }

    fn sync_task_with(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        let front = self.front_item_id(cx);
        // A task picked in the list stays shown until another tab comes in front.
        if let Some((_, at)) = self.work().picked
            && at != front
        {
            self.work_mut().picked = None;
        }
        let number = self
            .work()
            .picked
            .map(|(n, _)| n)
            .or_else(|| self.task_in_front(cx))
            .or(self.work().shown);
        let entry = number.and_then(|n| self.work().snapshot.task(n).cloned());
        // A task that is gone (deleted, renumbered) is not kept.
        self.work_mut().shown = entry.as_ref().and(number);
        let chats = match &entry {
            Some(entry) => {
                let all = self.work_chats(cx);
                let links = self.chat_links();
                glint_work_ui::list::chats_of(entry.number(), &all, &links)
                    .into_iter()
                    .cloned()
                    .collect()
            }
            None => Vec::new(),
        };
        for item in self.items_of::<WorkItem>(cx) {
            let list = item.read(cx).list().clone();
            list.update(cx, |list, cx| list.set_current(number, cx));
        }
        let review = number.and_then(|n| self.work().snapshot.reviews.get(&n).cloned());
        for item in self.items_of::<TaskItem>(cx) {
            let panel = item.read(cx).panel().clone();
            let (entry, chats, review) = (entry.clone(), chats.clone(), review.clone());
            let known = number.and_then(|n| self.work().snapshot.roles.get(&n).cloned());
            let config = Self::roles_config(settings);
            let schedule = number.and_then(|n| self.work().snapshot.schedules.get(&n).cloned());
            let run = number.and_then(|n| self.work().snapshot.runs.get(&n).cloned());
            let fix = number.and_then(|n| self.work().snapshot.fixes.get(&n).cloned());
            let machines = self.work().snapshot.machines.clone();
            let away = number.and_then(|n| self.work().snapshot.away.get(&n).cloned());
            let moved = number.and_then(|n| self.work().snapshot.moves.get(&n).cloned());
            let stay = number.and_then(|n| self.work().snapshot.stay.get(&n).cloned());
            let worktree = number.and_then(|n| self.work().snapshot.worktrees.get(&n).cloned());
            let loop_note = number.and_then(|n| self.work().snapshot.loops.get(&n).cloned());
            let loop_setup = self.loop_setup(entry.as_ref(), settings, cx);
            panel.update(cx, |panel, cx| {
                panel.set_place(machines, away, moved, stay, cx);
                panel.set_run(run, cx);
                panel.set_fix(fix, cx);
                panel.set_worktree(worktree, cx);
                panel.set_loop(loop_note, loop_setup, cx);
                panel.set_task(entry, chats, cx);
                panel.set_review(review, cx);
                panel.set_roles(known, config, cx);
                panel.set_schedule(schedule, cx);
            });
        }
        self.sync_issues(self.work().shown, cx);
        self.ask_about_issues(settings, cx);
        self.show_activity(cx);
    }

    /// Keep (`keep`) or Skip a lesson task `number`'s branch adds, off the main thread: Skip takes
    /// the line out of the lessons file in the task's checkout, and either way the file is
    /// committed on the branch, so the merge brings only what was kept.
    fn settle_lesson(&mut self, number: u32, line: String, keep: bool, cx: &mut Context<Self>) {
        let Some(checkout) = self
            .work()
            .snapshot
            .task(number)
            .filter(|t| t.writable())
            .and_then(|t| t.checkout.clone())
        else {
            return;
        };
        let config = self.work_config(cx);
        let written = line.clone();
        let settle = cx.background_spawn(async move {
            glint_tasks::roles::settle_lesson(
                &checkout,
                &config.lessons,
                &written,
                keep,
                &config.git,
            )
        });
        let work_id = self.work().id;
        cx.spawn(async move |this, cx| {
            let settled = settle.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Err(err) = settled {
                        for item in this.items_of::<TaskItem>(cx) {
                            let panel = item.read(cx).panel().clone();
                            panel.update(cx, |panel, cx| panel.lesson_failed(number, &line, cx));
                        }
                        this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not write the lesson"
                            ))
                            .message(err.to_string()),
                            cx,
                        );
                    }
                    this.read_work(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// Move to a QA Task: a new Inbox task holding the finding, which only the owner can close; the
    /// finding is marked moved and the task stays in review.
    fn finding_to_task(&mut self, number: u32, finding: String, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let Some(title) = self
            .work()
            .snapshot
            .task(number)
            .filter(|t| t.writable())
            .map(|t| t.task.title.clone())
        else {
            return;
        };
        let config = self.work_config(cx);
        let make = cx.background_spawn(async move {
            glint_work_ui::disk::finding_to_task(&root, &config, number, &title, &finding)
        });
        let work_id = self.work().id;
        cx.spawn(async move |this, cx| {
            let made = make.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Err(err) = made {
                        this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not make the task"
                            ))
                            .message(err.to_string()),
                            cx,
                        );
                    }
                    this.read_work(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// A board column's agent, written where it takes effect: the project's `.glint/settings.json`
    /// when that already sets the key (it would win over the user's), otherwise the user's
    /// settings, as Settings writes them.
    fn set_role_setting(&mut self, key: &'static str, agent: String, cx: &mut Context<Self>) {
        let value = serde_json::Value::String(agent);
        let project = self.work_root(cx).filter(|root| project_sets(root, key));
        let written = match &project {
            Some(root) => glint_base::config::write_project_setting(root, key, value, cx),
            None => glint_base::config::write_user_setting(key, value, cx),
        };
        if let Err(err) = written {
            let locale = glint_ui::locale(cx);
            self.notify(
                Notification::error(glint_l10n::tr!(
                    locale,
                    "Could not write {key}: {error}",
                    key = key,
                    error = format!("{err:#}")
                )),
                cx,
            );
        }
    }

    /// A template's stage is not written: it stays in Inbox and its runs move. Whether the move was
    /// refused.
    fn refuse_template_move(
        &mut self,
        number: u32,
        stage: Option<Stage>,
        cx: &mut Context<Self>,
    ) -> bool {
        let template = self
            .work()
            .snapshot
            .task(number)
            .is_some_and(TaskEntry::is_template);
        if !template || stage.is_none_or(|s| s == Stage::Inbox) {
            return false;
        }
        let why = glint_work_ui::schedule::template_stays(glint_ui::locale(cx));
        self.notify(Notification::info(why), cx);
        true
    }

    /// What a role's picker writes: the role's key, or its removal for the project's choice.
    /// A task whose `agent:` names the planner and the builder keeps it for the other role in
    /// that one's own key, and `agent:` goes, so the project's choice takes effect.
    fn role_changes(
        &self,
        number: u32,
        role: glint_tasks::Role,
        agent: Option<String>,
    ) -> Vec<Change> {
        use glint_tasks::Role;
        let key = role.key().to_owned();
        let Some(agent_line) = agent else {
            let fields = self
                .work()
                .snapshot
                .task(number)
                .map(|t| &t.task.file.fields);
            let shared = fields.and_then(|f| f.agent.clone());
            let mut changes = vec![Change::Remove(key)];
            if let (Some(shared), Some(fields), Role::Plan | Role::Build) = (shared, fields, role) {
                let other = if role == Role::Plan {
                    Role::Build
                } else {
                    Role::Plan
                };
                let other_own = match other {
                    Role::Plan => fields.planner.is_some(),
                    _ => fields.builder.is_some(),
                };
                if !other_own {
                    changes.push(Change::Field(
                        other.key().to_owned(),
                        FieldValue::Text(shared),
                    ));
                }
                changes.push(Change::Remove("agent".into()));
            }
            return changes;
        };
        vec![Change::Field(key, FieldValue::Text(agent_line))]
    }

    fn open_work_chat(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        // A row the Work tool keeps names an open chat by its session (see `detached`).
        let open = match &row.item {
            Item::Live(chat) => Some(chat.clone()),
            Item::Past(summary) => chats_list::chats_read(cx)
                .and_then(|chats| chats.with_session(summary.agent, &summary.id)),
            // Work lists chats of tasks; a main chat is no task's.
            Item::Main(_) => None,
        };
        match (&row.item, open) {
            (_, Some(chat)) => self.show_chat(chat, window, cx),
            (Item::Live(_) | Item::Main(_), None) => {}
            (Item::Past(summary), None)
                if summary.agent == glint_agent::Agent::Claude
                    && summary.path.as_os_str().is_empty() =>
            {
                self.notify(
                    Notification::error(glint_l10n::tr!(
                        glint_ui::locale(cx),
                        "This chat’s transcript is missing."
                    )),
                    cx,
                );
            }
            (Item::Past(summary), None) => self.open_past_chat(summary.clone(), window, cx),
        }
    }

    fn open_task_file(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .work()
            .snapshot
            .task(number)
            .and_then(TaskEntry::task_file)
        {
            Some(file) => self.open_path(&file, OpenMode::Permanent, None, window, cx),
            None => {
                let why = self
                    .work()
                    .snapshot
                    .task(number)
                    .and_then(TaskEntry::read_only_reason)
                    .unwrap_or_else(|| {
                        glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "There is no task {number}.",
                            number = glint_tasks::format_number(number)
                        )
                    });
                self.notify(Notification::info(why), cx);
            }
        }
    }

    /// Work: Open Lessons: the project's lessons file in the editor; while there is none, a note
    /// says that the first reviewer's lesson makes it.
    fn open_lessons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Open a folder to see its lessons."
                )),
                cx,
            );
            return;
        };
        let lessons = self.work_config(cx).lessons;
        let path = root.join(&lessons);
        // The file is on disk, so it is looked for off the main thread (the foreground IO lint).
        let check = path.clone();
        let found = cx.background_spawn(async move { check.is_file() });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                if found {
                    this.open_path(&path, OpenMode::Permanent, None, window, cx);
                } else {
                    this.notify(
                        Notification::info(glint_l10n::tr!(
                            glint_ui::locale(cx),
                            "No lessons yet: the first reviewer that adds one makes {path}.",
                            path = lessons.display()
                        )),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// Makes `change` in the task's live copy, off the main thread, then reads again.
    fn write_task(&mut self, number: u32, change: Change, cx: &mut Context<Self>) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let settings = &self.work_settings(cx).glint;
        if self.work_folder_changed(settings, cx) {
            for board in self.boards(cx) {
                board.update(cx, |board, cx| board.drop_pending(number, cx));
            }
            return;
        }
        let config = self.work_config_with(settings, cx);
        let write = cx.background_spawn(async move {
            let mut index = Index::load(&root, config)?;
            index.write(number, &change)
        });
        let work_id = self.work().id;
        cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    if let Err(err) = result {
                        // A card moved on the board goes back where it was.
                        for board in this.boards(cx) {
                            board.update(cx, |board, cx| board.drop_pending(number, cx));
                        }
                        this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not change task {number}",
                                number = glint_tasks::format_number(number)
                            ))
                            .message(err.to_string()),
                            cx,
                        );
                    }
                    this.sent_back_written(number);
                    this.read_work(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// Links the chat to `task`, or unlinks it, in the machine's links.
    fn link_chat(&mut self, chat: &ChatKey, task: Option<u32>, cx: &mut Context<Self>) {
        if self.work().links.is_none() {
            self.notify(
                Notification::error(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Could not save the chat's task"
                ))
                .message(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Glint has no folder of its own on this machine to keep it in."
                )),
                cx,
            );
            return;
        };
        let chat = chat.clone();
        self.save_work_links(
            glint_l10n::en!("Could not save the chat's task"),
            move |links| match task {
                Some(task) => links.link(&chat.0, &chat.1, task),
                None => links.unlink(&chat.0, &chat.1),
            },
            cx,
        );
    }

    /// Writes the machine's links in the background and says so when that fails.
    fn save_work_links(
        &mut self,
        title: &'static str,
        write: impl FnOnce(&mut Links) -> std::io::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.queue_links_write(
            write,
            move |this, result, cx| {
                if let Err(e) = result {
                    this.notify(
                        Notification::error(
                            glint_l10n::translate(glint_ui::locale(cx), title).to_owned(),
                        )
                        .message(e.to_string()),
                        cx,
                    );
                }
            },
            cx,
        );
    }

    /// Writes the machine's links in the background, one write after another: rapid drags, or
    /// a link followed by an unlink, keep their order. `done` gets what came of it before the
    /// tasks are read again.
    fn queue_links_write(
        &mut self,
        write: impl FnOnce(&mut Links) -> std::io::Result<()> + Send + 'static,
        done: impl FnOnce(&mut Self, std::io::Result<()>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(links) = &self.work().links else {
            return;
        };
        let path = links.path().to_owned();
        let root = self
            .work()
            .snapshot
            .project
            .as_ref()
            .map(|p| p.join(&self.work().snapshot.folder));
        let previous = self.work_mut().link_write.take();
        let id = self.work().id;
        let save = cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            let mut links = Links::at(path);
            if let Some(root) = root {
                links.use_folder(root);
            }
            let result = write(&mut links);
            (links, result)
        });
        self.work_mut().link_write = Some(cx.spawn(async move |this, cx| {
            let (links, result) = save.await;
            this.update(cx, |this, cx| {
                this.with_work(id, cx, |this, cx| {
                    done(this, result, cx);
                    this.work_mut().links_revision = this.work().links_revision.wrapping_add(1);
                    this.work_mut().links = Some(links);
                    this.push_work_chats(cx);
                    this.read_work(cx);
                })
            })
            .ok();
        }));
    }

    /// Make Task from Chat: New Task at its form step, assembled from the chat's messages; nothing
    /// is written until Create, which links the chat to the task.
    fn make_task_from_chat(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = chat_key(row) else {
            return;
        };
        self.start_work(cx);
        // One task per chat: a chat that has a task already makes none.
        if self.chat_links().task_of(&key).is_some() {
            return;
        }
        let live = match &row.item {
            Item::Live(chat) => Some(chat.clone()),
            Item::Past(summary) => chats_list::chats_read(cx)
                .and_then(|chats| chats.with_session(summary.agent, &summary.id)),
            Item::Main(_) => None,
        };
        let mut messages = live
            .map(|chat| chat.read(cx).messages())
            .unwrap_or_default();
        if messages.is_empty() && !row.untitled {
            messages.push(row.title.clone());
        }
        let text = glint_work_ui::assemble::chat_text(&messages);
        self.open_new_task(None, window, cx);
        let Some(state) = self.work_mut().new_task.as_mut() else {
            return;
        };
        state.from_chat = Some(key);
        let dialog = state.dialog.clone();
        dialog.update(cx, |dialog, cx| {
            dialog.set_problem(&text, window, cx);
            if text.trim().is_empty() {
                dialog.fill_in_myself(window, cx);
            } else {
                dialog.assemble_text(&text, cx);
            }
        });
    }

    fn open_task_diff(
        &mut self,
        task: u32,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.work().snapshot.task(task).cloned() else {
            return;
        };
        let Some(branch) = entry.branch else {
            return;
        };
        match branch.worktree {
            // The worktree's Changes tab, its diff at the file (a deleted one too).
            Some(worktree) => {
                self.open_worktree_changes(&worktree, Some(path.to_path_buf()), window, cx)
            }
            None => self.notify(
                Notification::info(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Open the task's worktree first."
                )),
                cx,
            ),
        }
    }

    /// The Changes tab of `worktree`, beside the chat (the tab bound to a worktree), at
    /// `file` (relative to the repository) when given. git is read off the main thread.
    fn open_worktree_changes(
        &mut self,
        worktree: &Path,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let options = self.work_config(cx).git;
        let worktree = worktree.to_path_buf();
        let read = cx.background_spawn(async move {
            glint_agent_ui::agent::worktree::read_worktree(&root, &worktree, &options)
        });
        let work_id = self.work().id;
        cx.spawn_in(window, async move |this, cx| {
            let info = read.await;
            this.update_in(cx, |this, window, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let Some(info) = info else {
                        this.notify(
                            Notification::info(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Open the task's worktree first."
                            )),
                            cx,
                        );
                        return;
                    };
                    let path = info.path.clone();
                    this.review_worktree(info, window, cx);
                    let Some(file) = file else {
                        return;
                    };
                    use glint_tabs::items::tools::ChangesItem;
                    if let Some(item) = this.items_of::<ChangesItem>(cx).into_iter().find(|item| {
                        item.read(cx)
                            .worktree()
                            .is_some_and(|bound| bound.path == path)
                    }) {
                        let tool = item.read(cx).tool().clone();
                        tool.update(cx, |tool, cx| tool.pick_file(&file, cx));
                    }
                })
            })
            .ok();
        })
        .detach();
    }

    /// The panel's Research or Spec tab: a read-only preview of `path`.
    fn show_task_document(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.work_root(cx);
        let preview = match &self.work().preview {
            Some((shown, preview)) if *shown == path => preview.clone(),
            _ => {
                let (document, gutter) = self.markdown_document(&path, window, cx);
                let preview = cx.new(|cx| MarkdownPreview::new(document, true, root, cx));
                preview.update(cx, |p, _| p.hold(gutter));
                self.work_mut().preview = Some((path.clone(), preview.clone()));
                preview
            }
        };
        for item in self.items_of::<TaskItem>(cx) {
            let panel = item.read(cx).panel().clone();
            let (path, view) = (path.clone(), preview.clone().into());
            panel.update(cx, |panel, cx| panel.set_document_view(path, view, cx));
        }
    }

    /// The row of the chat in front, as the Work tool lists it.
    fn chat_in_front_row(&self, cx: &App) -> Option<Row> {
        let item = self.front_item(cx)?;
        let agent = item.to_any_entity().downcast::<AgentItem>().ok()?;
        let chat = agent.read(cx).tool().clone();
        let registry = chats_list::chats_read(cx)?;
        let snapshot = registry.snapshot(&chat)?;
        Some(registry.row(&chat, snapshot))
    }

    /// The tasks a picker lists: (number, title), by number.
    fn work_task_choices(&self) -> Vec<(u32, String)> {
        self.work()
            .snapshot
            .tasks
            .iter()
            .map(|t| (t.number(), t.task.title.clone()))
            .collect()
    }

    /// The chats a picker lists for `task`: this project's chats with a session, not linked
    /// to it already.
    fn work_chat_choices(&self, task: u32, cx: &App) -> Vec<Row> {
        let links = self.chat_links();
        let linked: HashSet<ChatKey> = links.chats(task).into_iter().cloned().collect();
        self.work_chats(cx)
            .into_iter()
            .filter(|row| chat_key(row).is_some_and(|k| !linked.contains(&k)))
            .collect()
    }

    /// Puts the checks last read into the tasks' branches.
    fn apply_work_checks(&mut self) {
        let work = self.work_mut();
        for entry in &mut work.snapshot.tasks {
            if let Some(branch) = entry.branch.as_mut() {
                branch.checks = work.checks.get(&branch.name).copied();
            }
        }
    }

    /// Reads the checks of the tasks' branches' pull requests when signed in to GitHub, at most
    /// once a minute: a read of the tasks follows the disk, which changes far more often than the
    /// checks.
    fn read_work_checks(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        // A merge that waits for its checks (Merge When Ready) asks more often, so it goes soon
        // after they pass.
        let every = if self.work().runner.waits_for_checks() {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(60)
        };
        if self.work().reading_checks.is_some()
            || self
                .work()
                .checks_read_at
                .is_some_and(|at| at.elapsed() < every)
        {
            return;
        }
        let Some(client) = glint_base::github::account(cx).read(cx).client() else {
            return;
        };
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let branches: Vec<String> = self
            .work()
            .snapshot
            .tasks
            .iter()
            .filter_map(|t| t.branch.as_ref().map(|b| b.name.clone()))
            .collect();
        if branches.is_empty() {
            return;
        }
        self.work_mut().checks_read_at = Some(Instant::now());
        let config = self.work_config_with(settings, cx);
        let read = cx.background_spawn(async move {
            let repo = glint_work_ui::disk::github_repo(&root, &config)?;
            Some(glint_work_ui::disk::read_checks(&client, &repo, &branches))
        });
        let work_id = self.work().id;
        self.work_mut().reading_checks = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().reading_checks = None;
                    for result in read.unwrap_or_default() {
                        let branch = result.branch;
                        if let Some(pull) = result.pull {
                            let info = super::work_runner::info_of(&pull);
                            let work = this.work_mut();
                            for entry in &mut work.snapshot.tasks {
                                if entry.is_json()
                                    && entry.branch.as_ref().is_some_and(|b| b.name == branch)
                                {
                                    entry.task.merged |=
                                        pull.state == glint_github::pulls::PullState::Merged;
                                    work.runner.pulls.insert(entry.number(), info.clone());
                                }
                            }
                        }
                        match result.checks {
                            Some(checks) => {
                                this.work_mut().checks.insert(branch, checks);
                            }
                            None => {
                                this.work_mut().checks.remove(&branch);
                            }
                        }
                    }
                    this.apply_work_checks();
                    let settings = &this.work_settings(cx).glint;
                    this.push_work_snapshot(settings, cx);
                    this.sync_task_with(settings, cx);
                    // A merge waiting for these checks may go now.
                    this.run_queue(cx);
                })
            })
            .ok();
        }));
    }

    /// Keeps the first board's view and filter for the project.
    fn remember_board(&mut self, cx: &App) {
        let Some(board) = self.boards(cx).into_iter().next() else {
            return;
        };
        let board = board.read(cx);
        let filter = board.filter();
        self.work_mut().board = Some(SavedBoard {
            view: board.mode().as_str().to_owned(),
            filter: filter.text.clone(),
            agent: filter.agent.clone(),
            stage: filter.stage.map(|s| s.as_str().to_owned()),
            waiting: filter.waiting,
            group_by: board.group_by().as_str().to_owned(),
            new_task_stage: self.work_mut().board.take().and_then(|b| b.new_task_stage),
        });
    }

    /// The board the keys act on: the one with the keyboard, else the one in front.
    fn board_in_front(&self, window: &Window, cx: &App) -> Option<Entity<BoardView>> {
        let boards = self.boards(cx);
        if let Some(focused) = boards
            .iter()
            .find(|b| b.read(cx).focus_handle(cx).contains_focused(window, cx))
        {
            return Some(focused.clone());
        }
        let front = self.front_item(cx)?;
        let item = front.to_any_entity().downcast::<BoardItem>().ok()?;
        Some(item.read(cx).board().clone())
    }

    /// A card moved: the machine's new order, then the stage in the task's live copy.
    fn arrange(
        &mut self,
        task: u32,
        stage: Option<Stage>,
        column: Vec<u32>,
        places: Vec<u32>,
        cx: &mut Context<Self>,
    ) {
        let order = places.clone();
        self.save_work_links(
            glint_l10n::en!("Could not save the order of the cards"),
            move |links| links.place(task, &column, order),
            cx,
        );
        for board in self.boards(cx) {
            let places = places.clone();
            board.update(cx, |board, cx| board.set_places(places, cx));
        }
        // Plan to In Progress approves, Review to Done merges.
        if let Some(stage) = stage
            && !self.gate_move(task, stage, cx)
        {
            self.write_task(task, Change::Stage(stage), cx);
        }
    }

    /// Opens a task: its latest chat, else its `task.md`.
    fn open_task(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let links = self.chat_links();
        let chats = self.work_chats(cx);
        let latest = links.chats(number).into_iter().rev().find_map(|key| {
            chats
                .iter()
                .find(|row| chat_key(row).as_ref() == Some(key))
                .cloned()
        });
        match latest {
            Some(row) => self.open_work_chat(&row, window, cx),
            None => self.open_task_file(number, window, cx),
        }
    }

    /// The chats a picker lists for Make Task from Chat: this project's chats with a
    /// session that belong to no task.
    fn work_loose_chat_choices(&self, cx: &App) -> Vec<Row> {
        let links = self.chat_links();
        self.work_chats(cx)
            .into_iter()
            .filter(|row| {
                chat_key(row).is_some_and(|key| {
                    links
                        .task_of(&key)
                        .is_none_or(|t| self.work().snapshot.task(t).is_none())
                })
            })
            .collect()
    }

    /// Runs the assembling question once, without tools, in the project's folder; the answer
    /// goes to the dialog that asked, if it is still open.
    fn assemble_task(&mut self, prompt: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.work().new_task else {
            return;
        };
        let dialog = state.dialog.clone();
        let Some(root) = self.work_root(cx) else {
            return;
        };
        let (asker, profile) = self.assembler(&self.work_settings(cx).glint, cx);
        let asked = glint_work_ui::assemble::ask_as(&asker, profile, root, prompt, cx);
        let work_id = self.work().id;
        let task = cx.spawn_in(window, async move |this, cx| {
            let outcome = asked.await;
            this.update_in(cx, |this, window, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let asking = this
                        .work()
                        .new_task
                        .as_ref()
                        .is_some_and(|state| state.dialog == dialog);
                    if asking {
                        dialog.update(cx, |dialog, cx| dialog.assembled(outcome, window, cx));
                    }
                })
            })
            .ok();
        });
        if let Some(state) = self.work_mut().new_task.as_mut() {
            state.assembling = Some(task);
        }
    }

    /// The stage New Task last made a task in from its own menu.
    fn last_new_task_stage(&self) -> Option<Stage> {
        self.work()
            .board
            .as_ref()
            .and_then(|b| b.new_task_stage.as_deref())
            .and_then(Stage::parse)
    }

    /// Closes New Task, giving the keyboard back.
    fn close_new_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.work_mut().new_task.take() {
            if let Some(handle) = state.return_focus {
                window.focus(&handle, cx);
            }
            cx.notify();
        }
    }

    /// Create: the task's folder in the main checkout, off the main thread; the dialog
    /// closes and the new card is selected, or the dialog stays with the error.
    fn create_task(&mut self, new: NewTask, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.work().new_task else {
            return;
        };
        let dialog = state.dialog.clone();
        let from_column = state.from_column;
        let from_chat = state.from_chat.clone();
        let Some(root) = self.work_root(cx) else {
            dialog.update(cx, |dialog, cx| {
                dialog.set_error("This window has no folder to make the task in.".into(), cx)
            });
            return;
        };
        if !from_column {
            // Kept in the layout, so New Task opens on it after a restart too.
            let saved = self
                .work_mut()
                .board
                .get_or_insert_with(SavedBoard::default);
            saved.new_task_stage = Some(new.stage.as_str().to_owned());
            self.schedule_save(cx);
        }
        let config = self.work_config(cx);
        let make = self.make_new_task(root, config, new, &dialog, cx);
        let work_id = self.work().id;
        cx.spawn_in(window, async move |this, cx| {
            let made = make.await;
            this.update_in(cx, |this, window, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    // The answer belongs to the dialog that asked: one closed meanwhile (or
                    // replaced by a new one) is not touched, and a task made still shows.
                    let asking = this
                        .work()
                        .new_task
                        .as_ref()
                        .is_some_and(|state| state.dialog == dialog);
                    match made {
                        Ok(number) => {
                            if asking {
                                this.close_new_task(window, cx);
                            }
                            if let Some(chat) = &from_chat {
                                this.link_chat(chat, Some(number), cx);
                            }
                            this.work_mut().show = Some(number);
                            this.read_work(cx);
                        }
                        Err(err) if asking => {
                            dialog.update(cx, |dialog, cx| dialog.set_error(err.to_string(), cx));
                        }
                        Err(err) => this.notify(
                            Notification::error(glint_l10n::tr!(
                                glint_ui::locale(cx),
                                "Could not make the task"
                            ))
                            .message(err.to_string()),
                            cx,
                        ),
                    }
                })
            })
            .ok();
        })
        .detach();
    }

    /// The project's agents and its choice for each role, as the panel's Roles shows them.
    fn roles_config(settings: &GlintSettings) -> glint_work_ui::RolesConfig {
        glint_work_ui::RolesConfig {
            agents: agent_choices(settings),
            defaults: role_defaults(settings),
            reviewer: settings.work_reviewer,
            machines: settings
                .machines
                .iter()
                .map(|m| (m.id.clone(), m.shown_name().to_owned()))
                .collect(),
            only_here: agents_of_here(settings),
        }
    }

    /// The boards of the window (one, unless a saved layout had two).
    fn boards(&self, cx: &App) -> Vec<Entity<BoardView>> {
        self.items_of::<BoardItem>(cx)
            .into_iter()
            .map(|item| item.read(cx).board().clone())
            .collect()
    }

    /// Who assembles New Task's form: the plan role's agent, or the command a test stands in
    /// (`set_assemble_command`).
    fn assembler(
        &self,
        settings: &glint_settings::settings::GlintSettings,
        cx: &App,
    ) -> (glint_work_ui::assemble::Asker, Option<glint_agent::Profile>) {
        use glint_work_ui::assemble::Asker;
        if let Some(command) = &self.work().assemble_command {
            return (Asker::Command(command.clone()), None);
        }
        let defaults = role_defaults(settings);
        let id = defaults.of(glint_tasks::Role::Plan).to_owned();
        // The plan role's account too.
        let pick = super::work_runner::pick_or_default(&id, settings, cx);
        (Asker::Agent(pick.agent), pick.profile)
    }
}

/// The agents that speak the Agent Client Protocol: their programs are started on this machine only.
/// None of them has profiles.
fn agents_of_here(settings: &GlintSettings) -> Vec<String> {
    let mut out: Vec<String> = glint_agent::Agent::ALL
        .iter()
        .filter(|agent| agent.speaks_acp())
        .map(|agent| agent.as_str().to_owned())
        .collect();
    out.extend(settings.agent_servers.keys().cloned());
    out
}

impl<W: WorkWindow> WorkTasksParts for W {}

/// The agents New Task offers: `glint.agent.defaultAgent` first, then the built-in ones and
/// the ones the person added, each once.
fn agent_choices(settings: &glint_settings::settings::GlintSettings) -> Vec<(String, String)> {
    // An agent's default profile goes by the name given to it, as the Profiles popup
    // names it ("anna", not "Claude").
    let renamed = glint_base::accounts::default_names(settings);
    let mut out: Vec<(String, String)> = glint_agent::Agent::ALL
        .iter()
        .map(|a| {
            let name = renamed
                .iter()
                .find(|(of, _)| of == a)
                .map_or_else(|| a.label().to_owned(), |(_, name)| name.clone());
            (a.as_str().to_owned(), name)
        })
        .collect();
    for (id, server) in &settings.agent_servers {
        if !out.iter().any(|(a, _)| a == id) {
            let name = server.name.clone().unwrap_or_else(|| id.clone());
            out.push((id.clone(), name));
        }
    }
    // Each agent's profiles right under it.
    for profile in settings.agent_profiles().into_iter().rev() {
        if let Some(at) = out.iter().position(|(id, _)| id == profile.agent.as_str()) {
            out.insert(
                at + 1,
                (profile.id.clone(), profile.shown_name().to_owned()),
            );
        }
    }
    // The default agent first, with its profiles under it; a default profile brings its
    // agent and the agent's other profiles along.
    let default = settings.default_agent();
    let agent = settings.profile(default.as_str()).map_or_else(
        || default.as_str().to_owned(),
        |p| p.agent.as_str().to_owned(),
    );
    if let Some(at) = out.iter().position(|(id, _)| *id == agent) {
        let profiles = settings
            .agent_profiles()
            .iter()
            .filter(|p| p.agent.as_str() == agent)
            .count();
        let group: Vec<(String, String)> = out.drain(at..at + 1 + profiles).collect();
        out.splice(0..0, group);
    }
    out
}

/// `row` as the Work tool keeps it: an open chat named by its agent and session, not held
/// (a row that held the chat would keep it alive after its last tab closed). A chat with no
/// session yet can be neither linked nor found again, so it is left out.
/// The chats of `before` that are not in `now`.
fn live_ended(before: &HashSet<ChatKey>, now: &HashSet<ChatKey>) -> Vec<ChatKey> {
    before.difference(now).cloned().collect()
}

fn detached(mut row: Row, root: &Path) -> Option<Row> {
    if let Item::Live(_) = &row.item {
        let session = row.session.clone()?;
        row.item = Item::Past(glint_agent::history::SessionSummary {
            id: session,
            title: row.title.clone(),
            modified: SystemTime::now(),
            path: PathBuf::new(),
            agent: row.agent,
            folder: root.to_path_buf(),
            branch: row.branch.clone(),
            profile: None,
            machine: None,
        });
    }
    Some(row)
}

/// Whether the project's own settings at `root` set `key`, so a value for it belongs there.
// One small settings file, read when the person picks an agent; the write that follows is on
// the same thread for the same reason (see `config::write_project_setting`).
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn project_sets(root: &Path, key: &str) -> bool {
    std::fs::read_to_string(root.join(".glint").join("settings.json"))
        .ok()
        .and_then(|text| glint_settings::jsonc::parse_jsonc(&text).ok())
        .is_some_and(|value| value.get(key).is_some())
}

/// What Move Tasks to the New Format says when it moved `count` tasks.
fn converted(count: usize, locale: glint_l10n::Locale) -> Notification {
    if count == 0 {
        return Notification::info(glint_l10n::tr!(
            locale,
            "There are no tasks in the old format."
        ));
    }
    Notification::success(glint_l10n::trn!(
        locale,
        count,
        "Moved {n} task to the new format.",
        "Moved {n} tasks to the new format."
    ))
}

/// What Restore Tasks says when it brought `count` tasks back; `None`: there is no backup.
fn restored(count: Option<usize>, locale: glint_l10n::Locale) -> Notification {
    match count {
        None => Notification::info(glint_l10n::tr!(
            locale,
            "There is no backup of this project's tasks."
        )),
        Some(0) => Notification::info(glint_l10n::tr!(
            locale,
            "Every task is in place: nothing to restore."
        )),
        Some(count) => Notification::success(glint_l10n::trn!(
            locale,
            count,
            "Restored {n} task.",
            "Restored {n} tasks."
        )),
    }
}

#[cfg(test)]
mod tests {
    use glint_settings::settings::{LayerKind, SettingsStore};

    /// Work's agent menus (a column's agent, New Task's roles) name a renamed default
    /// profile by its name, as the Profiles popup does; a profile keeps its own.
    #[test]
    fn work_names_a_renamed_default_profile_by_its_name() {
        let mut store = SettingsStore::new();
        let report = store.set_text(
            LayerKind::User,
            r#"{ "glint.agent.profiles": [
                   { "id": "claude", "name": "anna" },
                   { "id": "codex", "name": "anna codex" },
                   { "id": "work", "agent": "claude", "name": "anna-work" }
               ] }"#,
        );
        assert!(report.diagnostics.is_empty(), "{report:?}");
        let choices = super::agent_choices(&store.settings().glint);
        let name = |id: &str| {
            choices
                .iter()
                .find(|(of, _)| of == id)
                .map(|(_, name)| name.as_str())
        };
        assert_eq!(name("claude"), Some("anna"), "{choices:?}");
        assert_eq!(name("codex"), Some("anna codex"), "{choices:?}");
        assert_eq!(name("work"), Some("anna-work"), "{choices:?}");
        assert_eq!(name("cursor"), Some("Cursor"), "{choices:?}");
    }
}
