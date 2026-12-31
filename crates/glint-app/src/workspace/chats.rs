//! Chats in every window: the Chats tool's choices, ⇧⌘A, New Chat in the window's own folder, and
//! the chats of any project as tabs here.

use std::path::{Path, PathBuf};

use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::{chats_list, children};
use gpui_kit::{AppContext as _, Context, Entity, Focusable as _, Window};

use super::{Closed, Workspace, pane};
use glint_base::item::ItemHandle;
use glint_base::tools::ToolId;
use glint_tabs::chats::{ChatsList, ChatsRequest};
use glint_tabs::items::tools::AgentItem;

impl Workspace {
    /// The Chats tools of this window.
    pub fn chats_lists(&self, cx: &gpui_kit::App) -> Vec<Entity<ChatsList>> {
        self.items_of::<ChatsList>(cx)
    }

    /// ⇧⌘A and the title bar's robot: Chats in front where it sits, its island open, with the
    /// keyboard in the list, as ⇧⌘E does for Files. Pressed with the keyboard in the list (or
    /// its search), the keyboard goes back to the editor island.
    pub fn show_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_list = self.chats_lists(cx).iter().any(|list| {
            let list = list.read(cx);
            list.is_list_focused(window) || list.is_search_focused(window, cx)
        });
        if in_list {
            self.focus_front(window, cx);
            cx.notify();
            return;
        }
        self.start.chats_asked = true;
        self.focus_tool(ToolId::Chats, window, cx);
        if let Some(list) = self.chats_lists(cx).first().cloned() {
            let focus = list.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        self.sync_chats_lists(cx);
        cx.notify();
    }

    /// `/history`, Past Chats and Search Chats: Chats in front with the keyboard in its
    /// search.
    pub fn find_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start.chats_asked = true;
        self.focus_tool(ToolId::Chats, window, cx);
        if let Some(list) = self.chats_lists(cx).first().cloned() {
            list.update(cx, |list, cx| list.focus_search(window, cx));
        }
        cx.notify();
    }

    /// ⌘] and ⌘[: the next or the previous open chat of the list, in front here.
    pub fn step_chats(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_chats_lists(cx);
        let list = match self.chats_lists(cx).first().cloned() {
            Some(list) => list,
            None => {
                // The window has no Chats tab: one is made where it goes, as ⇧⌘A would.
                self.focus_tool(ToolId::Chats, window, cx);
                self.focus_editor(window, cx);
                self.sync_chats_lists(cx);
                let Some(list) = self.chats_lists(cx).first().cloned() else {
                    return;
                };
                list
            }
        };
        if let Some(chat) = list.update(cx, |list, cx| list.step_from(delta, cx)) {
            self.show_chat_here(&chat, None, window, cx);
        }
    }

    /// Tells each Chats tool which chat is in front and which chats this window shows.
    pub(crate) fn sync_chats_lists(&mut self, cx: &mut Context<Self>) {
        self.sync_main_project(cx);
        let (selected, shown) = self.chats_here(cx);
        let main = self.main_project().map(Path::to_path_buf);
        for list in self.chats_lists(cx) {
            let (shown, main) = (shown.clone(), main.clone());
            list.update(cx, |list, cx| {
                list.set_window_chats(selected, shown, cx);
                list.set_main_project(main, cx);
            });
        }
    }

    /// What a choice in Chats asks.
    pub(crate) fn chats_request(
        &mut self,
        list: Option<gpui_kit::EntityId>,
        request: ChatsRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            ChatsRequest::New => {
                self.new_chat_in_front(window, cx);
            }
            ChatsRequest::Show { chat, find } => {
                self.show_chat_here(&chat, find.as_deref(), window, cx)
            }
            ChatsRequest::OpenPast {
                summary,
                project,
                find,
            } => {
                self.open_past_chat(&summary, &project, find.as_deref(), window, cx);
            }
            ChatsRequest::ShowMain { project, find } => {
                self.show_main_chat_of(&project, find.as_deref(), window, cx);
            }
            ChatsRequest::StartMainOver { project } => {
                self.start_main_chat_over(Some(project), window, cx)
            }
            ChatsRequest::OpenMemory { project } => {
                self.open_project_memory(Some(project), window, cx)
            }
            ChatsRequest::Close { chat, keep } => self.close_chat_here(&chat, keep, window, cx),
            ChatsRequest::TrashInNewChat { summary, project } => {
                let chat = self.new_chat_in(Some(project.clone()), window, cx);
                let list = list
                    .and_then(|id| {
                        self.chats_lists(cx)
                            .into_iter()
                            .find(|list| list.entity_id() == id)
                    })
                    .or_else(|| self.chats_lists(cx).first().cloned());
                if let Some(list) = list {
                    list.update(cx, |list, cx| {
                        list.trash_in(&chat, summary, Some(project), false, window, cx)
                    });
                }
            }
        }
        self.sync_chats_lists(cx);
    }

    /// `chat` in front here, with the keyboard in its message field: its tab, or a new tab in
    /// the middle island in focus. With `find`, its find bar opens at the first place it says
    /// that.
    pub fn show_chat_here(
        &mut self,
        chat: &Entity<AgentView>,
        find: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == chat);
        match open {
            Some(item) => self.focus_item(item.entity_id(), window, cx),
            None => {
                let item = cx.new(|cx| AgentItem::with_chat(chat.clone(), window, cx));
                self.add_to_middle(Box::new(item), window, cx);
            }
        }
        chat.update(cx, |chat, cx| {
            chat.focus_prompt(window, cx);
            if let Some(query) = find {
                chat.open_find_at_first(query, window, cx);
            }
        });
        self.sync_guests(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// The past chat `summary` of `project` continued here; a chat open already in any window
    /// on its session is shown instead.
    pub fn open_past_chat(
        &mut self,
        summary: &SessionSummary,
        project: &Path,
        find: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A project's main chat goes on as itself.
        if let Some(main) =
            glint_tabs::main_chat::project_of_session(summary.agent, &summary.id, cx)
            && self.show_main_chat_of(&main, find, window, cx).is_some()
        {
            return;
        }
        let live = chats_list::chats(cx)
            .read(cx)
            .with_session(summary.agent, &summary.id)
            // One an agent started works on in no tab.
            .filter(|chat| {
                children::is_held(chat, cx) || glint_base::windows::windows_showing(chat, cx) > 0
            });
        if let Some(chat) = live {
            self.show_chat_here(&chat, find, window, cx);
            return;
        }
        let chat = self.new_chat_in(Some(project.to_path_buf()), window, cx);
        chat.update(cx, |chat, cx| {
            chat.open_session(summary, cx);
            // It keeps the name its row had, not the first thing asked in it; a fork keeps the name
            // kept with it.
            if chat.forked_from().is_none() {
                chat.show_renamed(&summary.title, cx);
            }
            if let Some(query) = find {
                chat.open_find_at_first(query, window, cx);
            }
        });
    }

    /// A blank chat in `project` (`None`: the home folder), as a new tab of the middle island
    /// in focus, in front with the keyboard in its message field.
    pub fn new_chat_in(
        &mut self,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AgentView> {
        let ctx = match &project {
            Some(folder) => self.tool_context_for(Some(folder), cx),
            None => glint_base::tools::ToolContext {
                project: None,
                settings: glint_base::config::settings(cx),
                github: None,
            },
        };
        let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
        let chat = item.read(cx).tool().clone();
        self.add_to_middle(Box::new(item), window, cx);
        chat.update(cx, |chat, cx| chat.focus_prompt(window, cx));
        self.sync_guests(window, cx);
        self.sync_chats_lists(cx);
        self.schedule_save(cx);
        cx.notify();
        chat
    }

    /// A blank chat in `project` in no tab, for a chat that starts one: it is set up as a new chat
    /// of this window is, and lives as long as the caller keeps it.
    pub(crate) fn new_chat_without_tab(
        &mut self,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AgentView> {
        let ctx = self.tool_context_for(project.as_deref(), cx);
        let chat = cx
            .new(|cx| AgentItem::new(&ctx, window, cx))
            .read(cx)
            .tool()
            .clone();
        // The folder of a guest may have been brought in for it.
        self.sync_guests(window, cx);
        chat
    }

    /// New Chat (the Agents window's ⌘N, `glint.agents.newChat`): a blank chat in the window's own
    /// folder.
    pub fn new_chat_in_front(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AgentView> {
        let folder = self.root(cx);
        self.new_chat_in(folder, window, cx)
    }

    /// Closes `chat`'s tab here. `keep`: ⇧⌘T brings it back; a chat moved to the Trash keeps
    /// nothing. Another window that shows it goes on showing it. One an agent started, which works
    /// on without a tab (a tab's own × leaves it at that), ends with it.
    pub fn close_chat_here(
        &mut self,
        chat: &Entity<AgentView>,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == chat)
        else {
            children::let_go(chat, cx);
            return;
        };
        // A terminal chat's program running asks first, as its tab's × does.
        if chat.read(cx).terminal_running() {
            let pane = self
                .all_panes()
                .into_iter()
                .find(|(_, pane)| pane.read(cx).index_of(item.entity_id()).is_some());
            if let Some((_, pane)) = pane {
                pane.update(cx, |pane, cx| pane.close_item(item.entity_id(), cx));
            }
            self.sync_guests(window, cx);
            return;
        }
        let session = AgentView::saved_session(&chat.read(cx).saved_state()).map(str::to_owned);
        self.close_item(item.entity_id(), window, cx);
        children::let_go(chat, cx);
        if !keep && session.is_some() {
            self.recents.closed.retain(|closed| match closed {
                Closed::Chat { state, .. } => AgentView::saved_session(state) != session.as_deref(),
                Closed::File(_) => true,
            });
        }
        self.sync_guests(window, cx);
    }

    /// The agent of a chat on another machine ends with the chat's last tab, as one here does; what
    /// runs there goes on by itself only while Glint is closed.
    pub(super) fn end_there_if_closed(&self, chat: Entity<AgentView>, cx: &mut Context<Self>) {
        cx.defer(move |cx| {
            let held = children::is_held(&chat, cx);
            if !held && glint_base::windows::windows_showing(&chat, cx) == 0 {
                chat.update(cx, |chat, cx| chat.close_there(cx));
            }
        });
    }

    /// The chat in front of the island in focus, else of the active editor island.
    pub fn front_chat(&self, cx: &gpui_kit::App) -> Option<Entity<AgentView>> {
        let (selected, _) = self.chats_here(cx);
        let selected = selected?;
        self.items_of::<AgentItem>(cx)
            .into_iter()
            .map(|item| item.read(cx).tool().clone())
            .find(|chat| chat.entity_id() == selected)
    }

    /// New Chat's project picked: the new chat `chat` moves to `project`, in its tab's place, with
    /// what is typed and attached in it and the agent picked on its cards. A chat with a
    /// conversation stays where it is.
    pub fn pick_new_chat_project(
        &mut self,
        chat: &Entity<AgentView>,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !chat.read(cx).takes_a_chat() || chat.read(cx).root() == project.as_deref() {
            return;
        }
        let Some(item) = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == chat)
        else {
            return;
        };
        let (text, paths, agent) = {
            let view = chat.read(cx);
            let paths: Vec<PathBuf> = view
                .attachments()
                .iter()
                .map(|attachment| attachment.path.clone())
                .collect();
            (view.draft(cx), paths, view.agent())
        };
        // The moved chat takes the tab's place: the new one opens after it, then it goes.
        let pane = self
            .all_panes()
            .into_iter()
            .find(|(_, pane)| pane.read(cx).index_of(item.entity_id()).is_some());
        if let Some((super::IslandRef::Editor(id), _)) = pane {
            self.active_pane = id;
        }
        let moved = self.new_chat_in(project, window, cx);
        moved.update(cx, |moved, cx| {
            moved.set_agent(agent, window, cx);
            moved.attach_paths(paths, cx);
            moved.set_draft(&text, window, cx);
        });
        self.close_item(item.entity_id(), window, cx);
        if let Some(item) = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == &moved)
        {
            self.focus_item(item.entity_id(), window, cx);
        }
        self.sync_guests(window, cx);
        self.sync_chats_lists(cx);
    }

    /// Adds `item` to the middle island in focus (the active editor island), in front, with
    /// the keyboard in it.
    fn add_to_middle(
        &mut self,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = (!pane.is_empty()).then(|| pane.active_index() + 1);
            pane.add_item(item, false, index, true, window, cx);
        });
        pane::focus(&pane, window, cx);
        self.last_island = super::IslandRef::Editor(pane.read(cx).id());
    }
}
