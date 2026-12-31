//! A chat's conversation to the Trash: Claude Code's transcript goes to the system's, so that
//! Put Back works, and a Codex thread is archived. Chats moves the conversation of a chat that
//! asks nothing first. A worktree chat's goes once its worktree is gone, which its card may ask
//! about and cleanup commands may take a while over: the chat that removes the worktree moves it
//! itself, whether the list that asked for it is still open or not. Of a chat on another machine
//! Glint's own record goes to the Trash.

use std::path::Path;
use std::sync::Arc;

use glint_agent::history::SessionSummary;
use glint_agent::remote_chat::Record;
use glint_agent::{Agent, codex};
use gpui_kit::{App, AppContext as _, Context, Task};

use super::{AgentEvent, AgentView, chat_search};

/// How a Claude Code chat's conversation, the file at the path, leaves.
pub type Remover = Arc<dyn Fn(&Path) -> anyhow::Result<()> + Send + Sync>;

/// To the system's Trash, so Finder's Put Back works.
pub fn to_the_trash() -> Remover {
    Arc::new(|path| Ok(glint_project::fs_ops::move_to_trash(path)?))
}

/// Moves `summary`'s conversation to the Trash with `remover`, or archives a Codex thread, asked
/// of the binary `codex` in the folder `project`; in the background. An error says why it stays.
pub fn trash(
    summary: SessionSummary,
    project: &Path,
    codex: String,
    remover: Remover,
    cx: &mut App,
) -> Task<anyhow::Result<()>> {
    let (agent, id) = (summary.agent, summary.id.clone());
    let project = project.to_path_buf();
    let gone = cx.background_spawn(async move {
        if summary.machine.is_some()
            && let Some(record) = Record::of(&summary.path)
        {
            return record.let_go().iter().try_for_each(|file| remover(file));
        }
        match agent {
            Agent::Claude => remover(&summary.path),
            Agent::Codex => Ok(codex::history::archive(&codex, &summary.id, &project)?),
            Agent::Cursor | Agent::Added(_) => {
                anyhow::bail!("{} keeps its chats itself", agent.product())
            }
        }
    });
    cx.spawn(async move |cx| {
        gone.await?;
        // What search kept of it goes with it.
        cx.update(|cx| chat_search::forget(agent, &id, cx));
        Ok(())
    })
}

impl AgentView {
    /// Has conversations leave with `remover` instead of going to the Trash (tests).
    pub fn set_remover(&mut self, remover: Remover) {
        self.remover = remover;
    }

    /// Moves `summary`'s conversation to the Trash, or archives it, its worktree being gone, and
    /// says how that ended.
    pub(super) fn trash_conversation(&mut self, summary: SessionSummary, cx: &mut Context<Self>) {
        let project = self.project_root();
        let (codex, remover) = (self.codex_program.clone(), self.remover.clone());
        let gone = trash(summary.clone(), &project, codex, remover, cx);
        cx.spawn(async move |this, cx| {
            let event = match gone.await {
                Ok(()) => AgentEvent::ChatTrashed(summary),
                Err(error) => AgentEvent::ChatTrashFailed {
                    summary,
                    error: error.to_string(),
                },
            };
            this.update(cx, |_, cx| cx.emit(event)).ok();
        })
        .detach();
    }
}
