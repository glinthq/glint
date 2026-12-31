//! An agent's account as the pages say it: Agent Profiles, Machines and the list of what is left on a
//! machine.

use glint_agent::Agent;
use gpui_kit::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px};

/// What a profile's account is, as far as Glint knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Account {
    /// Being asked of the agent.
    Checking,
    /// No account is signed in.
    SignedOut,
    /// Signed in: the email and the plan, or what the agent says of it.
    SignedIn(String),
    /// The agent is not installed, or did not answer.
    Unknown,
}

/// The agent's mark, as the chat's cards draw it.
pub(crate) fn mark(agent: Agent, t: &glint_theme::Theme) -> AnyElement {
    let mark = match agent {
        Agent::Codex => glint_ui::AgentMark::OpenAi,
        _ => glint_ui::AgentMark::Claude,
    };
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(mark.render(px(14.), t.appearance))
        .into_any_element()
}
