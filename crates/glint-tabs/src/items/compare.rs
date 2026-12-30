//! The Compare tab of a group of agent runs: glint-tools' view in a tab.

use glint_agent_ui::agent::compare::CompareView;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
};

use glint_base::item::{ItemEvent, TabIcon, TabItem};

/// The tab: "Compare · Fix the caret blink".
pub struct CompareItem {
    view: Entity<CompareView>,
}

impl CompareItem {
    /// The tab for the group `group`.
    pub fn new(group: String, cx: &mut Context<Self>) -> Self {
        let view = cx.new(|cx| CompareView::new(group, cx));
        // The title follows the group (a restart brings its runs back one by one).
        cx.observe(&view, |_, _, cx| cx.emit(ItemEvent::Changed))
            .detach();
        Self { view }
    }

    /// The view in the tab.
    pub fn view(&self) -> &Entity<CompareView> {
        &self.view
    }

    /// The group the tab compares.
    pub fn group(&self, cx: &App) -> String {
        self.view.read(cx).group().to_owned()
    }
}

impl EventEmitter<ItemEvent> for CompareItem {}

impl Focusable for CompareItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle(cx)
    }
}

impl Render for CompareItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.view.clone())
    }
}

impl TabItem for CompareItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        self.view.read(cx).title(cx).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(glint_ui::IconName::GitCompare)
    }
}
