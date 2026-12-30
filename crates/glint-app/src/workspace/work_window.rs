//! What the window does for Work: its answers to [`WorkWindow`].

use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::{AgentView, WorktreeInfo};
use glint_editor::Document;
use gpui_kit::{AnyEntity, App, Context, Entity, EntityId, Window};

use super::Workspace;
use super::windows::WorkspaceWindow;
use crate::os_notifications::{TaskRef, notify_task};
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use glint_base::project::ProjectState;
use glint_base::tools::{ToolContext, ToolId, ToolRegistry};
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::tools::AgentItem;
use glint_tabs::items::work::BoardItem;
use glint_work::host::WorkHost;
use glint_work::host::work_asks::{TaskNews, WorkPopups, WorkWindow};

impl WorkWindow for Workspace {
    fn work(&self) -> &WorkHost {
        &self.work
    }

    fn work_mut(&mut self) -> &mut WorkHost {
        &mut self.work
    }

    fn work_popups(&self) -> &WorkPopups<Self> {
        &self.popups.work
    }

    fn work_popups_mut(&mut self) -> &mut WorkPopups<Self> {
        &mut self.popups.work
    }

    fn project(&self) -> Option<Entity<ProjectState>> {
        self.project.clone()
    }

    fn animates(&self) -> bool {
        self.options.animate
    }

    fn keep_notice(&mut self, notification: Notification, cx: &mut Context<Self>) -> u64 {
        cx.notify();
        self.notices.notifications.push(notification)
    }

    fn take_back_notice(&mut self, id: u64, cx: &mut Context<Self>) {
        self.notices.notifications.remove(id);
        cx.notify();
    }

    fn post_task_news(&self, number: u32, title: &str, news: TaskNews, cx: &mut Context<Self>) {
        let window = Rc::new(WorkspaceWindow(cx.entity().downgrade()));
        let task = TaskRef {
            host: self.work.id(),
            number,
        };
        notify_task(window, self.work.window(), task, title, news, cx);
    }

    fn sync_awake(cx: &mut App) {
        crate::awake::sync(cx);
    }

    fn add_board(&mut self, board: Entity<BoardItem>, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = Some(pane.active_index() + 1);
            pane.add_item(Box::new(board), false, index, true, window, cx);
        });
        super::pane::focus(&pane, window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn dock_chat(&mut self, chat: Entity<AgentItem>, window: &mut Window, cx: &mut Context<Self>) {
        let dock = cx
            .global::<ToolRegistry>()
            .get(ToolId::Agent)
            .map_or(ToolId::Agent.default_dock(), |tool| tool.dock);
        self.docks[dock.index()].open = true;
        self.populate_dock(dock, window, cx);
        let pane = self.docks[dock.index()].pane.clone();
        pane.update(cx, |pane, cx| {
            pane.add_item(Box::new(chat), false, None, false, window, cx);
        });
    }

    fn show_chat_in_window(
        &mut self,
        chat: &Entity<AgentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_chat_here(chat, None, window, cx);
    }

    fn open_past_chat(
        &mut self,
        session: SessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_agent_chat_beside(None, Some(session), None, None, window, cx);
    }

    fn close_chat_tab(&mut self, view: &Entity<AgentView>, cx: &mut Context<Self>) {
        let Some(item) = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == view)
        else {
            return;
        };
        let id = item.entity_id();
        for (_, pane) in self.all_panes() {
            let there = pane.read(cx);
            if there.index_of(id).is_none() {
                continue;
            }
            let in_front = there.active_item().is_some_and(|item| item.item_id() == id);
            if !in_front {
                pane.update(cx, |pane, cx| pane.take_item(id, cx));
                self.schedule_save(cx);
                cx.notify();
            }
            break;
        }
    }

    fn reveal_tool(&mut self, tool: ToolId, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.all_panes().into_iter().find_map(|(_, pane)| {
            pane.read(cx)
                .tabs()
                .iter()
                .find(|t| t.item.tool_id(cx) == Some(tool))
                .map(|t| t.item.item_id())
        });
        match found {
            Some(id) => {
                self.reveal_item(id, cx);
                self.uncover_item(id, cx);
            }
            None => {
                let focused = window.focused(cx);
                self.focus_tool(tool, window, cx);
                if let Some(handle) = focused {
                    window.focus(&handle, cx);
                }
            }
        }
    }

    fn front_item(&self, cx: &App) -> Option<Box<dyn glint_base::item::ItemHandle>> {
        let front = self
            .island_pane(self.last_island)
            .and_then(|pane| pane.read(cx).active_item().map(|i| i.boxed_clone()));
        match front {
            Some(item) if !matches!(item.tool_id(cx), Some(ToolId::Work) | Some(ToolId::Task)) => {
                Some(item)
            }
            _ => self.active_item(cx),
        }
    }

    fn root(&self, cx: &App) -> Option<PathBuf> {
        Workspace::root(self, cx)
    }

    fn host(&self) -> &Entity<ProjectHost> {
        Workspace::host(self)
    }

    fn notify(&mut self, notification: Notification, cx: &mut Context<Self>) {
        Workspace::notify(self, notification, cx)
    }

    fn tell_main_chat(&mut self, read: bool, cx: &mut Context<Self>) {
        Workspace::tell_main_chat(self, read, cx)
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        Workspace::schedule_save(self, cx)
    }

    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Workspace::close_popup(self, window, cx)
    }

    fn open_settings_json(
        &mut self,
        workspace: bool,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Workspace::open_settings_json(self, workspace, key, window, cx)
    }

    fn items_of<T: 'static>(&self, cx: &App) -> Vec<Entity<T>> {
        Workspace::items_of::<T>(self, cx)
    }

    fn is_in_sight(&self, item: EntityId, cx: &App) -> bool {
        Workspace::is_in_sight(self, item, cx)
    }

    fn focus_item(&mut self, item: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        Workspace::focus_item(self, item, window, cx)
    }

    fn focus_tool(&mut self, tool: ToolId, window: &mut Window, cx: &mut Context<Self>) {
        Workspace::focus_tool(self, tool, window, cx)
    }

    fn tool_context_for(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) -> ToolContext {
        Workspace::tool_context_for(self, folder, cx)
    }

    fn open_path(
        &mut self,
        path: &Path,
        mode: OpenMode,
        position: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Workspace::open_path(self, path, mode, position, window, cx)
    }

    fn reveal_in_files(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        Workspace::reveal_in_files(self, path, window, cx)
    }

    fn markdown_document(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Document>, Option<AnyEntity>) {
        Workspace::markdown_document(self, path, window, cx)
    }

    fn show_chat(&mut self, chat: Entity<AgentView>, window: &mut Window, cx: &mut Context<Self>) {
        Workspace::show_chat(self, chat, window, cx)
    }

    fn review_worktree(
        &mut self,
        worktree: WorktreeInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Workspace::review_worktree(self, worktree, window, cx)
    }

    fn find_issues(
        &mut self,
        folder: &Path,
        worktree: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Workspace::find_issues(self, folder, worktree, window, cx)
    }
}
