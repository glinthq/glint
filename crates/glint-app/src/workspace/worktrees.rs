//! The project window around agent worktrees: which worktree a file is in, so its tab names the
//! branch and no language server starts for it, and the watcher follows the worktree files open in
//! the editor (the worktree folder is left out otherwise).

use std::path::{Path, PathBuf};

use glint_agent_ui::agent::Place;
use gpui_kit::{App, Context, Entity, FocusHandle, Focusable as _, Window};

use super::Workspace;
use glint_tabs::items::tools::AgentItem;

/// The commands that act on the chat in front's worktree: ⇧⌘P lists them only for a worktree chat.
pub(crate) const WORKTREE_COMMANDS: &[&str] = &[
    "glint.agent.reviewWorktree",
    // The project's setup again.
    "glint.agent.runWorktreeSetup",
    "glint.agent.mergeWorktree",
    "glint.agent.removeWorktree",
    "glint.agent.openWorktreeInNewWindow",
    "glint.agent.revealWorktree",
    // A pull request from the chat's worktree.
    "glint.agent.openPullRequest",
    "glint.agent.pushToPullRequest",
    "glint.agent.viewPullRequest",
    // Its checks.
    "glint.agent.fixChecks",
    "glint.agent.toggleAutoFix",
    "glint.agent.mergePullRequest",
    "glint.agent.cancelAutoMerge",
];

/// Those of [`WORKTREE_COMMANDS`] that open the worktree's folder: none is here for a chat on another
/// machine.
pub(crate) const WORKTREE_FOLDER_COMMANDS: &[&str] = &[
    "glint.agent.openWorktreeInNewWindow",
    "glint.agent.revealWorktree",
];

/// Whether a chat itself does the command `id`.
pub(super) fn is_a_chats(id: &str, cx: &App) -> bool {
    let hub = cx.global::<glint_base::command_hub::CommandHub>();
    let owner = hub
        .context_of(id)
        .map(glint_base::command_hub::base_context);
    owner == Some(glint_agent_ui::agent::KEY_CONTEXT)
}

/// Whether the chat command `id` does nothing without a chat in front: ⇧⌘P lists it only with
/// one. The others open a chat, or say that there is none.
pub(super) fn needs_a_chat(id: &str, cx: &App) -> bool {
    let without = [
        "glint.agent.newChat",
        "glint.agent.newWorktreeChat",
        "glint.agent.newMachineChat",
        "glint.agent.newRuns",
        "glint.agent.continueIn",
        "glint.agent.showUsage",
    ];
    id.starts_with("glint.agent.") && is_a_chats(id, cx) && !without.contains(&id)
}

/// The chat among `shown` that had the keyboard last, else the first.
fn last_with_the_keyboard<'a>(
    shown: &'a [Entity<AgentItem>],
    cx: &App,
) -> Option<&'a Entity<AgentItem>> {
    let at = |chat: &Entity<AgentItem>| chat.read(cx).tool().read(cx).focused_at();
    shown
        .iter()
        .filter(|chat| at(chat).is_some())
        .max_by_key(|chat| at(chat))
        .or(shown.first())
}

impl Workspace {
    /// Shows folders through `reveal` instead of the system's file manager (tests).
    pub fn set_reveal(&mut self, reveal: super::Reveal) {
        self.reveal = reveal;
    }

    /// Whether the chat in sight that works in a worktree can run its setup again now: ⇧⌘P lists
    /// Run Worktree Setup only then.
    pub fn worktree_setup_offered(&self, cx: &App) -> bool {
        self.items_of::<AgentItem>(cx).iter().any(|chat| {
            self.is_shown(chat.entity_id(), cx) && chat.read(cx).tool().read(cx).can_set_up_again()
        })
    }

    /// The chat in front that is a run of several: Compare Runs acts on it.
    pub(super) fn runs_chat_in_front(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<AgentItem>> {
        self.chat_in_front(true, window, cx)
            .filter(|chat| chat.read(cx).tool().read(cx).run_member().is_some())
    }

    /// Whether a chat in sight is a run of several (Compare Runs is listed then).
    pub fn runs_chat_in_sight(&self, cx: &App) -> bool {
        self.items_of::<AgentItem>(cx).iter().any(|chat| {
            self.is_shown(chat.entity_id(), cx)
                && chat.read(cx).tool().read(cx).run_member().is_some()
        })
    }

    /// Whether a chat in sight works in a worktree, here or on another machine (its commands are
    /// listed then).
    pub fn worktree_chat_in_front(&self, cx: &App) -> bool {
        self.items_of::<AgentItem>(cx).iter().any(|chat| {
            self.is_shown(chat.entity_id(), cx)
                && chat.read(cx).tool().read(cx).branch_key().is_some()
        })
    }

    /// Whether the worktree of a chat in sight is a folder of this computer.
    pub(super) fn worktree_folder_in_front(&self, cx: &App) -> bool {
        self.items_of::<AgentItem>(cx).iter().any(|chat| {
            self.is_shown(chat.entity_id(), cx)
                && chat.read(cx).tool().read(cx).chat_worktree().is_some()
        })
    }

    /// The chat in sight a chat command is for: the one with the keyboard, else the one
    /// that had it last, else the first shown; with `worktree`, among the chats that
    /// work in one.
    pub(super) fn chat_in_front(
        &self,
        worktree: bool,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<AgentItem>> {
        let shown: Vec<Entity<AgentItem>> = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .filter(|chat| self.is_shown(chat.entity_id(), cx))
            .filter(|chat| !worktree || chat.read(cx).tool().read(cx).branch_key().is_some())
            .collect();
        shown
            .iter()
            .find(|chat| {
                chat.read(cx)
                    .tool()
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)
            })
            .or_else(|| last_with_the_keyboard(&shown, cx))
            .cloned()
    }

    /// Whether the chat in front takes a chat's commands. A terminal chat takes none: what they do
    /// is its program's own.
    pub(super) fn chat_commands_offered(&self, cx: &App) -> bool {
        self.front_chat_says(cx, |chat| !chat.is_terminal())
    }

    /// Where the command `id` starts when a chat does it itself and the keyboard is elsewhere:
    /// the chat in front.
    pub(super) fn chat_to_run_in(
        &self,
        id: &str,
        window: &Window,
        cx: &App,
    ) -> Option<FocusHandle> {
        let chat = self
            .chat_in_front(false, window, cx)
            .filter(|_| is_a_chats(id, cx))?;
        let focus = chat.read(cx).focus_handle(cx);
        (!focus.contains_focused(window, cx)).then_some(focus)
    }

    /// Whether the chat in front can turn ultracode on or off: ⇧⌘P, which has the keyboard itself
    /// by then, lists the command for it.
    pub(super) fn ultracode_offered(&self, cx: &App) -> bool {
        self.front_chat_says(cx, glint_agent_ui::agent::AgentView::offers_ultracode)
    }

    /// Whether the chat in front takes side questions: ⇧⌘P lists the command for it.
    pub(super) fn side_questions_offered(&self, cx: &App) -> bool {
        self.front_chat_says(cx, glint_agent_ui::agent::AgentView::takes_side_questions)
    }

    /// Whether the chat in front has a use for the goal's command `id`.
    pub(super) fn goal_command_offered(&self, id: &str, cx: &App) -> bool {
        self.front_chat_says(cx, |chat| chat.offers_goal_command(id))
    }

    /// Whether a workflow of the chat in front runs: ⇧⌘P lists Stop Workflow for it.
    pub(super) fn workflow_runs_in_front(&self, cx: &App) -> bool {
        self.front_chat_says(cx, glint_agent_ui::agent::AgentView::runs_workflow)
    }

    fn front_chat_says(
        &self,
        cx: &App,
        says: impl Fn(&glint_agent_ui::agent::AgentView) -> bool,
    ) -> bool {
        let shown: Vec<Entity<AgentItem>> = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .filter(|chat| self.is_shown(chat.entity_id(), cx))
            .collect();
        last_with_the_keyboard(&shown, cx).is_some_and(|chat| says(chat.read(cx).tool().read(cx)))
    }

    /// "Agent: New Terminal Chat": a new chat in the folder in front, its Terminal list open.
    pub(super) fn new_terminal_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.new_chat_in_front(window, cx);
        chat.update(cx, |chat, cx| {
            // A terminal runs only here, wherever the next chat of an agent goes.
            if chat.place() == Place::Machine {
                chat.start_in(Place::Local, cx);
            }
            chat.set_terminal_list_open(true, cx);
        });
    }

    /// Runs a worktree command of the palette on the chat in front, wherever the
    /// keyboard is: ⇧⌘P lists them while such a chat is in sight, so they must act, or
    /// the list would offer what does nothing. `false`: `id` is not one of them.
    pub(super) fn run_worktree_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The chat in front opens its new one, as its ⌘N does; without one a chat opens.
        if id == "glint.agent.newChat" {
            match self.chat_in_front(false, window, cx) {
                Some(chat) => {
                    let view = chat.read(cx).tool().clone();
                    view.update(cx, |view, cx| view.new_chat(window, cx));
                }
                None => {
                    self.open_agent_chat_beside(None, None, None, None, window, cx);
                    self.make_room_for_a_chat(cx);
                }
            }
            return true;
        }
        if id == "glint.agent.newWorktreeChat" {
            let from = self
                .chat_in_front(false, window, cx)
                .map(|chat| chat.entity_id());
            self.open_agent_chat_beside(from, None, None, Some(Place::Worktree), window, cx);
            return true;
        }
        if id == "glint.agent.newMachineChat" {
            if glint_base::config::settings(cx).glint.machines.is_empty() {
                self.run_command("glint.machines.show", window, cx);
                return true;
            }
            if self.root(cx).is_none() {
                let locale = glint_ui::locale(cx);
                let why = glint_l10n::tr!(
                    locale,
                    "A chat on another machine works on a project from GitHub."
                );
                self.say_open_a_folder(why, cx);
                return true;
            }
            let from = self
                .chat_in_front(false, window, cx)
                .map(|chat| chat.entity_id());
            self.open_agent_chat_beside(from, None, None, Some(Place::Machine), window, cx);
            return true;
        }
        // Several agents.
        if id == "glint.agent.newRuns" {
            let from = self
                .chat_in_front(false, window, cx)
                .map(|chat| chat.entity_id());
            self.open_agent_chat_beside(from, None, None, Some(Place::Several), window, cx);
            return true;
        }
        // Continue in Another Agent…: the field of the chat in front asks `/continue `, whose list
        // names the agents it can go on in, or why not now.
        if id == "glint.agent.continueIn" {
            match self.chat_in_front(false, window, cx) {
                Some(chat) => {
                    let view = chat.read(cx).tool().clone();
                    view.update(cx, |view, cx| view.offer_continue(window, cx));
                }
                None => self.notify(
                    glint_base::notifications::Notification::info("No agent chat")
                        .message("Continue in another agent from a chat with a conversation."),
                    cx,
                ),
            }
            return true;
        }
        // Claude Code's ultracode.
        if id == "glint.agent.toggleUltracode" {
            if let Some(chat) = self.chat_in_front(false, window, cx) {
                let view = chat.read(cx).tool().clone();
                view.update(cx, |view, cx| view.toggle_ultracode(cx));
            }
            return true;
        }
        if id == "glint.agent.sideQuestion" {
            if let Some(chat) = self.chat_in_front(false, window, cx) {
                let view = chat.read(cx).tool().clone();
                view.update(cx, |view, cx| view.open_side_question(window, cx));
            }
            return true;
        }
        // The chat's goal.
        if glint_agent_ui::agent::goal::COMMANDS.contains(&id) {
            if let Some(chat) = self.chat_in_front(false, window, cx) {
                let view = chat.read(cx).tool().clone();
                view.update(cx, |view, cx| view.run_goal_command(id, window, cx));
            }
            return true;
        }
        if id == "glint.agent.stopWorkflow" {
            if let Some(chat) = self.chat_in_front(false, window, cx) {
                let view = chat.read(cx).tool().clone();
                view.update(cx, |view, cx| view.stop_workflows(cx));
            }
            return true;
        }
        // The plan's limits: the popover of the chat in front.
        if id == "glint.agent.showUsage" {
            match self.chat_in_front(false, window, cx) {
                Some(chat) => {
                    let view = chat.read(cx).tool().clone();
                    view.update(cx, |view, cx| view.show_usage(cx));
                }
                None => self.notify(
                    glint_base::notifications::Notification::info("No agent chat")
                        .message("Usage limits show in a Claude Code or Codex chat."),
                    cx,
                ),
            }
            return true;
        }
        if id == "glint.agent.compareRuns" {
            if let Some(chat) = self.runs_chat_in_front(window, cx) {
                let view = chat.read(cx).tool().clone();
                view.update(cx, |view, cx| view.compare_runs(cx));
            }
            return true;
        }
        if !WORKTREE_COMMANDS.contains(&id) {
            return false;
        }
        let Some(chat) = self.chat_in_front(true, window, cx) else {
            return true;
        };
        let view = chat.read(cx).tool().clone();
        view.update(cx, |view, cx| match id {
            "glint.agent.reviewWorktree" => view.review_worktree(cx),
            "glint.agent.runWorktreeSetup" => view.run_worktree_setup(cx),
            "glint.agent.mergeWorktree" => view.open_merge_card(window, cx),
            "glint.agent.removeWorktree" => view.ask_remove_worktree(cx),
            "glint.agent.openWorktreeInNewWindow" => view.open_worktree_in_new_window(cx),
            "glint.agent.revealWorktree" => view.reveal_worktree(cx),
            "glint.agent.openPullRequest" => view.open_pull_request(window, cx),
            "glint.agent.pushToPullRequest" => view.open_push_form(window, cx),
            "glint.agent.viewPullRequest" => view.view_pull_request(cx),
            "glint.agent.fixChecks" => view.fix_checks(cx),
            "glint.agent.toggleAutoFix" => view.toggle_auto_fix(cx),
            "glint.agent.mergePullRequest" => view.open_merge_pull_request(cx),
            "glint.agent.cancelAutoMerge" => view.cancel_auto_merge(cx),
            _ => {}
        });
        true
    }

    /// Tells each chat whether it is in sight in an active window: its pull request is read then,
    /// and never while it is hidden. Runs as the window is laid out.
    pub(super) fn sync_chats_in_sight(&self, window: &Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        // A chat can be in sight in another window too (the Agents window): this window says only
        // what holds here.
        let handle = window.window_handle();
        let changed: Vec<(Entity<glint_agent_ui::agent::AgentView>, bool)> = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .filter_map(|chat| {
                let view = chat.read(cx).tool().clone();
                let in_sight = active && self.is_in_sight(chat.entity_id(), cx);
                (view.read(cx).in_sight_in(handle) != in_sight).then_some((view, in_sight))
            })
            .collect();
        // A worktree's Changes tab shows its chat's Pull Request place: the chat there
        // now, also one that closed and came back.
        let unbound: Vec<(
            Entity<glint_agent_ui::changes::ChangesTool>,
            Entity<glint_agent_ui::agent::AgentView>,
        )> = self
            .items_of::<glint_tabs::items::tools::ChangesItem>(cx)
            .into_iter()
            .filter_map(|item| {
                let path = item.read(cx).worktree()?.path;
                let chat = self.worktree_chat(&path, cx)?.read(cx).tool().clone();
                let tool = item.read(cx).tool().clone();
                (tool.read(cx).followed_chat() != Some(chat.entity_id())).then_some((tool, chat))
            })
            .collect();
        if !changed.is_empty() || !unbound.is_empty() {
            cx.defer(move |cx| {
                for (view, in_sight) in changed {
                    view.update(cx, |view, cx| view.set_in_sight_in(handle, in_sight, cx));
                }
                for (tool, chat) in unbound {
                    tool.update(cx, |tool, cx| tool.follow_chat(&chat, cx));
                }
            });
        }
    }

    /// The agent worktree `path` is in: its folder and branch. A worktree in the
    /// project's folder of worktrees, or the worktree of an open chat wherever it is.
    pub fn worktree_of(&self, path: &Path, cx: &App) -> Option<(PathBuf, String)> {
        // The project of the folder the file is in: the window's own, or a guest's.
        let project = self
            .host_of_path(path, cx)
            .read(cx)
            .project()
            .cloned()
            .or_else(|| self.project.clone());
        if let Some(project) = &project
            && let Some(found) =
                glint_project_host::project_host::left_out_worktree(project.read(cx), path)
        {
            return Some(found);
        }
        self.items_of::<AgentItem>(cx).into_iter().find_map(|chat| {
            let view = chat.read(cx).tool().read(cx);
            let worktree = view.chat_worktree()?;
            path.starts_with(&worktree.path)
                .then(|| (worktree.path.clone(), worktree.branch.clone()))
        })
    }

    /// The worktree folder of the file in front, when it is a worktree's (the status bar
    /// says it has no language servers here).
    pub(super) fn active_worktree_file(&self, cx: &App) -> Option<PathBuf> {
        let editor = self.active_editor(cx)?;
        editor.read(cx).worktree().map(|(folder, _)| folder.clone())
    }

    /// Open chats take the worktree settings and the project's git as they are now: a
    /// changed `glint.agent.worktreeFolder`, or a folder trusted since (its merges then
    /// run hooks, as the Git tool's commits do).
    pub(super) fn worktree_options_changed(&self, cx: &mut Context<Self>) {
        let settings = glint_base::config::settings(cx);
        let (options, kept) =
            glint_tabs::items::tools::worktree_options(self.project.as_ref(), &settings, cx);
        // `glint.agent.pullRequestDraft`: every chat's next card starts with it; so does its next
        // merge card with `glint.agent.pullRequestMergeMethod`.
        let draft = settings.glint.agent_pull_request_draft;
        let method = glint_tabs::items::tools::merge_method(&settings);
        for chat in self.items_of::<AgentItem>(cx) {
            let view = chat.read(cx).tool().clone();
            let terminal = glint_tabs::items::tools::terminal_options(&settings);
            view.update(cx, |view, cx| {
                view.set_worktree_options(options.clone(), kept, cx);
                view.set_terminal_options(terminal, cx);
                view.set_pull_request_draft(draft);
                view.set_pull_request_merge_method(method);
            });
        }
    }

    /// Tells the watcher which open files of agent worktrees to report: the project's
    /// folder of worktrees is left out otherwise, and a folder set elsewhere
    /// (`glint.agent.worktreeFolder`) is outside the project.
    pub(super) fn follow_worktree_files(&self, cx: &mut Context<Self>) {
        // The guest folders' watchers too: a worktree's file of another folder open here.
        for host in std::iter::once(self.folder.host.clone()).chain(self.guest_hosts()) {
            host.update(cx, |host, cx| host.follow_worktree_files(cx));
        }
    }
}
