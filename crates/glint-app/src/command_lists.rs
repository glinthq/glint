//! The commands of every part of Glint, in the [`CommandHub`]: the workspace's, the editor's, the
//! terminal's and the tools'.

use gpui_kit::{App, Global};

use glint_base::actions;
use glint_base::command_hub::CommandHub;

/// The hub has them.
struct Listed;

impl Global for Listed {}

/// Registers the workspace, editor, terminal and tool actions.
fn list(hub: &mut CommandHub) {
    hub.register(actions::command_actions(), actions::KEY_CONTEXT);
    // Format Document, Format Selection, Format Document With….
    hub.register(
        crate::workspace::format::command_actions(),
        actions::KEY_CONTEXT,
    );
    // Configure Display Language.
    hub.register(
        glint_pickers::locale_picker::command_actions(),
        actions::KEY_CONTEXT,
    );
    // MCP servers.
    hub.register(
        crate::workspace::mcp::command_actions(),
        actions::KEY_CONTEXT,
    );
    // Agents: Profiles, Add Profile.
    hub.register(
        crate::workspace::profiles::command_actions(),
        actions::KEY_CONTEXT,
    );
    // Host: Let Agents Use This PC, Pair a Mac.
    hub.register(crate::workspace::link_page_commands(), actions::KEY_CONTEXT);
    // Machines: Show Machines, Connect by Code, Add Machine, Check.
    hub.register(
        crate::workspace::machines_page::command_actions(),
        actions::KEY_CONTEXT,
    );
    // Git: Clone.
    hub.register(
        glint_pickers::clone_picker::command_actions(),
        actions::KEY_CONTEXT,
    );
    // Extensions: Show Tools; Tools: Install, Update, Uninstall Tool.
    hub.register(
        crate::workspace::dev_tools::command_actions(),
        actions::KEY_CONTEXT,
    );
    // Install from Location, Uninstall, Disable, Enable, and the buttons of a server's
    // notification.
    hub.register(
        crate::workspace::extension_commands::command_actions(),
        actions::KEY_CONTEXT,
    );
    hub.register(glint_editor::command_actions(), glint_editor::KEY_CONTEXT);
    hub.register(
        glint_terminal::command_actions(),
        glint_terminal::KEY_CONTEXT,
    );
    let tools = glint_tools::commands().into_iter();
    let git = glint_git_ui::commands();
    for command in tools.chain(git).chain(glint_agent_ui::commands()) {
        hub.add(command.id, command.action, command.context);
    }
    hub.register(
        glint_work_ui::list::command_actions(),
        glint_work_ui::list::BINDING_CONTEXT,
    );
    hub.register(
        glint_tools::list::command_actions(),
        glint_tabs::items::extension_panel::BINDING_CONTEXT,
    );
    hub.register(
        glint_tabs::items::extension_panel::command_actions(),
        glint_tabs::items::extension_panel::KEY_CONTEXT,
    );
    hub.register(
        glint_work_ui::board::command_actions(),
        glint_work_ui::board::KEY_CONTEXT,
    );
}

/// A hub with every command.
pub fn hub() -> CommandHub {
    let mut hub = CommandHub::default();
    list(&mut hub);
    hub
}

/// Installs the hub as a global (idempotent).
pub fn init(cx: &mut App) {
    if !cx.has_global::<Listed>() {
        cx.set_global(Listed);
        list(cx.default_global::<CommandHub>());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_settings::CommandRegistry;
    use glint_settings::commands::DEFAULT_KEYBINDINGS;

    /// The palette says "not available yet" beside them.
    const NO_ACTION: [&str; 3] = [
        "glint.toggleSmartMode",
        "workbench.action.navigateBack",
        "workbench.action.navigateForward",
    ];

    /// What the palette lists and a key runs is there, and so is the title of all that runs.
    #[test]
    fn every_command_has_one_action_and_a_title() {
        let (hub, registry) = (hub(), CommandRegistry::global());
        for id in hub.ids() {
            assert!(registry.contains(id), "{id} has no title in glint-settings");
            let mut views = hub.contexts_of(id);
            views.sort_unstable();
            let twice = views.windows(2).find(|pair| pair[0] == pair[1]);
            assert_eq!(twice, None, "{id} is listed twice for one view");
        }
        let listed = registry.palette_commands().map(|info| &*info.id);
        let keys = DEFAULT_KEYBINDINGS.iter().map(|binding| binding.command);
        let mut nothing: Vec<&str> = listed
            .chain(keys)
            .filter(|id| !hub.is_available(id))
            .collect();
        nothing.sort_unstable();
        nothing.dedup();
        assert_eq!(
            nothing, NO_ACTION,
            "in the palette or on a key, and no action"
        );
    }

    /// The palette runs a command in the first of its views.
    #[test]
    fn an_id_runs_in_each_context_that_owns_it() {
        let hub = hub();
        for (id, views) in [
            ("workbench.action.quickOpen", &["Workspace"][..]),
            ("editor.action.formatDocument", &["Workspace"]),
            ("cursorDown", &["Editor"]),
            ("workbench.action.terminal.copySelection", &["Terminal"]),
            // The popup's search, and the switch of the Search tool.
            (
                "workbench.action.replaceInFiles",
                &["Workspace", "Search && !Input"],
            ),
        ] {
            assert_eq!(hub.contexts_of(id), views, "{id}");
            assert_eq!(hub.context_of(id), views.first().copied(), "{id}");
        }
    }
}
