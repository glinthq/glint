//! The workspace's side of the agents: the Agents picker, and adding, using and removing an agent.

use glint_agent::Agent;
use glint_agent::acp::{install, prepare};
use glint_tools::agents;
use glint_ui::picker::Picker;
use gpui_kit::{
    App, AppContext as _, Context, DismissEvent, Entity, FocusHandle, Subscription, Window,
};

use super::Workspace;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::agents_picker::{AgentsOutcome, AgentsPicker, AgentsTab};

/// The open Agents picker.
pub(super) struct AgentsPickerState {
    pub(super) picker: Entity<Picker<AgentsPicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

impl Workspace {
    /// Opens the Agents picker at `tab`, or closes it when it is open.
    pub fn open_agents_picker(
        &mut self,
        tab: AgentsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popups.agents_picker.is_some() {
            self.close_agents_picker(window, cx);
            return;
        }
        self.close_extensions_picker(window, cx);
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
        let source = agents::places(cx).map(|(folders, address)| (folders.cache, address));
        let host = Self::taking(Self::apply_agents_outcome, cx);
        let delegate = AgentsPicker::new(Some(host), tab, agents::list(cx), source);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_agents_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.agents_picker = Some(AgentsPickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the Agents picker.
    pub fn close_agents_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.agents_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open Agents picker (tests).
    pub fn agents_picker(&self) -> Option<&Entity<Picker<AgentsPicker>>> {
        self.popups
            .agents_picker
            .as_ref()
            .map(|state| &state.picker)
    }

    /// Does what the Agents picker was confirmed for.
    pub fn apply_agents_outcome(
        &mut self,
        outcome: AgentsOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            AgentsOutcome::Use(agent) => self.open_agent_chat_with(agent, window, cx),
            AgentsOutcome::Add { id, name } => self.add_agent(&id, &name, window, cx),
            AgentsOutcome::Remove { id, name } => self.remove_agent(&id, &name, cx),
        }
    }

    /// Runs `glint.agent.use` for the agent `id` (a key binding's `args`, the
    /// palette's "Agent: <name>"): a chat with it, as "Agent: Cursor" does.
    /// An id that is not in the list does nothing.
    pub fn use_agent(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(agent) = agents::find(id, cx) {
            self.open_agent_chat_with(agent, window, cx);
        }
    }

    /// Adds the registry's agent `id` to `glint.agent.servers` in the user
    /// settings (`"<id>": {}`) and opens a chat with it, which starts getting
    /// it ready.
    pub fn add_agent(&mut self, id: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let agent = match add_agent_setting(id, name, cx) {
            Ok(agent) => agent,
            Err(error) => {
                self.notify(
                    Notification::error(format!("Cannot add {name}"))
                        .message(format!("settings.json was left unchanged: {error}")),
                    cx,
                );
                return;
            }
        };
        self.open_agent_chat_with(agent, window, cx);
        // Adding it asks for it: a build it lacks downloads now.
        let chats = self.items_of::<glint_tabs::items::tools::AgentItem>(cx);
        if let Some(view) = chats
            .iter()
            .map(|item| item.read(cx).tool().clone())
            .rfind(|view| view.read(cx).agent() == agent)
        {
            view.update(cx, |view, cx| view.get_ready_with_download(cx));
        }
    }

    /// Removes the added agent `id`: its entry leaves the user settings (its
    /// model and effort entries stay, so adding it again brings them back),
    /// and its downloaded builds go once no chat runs them.
    pub fn remove_agent(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        match remove_agent_setting(id, cx) {
            Ok(true) => self.notify(Notification::success(format!("Removed {name}")), cx),
            Ok(false) => {}
            Err(error) => self.notify(
                Notification::error(format!("Cannot remove {name}"))
                    .message(format!("settings.json was left unchanged: {error}")),
                cx,
            ),
        }
    }
}

/// Adds the registry's agent `id` to `glint.agent.servers` in the user settings (`"<id>": {}`),
/// held to where the registry's copy says it comes from now: the agent, in the list at once. `Err`:
/// why settings.json was left unchanged. A project window or the Agents window then opens a chat
/// with it.
pub(crate) fn add_agent_setting(id: &str, name: &str, cx: &mut App) -> anyhow::Result<Agent> {
    // Where it comes from now (its package, or its build's origin), as the registry's copy
    // the picker read says: it is held to that.
    if let Some((folders, _)) = agents::places(cx) {
        let origin = glint_agent::registry::kept(&folders.cache).and_then(|copy| {
            glint_agent::acp::launch::origin_of(
                &copy.registry,
                id,
                glint_agent::registry::this_system(),
            )
        });
        let id = id.to_string();
        std::thread::spawn(move || prepare::note_added(&folders, &id, origin));
    }
    config::write_user_setting_entry("glint.agent.servers", id, serde_json::json!({}), cx)?;
    // The settings applied at once: the list has it.
    Ok(agents::find(id, cx).unwrap_or_else(|| Agent::added(id, name)))
}

/// Removes the added agent `id` from the user settings (its model and effort entries stay);
/// its downloaded builds go once no chat runs them. `Ok(false)`: not an added agent of the
/// list (a built-in one, an unknown id), so nothing was done. `Err`: why settings.json was
/// left unchanged.
pub(crate) fn remove_agent_setting(id: &str, cx: &mut App) -> anyhow::Result<bool> {
    // An added agent of the list alone: a built-in one, an id not in the list, or none (a
    // key binding without `args`) does nothing.
    if !matches!(agents::find(id, cx), Some(Agent::Added(_))) {
        return Ok(false);
    }
    config::remove_user_setting_entry("glint.agent.servers", id, cx)?;
    if let Some((folders, _)) = agents::places(cx) {
        // Added again, it comes from where the registry says then.
        let id = id.to_string();
        std::thread::spawn(move || {
            prepare::forget(&folders, &id);
            install::remove_agent(&folders.cache, &id)
        });
    }
    Ok(true)
}
