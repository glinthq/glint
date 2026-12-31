//! The glint-tools views behind the shell's [`TabItem`] seam.
//!
//! Each adapter owns one tool entity, feeds it from the [`ToolContext`] (the
//! project, its watcher batches, git status, settings) and translates its typed
//! events into [`ItemEvent`]s: plain navigation (`OpenPath`), notifications,
//! commands, and workspace [`Request`]s for everything that crosses tools (diff tabs,
//! hunk patches, renames, the active editor's selection, settings files).
//!
//! | Adapter | Tool | Lives in |
//! |---|---|---|
//! | [`FilesItem`] | `FilesTool` | left panel |
//! | [`GitItem`] | `GitTool` | left panel |
//! | [`ActionsItem`] | `ActionsTool` (GitHub Actions) | left panel |
//! | [`SearchItem`] | `SearchTool` | left panel |
//! | [`StructureItem`] | `StructureTool` | right panel |
//! | [`ProblemsItem`] | `ProblemsTool` | bottom panel |
//! | [`DiffItem`] | `DiffView` | editor area |
//! | [`WelcomeItem`] | `WelcomeView` | window without a folder, or a tab |
//! | [`OnboardingItem`] | `OnboardingView` | first-run tab |
//! | [`SettingsItem`] | `SettingsView` | editor area (⌘,) |

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use glint_agent_ui::agent::{Activity, AgentEvent, AgentView, GitHubLink, PLACE_KEY, chats_list};
use glint_agent_ui::changes::{ChangesEvent, ChangesTool};
use glint_git_ui::diff::{DiffEvent, DiffView, HunkActions};
use glint_git_ui::git::commit::{CommitEvent, CommitView};
use glint_git_ui::git::{GitEvent, GitTool};
use glint_syntax::Symbol;
use glint_tools::actions::{ActionsEvent, ActionsTool};
use glint_tools::files::{FilesEvent, FilesOptions, FilesTool};
use glint_tools::onboarding::{OnboardingEvent, OnboardingView, Placement, Step};
use glint_tools::problems::{ProblemsEvent, ProblemsTool};
use glint_tools::search::{SearchTool, SearchToolEvent};
use glint_tools::settings_view::{Scope, SettingsPaths, SettingsView, SettingsViewEvent};
use glint_tools::structure::{StructureEvent, StructureTool};
use glint_tools::welcome::{RecentWorkspace as ToolRecent, WelcomeEvent, WelcomeView};
use glint_ui::IconName;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div,
};

use glint_base::github::RunAction;
use glint_base::item::{ItemEvent, OpenMode, Request, TabIcon, TabItem, display_path};
use glint_base::notifications::Notification;
use glint_base::persistence::{RecentWorkspace, SerializedItem};
use glint_base::project::{ProjectState, ProjectUpdate};
use glint_base::tools::{ToolContext, ToolId};

/// Shared impls: events, focus (the tool's own handle) and rendering (the tool
/// filling the island body).
macro_rules! adapter {
    ($item:ident, $field:ident) => {
        impl EventEmitter<ItemEvent> for $item {}

        impl Focusable for $item {
            fn focus_handle(&self, cx: &App) -> FocusHandle {
                self.$field.read(cx).focus_handle(cx)
            }
        }

        impl Render for $item {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.$field.clone())
            }
        }
    };
}

fn tool_item(tool: ToolId) -> Option<SerializedItem> {
    Some(SerializedItem::Tool {
        tool: tool.as_str().into(),
        state: None,
    })
}

fn position(p: &glint_tools::TextPosition) -> (u32, u32) {
    (p.line, p.column)
}

// ----- Files -----

/// The Files tool.
pub struct FilesItem {
    tool: Entity<FilesTool>,
    _subscriptions: Vec<Subscription>,
}

adapter!(FilesItem, tool);

impl FilesItem {
    /// A Files tool for the context's project.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(|cx| FilesTool::new(window, cx));
        let options = FilesOptions {
            enable_trash: true,
            confirm_delete: ctx.settings.explorer.confirm_delete,
        };
        let project = ctx
            .project
            .as_ref()
            .map(|p| p.read(cx).project().as_ref().clone());
        let clone = command_built("git.clone", cx);
        tool.update(cx, |tool, cx| {
            tool.set_options(options, cx);
            tool.set_project(project, cx);
            tool.set_clone_available(clone, cx);
        });
        let mut subscriptions = vec![cx.subscribe(&tool, |_, _, event: &FilesEvent, cx| {
            let event = match event {
                FilesEvent::OpenFile { path, preview } => ItemEvent::OpenPath {
                    path: path.clone(),
                    mode: if *preview {
                        OpenMode::Preview
                    } else {
                        OpenMode::Permanent
                    },
                    position: None,
                },
                FilesEvent::Created { .. } => return,
                FilesEvent::Renamed { from, to } => ItemEvent::Request(Request::Renamed {
                    from: from.clone(),
                    to: to.clone(),
                }),
                FilesEvent::Deleted { path } => {
                    ItemEvent::Request(Request::Deleted { path: path.clone() })
                }
                FilesEvent::OpenFolder => {
                    ItemEvent::RunCommand("workbench.action.files.openFileFolder".into())
                }
                FilesEvent::CloneRepository => ItemEvent::RunCommand("git.clone".into()),
                FilesEvent::Error { message } => {
                    ItemEvent::Notify(Notification::error("Files").message(message.clone()))
                }
                FilesEvent::OpenFileHistory { path } => {
                    ItemEvent::Request(Request::OpenFileHistory { path: path.clone() })
                }
                // Remembered in settings.json like VS Code; ⌘, (explorer.confirmDelete)
                // turns the question back on.
                FilesEvent::StopConfirmingTrash => {
                    let result = glint_base::config::write_user_setting(
                        "explorer.confirmDelete",
                        serde_json::Value::Bool(false),
                        cx,
                    );
                    match result {
                        Ok(()) => return,
                        Err(error) => ItemEvent::Notify(
                            Notification::error("Could not save the setting")
                                .message(error.to_string()),
                        ),
                    }
                }
            };
            cx.emit(event);
        })];
        // `explorer.confirmDelete` can change while the tool is open.
        subscriptions.push(
            cx.observe_global::<glint_base::config::AppConfig>(|this, cx| {
                let confirm_delete = glint_base::config::settings(cx).explorer.confirm_delete;
                this.tool.update(cx, |tool, cx| {
                    tool.set_options(
                        FilesOptions {
                            enable_trash: true,
                            confirm_delete,
                        },
                        cx,
                    )
                });
            }),
        );
        if let Some(project) = &ctx.project {
            subscriptions.push(cx.subscribe(
                project,
                |this, project, update: &ProjectUpdate, cx| match update {
                    ProjectUpdate::Files(events) => {
                        this.tool.update(cx, |t, cx| t.apply_events(events, cx));
                    }
                    // The tree also lists what git ignores (`explorer.excludeGitIgnore`
                    // off): it takes those changes without asking git.
                    ProjectUpdate::IgnoredFiles(events) => {
                        this.tool
                            .update(cx, |t, cx| t.apply_ignored_events(events, cx));
                    }
                    ProjectUpdate::Git => {
                        let status = project.read(cx).git().status.as_ref().clone();
                        this.tool.update(cx, |t, cx| t.set_git_status(status, cx));
                    }
                    // A new repository, or new filters.
                    ProjectUpdate::Repository | ProjectUpdate::Options => {
                        let replaced = project.read(cx).project().as_ref().clone();
                        this.tool
                            .update(cx, |t, cx| t.replace_project(replaced, cx));
                    }
                    ProjectUpdate::Index(_) => {}
                },
            ));
        }
        Self {
            tool,
            _subscriptions: subscriptions,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<FilesTool> {
        &self.tool
    }

    /// Expands, selects and scrolls to `path`.
    pub fn reveal(&self, path: &Path, cx: &mut App) -> bool {
        self.tool.update(cx, |t, cx| t.reveal(path, cx))
    }
}

impl TabItem for FilesItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Files.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Files.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Files)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        tool_item(ToolId::Files)
    }
}

// ----- Git -----

/// The toast of a commit message the agent (or the person's command) could not write: its reason,
/// and Sign In when that is it and Glint can run it.
pub fn message_failed(
    author: &glint_git_ui::git::write_message::Author,
    reason: &str,
    sign_in: bool,
    cx: &App,
) -> Notification {
    use glint_git_ui::git::write_message;
    let notification = Notification::error(write_message::failure_text(author, reason, cx));
    match author.sign_in_id().filter(|_| sign_in) {
        Some(id) => notification.action_with(
            glint_l10n::tr!(glint_ui::locale(cx), "Sign In"),
            write_message::SIGN_IN_COMMAND,
            id,
        ),
        None => notification,
    }
}

/// The Git tool.
pub struct GitItem {
    tool: Entity<GitTool>,
    /// The change count the tab shows (re-rendered only when it changes).
    changes: usize,
    _subscriptions: Vec<Subscription>,
}

adapter!(GitItem, tool);

impl GitItem {
    /// A Git tool for the context's repository.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(|cx| GitTool::new(window, cx));
        let repo = ctx
            .project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned());
        tool.update(cx, |t, cx| t.set_repository(repo, cx));
        let mut subscriptions = vec![cx.subscribe(&tool, |_, _, event: &GitEvent, cx| {
            let short = |oid: &str| oid.chars().take(7).collect::<String>();
            match event {
                GitEvent::OpenDiff {
                    path,
                    staged,
                    preview,
                } => cx.emit(ItemEvent::Request(Request::OpenDiff {
                    path: path.clone(),
                    staged: *staged,
                    preview: *preview,
                })),
                GitEvent::OpenFile { path } => cx.emit(ItemEvent::OpenPath {
                    path: path.clone(),
                    mode: OpenMode::Permanent,
                    position: None,
                }),
                GitEvent::ShowCommit { oid, preview } => {
                    cx.emit(ItemEvent::Request(Request::ShowCommit {
                        oid: oid.clone(),
                        preview: *preview,
                    }))
                }
                GitEvent::OpenCommitFileDiff {
                    oid,
                    short_oid,
                    path,
                    previous_path,
                    preview,
                } => cx.emit(ItemEvent::Request(Request::OpenCommitFileDiff {
                    revision: crate::items::revision::Revision {
                        oid: oid.clone(),
                        short_oid: short_oid.clone(),
                        path: path.clone(),
                    },
                    previous_path: previous_path.clone(),
                    preview: *preview,
                })),
                GitEvent::OpenFileAtCommit {
                    oid,
                    short_oid,
                    path,
                } => cx.emit(ItemEvent::Request(Request::OpenFileAtCommit {
                    revision: crate::items::revision::Revision {
                        oid: oid.clone(),
                        short_oid: short_oid.clone(),
                        path: path.clone(),
                    },
                })),
                GitEvent::Committed { oid } => {
                    cx.emit(ItemEvent::Notify(Notification::success(format!(
                        "Committed {}",
                        short(oid)
                    ))));
                    cx.emit(ItemEvent::Request(Request::GitChanged));
                }
                GitEvent::RepositoryChanged => cx.emit(ItemEvent::Request(Request::GitChanged)),
                GitEvent::InitRepository => cx.emit(ItemEvent::Request(Request::InitRepository)),
                GitEvent::PickHistoryScope => cx.emit(ItemEvent::Request(Request::PickHistoryRefs)),
                GitEvent::Error { message } => cx.emit(ItemEvent::Notify(
                    Notification::error("Git").message(message.clone()),
                )),
                GitEvent::RunCommand(id) => cx.emit(ItemEvent::RunCommand((*id).into())),
                GitEvent::MessageFailed {
                    author,
                    reason,
                    sign_in,
                } => cx.emit(ItemEvent::Notify(message_failed(
                    author, reason, *sign_in, cx,
                ))),
            }
        })];
        if let Some(project) = &ctx.project {
            subscriptions.push(cx.subscribe(
                project,
                |this, project, update: &ProjectUpdate, cx| match update {
                    ProjectUpdate::Files(events) => {
                        this.tool.update(cx, |t, cx| t.apply_events(events, cx));
                    }
                    ProjectUpdate::Repository => {
                        let repo = project.read(cx).project().repository().cloned();
                        this.tool.update(cx, |t, cx| t.set_repository(repo, cx));
                    }
                    // Git leaves ignored files out, whatever the tree lists.
                    ProjectUpdate::Git
                    | ProjectUpdate::Index(_)
                    | ProjectUpdate::IgnoredFiles(_)
                    | ProjectUpdate::Options => {}
                },
            ));
        }
        // A file's history reads as `git.timeline.*` says.
        let timeline = timeline_options(cx);
        tool.update(cx, |t, cx| t.set_timeline(timeline, cx));
        subscriptions.push(
            cx.observe_global::<glint_base::config::AppConfig>(|this, cx| {
                let timeline = timeline_options(cx);
                this.tool.update(cx, |t, cx| t.set_timeline(timeline, cx));
            }),
        );
        // The tab's count follows the tool's status.
        subscriptions.push(cx.observe(&tool, |this: &mut Self, tool, cx| {
            let changes = tool.read(cx).change_count();
            if changes != this.changes {
                this.changes = changes;
                cx.emit(ItemEvent::Changed);
            }
        }));
        Self {
            tool,
            changes: 0,
            _subscriptions: subscriptions,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<GitTool> {
        &self.tool
    }

    /// Reloads status, log and stashes.
    pub fn refresh(&self, cx: &mut App) {
        self.tool.update(cx, |t, cx| t.refresh(cx));
    }
}

/// `git.timeline.*` in the Git tool's terms.
fn timeline_options(cx: &App) -> glint_git_ui::git::TimelineOptions {
    let settings = glint_base::config::settings(cx);
    let explorer = &settings.explorer;
    glint_git_ui::git::TimelineOptions {
        show_author: explorer.timeline_show_author,
        date: match explorer.timeline_date {
            glint_settings::settings::TimelineDate::Committed => {
                glint_git_ui::git::TimelineDate::Committed
            }
            glint_settings::settings::TimelineDate::Authored => {
                glint_git_ui::git::TimelineDate::Authored
            }
        },
        show_uncommitted: explorer.timeline_show_uncommitted,
    }
}

impl TabItem for GitItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Git.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Git.icon())
    }

    /// The number of changes, as VS Code's Source Control badge (`scm.countBadge`).
    fn tab_badge(&self, cx: &App) -> Option<SharedString> {
        if glint_base::config::settings(cx).explorer.count_badge
            == glint_settings::settings::CountBadge::Off
            || self.changes == 0
        {
            return None;
        }
        Some(if self.changes > 999 {
            "999+".into()
        } else {
            self.changes.to_string().into()
        })
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Git)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        tool_item(ToolId::Git)
    }
}

// ----- GitHub Actions -----

/// GitHub Actions: the tool, fed by the window's
/// [`GitHubActions`](glint_base::github::GitHubActions).
pub struct ActionsItem {
    tool: Entity<ActionsTool>,
    _subscriptions: Vec<Subscription>,
}

adapter!(ActionsItem, tool);

impl ActionsItem {
    /// GitHub Actions for the context's window.
    pub fn new(ctx: &ToolContext, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(ActionsTool::new);
        let mut subscriptions = Vec::new();
        if let Some(github) = ctx.github.clone() {
            let model = github.read(cx).model(cx);
            tool.update(cx, |t, cx| t.set_model(model, cx));
            github.update(cx, |github, cx| github.tool_opened(&tool, cx));
            subscriptions.push(cx.observe(&github, |this: &mut Self, github, cx| {
                let model = github.read(cx).model(cx);
                this.tool.update(cx, |t, cx| t.set_model(model, cx));
            }));
            let weak = github.downgrade();
            subscriptions.push(cx.subscribe(&tool, move |_, _, event: &ActionsEvent, cx| {
                match event.clone() {
                    ActionsEvent::SignIn => {
                        cx.emit(ItemEvent::RunCommand("glint.github.signIn".into()))
                    }
                    ActionsEvent::OpenUrl(url) => cx.open_url(&url),
                    ActionsEvent::Refresh => {
                        weak.update(cx, |github, cx| github.refresh_by_hand(cx))
                            .ok();
                    }
                    ActionsEvent::LoadJobs(run) => {
                        weak.update(cx, |github, cx| github.load_jobs(run, cx)).ok();
                    }
                    ActionsEvent::LoadWorkflowRuns(workflow) => {
                        weak.update(cx, |github, cx| github.load_workflow_runs(workflow, cx))
                            .ok();
                    }
                    ActionsEvent::OpenLog { run, job, step } => {
                        weak.update(cx, |github, cx| github.request_log(run, job, step, cx))
                            .ok();
                    }
                    ActionsEvent::Rerun(run) => {
                        weak.update(cx, |github, cx| {
                            github.run_action(RunAction::Rerun, run, cx)
                        })
                        .ok();
                    }
                    ActionsEvent::RerunFailedJobs(run) => {
                        weak.update(cx, |github, cx| {
                            github.run_action(RunAction::RerunFailedJobs, run, cx)
                        })
                        .ok();
                    }
                    ActionsEvent::Cancel(run) => {
                        weak.update(cx, |github, cx| {
                            github.run_action(RunAction::Cancel, run, cx)
                        })
                        .ok();
                    }
                    ActionsEvent::RunWorkflow(workflow) => {
                        weak.update(cx, |github, cx| github.request_run_form(workflow, cx))
                            .ok();
                    }
                    // Remembered in settings.json, as explorer.confirmDelete is; ⌘,
                    // (glint.github.confirmCancelRun) turns the question back on.
                    ActionsEvent::StopAskingBeforeCancel => {
                        if let Err(error) = glint_base::config::write_user_setting(
                            "glint.github.confirmCancelRun",
                            serde_json::Value::Bool(false),
                            cx,
                        ) {
                            cx.emit(ItemEvent::Notify(
                                Notification::error("Could not save the setting")
                                    .message(error.to_string()),
                            ));
                        }
                    }
                }
            }));
        }
        Self {
            tool,
            _subscriptions: subscriptions,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<ActionsTool> {
        &self.tool
    }
}

impl TabItem for ActionsItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Actions.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Actions.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Actions)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        tool_item(ToolId::Actions)
    }
}

// ----- Search -----

/// The Search tool.
pub struct SearchItem {
    tool: Entity<SearchTool>,
    _subscription: Subscription,
}

adapter!(SearchItem, tool);

impl SearchItem {
    /// A Search tool over the context's project.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(|cx| SearchTool::new(window, cx));
        if let Some(project) = &ctx.project {
            let (root, options) = {
                let project = project.read(cx).project();
                (project.root().to_path_buf(), project.options().clone())
            };
            tool.update(cx, |t, cx| t.set_root(Some(root), options, cx));
        }
        let subscription = cx.subscribe(&tool, |_, _, event: &SearchToolEvent, cx| {
            let event = match event {
                SearchToolEvent::OpenAt {
                    path,
                    range,
                    preview,
                } => ItemEvent::Request(Request::OpenRange {
                    path: path.clone(),
                    start: position(&range.start),
                    end: position(&range.end),
                    preview: *preview,
                }),
                SearchToolEvent::FilesReplaced {
                    paths,
                    replacements,
                } => ItemEvent::Request(Request::FilesReplaced {
                    paths: paths.clone(),
                    replacements: *replacements,
                }),
                SearchToolEvent::Error { message } => {
                    ItemEvent::Notify(Notification::error("Search").message(message.clone()))
                }
            };
            cx.emit(event);
        });
        Self {
            tool,
            _subscription: subscription,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<SearchTool> {
        &self.tool
    }

    /// Unsaved buffers searched instead of their files.
    pub fn set_buffers(&self, buffers: HashMap<PathBuf, Arc<str>>, cx: &mut App) {
        self.tool.update(cx, |t, _| t.set_buffers(buffers));
    }

    /// Searches for `query` and focuses the query field.
    pub fn search(&self, query: &str, window: &mut Window, cx: &mut App) {
        self.tool.update(cx, |t, cx| {
            if !query.is_empty() {
                t.set_query(query, window, cx);
            }
            t.focus_query(window, cx);
        });
    }
}

impl TabItem for SearchItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Search.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Search.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Search)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        tool_item(ToolId::Search)
    }
}

// ----- Changes -----

/// The Changes tool: the current branch against the one it left.
pub struct ChangesItem {
    tool: Entity<ChangesTool>,
    /// The agent chat's worktree the tab is bound to.
    bound: Option<glint_agent_ui::changes::BoundWorktree>,
    _subscriptions: Vec<Subscription>,
}

adapter!(ChangesItem, tool);

impl ChangesItem {
    /// A Changes tool for the context's repository.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(|cx| ChangesTool::new(window, cx));
        let repo = ctx
            .project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned());
        tool.update(cx, |t, cx| t.set_repository(repo, cx));
        Self::with_tool(ctx, tool, false, cx)
    }

    /// A Changes tab bound to an agent chat's worktree: `main → glint/…`, the base being where the
    /// branch left it, with Merge into the base in its header.
    pub fn for_worktree(
        ctx: &ToolContext,
        worktree: glint_agent_ui::agent::WorktreeInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tool = cx.new(|cx| ChangesTool::new(window, cx));
        let git = ctx
            .project
            .as_ref()
            .and_then(|p| {
                p.read(cx)
                    .project()
                    .repository()
                    .map(|repo| repo.options().clone())
            })
            .unwrap_or_default();
        let repo = glint_project::git::Repository::discover_with(&worktree.path, git)
            .ok()
            .flatten()
            .map(std::sync::Arc::new);
        let base = worktree
            .base
            .branch
            .clone()
            .unwrap_or_else(|| worktree.base.commit.clone());
        let bound = glint_agent_ui::changes::BoundWorktree {
            path: worktree.path.clone(),
            name: worktree.name(),
            base_label: worktree.base_label(),
            there: None,
        };
        tool.update(cx, |t, cx| match repo {
            Some(repo) => t.bind_worktree(repo, base, bound, cx),
            None => t.set_repository(None, cx),
        });
        Self::with_tool(ctx, tool, true, cx)
    }

    /// A Changes tab with what an agent chat did on another machine, brought into the project's
    /// repository here: `main → glint/…`, with Merge into the base in its header.
    pub fn for_work_there(
        ctx: &ToolContext,
        work: glint_agent_ui::agent::WorkThere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tool = cx.new(|cx| ChangesTool::new(window, cx));
        let repo = ctx.project.as_ref().and_then(|project| {
            let repo = project.read(cx).project().repository().cloned();
            // The window may show another folder than the chat's.
            repo.filter(|repo| repo.work_dir() == work.project)
        });
        let repo = repo.or_else(|| {
            glint_project::git::Repository::discover(&work.project)
                .ok()
                .flatten()
                .map(std::sync::Arc::new)
        });
        tool.update(cx, |t, cx| match repo {
            Some(repo) => t.bind_there(repo, work, cx),
            None => t.set_repository(None, cx),
        });
        Self::with_tool(ctx, tool, true, cx)
    }

    /// The worktree the tab is bound to, if it is a worktree's.
    pub fn worktree(&self) -> Option<glint_agent_ui::changes::BoundWorktree> {
        // Read through the entity: the tab is drawn from the tool's state.
        self.bound.clone()
    }

    fn with_tool(
        ctx: &ToolContext,
        tool: Entity<ChangesTool>,
        bound: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let bound_worktree = if bound {
            tool.read(cx).bound_worktree().cloned()
        } else {
            None
        };
        let mut subscriptions =
            vec![
                cx.subscribe(&tool, |this, _, event: &ChangesEvent, cx| match event {
                    ChangesEvent::MergeWorktree { path } => {
                        cx.emit(ItemEvent::Request(Request::MergeWorktreeFromChanges {
                            path: path.clone(),
                        }))
                    }
                    ChangesEvent::PullRequest { path } => {
                        cx.emit(ItemEvent::Request(Request::PullRequestFromChanges {
                            path: path.clone(),
                        }))
                    }
                    ChangesEvent::OpenFile { path } => cx.emit(ItemEvent::OpenPath {
                        path: path.clone(),
                        mode: OpenMode::Permanent,
                        position: None,
                    }),
                    ChangesEvent::OpenFileThere {
                        machine,
                        name,
                        path,
                        shown,
                    } => cx.emit(ItemEvent::Request(Request::OpenRemoteFile {
                        machine: machine.clone(),
                        name: name.clone(),
                        path: path.clone(),
                        shown: shown.clone(),
                        line: None,
                    })),
                    ChangesEvent::OpenUrl { url } => cx.open_url(url),
                    ChangesEvent::AddToChat { path } => {
                        cx.emit(ItemEvent::Request(Request::AddToChat {
                            path: path.clone(),
                        }))
                    }
                    ChangesEvent::ModeChanged { side_by_side } => {
                        cx.emit(ItemEvent::Request(Request::DiffModeChanged {
                            side_by_side: *side_by_side,
                        }))
                    }
                    ChangesEvent::SendComments { folder, order } => {
                        cx.emit(ItemEvent::Request(Request::SendReviewComments {
                            folder: folder.clone(),
                            order: order.clone(),
                            worktree: this.bound.as_ref().map(|bound| bound.path.clone()),
                        }))
                    }
                    ChangesEvent::FindIssues { folder } => {
                        cx.emit(ItemEvent::Request(Request::FindIssues {
                            folder: folder.clone(),
                            worktree: this.bound.as_ref().map(|bound| bound.path.clone()),
                        }))
                    }
                    ChangesEvent::FixFindings { folder, ids } => {
                        cx.emit(ItemEvent::Request(Request::FixFindings {
                            folder: folder.clone(),
                            ids: ids.clone(),
                            worktree: this.bound.as_ref().map(|bound| bound.path.clone()),
                        }))
                    }
                }),
            ];
        if let Some(project) = &ctx.project {
            subscriptions.push(cx.subscribe(
                project,
                |this, project, update: &ProjectUpdate, cx| match update {
                    // Edits (and new files) change the branch's changes.
                    ProjectUpdate::Files(_) => {
                        this.tool.update(cx, |t, cx| t.files_changed(cx));
                    }
                    // A worktree's tab keeps the worktree's repository.
                    ProjectUpdate::Repository if this.bound.is_some() => {
                        this.tool.update(cx, |t, cx| t.refresh(cx));
                    }
                    ProjectUpdate::Repository => {
                        let repo = project.read(cx).project().repository().cloned();
                        this.tool.update(cx, |t, cx| t.set_repository(repo, cx));
                    }
                    // A commit, a checkout, a fetch.
                    ProjectUpdate::Git => this.tool.update(cx, |t, cx| t.refresh(cx)),
                    // Ignored files are never a branch's changes, whatever the tree lists.
                    ProjectUpdate::Index(_)
                    | ProjectUpdate::IgnoredFiles(_)
                    | ProjectUpdate::Options => {}
                },
            ));
        }
        Self {
            tool,
            bound: bound_worktree,
            _subscriptions: subscriptions,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<ChangesTool> {
        &self.tool
    }

    /// Compares again.
    pub fn refresh(&self, cx: &mut App) {
        self.tool.update(cx, |t, cx| t.refresh(cx));
    }
}

impl TabItem for ChangesItem {
    /// "Changes", or "Changes · fix-the-caret-blink" for a worktree's.
    fn tab_title(&self, cx: &App) -> SharedString {
        let name = ToolId::Changes.name(glint_ui::locale(cx));
        match &self.bound {
            Some(worktree) => format!("{name} · {}", worktree.name).into(),
            None => name.into(),
        }
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Changes.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Changes)
    }

    /// A worktree's tab is not kept: its chat opens it again.
    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        if self.bound.is_some() {
            return None;
        }
        tool_item(ToolId::Changes)
    }
}

// ----- Structure -----

/// The Structure tool (outline of the active editor, fed by the workspace).
pub struct StructureItem {
    tool: Entity<StructureTool>,
    /// What the outline was last fed from: (editor entity, outline pointer).
    source: Option<(gpui_kit::EntityId, usize)>,
    _subscription: Subscription,
}

adapter!(StructureItem, tool);

impl StructureItem {
    /// An empty Structure tool.
    pub fn new(_ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(|cx| StructureTool::new(window, cx));
        let subscription = cx.subscribe(&tool, |_, _, event: &StructureEvent, cx| {
            let StructureEvent::RevealRange { range, name_range } = event;
            cx.emit(ItemEvent::Request(Request::RevealInEditor {
                range: range.clone(),
                name_range: name_range.clone(),
            }));
        });
        Self {
            tool,
            source: None,
            _subscription: subscription,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<StructureTool> {
        &self.tool
    }

    /// Shows the outline of `editor` (only rebuilt when the editor or its parse
    /// changed) and moves the caret highlight.
    pub fn show(
        &mut self,
        editor: Option<gpui_kit::EntityId>,
        symbols: &Arc<[Symbol]>,
        caret: Option<Range<usize>>,
        cx: &mut App,
    ) {
        let source = editor.map(|id| (id, Arc::as_ptr(symbols) as *const u8 as usize));
        if source != self.source {
            self.source = source;
            let symbols = symbols.to_vec();
            self.tool
                .update(cx, |t, cx| t.set_outline(symbols, caret, cx));
        } else {
            self.tool.update(cx, |t, cx| t.set_active(caret, cx));
        }
    }
}

impl TabItem for StructureItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Structure.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Structure.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Structure)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        tool_item(ToolId::Structure)
    }
}

// ----- Problems -----

/// The Problems tool.
pub struct ProblemsItem {
    tool: Entity<ProblemsTool>,
    _subscription: Subscription,
}

adapter!(ProblemsItem, tool);

impl ProblemsItem {
    /// A Problems tool for the context's project.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tool = cx.new(|cx| ProblemsTool::new(window, cx));
        let root = ctx
            .project
            .as_ref()
            .map(|p| p.read(cx).root().to_path_buf());
        tool.update(cx, |t, cx| t.set_root(root, cx));
        let subscription = cx.subscribe(&tool, |_, _, event: &ProblemsEvent, cx| {
            let ProblemsEvent::OpenAt {
                path,
                range,
                preview,
            } = event;
            cx.emit(ItemEvent::Request(Request::OpenRange {
                path: path.clone(),
                start: position(&range.start),
                end: position(&range.end),
                preview: *preview,
            }));
        });
        Self {
            tool,
            _subscription: subscription,
        }
    }

    /// The tool view.
    pub fn tool(&self) -> &Entity<ProblemsTool> {
        &self.tool
    }
}

impl TabItem for ProblemsItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Problems.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Problems.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Problems)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        tool_item(ToolId::Problems)
    }
}

// ----- Agent -----

/// The agent chat tool (Claude Code).
pub struct AgentItem {
    tool: Entity<AgentView>,
    /// The window it is a tab of. A chat shown in two windows asks what it asks of the one the
    /// person is in, so this tab passes on only what the chat asks while its window is the chat's
    /// acting one.
    window: gpui_kit::AnyWindowHandle,
    _subscription: Subscription,
    /// The chat follows the app's GitHub sign-in.
    _github: Subscription,
}

/// The app's GitHub sign-in, as a chat takes it: its client, and whether it is the GitHub CLI's.
fn github_link(account: &Entity<glint_base::github::Account>, cx: &App) -> GitHubLink {
    let account = account.read(cx);
    GitHubLink {
        client: account.client(),
        cli: matches!(account.sign_in(), glint_base::github::SignIn::Cli { .. }),
    }
}

adapter!(AgentItem, tool);

/// `glint.agent.pullRequestMergeMethod`, as GitHub's API names the method.
pub fn merge_method(settings: &glint_settings::Settings) -> glint_github::MergeMethod {
    glint_github::MergeMethod::from_setting(settings.glint.agent_pull_request_merge_method.as_str())
        .unwrap_or_default()
}

/// How terminal chats run: the commands, the help line, and the terminal's look and environment as
/// the terminal tabs have them.
pub fn terminal_options(
    settings: &glint_settings::Settings,
) -> glint_agent_ui::agent::terminal_chat::TerminalOptions {
    let spawn = crate::items::terminal::spawn_options(None, settings);
    glint_agent_ui::agent::terminal_chat::TerminalOptions {
        commands: settings.glint.agent_terminal_commands.clone(),
        bell_hint: settings.glint.agent_terminal_bell_hint,
        style: Some(crate::items::terminal::style_from_settings(settings)),
        env: spawn.env,
        shell: spawn.shell,
        scrollback: spawn.scrollback,
    }
}

/// How a chat's worktree is made, here or on a machine of `glint.machines`, from the settings and the
/// project's git (trusted or not), and `glint.agent.worktree`: what a new chat starts with.
pub fn worktree_options(
    project: Option<&Entity<ProjectState>>,
    settings: &glint_settings::Settings,
    cx: &App,
) -> (
    glint_agent_ui::agent::WorktreeOptions,
    glint_agent_ui::agent::Place,
) {
    let glint = &settings.glint;
    let options = glint_agent_ui::agent::WorktreeOptions {
        settings: glint_project::git::worktree::WorktreeSettings {
            folder: glint.agent_worktree_folder.clone(),
            branch_prefix: glint.agent_worktree_branch_prefix.clone(),
            home: dirs::home_dir(),
            // Linked when a worktree is made, from the setting or Orca's file.
            shared_folders: Vec::new(),
        },
        git: project
            .and_then(|project| {
                project
                    .read(cx)
                    .project()
                    .repository()
                    .map(|repo| repo.options().clone())
            })
            .unwrap_or_default(),
        // A new worktree's setup, Remove Worktree's cleanup and the shared folders.
        setup: glint.agent_worktree_setup.clone(),
        cleanup: glint.agent_worktree_cleanup.clone(),
        shared_folders: glint.agent_worktree_shared_folders.clone(),
        // The machines of the Local menu, and the one a new chat goes to.
        machines: glint.machines.clone(),
        machine: glint.agent_machine.clone(),
    };
    let kept = if glint.agent_worktree {
        glint_agent_ui::agent::Place::Worktree
    } else {
        glint_agent_ui::agent::Place::Local
    };
    (options, kept)
}

/// Gives the app the choices every chat shares from `glint`: the dictation language (only
/// while no chat set it), the model and the effort picked last for each agent, and the runs
/// of Several Agents. Every new chat does this; Work also does it for a task chat of another
/// folder when no chat did yet, so the choices it restores are the window's.
pub fn seed_agent_choices(glint: &glint_settings::settings::GlintSettings, cx: &mut App) {
    glint_agent_ui::agent::init_dictation_language(glint.agent_dictation_language.clone(), cx);
    // A chat starts with the model and the effort picked last: the model
    // menu keeps them in the settings.
    for (agent, model, effort) in [
        (
            glint_agent::Agent::Claude,
            &glint.agent_claude_model,
            &glint.agent_claude_effort,
        ),
        (
            glint_agent::Agent::Codex,
            &glint.agent_codex_model,
            &glint.agent_codex_effort,
        ),
        (
            glint_agent::Agent::Cursor,
            &glint.agent_cursor_model,
            &glint.agent_cursor_effort,
        ),
    ] {
        let choice = glint_agent_ui::agent::ModelChoice {
            model: model.clone().unwrap_or_default(),
            effort: effort.clone().filter(|effort| !effort.is_empty()),
        };
        glint_agent_ui::agent::set_last_picked(agent, choice, cx);
    }
    glint_agent_ui::agent::set_last_ultracode(glint.agent_claude_ultracode, cx);
    // And in the mode picked last.
    for (agent, mode) in [
        (glint_agent::Agent::Claude, &glint.agent_claude_mode),
        (glint_agent::Agent::Codex, &glint.agent_codex_mode),
        (glint_agent::Agent::Cursor, &glint.agent_cursor_mode),
    ] {
        let mode = mode
            .as_deref()
            .and_then(glint_agent::PermissionMode::from_cli);
        glint_agent_ui::agent::set_last_mode(agent, mode, cx);
    }
    // An added agent's are the entries of its id in the object keys.
    for info in glint_tools::agents::list(cx) {
        let glint_agent::Agent::Added(added) = info.agent else {
            continue;
        };
        let choice = glint_agent_ui::agent::ModelChoice {
            model: glint
                .agent_models
                .get(added.id())
                .cloned()
                .unwrap_or_default(),
            effort: glint
                .agent_efforts
                .get(added.id())
                .cloned()
                .filter(|effort| !effort.is_empty()),
        };
        glint_agent_ui::agent::set_last_picked(info.agent, choice, cx);
    }
    // The runs picked last for several agents.
    let kept_runs = glint
        .agent_runs
        .iter()
        .filter_map(|run| {
            Some(glint_agent_ui::agent::RunPick {
                agent: glint_tools::agents::find(&run.agent, cx)?,
                model: run.model.clone(),
            })
        })
        .collect();
    glint_agent_ui::agent::set_kept_runs(kept_runs, cx);
}

impl AgentItem {
    /// A chat for the context's project.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let root = ctx
            .project
            .as_ref()
            .map(|p| p.read(cx).root().to_path_buf());
        let glint = &ctx.settings.glint;
        let program = glint.agent_claude_path.clone().unwrap_or_default();
        let codex = glint.agent_codex_path.clone().unwrap_or_default();
        let cursor = glint.agent_cursor_path.clone().unwrap_or_default();
        // An agent of glint.agent.servers or a profile, as the list names it.
        let pick = glint_tools::agents::find_pick(glint.default_agent().as_str(), cx)
            .unwrap_or_else(|| glint_tools::agents::Pick::agent(glint_agent::Agent::Claude));
        // How much of the plan's limits is left, and whether Anthropic is asked.
        glint_agent_ui::agent::usage::set_codex_program(codex.clone(), cx);
        glint_agent_ui::agent::usage::set_mode(glint.agent_usage_limits, cx);
        seed_agent_choices(glint, cx);
        let (options, kept) = worktree_options(ctx.project.as_ref(), &ctx.settings, cx);
        let draft = glint.agent_pull_request_draft;
        // Its pull request's checks: Auto-fix and the merge card's method.
        let auto_fix = glint.agent_pull_request_auto_fix;
        let follow = glint.agent_follow_by_default;
        let method = merge_method(&ctx.settings);
        let account = glint_base::github::account(cx);
        let link = github_link(&account, cx);
        let terminal = terminal_options(&ctx.settings);
        let tool = cx.new(|cx| {
            let mut view = AgentView::new(root, &program, window, cx);
            view.set_codex_program(&codex, window, cx);
            view.set_cursor_program(&cursor, window, cx);
            // A new chat talks to the agent of `glint.agent.defaultAgent`, with its profile.
            view.set_default_pick(pick, cx);
            // Where it works, and how its worktree is made.
            view.set_worktree_options(options, kept, cx);
            // Its pull requests: the GitHub sign-in and the Draft kept.
            view.set_pull_request_draft(draft);
            view.set_pull_request_auto_fix(auto_fix, cx);
            view.set_pull_request_merge_method(method);
            view.set_github(link, cx);
            // Its Terminal list, and how a terminal chat runs.
            view.set_terminal_options(terminal, cx);
            // It follows its agent through its files as `glint.agent.followByDefault` says, until
            // it is turned off.
            view.set_following(follow, cx);
            view
        });
        Self::wrap(tool, window, cx)
    }

    /// A tab of `chat`, a chat that another window shows already ("Open in Project Window", the
    /// Agents window selecting a project window's chat). The chat is the same one: one session, one
    /// process, one thread, one draft.
    pub fn with_chat(chat: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::wrap(chat, window, cx)
    }

    /// The tab of `tool`, in `window`: it follows the app's GitHub sign-in and passes on
    /// what the chat asks.
    fn wrap(tool: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let account = glint_base::github::account(cx);
        let chat = tool.clone();
        let github = cx.observe(&account, move |_, account, cx| {
            let link = github_link(&account, cx);
            chat.update(cx, |view, cx| view.set_github(link, cx));
        });
        let subscription = cx.subscribe(&tool, |this, chat, event: &AgentEvent, cx| {
            // A title or a state every window's tab shows; the rest is asked of the window
            // the person is in.
            if *event != AgentEvent::TitleChanged
                && chat.read(cx).acting_window() != Some(this.window)
            {
                return;
            }
            this.pass_on(chat, event, cx);
        });
        // A tab that closes, or a chat the Agents window lets go of: the chat no longer asks this
        // window. Held weakly: a chat with no other view ends.
        let chat = tool.downgrade();
        let handle = window.window_handle();
        cx.on_release(move |_, cx| {
            cx.defer(move |cx| {
                chat.update(cx, |chat, cx| chat.leave_window(handle, cx))
                    .ok();
            });
        })
        .detach();
        Self {
            tool,
            window: handle,
            _subscription: subscription,
            _github: github,
        }
    }

    /// What the chat asks, as the tab's events: the window does it.
    fn pass_on(&mut self, chat: Entity<AgentView>, event: &AgentEvent, cx: &mut Context<Self>) {
        match event {
            AgentEvent::Follow(target) => cx.emit(ItemEvent::Request(Request::FollowAgent {
                chat: chat.downgrade(),
                path: target.path.clone(),
                line: target.line,
            })),
            AgentEvent::FollowChanged { .. } => cx.emit(ItemEvent::Request(Request::FollowChanged)),
            // A file a chat on another machine names is there, not here.
            AgentEvent::OpenFile { path, line }
                if let Some(remote) = chat.read(cx).remote().cloned() =>
            {
                let folder = chat.read(cx).session().cwd().to_path_buf();
                let there = glint_agent::remote::path_there(&remote, &folder, path)
                    .unwrap_or_else(|| path.display().to_string());
                cx.emit(ItemEvent::Request(Request::OpenRemoteFile {
                    machine: remote.machine.clone(),
                    name: remote.name,
                    path: there,
                    shown: path.clone(),
                    line: *line,
                }));
            }
            AgentEvent::OpenFile { path, line } => cx.emit(ItemEvent::OpenPath {
                path: path.clone(),
                mode: OpenMode::Permanent,
                // The event's line is 1-based; the shell's is 0-based.
                position: line.map(|line| (line.saturating_sub(1), 0)),
            }),
            AgentEvent::OpenChat {
                agent,
                profile,
                place,
            } => cx.emit(ItemEvent::Request(Request::OpenAgentChat {
                agent: *agent,
                profile: profile.clone(),
                place: *place,
            })),
            AgentEvent::PlacePicked { worktree } => {
                cx.emit(ItemEvent::Request(Request::AgentPlacePicked {
                    worktree: *worktree,
                }))
            }
            AgentEvent::MachinePicked { id } => {
                cx.emit(ItemEvent::Request(Request::AgentMachinePicked {
                    id: id.clone(),
                }))
            }
            AgentEvent::ShowMachines => {
                cx.emit(ItemEvent::RunCommand("glint.machines.show".into()))
            }
            AgentEvent::ReviewThere { work } => cx.emit(ItemEvent::Request(Request::ReviewThere {
                work: work.clone(),
            })),
            AgentEvent::ReviewWorktree { worktree } => {
                cx.emit(ItemEvent::Request(Request::ReviewWorktree {
                    worktree: worktree.clone(),
                }))
            }
            // Several agents.
            AgentEvent::RunsPicked(runs) => cx.emit(ItemEvent::Request(Request::AgentRunsPicked {
                runs: runs.clone(),
            })),
            AgentEvent::StartRuns(request) => {
                cx.emit(ItemEvent::Request(Request::StartAgentRuns {
                    request: request.clone(),
                }))
            }
            AgentEvent::BringToFront => cx.emit(ItemEvent::Request(Request::BringToFront)),
            AgentEvent::CompareRuns { group } => {
                cx.emit(ItemEvent::Request(Request::CompareAgentRuns {
                    group: group.clone(),
                }))
            }
            AgentEvent::ShowFindings { .. } => cx.emit(ItemEvent::Request(Request::ShowFindings {
                worktree: chat.read(cx).chat_worktree().cloned(),
            })),
            AgentEvent::OpenFolderInNewWindow { path } => {
                cx.emit(ItemEvent::Request(Request::OpenFolderInNewWindow {
                    path: path.clone(),
                }))
            }
            AgentEvent::OpenGit => cx.emit(ItemEvent::Request(Request::OpenGit)),
            AgentEvent::RevealPath { path } => cx.emit(ItemEvent::Request(Request::RevealPath {
                path: path.clone(),
            })),
            AgentEvent::ShowCommit { commit, .. } => {
                cx.emit(ItemEvent::Request(Request::ShowCommit {
                    oid: commit.clone(),
                    preview: false,
                }))
            }
            // The tab shows the chat's title.
            AgentEvent::TitleChanged => cx.emit(ItemEvent::Changed),
            // A fork of the chat, and the chat a fork came from. A task the main chat names.
            AgentEvent::ShowTask { number } => {
                cx.emit(ItemEvent::Request(Request::ShowTask { number: *number }))
            }
            AgentEvent::Forked => cx.emit(ItemEvent::Request(Request::OpenForkedChat)),
            AgentEvent::ShowChat { chat, session } => {
                cx.emit(ItemEvent::Request(Request::ShowAgentChat {
                    chat: *chat,
                    session: session.clone(),
                }))
            }
            AgentEvent::RunInTerminal { command } => {
                cx.emit(ItemEvent::Request(Request::RunInTerminal {
                    command: command.clone(),
                }))
            }
            AgentEvent::UsageLimitsAsk => cx.emit(ItemEvent::Request(Request::AgentUsageLimitsAsk)),
            AgentEvent::ShowProfiles => {
                cx.emit(ItemEvent::RunCommand("glint.agent.profiles.open".into()))
            }
            AgentEvent::DictationLanguageChanged { language } => {
                cx.emit(ItemEvent::Request(Request::DictationLanguageChanged {
                    language: language.clone(),
                }))
            }
            AgentEvent::ContinuedIn => cx.emit(ItemEvent::Request(Request::OpenContinuedChat)),
            // A switch line's old profile.
            AgentEvent::OpenProfiles => {
                cx.emit(ItemEvent::RunCommand("glint.agent.profiles.open".into()))
            }
            // The Add Agent card: the Agents picker's registry tab.
            AgentEvent::AddAgent => cx.emit(ItemEvent::RunCommand("glint.agent.addAgent".into())),
            // The chat's MCP menu and cards.
            AgentEvent::McpShowServers => {
                cx.emit(ItemEvent::RunCommand("glint.mcp.showServers".into()))
            }
            AgentEvent::McpAddServer => {
                cx.emit(ItemEvent::RunCommand("glint.mcp.addServer".into()))
            }
            AgentEvent::McpImportServers => {
                cx.emit(ItemEvent::RunCommand("glint.mcp.importServers".into()))
            }
            AgentEvent::McpUseToken(server) => cx.emit(ItemEvent::Request(Request::McpUseToken {
                server: server.clone(),
            })),
            // Don't Show Again on a terminal chat's help line.
            AgentEvent::TerminalHintDismissed => {
                if let Err(error) = glint_base::config::write_user_setting(
                    "glint.agent.terminalBellHint",
                    serde_json::Value::Bool(false),
                    cx,
                ) {
                    cx.emit(ItemEvent::Notify(
                        Notification::error("Could not save the setting")
                            .message(error.to_string()),
                    ));
                }
            }
            // `/history`: the window's list of chats.
            AgentEvent::ShowChatList => {
                cx.emit(ItemEvent::RunCommand("glint.agents.findChats".into()))
            }
            // The list of chats that asked for it hears the chat itself.
            AgentEvent::ChatTrashed(_) | AgentEvent::ChatTrashFailed { .. } => {}
            // The card of an ACP agent held in an untrusted folder: Trust Folder.
            AgentEvent::TrustFolder => {
                cx.emit(ItemEvent::RunCommand("glint.trustWorkspace".into()))
            }
            AgentEvent::MessageFailed {
                author,
                reason,
                sign_in,
            } => cx.emit(ItemEvent::Notify(message_failed(
                author, reason, *sign_in, cx,
            ))),
            AgentEvent::SignInInTerminal {
                title,
                program,
                args,
                env,
                cwd,
            } => cx.emit(ItemEvent::Request(Request::SignInInTerminal {
                title: title.clone(),
                program: program.clone(),
                args: args.clone(),
                env: env.clone(),
                cwd: cwd.clone(),
                chat: chat.downgrade(),
            })),
            AgentEvent::ModePicked { agent, mode } => {
                cx.emit(ItemEvent::Request(Request::AgentModePicked {
                    agent: *agent,
                    mode: *mode,
                }))
            }
            AgentEvent::UltracodePicked { on } => {
                cx.emit(ItemEvent::Request(Request::AgentUltracodePicked {
                    on: *on,
                }))
            }
            AgentEvent::ModelPicked { agent, choice } => {
                cx.emit(ItemEvent::Request(Request::AgentModelPicked {
                    agent: *agent,
                    choice: choice.clone(),
                }))
            }
            // The pull-request card's Sign In: the GitHub tool's sign-in.
            AgentEvent::SignInToGitHub => {
                cx.emit(ItemEvent::RunCommand("glint.github.signIn".into()))
            }
            // GitHub refused the sign-in: signed out, as the GitHub tool does on a 401.
            AgentEvent::GitHubSignedOut => {
                let account = glint_base::github::account(cx);
                account.update(cx, |account, cx| account.sign_out(true, cx));
            }
            AgentEvent::PullRequestDraftPicked { draft } => {
                cx.emit(ItemEvent::Request(Request::AgentPullRequestDraft {
                    draft: *draft,
                }))
            }
            AgentEvent::PullRequestAutoFixPicked { on } => {
                cx.emit(ItemEvent::Request(Request::AgentPullRequestAutoFix {
                    on: *on,
                }))
            }
            AgentEvent::PullRequestMergeMethodPicked { method } => {
                cx.emit(ItemEvent::Request(Request::AgentPullRequestMergeMethod {
                    method: method.setting().to_owned(),
                }))
            }
            // The chat's dev servers: the window runs them.
            AgentEvent::Preview(request) => {
                cx.emit(ItemEvent::Request(Request::Preview(request.clone())))
            }
        }
    }

    /// The chat view.
    pub fn tool(&self) -> &Entity<AgentView> {
        &self.tool
    }
}

impl TabItem for AgentItem {
    /// A terminal chat whose program still runs asks first: closing its last tab ends the program.
    /// Another window that shows it goes on showing it.
    fn close_confirmation(&self, cx: &App) -> Option<SharedString> {
        let view = self.tool.read(cx);
        let launch = view.terminal_launch()?;
        // Asked while a window is being updated (its Chats' Close Chat): the windows the chat
        // is drawn in, not the windows' tabs, say whether another one shows it.
        if !view.terminal_running() || view.windows(cx).len() > 1 {
            return None;
        }
        let locale = glint_ui::locale(cx);
        Some(
            glint_l10n::tr!(
                locale,
                "End {name}?",
                name = view.terminal_name().unwrap_or(&launch.name)
            )
            .into(),
        )
    }

    /// The start of the chat's first message, so chats side by side tell
    /// apart; "Agent" while it has none. Cut at the end, not in the middle as
    /// a file name is, and shorter: a chat panel is narrow.
    fn tab_title(&self, cx: &App) -> SharedString {
        const MAX: usize = 20;
        // What is left of a fork's title beside its mark, however long the mark is.
        const LEAST: usize = 8;
        let locale = glint_ui::locale(cx);
        let view = self.tool.read(cx);
        let Some(title) = view.shown_title(locale) else {
            return ToolId::Agent.name(locale).into();
        };
        if title.chars().count() <= MAX {
            return title.into();
        }
        // A fork keeps "(fork)" when its title is cut: it is what tells it from the chat
        // it came from, which starts the same.
        let mark = view.fork_mark(locale).unwrap_or_default();
        let start = &title[..title.len() - mark.len()];
        let room = MAX.saturating_sub(mark.chars().count()).max(LEAST);
        format!("{}{mark}", cut_at_word(start, room)).into()
    }

    /// A spinner while the chat works; a chat in a worktree has the branch icon.
    fn tab_icon(&self, cx: &App) -> TabIcon {
        let view = self.tool.read(cx);
        match view.activity() {
            Activity::Working | Activity::Waiting => TabIcon::Busy,
            Activity::Idle | Activity::Finished if view.chat_worktree().is_some() => {
                TabIcon::Lucide(glint_ui::IconName::GitBranch)
            }
            // A terminal chat has the terminal's icon.
            Activity::Idle | Activity::Finished if view.is_terminal() => {
                TabIcon::Lucide(glint_ui::IconName::Terminal)
            }
            Activity::Idle | Activity::Finished => TabIcon::Lucide(ToolId::Agent.icon()),
        }
    }

    /// The title, and a worktree chat's branch on a line of its own.
    fn tab_tooltip(&self, cx: &App) -> Option<SharedString> {
        let view = self.tool.read(cx);
        let locale = glint_ui::locale(cx);
        let title = view
            .shown_title(locale)
            .unwrap_or_else(|| ToolId::Agent.name(locale).to_string());
        Some(match view.chat_worktree() {
            Some(worktree) => format!("{title}\nWorktree {}", worktree.branch).into(),
            None => title.into(),
        })
    }

    /// "!" while the chat waits for the person, a dot when a turn ended out of
    /// sight (until the chat is seen).
    fn tab_badge(&self, cx: &App) -> Option<SharedString> {
        let view = self.tool.read(cx);
        // A terminal chat whose program ended badly: a red dot.
        if view.terminal_failed() && view.activity() != Activity::Waiting {
            return Some("●".into());
        }
        match view.activity() {
            Activity::Waiting => Some("!".into()),
            Activity::Finished => Some("●".into()),
            Activity::Idle | Activity::Working => None,
        }
    }

    fn tab_badge_tone(&self, cx: &App) -> glint_ui::Tone {
        let view = self.tool.read(cx);
        if view.terminal_failed() && view.activity() != Activity::Waiting {
            return glint_ui::Tone::Error;
        }
        match view.activity() {
            Activity::Waiting => glint_ui::Tone::Warning,
            _ => glint_ui::Tone::Accent,
        }
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Agent)
    }

    /// The chat's conversation and how it runs come back after a restart.
    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        let chat = self.tool.read(cx);
        // A terminal chat keeps its last screen too.
        let mut state = chat.saved_state_with(cx);
        // The chat's own folder, which a tab of another folder's window does not share: it comes
        // back there, not in the window's folder.
        if let (Some(fields), Some(root)) = (state.as_object_mut(), chat.root()) {
            fields.insert("project".into(), serde_json::json!(root));
        }
        // Where it stands in the lists of chats: a restart moves no row.
        let place = chats_list::chats_read(cx).and_then(|chats| chats.settled_place(&self.tool));
        if let Some(fields) = state.as_object_mut()
            && let Some(place) = place
            && let Ok(since) = place.duration_since(std::time::UNIX_EPOCH)
        {
            let micros = glint_platform::num::saturate::<u64>(since.as_micros());
            fields.insert(PLACE_KEY.into(), serde_json::json!(micros));
        }
        Some(SerializedItem::Tool {
            tool: ToolId::Agent.as_str().into(),
            state: Some(state),
        })
    }

    fn restore_state(
        &mut self,
        state: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A terminal chat comes back ended, with its last screen and Run Again.
        let terminal = self
            .tool
            .update(cx, |view, cx| view.restore_terminal(state, window, cx));
        if terminal {
            return;
        }
        self.tool
            .update(cx, |view, cx| view.restore_state(state, cx));
    }
}

// ----- Diff -----

/// A diff tab (git changes of one file).
pub struct DiffItem {
    view: Entity<DiffView>,
    path: PathBuf,
    staged: bool,
    root: Option<PathBuf>,
    /// The user's document as the new side (working-tree diffs): side by side, the
    /// right editor edits it, and ⌘S here saves it.
    document: Option<Entity<glint_editor::Document>>,
    editor_options: glint_editor::EditorOptions,
    _subscription: Subscription,
    _document_subscription: Option<Subscription>,
}

adapter!(DiffItem, view);

impl DiffItem {
    /// A diff of `path` (`staged`: HEAD ↔ index, otherwise index ↔ working tree)
    /// with `repo_path` used in hunk patches. Texts arrive with [`DiffItem::set_texts`].
    pub fn new(
        path: PathBuf,
        staged: bool,
        repo_path: String,
        root: Option<PathBuf>,
        side_by_side: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.new(|cx| DiffView::new(window, cx));
        view.update(cx, |v, cx| {
            if staged {
                v.set_labels("HEAD", "Index", cx);
                v.set_hunk_actions(HunkActions::Unstage, cx);
            } else {
                v.set_labels("Index", "Working Tree", cx);
                v.set_hunk_actions(HunkActions::StageRevert, cx);
            }
            v.set_patch_path(repo_path);
            v.set_side_by_side(side_by_side, cx);
        });
        let patch_target = path.clone();
        let subscription = cx.subscribe(&view, move |_, view, event: &DiffEvent, cx| {
            let request = match event {
                DiffEvent::StageHunk { patch, .. } => Request::ApplyPatch {
                    patch: patch.as_str().into(),
                    cached: true,
                    reverse: false,
                    path: patch_target.clone(),
                },
                DiffEvent::UnstageHunk { patch, .. } => Request::ApplyPatch {
                    patch: patch.as_str().into(),
                    cached: true,
                    reverse: true,
                    path: patch_target.clone(),
                },
                DiffEvent::RevertHunk { index, patch } => {
                    let model = view.read(cx).model();
                    Request::RevertHunk {
                        path: patch_target.clone(),
                        patch: patch.as_str().into(),
                        edit: model.hunk_revert(*index),
                        based_on: model.new_text().into(),
                    }
                }
                DiffEvent::ModeChanged { side_by_side } => Request::DiffModeChanged {
                    side_by_side: *side_by_side,
                },
                DiffEvent::SendComments { folder } => Request::SendReviewComments {
                    folder: folder.clone(),
                    order: None,
                    worktree: None,
                },
                DiffEvent::FindIssues { folder } => Request::FindIssues {
                    folder: folder.clone(),
                    worktree: None,
                },
                DiffEvent::FixFindings { folder, ids } => Request::FixFindings {
                    folder: folder.clone(),
                    ids: ids.clone(),
                    worktree: None,
                },
            };
            cx.emit(ItemEvent::Request(request));
        });
        Self {
            view,
            path,
            staged,
            root,
            document: None,
            editor_options: glint_editor::EditorOptions::default(),
            _subscription: subscription,
            _document_subscription: None,
        }
    }

    /// Makes the right side of the side-by-side view `document` (editable), with the
    /// options its editor tabs use.
    pub fn set_document(
        &mut self,
        document: Entity<glint_editor::Document>,
        options: glint_editor::EditorOptions,
        cx: &mut Context<Self>,
    ) {
        // The tab's dirty dot follows the document, and unsaved text keeps the tab: a
        // preview of it is never replaced (whichever window edited it).
        self._document_subscription = Some(cx.subscribe(
            &document,
            |_, _, event: &glint_editor::DocumentEvent, cx| {
                if let glint_editor::DocumentEvent::DirtyChanged(dirty) = event {
                    if *dirty {
                        cx.emit(ItemEvent::Pin);
                    }
                    cx.emit(ItemEvent::Changed);
                }
            },
        ));
        self.view.update(cx, |v, cx| {
            v.set_document(Some(document.clone()), cx);
            v.set_editor_options(options.clone(), cx);
        });
        self.document = Some(document);
        self.editor_options = options;
    }

    /// Shows the comments on changed lines of `folder` (the repository's work tree) on this
    /// working-tree diff, `relative` being the file there. A staged diff takes none: its new side
    /// is the index, not the files the agent works on.
    pub fn set_review(&mut self, folder: &Path, relative: PathBuf, cx: &mut Context<Self>) {
        if self.staged {
            return;
        }
        let store = glint_git_ui::diff::comments::comments_of(folder, cx);
        self.view.update(cx, |view, cx| {
            // Its old side is the index: comments on its removed lines are the index's, not
            // a Changes tab's base's.
            view.set_review_base(Some(glint_git_ui::diff::comments::Base::Index), cx);
            view.set_review(Some((store, relative)), cx);
        });
    }

    /// The editable document, for a working-tree diff.
    pub fn document(&self) -> Option<&Entity<glint_editor::Document>> {
        self.document.as_ref()
    }

    /// New editor options (settings changed).
    pub fn set_editor_options(&mut self, options: glint_editor::EditorOptions, cx: &mut App) {
        self.view
            .update(cx, |v, cx| v.set_editor_options(options.clone(), cx));
        self.editor_options = options;
    }

    /// The diff view.
    pub fn view(&self) -> &Entity<DiffView> {
        &self.view
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// HEAD ↔ index.
    pub fn staged(&self) -> bool {
        self.staged
    }

    /// Replaces both sides.
    pub fn set_texts(&self, old: &str, new: &str, cx: &mut App) {
        let path = self.path.clone();
        self.view
            .update(cx, |v, cx| v.set_texts(old, new, Some(&path), cx));
    }

    /// Inline or side by side.
    pub fn set_side_by_side(&self, side_by_side: bool, cx: &mut App) {
        self.view
            .update(cx, |v, cx| v.set_side_by_side(side_by_side, cx));
    }
}

impl TabItem for DiffItem {
    fn is_dirty(&self, cx: &App) -> bool {
        self.document
            .as_ref()
            .is_some_and(|d| d.read(cx).is_dirty())
    }

    /// ⌘S in the editable diff saves the file it edits.
    fn save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Task<anyhow::Result<()>> {
        let Some(document) = self.document.clone() else {
            return gpui_kit::Task::ready(Ok(()));
        };
        let options = self.editor_options.save_options();
        let task = document.update(cx, |d, cx| d.save(options, cx));
        cx.spawn_in(window, async move |_, cx| {
            super::editor::finish_save(task.await, document, None, options, cx).await
        })
    }

    fn tab_title(&self, _: &App) -> SharedString {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let side = if self.staged { "Index" } else { "Working Tree" };
        format!("{name} ({side})").into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::FileDiff)
    }

    fn tab_tooltip(&self, _: &App) -> Option<SharedString> {
        let sides = if self.staged {
            "HEAD ↔ Index"
        } else {
            "Index ↔ Working Tree"
        };
        Some(
            format!(
                "{} · {sides}",
                display_path(&self.path, self.root.as_deref())
            )
            .into(),
        )
    }
}

// ----- Commit details -----

/// The details of one commit (a click on a History row), like Fleet's
/// "Detail for …" tab: message, author, parents, the changed files and their diffs.
pub struct CommitItem {
    view: Entity<CommitView>,
    _subscription: Subscription,
}

adapter!(CommitItem, view);

impl CommitItem {
    /// The details of `oid` in `repo`.
    pub fn new(
        repo: Arc<glint_project::git::Repository>,
        oid: String,
        side_by_side: bool,
        options: glint_editor::EditorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.new(|cx| CommitView::new(repo, oid, window, cx));
        view.read(cx).diff().clone().update(cx, |d, cx| {
            d.set_side_by_side(side_by_side, cx);
            d.set_editor_options(options, cx);
        });
        let subscription = cx.subscribe(&view, |_, _, event: &CommitEvent, cx| {
            cx.emit(match event {
                CommitEvent::ShowCommit { oid } => ItemEvent::Request(Request::ShowCommit {
                    oid: oid.clone(),
                    preview: false,
                }),
                CommitEvent::OpenFile { path } => ItemEvent::OpenPath {
                    path: path.clone(),
                    mode: OpenMode::Permanent,
                    position: None,
                },
                CommitEvent::ModeChanged { side_by_side } => {
                    ItemEvent::Request(Request::DiffModeChanged {
                        side_by_side: *side_by_side,
                    })
                }
            })
        });
        Self {
            view,
            _subscription: subscription,
        }
    }

    /// The view.
    pub fn view(&self) -> &Entity<CommitView> {
        &self.view
    }

    /// The commit id.
    pub fn oid<'a>(&self, cx: &'a App) -> &'a str {
        self.view.read(cx).oid()
    }

    /// New editor options for the side-by-side diff (settings changed).
    pub fn set_editor_options(&self, options: glint_editor::EditorOptions, cx: &mut App) {
        let diff = self.view.read(cx).diff().clone();
        diff.update(cx, |d, cx| d.set_editor_options(options, cx));
    }

    /// Inline or side by side.
    pub fn set_side_by_side(&self, side_by_side: bool, cx: &mut App) {
        let diff = self.view.read(cx).diff().clone();
        diff.update(cx, |d, cx| d.set_side_by_side(side_by_side, cx));
    }
}

impl TabItem for CommitItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        let oid = self.view.read(cx).oid();
        let short: String = self
            .view
            .read(cx)
            .details()
            .map(|d| d.info.short_oid.clone())
            .unwrap_or_else(|| oid.chars().take(7).collect());
        format!("Commit {short}").into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::GitCommitHorizontal)
    }

    fn tab_tooltip(&self, cx: &App) -> Option<SharedString> {
        let details = self.view.read(cx).details()?;
        Some(
            format!(
                "{} · {}, {}",
                details.info.summary, details.info.author_name, details.date
            )
            .into(),
        )
    }
}

// ----- Welcome -----

/// The welcome page (no folder open, or ⌘⇧P "Welcome").
pub struct WelcomeItem {
    view: Entity<WelcomeView>,
    _subscription: Subscription,
}

adapter!(WelcomeItem, view);

/// Whether the command `id` does something yet (the palette greys out those
/// that don't; the views that offer them tag them "Soon").
fn command_built(id: &str, cx: &App) -> bool {
    cx.try_global::<glint_base::command_hub::CommandHub>()
        .is_none_or(|hub| hub.is_available(id))
}

/// The app's recent workspaces in the welcome view's terms.
pub fn tool_recent(recent: &[RecentWorkspace]) -> Vec<ToolRecent> {
    recent
        .iter()
        .map(|r| ToolRecent {
            name: r.name.clone(),
            path: r.path.clone(),
            branch: r.branch.clone(),
            last_opened: SystemTime::UNIX_EPOCH + Duration::from_secs(r.opened_at),
        })
        .collect()
}

impl WelcomeItem {
    /// A welcome page listing `recent`.
    pub fn new(recent: &[RecentWorkspace], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = cx.new(|cx| WelcomeView::new(window, cx));
        let recent = tool_recent(recent);
        let clone = command_built("git.clone", cx);
        view.update(cx, |v, cx| {
            v.set_recent(recent, cx);
            v.set_available(&WelcomeEvent::CloneRepository, clone, cx);
        });
        let subscription = cx.subscribe(&view, |_, _, event: &WelcomeEvent, cx| {
            let event = match event {
                WelcomeEvent::OpenFolder => {
                    ItemEvent::RunCommand("workbench.action.files.openFileFolder".into())
                }
                WelcomeEvent::CloneRepository => ItemEvent::RunCommand("git.clone".into()),
                WelcomeEvent::NewFile => {
                    ItemEvent::RunCommand("workbench.action.files.newUntitledFile".into())
                }
                WelcomeEvent::OpenSettings => {
                    ItemEvent::RunCommand("workbench.action.openSettings".into())
                }
                WelcomeEvent::OpenRecent { path } => ItemEvent::OpenWorkspace(path.clone()),
                WelcomeEvent::ShowAllRecent => {
                    ItemEvent::RunCommand("workbench.action.openRecent".into())
                }
            };
            cx.emit(event);
        });
        Self {
            view,
            _subscription: subscription,
        }
    }

    /// The view.
    pub fn view(&self) -> &Entity<WelcomeView> {
        &self.view
    }

    /// Replaces the recent workspaces.
    pub fn set_recent(&self, recent: &[RecentWorkspace], cx: &mut App) {
        let recent = tool_recent(recent);
        self.view.update(cx, |v, cx| v.set_recent(recent, cx));
    }
}

impl TabItem for WelcomeItem {
    fn tab_title(&self, _: &App) -> SharedString {
        "Welcome".into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::None
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::Welcome)
    }
}

// ----- Onboarding -----

/// Setting Glint up: theme, import from another editor, keymap preset. The
/// same entity is the welcome page of a window without a folder and, once a
/// folder opens, the "Get Started" tab ([`Placement`]).
pub struct OnboardingItem {
    view: Entity<OnboardingView>,
    _subscription: Subscription,
}

adapter!(OnboardingItem, view);

impl OnboardingItem {
    /// The onboarding page writing into `config_dir`; detects installed editors
    /// (read-only) unless `detect` is false (screenshots, tests).
    pub fn new(
        config_dir: PathBuf,
        detect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.new(|cx| OnboardingView::new(config_dir, window, cx));
        let theme_key = glint_base::config::key_for_command("workbench.action.selectTheme", cx)
            .map(|k| glint_ui::key_text(&k, cx).into());
        view.update(cx, |v, cx| v.set_theme_key(theme_key, cx));
        if detect {
            view.update(cx, |v, cx| v.detect(None, cx));
        }
        let subscription = cx.subscribe(&view, |_, _, event: &OnboardingEvent, cx| {
            let event = match event {
                OnboardingEvent::ThemeSelected {
                    dark,
                    accent,
                    base,
                    style,
                } => ItemEvent::Request(Request::SelectTheme {
                    dark: *dark,
                    accent: *accent,
                    base: *base,
                    style: *style,
                }),
                OnboardingEvent::Applied {
                    source,
                    settings_changed,
                    keybindings_added,
                    preset,
                    ..
                } => {
                    cx.emit(ItemEvent::Request(Request::ConfigWritten));
                    let summary = glint_tools::onboarding::ApplySummary {
                        settings_changed: *settings_changed,
                        keybindings_added: *keybindings_added,
                        source: source.clone(),
                    };
                    let (title, detail) = summary.describe(*preset);
                    ItemEvent::Notify(Notification::success(title).message(detail))
                }
                OnboardingEvent::Skipped | OnboardingEvent::Finished => ItemEvent::CloseRequested,
                OnboardingEvent::OpenFolder => {
                    ItemEvent::RunCommand("workbench.action.files.openFileFolder".into())
                }
                OnboardingEvent::Error { message } => {
                    ItemEvent::Notify(Notification::error("Import failed").message(message.clone()))
                }
            };
            cx.emit(event);
        });
        Self {
            view,
            _subscription: subscription,
        }
    }

    /// The view.
    pub fn view(&self) -> &Entity<OnboardingView> {
        &self.view
    }

    /// Shows `item` on the welcome page or as a tab, at `step` (a tab's step).
    pub fn show_as(item: &Entity<Self>, placement: Placement, step: Option<Step>, cx: &mut App) {
        let view = item.read(cx).view.clone();
        view.update(cx, |view, cx| {
            view.set_placement(placement, cx);
            if let Some(step) = step {
                view.set_step(step, cx);
            }
        });
    }
}

impl TabItem for OnboardingItem {
    fn tab_title(&self, _: &App) -> SharedString {
        "Get Started".into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::None
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::Onboarding)
    }
}

// ----- Settings -----

/// The settings editor (generated from the schema; JSON stays the source of truth).
pub struct SettingsItem {
    view: Entity<SettingsView>,
    _subscription: Subscription,
}

adapter!(SettingsItem, view);

impl SettingsItem {
    /// A settings editor over the user file and, with a folder, the workspace file.
    pub fn new(paths: SettingsPaths, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = cx.new(|cx| SettingsView::new(paths, window, cx));
        let subscription = cx.subscribe(&view, |_, _, event: &SettingsViewEvent, cx| {
            let event = match event {
                SettingsViewEvent::SettingChanged { scope, .. } => {
                    ItemEvent::Request(Request::SettingWritten {
                        workspace: *scope == Scope::Workspace,
                    })
                }
                SettingsViewEvent::OpenSettingsJson { scope, key } => {
                    ItemEvent::Request(Request::OpenSettingsJson {
                        workspace: *scope == Scope::Workspace,
                        key: key.clone(),
                    })
                }
                SettingsViewEvent::Error { message } => {
                    ItemEvent::Notify(Notification::error("Settings").message(message.clone()))
                }
            };
            cx.emit(event);
        });
        Self {
            view,
            _subscription: subscription,
        }
    }

    /// The view.
    pub fn view(&self) -> &Entity<SettingsView> {
        &self.view
    }

    /// Shows the settings of `extensions` after Glint's own.
    pub fn set_extensions(
        &self,
        extensions: Vec<glint_tools::settings_view::ExtensionSection>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.view
            .update(cx, |v, cx| v.set_extensions(extensions, window, cx));
    }

    /// Re-reads both files (after a configuration reload).
    pub fn reload(&self, window: &mut Window, cx: &mut App) {
        self.view.update(cx, |v, cx| v.reload(window, cx));
    }
}

impl TabItem for SettingsItem {
    fn tab_title(&self, _: &App) -> SharedString {
        "Settings".into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::Settings)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::Settings)
    }
}

/// `text` cut to `max` characters with "…" at the end, at a word's end when one is near:
/// "Rename the config…".
pub fn cut_at_word(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(space) if cut[..space].chars().count() >= max / 2 => &cut[..space],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end())
}
