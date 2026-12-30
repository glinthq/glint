//! Chats an agent starts, the app's part: the program agents reach Glint's MCP server through, the
//! setting, and a chat made in the window of the one that starts it, in no tab. The tools and what
//! the chats tell each other are in `glint_agent_ui::agent::children`.

use std::rc::Rc;

use glint_agent::children::server;
use glint_agent_ui::agent::{AgentView, children};
use gpui_kit::{App, Entity};

use glint_base::windows::OpenWindow;

/// The file with who started whom, in Glint's data folder.
const FILE: &str = "child-chats.json";

/// What `Glint --mcp-chats` does: carries an agent's calls to the Glint that started it and
/// the answers back, until either ends, and returns the exit code. `None`: Glint was started
/// for something else.
pub fn helper_main() -> Option<i32> {
    if std::env::args_os().nth(1).as_deref() != Some(server::HELPER_ARG.as_ref()) {
        return None;
    }
    let port = std::env::var(server::PORT_VAR)
        .ok()
        .and_then(|port| port.parse().ok());
    let (Some(port), Ok(token)) = (port, std::env::var(server::TOKEN_VAR)) else {
        eprintln!("Glint starts this for the agents of its chats.");
        return Some(2);
    };
    match server::relay(port, &token, std::io::stdin(), std::io::stdout()) {
        Ok(()) => Some(0),
        Err(error) => {
            eprintln!("Glint's tools for chats: {error}");
            Some(1)
        }
    }
}

/// Lets chats start chats, as the settings say. Tests, whose settings are in memory, keep
/// the record there too and start the server themselves ([`children::serve`]).
pub(crate) fn init(cx: &mut App) {
    children::open_chats_with(Rc::new(open), cx);
    sync(cx);
    let in_memory = cx
        .global::<glint_base::config::AppConfig>()
        .paths()
        .is_none();
    if in_memory {
        return;
    }
    let file = glint_base::persistence::data_dir().map(|dir| dir.join(FILE));
    children::keep_child_chats_in(file, cx);
    let program = match std::env::current_exe() {
        Ok(program) => program.to_string_lossy().into_owned(),
        Err(error) => {
            log::warn!("agent chat: agents cannot start chats: Glint's own program: {error}");
            return;
        }
    };
    if let Err(error) = children::serve(program, cx) {
        log::warn!("agent chat: agents cannot start chats: {error}");
    }
}

/// Hands the chats `glint.agent.childChats` and `glint.agent.maxChildChats`.
pub(crate) fn sync(cx: &mut App) {
    let settings = glint_base::config::settings(cx);
    let running = settings.glint.agent_max_child_chats.clamp(1, 16) as usize;
    children::set_child_chats(settings.glint.agent_child_chats, running, cx);
}

/// A chat for `parent`, in its project and in no tab: made in the window that shows it, else
/// in one of its project, else in any.
fn open(parent: &Entity<AgentView>, cx: &mut App) -> Option<Entity<AgentView>> {
    let root = parent.read(cx).root().map(std::path::Path::to_path_buf);
    let windows = glint_base::windows::open_windows(cx);
    let shows = windows.iter().find(|w| w.project.shows_chat(parent, cx));
    let OpenWindow { handle, project } = shows
        .or_else(|| windows.iter().find(|w| w.project.root(cx) == root))
        .or_else(|| windows.first())?;
    handle
        .update(cx, |_, window, cx| {
            project.new_chat_without_tab(root, window, cx)
        })
        .inspect_err(|error| log::warn!("agent chat: no window for a started chat: {error}"))
        .ok()?
}
