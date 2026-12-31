//! What Work asks of its window ([`WorkWindow`]), and what a window asks of Work.
//!
//! Work's functions are written for any window that answers [`WorkWindow`], so they do not know what
//! else a window is made of. They run on the window itself, in the update that called them: what they
//! ask of it happens at once, and in the order they ask. A window gets them by answering the trait, and
//! calls them with the traits of this module in scope.

use std::path::{Path, PathBuf};

use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::{AgentView, WorktreeInfo};
use glint_base::item::{ItemHandle, OpenMode};
use glint_base::notifications::Notification;
use glint_base::project::ProjectState;
use glint_base::tools::{ToolContext, ToolId};
use glint_editor::Document;
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::tools::AgentItem;
use glint_tabs::items::work::BoardItem;
use gpui_kit::{AnyEntity, App, Context, Entity, EntityId, Window};

use super::work::WorkHost;
use super::work_picker::WorkPickerState;
use super::work_youtrack::{YouTrackFormState, YouTrackPickerState};

pub use super::work::WorkTasks;
pub(super) use super::work::WorkTasksParts;
pub(super) use super::work_activity::WorkActivityParts;
pub use super::work_cleanup::WorkCleanup;
pub(super) use super::work_cleanup::WorkCleanupParts;
pub use super::work_fix::WorkFixes;
pub(super) use super::work_fix::WorkFixesParts;
pub(super) use super::work_loop::WorkLoopsParts;
pub(super) use super::work_machines::WorkMachinesParts;
pub use super::work_machines::run_on_of;
pub use super::work_picker::WorkPickers;
pub(super) use super::work_picker::WorkPickersParts;
pub use super::work_runner::WorkRunner;
pub(super) use super::work_runner::WorkRunnerParts;
pub use super::work_schedule::WorkSchedules;
pub(super) use super::work_schedule::WorkSchedulesParts;
pub(super) use super::work_send::WorkSendingParts;
pub use super::work_send::{WorkSending, this_machine_name};
pub use super::work_youtrack::WorkYouTrack;
pub(super) use super::work_youtrack::WorkYouTrackParts;
pub use crate::task_news::TaskNews;

/// What a window keeps for Work, and does for it.
pub trait WorkWindow: Sized + 'static {
    /// The tasks of the window's folder.
    fn work(&self) -> &WorkHost;
    /// As [`WorkWindow::work`], to change them.
    fn work_mut(&mut self) -> &mut WorkHost;
    /// Work's open pickers and forms.
    fn work_popups(&self) -> &WorkPopups<Self>;
    /// As [`WorkWindow::work_popups`], to open and close them.
    fn work_popups_mut(&mut self) -> &mut WorkPopups<Self>;

    /// The window's folder.
    fn root(&self, cx: &App) -> Option<PathBuf>;
    /// The project of its folder.
    fn project(&self) -> Option<Entity<ProjectState>>;
    /// The host of its folder.
    fn host(&self) -> &Entity<ProjectHost>;
    /// Whether what opens over the window moves in.
    fn animates(&self) -> bool;

    /// Shows a notification.
    fn notify(&mut self, notification: Notification, cx: &mut Context<Self>);
    /// Shows a notification that stays until [`WorkWindow::take_back_notice`] gets its id.
    fn keep_notice(&mut self, notification: Notification, cx: &mut Context<Self>) -> u64;
    /// Takes the notification `id` off the screen.
    fn take_back_notice(&mut self, id: u64, cx: &mut Context<Self>);
    /// Posts what `news` says of task `number` (`title`, "065 Tasks format") as the system's
    /// notification; a click on it shows the task in this window.
    fn post_task_news(&self, number: u32, title: &str, news: TaskNews, cx: &mut Context<Self>);
    /// What keeps the computer awake looks again whether a loop runs.
    fn sync_awake(cx: &mut App);
    /// The tasks were read (`read`), or their chats changed: the main chat hears of its own.
    fn tell_main_chat(&mut self, read: bool, cx: &mut Context<Self>);

    /// Saves the layout soon.
    fn schedule_save(&mut self, cx: &mut Context<Self>);
    /// Closes what is open over the window.
    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Opens a settings file at `key`: the project's (`workspace`), or the person's.
    fn open_settings_json(
        &mut self,
        workspace: bool,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// The tabs whose view is a `T`.
    fn items_of<T: 'static>(&self, cx: &App) -> Vec<Entity<T>>;
    /// The tab in front of the focused island, unless that is the Work tool or the task's panel
    /// (then the active editor area's).
    fn front_item(&self, cx: &App) -> Option<Box<dyn ItemHandle>>;
    /// Whether the tab `item` is on the screen.
    fn is_in_sight(&self, item: EntityId, cx: &App) -> bool;
    /// Brings the tab `item` to the front, with the keyboard.
    fn focus_item(&mut self, item: EntityId, window: &mut Window, cx: &mut Context<Self>);
    /// Shows a tool with the keyboard in it.
    fn focus_tool(&mut self, tool: ToolId, window: &mut Window, cx: &mut Context<Self>);
    /// Shows a tool, its panel open, leaving the keyboard where it is.
    fn reveal_tool(&mut self, tool: ToolId, window: &mut Window, cx: &mut Context<Self>);
    /// What a tool of `folder` is made with (`None`: the window's own folder).
    fn tool_context_for(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) -> ToolContext;
    /// Puts a new board beside the tab in front of the active editor area, with the keyboard.
    fn add_board(&mut self, board: Entity<BoardItem>, window: &mut Window, cx: &mut Context<Self>);

    /// Opens a file in the editor.
    fn open_path(
        &mut self,
        path: &Path,
        mode: OpenMode,
        position: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// Shows a file in the Files tree.
    fn reveal_in_files(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>);
    /// The document a Markdown preview of `path` shows, with what it has to hold.
    fn markdown_document(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Document>, Option<AnyEntity>);

    /// Adds a chat's tab to the panel of chats, open now, leaving the keyboard where it is.
    fn dock_chat(&mut self, chat: Entity<AgentItem>, window: &mut Window, cx: &mut Context<Self>);
    /// Closes the tab of `chat`, unless it is in front of its pane.
    fn close_chat_tab(&mut self, chat: &Entity<AgentView>, cx: &mut Context<Self>);
    /// Shows an open chat where its tab is, or in a new one.
    fn show_chat(&mut self, chat: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>);
    /// Shows an open chat in this window, whichever has it now.
    fn show_chat_in_window(
        &mut self,
        chat: &Entity<AgentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// Opens a past chat.
    fn open_past_chat(
        &mut self,
        session: SessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// Shows a worktree's changes.
    fn review_worktree(
        &mut self,
        worktree: WorktreeInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// Find Issues in `folder`, or in a worktree of it.
    fn find_issues(
        &mut self,
        folder: &Path,
        worktree: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

/// Work's pickers and forms over the window, while they are open.
pub struct WorkPopups<W: WorkWindow> {
    /// Link Chat… or Link to Task….
    pub(super) work_picker: Option<WorkPickerState<W>>,
    /// Take from YouTrack….
    pub(super) youtrack_picker: Option<YouTrackPickerState<W>>,
    /// The Connect form.
    pub(super) youtrack_form: Option<YouTrackFormState>,
}

impl<W: WorkWindow> Default for WorkPopups<W> {
    fn default() -> Self {
        Self {
            work_picker: None,
            youtrack_picker: None,
            youtrack_form: None,
        }
    }
}
