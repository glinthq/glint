//! Placeholder tools: an empty state with the facts the shell already knows. Only
//! Run uses it today (run configurations do not exist yet); the other tools are
//! the real glint-tools views.

use glint_ui::{EmptyState, IconName};
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div,
};

use glint_base::item::{ItemEvent, TabIcon, TabItem};
use glint_base::persistence::SerializedItem;
use glint_base::project::{ProjectState, ProjectUpdate};
use glint_base::tools::ToolId;

/// A placeholder tool tab.
pub struct PlaceholderTool {
    tool: ToolId,
    project: Option<Entity<ProjectState>>,
    focus: FocusHandle,
    _subscription: Option<Subscription>,
}

impl EventEmitter<ItemEvent> for PlaceholderTool {}

impl Focusable for PlaceholderTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PlaceholderTool {
    /// A placeholder for `tool`.
    pub fn new(
        tool: ToolId,
        project: Option<Entity<ProjectState>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = project.as_ref().map(|p| {
            cx.subscribe(p, |_, _, update: &ProjectUpdate, cx| {
                if matches!(update, ProjectUpdate::Git) {
                    cx.notify();
                }
            })
        });
        Self {
            tool,
            project,
            focus: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    /// The tool shown.
    pub fn tool(&self) -> ToolId {
        self.tool
    }

    fn state(&self, cx: &App) -> EmptyState {
        let git = self.project.as_ref().map(|p| p.read(cx).git().clone());
        match self.tool {
            ToolId::Git => {
                let (title, description) = match &git {
                    Some(git) if git.head.is_some() => {
                        let changes = git.status.iter().count();
                        (
                            if changes == 0 {
                                "Working tree clean".to_string()
                            } else {
                                format!(
                                    "{changes} changed file{}",
                                    if changes == 1 { "" } else { "s" }
                                )
                            },
                            format!(
                                "On {}. Staging and commits arrive with the Git tool.",
                                git.head.clone().unwrap_or_default()
                            ),
                        )
                    }
                    _ => (
                        "No repository".to_string(),
                        "This folder is not a git repository.".to_string(),
                    ),
                };
                EmptyState::new(title)
                    .icon(IconName::GitBranch)
                    .description(description)
            }
            ToolId::Search => EmptyState::new("Search the project")
                .icon(IconName::TextSearch)
                .description(
                    match glint_base::config::key_text_for_command(
                        "workbench.action.findInFiles",
                        cx,
                    ) {
                        Some(key) => {
                            format!("Results of text searches appear here. Search with {key}.")
                        }
                        None => "Results of text searches appear here.".to_string(),
                    },
                ),
            ToolId::Structure => EmptyState::new("Structure")
                .icon(IconName::ListTree)
                .description(
                    match glint_base::config::key_text_for_command(
                        "workbench.action.gotoSymbol",
                        cx,
                    ) {
                        Some(key) => {
                            format!(
                                "Symbols of the active file appear here. Jump to one with {key}."
                            )
                        }
                        None => "Symbols of the active file appear here.".to_string(),
                    },
                ),
            ToolId::Problems => EmptyState::new("No problems")
                .icon(IconName::CircleCheck)
                .description("Diagnostics from language servers and builds appear here."),
            ToolId::Run => EmptyState::new("No run configurations")
                .icon(IconName::Play)
                .description("Run configurations from .glint/run.toml appear here."),
            ToolId::Files
            | ToolId::Terminal
            | ToolId::Agent
            | ToolId::Changes
            | ToolId::Actions
            | ToolId::Extensions
            | ToolId::Work
            | ToolId::Task
            | ToolId::Chats => EmptyState::new(self.tool.name(glint_ui::locale(cx))),
        }
    }
}

impl Render for PlaceholderTool {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context(self.tool.title())
            .track_focus(&self.focus)
            .size_full()
            .child(self.state(cx))
    }
}

impl TabItem for PlaceholderTool {
    fn tab_title(&self, cx: &App) -> SharedString {
        self.tool.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(self.tool.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(self.tool)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::Tool {
            tool: self.tool.as_str().into(),
            state: None,
        })
    }
}
