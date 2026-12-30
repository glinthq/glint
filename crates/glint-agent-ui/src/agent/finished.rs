//! What a task's build chat says once its agent stopped, with no offer to change the stage.

use glint_l10n::{Locale, tr};
use gpui_kit::{App, Div, InteractiveElement as _, ParentElement as _, Styled as _, div, px};

/// The status of an agent that ended its turn.
pub fn sentence(agent: Option<&str>, locale: Locale) -> String {
    match agent {
        Some(agent) => tr!(locale, "{agent} stopped", agent = agent),
        None => tr!(locale, "agent stopped").to_string(),
    }
}

/// A status line without completion actions.
pub fn card(agent: Option<&str>, locale: Locale, cx: &App) -> Div {
    let t = glint_theme::theme(cx);
    div()
        .debug_selector(|| "agent-task-finished".into())
        .px(px(12.))
        .py(px(8.))
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.secondary)
        .child(sentence(agent, locale))
}
