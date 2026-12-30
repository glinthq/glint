//! The Work tool and the task panel, and the board, behind the shell's [`TabItem`] seam.
//!
//! The adapters hold the glint-tools views and turn what the person asks for into
//! [`Request::Work`]; the window's Work feeds them the project's tasks
//! and chats (`glint-work`), as the workspace feeds Structure the outline.

use glint_work_ui::{BoardView, TaskPanel, WorkEvent, WorkList};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div,
};

use glint_base::item::{ItemEvent, Request, TabIcon, TabItem};
use glint_base::persistence::SerializedItem;
use glint_base::tools::{ToolContext, ToolId};

/// The Work tool: the project's tasks with their documents and chats.
pub struct WorkItem {
    list: Entity<WorkList>,
    _subscription: Subscription,
}

/// The task panel: the task of the tab in front.
pub struct TaskItem {
    panel: Entity<TaskPanel>,
    _subscription: Subscription,
}

/// The board: the project's tasks as cards in five columns, or as a List. One a window, in the
/// centre.
pub struct BoardItem {
    board: Entity<BoardView>,
    _subscription: Subscription,
}

impl EventEmitter<ItemEvent> for BoardItem {}

impl Focusable for BoardItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.board.read(cx).focus_handle(cx)
    }
}

impl Render for BoardItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.board.clone())
    }
}

impl BoardItem {
    /// An empty board; the workspace gives it the project's tasks.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let board = cx.new(|cx| BoardView::new(window, cx));
        let subscription = cx.subscribe(&board, |_, _, event: &WorkEvent, cx| {
            if let WorkEvent::BoardChanged = event {
                cx.emit(ItemEvent::Changed);
            }
            cx.emit(ItemEvent::Request(Request::Work(Box::new(event.clone()))));
        });
        Self {
            board,
            _subscription: subscription,
        }
    }

    /// The board.
    pub fn board(&self) -> &Entity<BoardView> {
        &self.board
    }
}

impl TabItem for BoardItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Work.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(glint_ui::IconName::SquareKanban)
    }

    /// The view and the filter are the project's, kept with the layout (`board`).
    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::WorkBoard)
    }
}

impl EventEmitter<ItemEvent> for WorkItem {}
impl EventEmitter<ItemEvent> for TaskItem {}

impl Focusable for WorkItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle(cx)
    }
}

impl Focusable for TaskItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.panel.read(cx).focus_handle(cx)
    }
}

impl Render for WorkItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.list.clone())
    }
}

impl Render for TaskItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.panel.clone())
    }
}

impl WorkItem {
    /// An empty Work tool; the workspace gives it the project's tasks.
    pub fn new(ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let loose = ctx.settings.glint.work_loose_chats;
        let list = cx.new(|cx| {
            let mut list = WorkList::new(window, cx);
            list.set_loose_chats(loose, cx);
            list
        });
        let subscription = cx.subscribe(&list, |_, _, event: &WorkEvent, cx| {
            if let WorkEvent::GroupsChanged = event {
                // The groups are kept with the layout, per project.
                cx.emit(ItemEvent::Changed);
            }
            cx.emit(ItemEvent::Request(Request::Work(Box::new(event.clone()))));
        });
        Self {
            list,
            _subscription: subscription,
        }
    }

    /// The list.
    pub fn list(&self) -> &Entity<WorkList> {
        &self.list
    }
}

impl TaskItem {
    /// An empty task panel; the workspace shows the task of the tab in front in it.
    pub fn new(_ctx: &ToolContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panel = cx.new(|cx| TaskPanel::new(window, cx));
        let subscription = cx.subscribe(&panel, |_, _, event: &WorkEvent, cx| {
            cx.emit(ItemEvent::Request(Request::Work(Box::new(event.clone()))));
        });
        Self {
            panel,
            _subscription: subscription,
        }
    }

    /// The panel.
    pub fn panel(&self) -> &Entity<TaskPanel> {
        &self.panel
    }
}

impl TabItem for WorkItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Work.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Work.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Work)
    }

    /// The groups the person opened, kept per project like the islands.
    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        let groups = self.list.read(cx).open_groups();
        Some(SerializedItem::Tool {
            tool: ToolId::Work.as_str().into(),
            state: (!groups.is_empty()).then(|| serde_json::json!({ "open": groups })),
        })
    }

    fn restore_state(&mut self, state: &serde_json::Value, _: &mut Window, cx: &mut Context<Self>) {
        let groups: Vec<String> = state
            .get("open")
            .and_then(|open| serde_json::from_value(open.clone()).ok())
            .unwrap_or_default();
        self.list
            .update(cx, |list, cx| list.restore_groups(&groups, cx));
    }
}

impl TabItem for TaskItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Task.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Task.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Task)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::Tool {
            tool: ToolId::Task.as_str().into(),
            state: None,
        })
    }
}
