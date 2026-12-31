//! Wiring of the editor and the tools into the workspace: editor tabs over shared
//! documents, disk checks and conflict notifications, the git gutter, Structure fed
//! from the active editor, Search over unsaved buffers, diff tabs with hunk actions,
//! the settings editor, onboarding, and the native Edit menu.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_editor::{Document, DocumentEvent};
use glint_platform::num::saturate;
use glint_platform::process::Spawn as _;
use glint_project::ProjectEvent;
use glint_tools::settings_view::SettingsPaths;
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, PromptLevel, Task, Window};

use super::{Workspace, pane};
use glint_work::host::work_asks::{WorkCleanup as _, WorkTasks as _};

/// A side panel narrower than this is widened to [`AGENT_WIDTH`] when the agent
/// chat opens in it.
const AGENT_MIN_WIDTH: f32 = 400.;
const AGENT_WIDTH: f32 = 460.;
use glint_base::config;
use glint_base::item::{ItemHandle, OpenMode, Request};
use glint_base::notifications::Notification;
use glint_base::tools::ToolId;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::{
    CommitItem, DiffItem, FilesItem, GitItem, SearchItem, SettingsItem, StructureItem,
};

/// Unsaved buffers reach the Search tool this long after the last edit.
const BUFFERS_DEBOUNCE: Duration = Duration::from_millis(300);

/// Larger unsaved buffers are searched on disk (copying them per edit is too slow).
const BUFFERS_SIZE_LIMIT: usize = 8 * 1024 * 1024;

/// Command ids of the conflict notification's buttons (with the path as argument).
pub(crate) const REVERT_COMMAND: &str = "workbench.action.files.revert";
pub(crate) const KEEP_COMMAND: &str = "glint.keepLocalChanges";

/// Which edit command the native Edit menu asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditCommand {
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Cut.
    Cut,
    /// Copy.
    Copy,
    /// Paste.
    Paste,
    /// Select all.
    SelectAll,
}

/// What a chat message takes for the selection of `editor` (`@src/main.rs#L10-24 `, the
/// path from `root`): the lines of its primary selection; without one, the caret's line
/// when `line_if_empty`, else nothing.
pub(crate) fn selection_reference(
    editor: &Entity<glint_editor::Editor>,
    root: Option<&Path>,
    line_if_empty: bool,
    cx: &App,
) -> Option<String> {
    use glint_text::RopeExt as _;
    let editor = editor.read(cx);
    let selection = editor.selections().primary();
    if selection.is_empty() && !line_if_empty {
        return None;
    }
    let document = editor.document().read(cx);
    let path = document.path()?;
    let rope = document.text();
    let first = rope.row_of(selection.start());
    let mut last = rope.row_of(selection.end());
    // A selection ending at a line's start does not include that line.
    if last > first && rope.line_start(last) == selection.end() {
        last -= 1;
    }
    let shown = root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path)
        .display()
        .to_string();
    Some(if first == last {
        format!("@{shown}#L{} ", first + 1)
    } else {
        format!("@{shown}#L{}-{} ", first + 1, last + 1)
    })
}

/// `git init` in `dir`, off the main thread (a project window's and the Agents window's
/// Initialize Repository).
pub(crate) fn git_init(dir: PathBuf, cx: &App) -> Task<anyhow::Result<()>> {
    cx.background_spawn(async move {
        let mut git = glint_platform::command("git");
        // The git a terminal finds, as for the folder's other git (not for an untrusted
        // folder, whose files a relative `PATH` entry could name).
        let trusted = glint_base::persistence::is_trusted(&dir);
        if let Some(path) = glint_base::project::git_options(trusted).path {
            git.env("PATH", path.get());
        }
        // No console window flashes up beside the app on Windows.
        let out = git.arg("init").current_dir(&dir).output_alone()?;
        anyhow::ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    })
}

impl Workspace {
    // ----- tabs of a type -----

    /// Every tab whose item is a `T`, across editor panes and panels.
    pub fn items_of<T: 'static>(&self, cx: &App) -> Vec<Entity<T>> {
        self.all_panes()
            .into_iter()
            .flat_map(|(_, pane)| {
                pane.read(cx)
                    .tabs()
                    .iter()
                    .filter_map(|t| t.item.to_any_entity().downcast::<T>().ok())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The active editor tab of the active editor pane.
    pub fn active_editor(&self, cx: &App) -> Option<Entity<EditorItem>> {
        self.active_pane()
            .read(cx)
            .active_item()?
            .to_any_entity()
            .downcast::<EditorItem>()
            .ok()
    }

    /// ⌘L: shows the agent chat and focuses its message field. A selection in
    /// the active editor is added to the message as a reference
    /// (`@src/main.rs#L10-24`), as Cursor does.
    pub fn open_agent_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reference = self
            .active_editor(cx)
            .and_then(|item| self.editor_reference(item.entity_id(), false, cx));
        self.add_reference_to_chat(reference, false, window, cx);
    }

    /// What a chat message takes for the selection of editor tab `item`
    /// (`@src/main.rs#L10-24 `, the path from the project's folder): the lines
    /// of its primary selection; without one, the caret's line when
    /// `line_if_empty`, else nothing.
    pub(crate) fn editor_reference(
        &self,
        item: gpui_kit::EntityId,
        line_if_empty: bool,
        cx: &App,
    ) -> Option<String> {
        let root = self.root(cx);
        let item = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|editor| editor.entity_id() == item)?;
        selection_reference(item.read(cx).editor(), root.as_deref(), line_if_empty, cx)
    }

    /// Shows the agent chat with `reference` added to its message: the chat in
    /// sight, or with `new_chat` a new one beside it (a blank chat in sight
    /// takes it itself). Without a reference, or with one that the message holds
    /// already, the message field just gets focus.
    pub(crate) fn add_reference_to_chat(
        &mut self,
        reference: Option<String>,
        new_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(agent) = self.chat_for_reference(new_chat, window, cx) {
            let view = agent.read(cx).tool().clone();
            view.update(cx, |view, cx| match &reference {
                Some(reference) if !view.refers_to(reference) => {
                    view.insert_into_prompt(reference, window, cx)
                }
                _ => view.focus_prompt(window, cx),
            });
        }
    }

    /// The chat Add to Chat gives a reference to, in front: the chat in sight, else the
    /// first, else a new one; with `new_chat`, a new one beside the chat in sight (a blank
    /// chat in sight takes it itself).
    pub(super) fn chat_for_reference(
        &mut self,
        new_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<glint_tabs::items::tools::AgentItem>> {
        // The chat in sight, when several are open; else the first, or a new one.
        let agents = self.items_of::<glint_tabs::items::tools::AgentItem>(cx);
        let shown = agents
            .iter()
            .find(|agent| self.is_shown(agent.entity_id(), cx))
            .or_else(|| agents.first())
            .cloned();
        match &shown {
            Some(agent) => self.focus_item(agent.entity_id(), window, cx),
            None => self.focus_tool(ToolId::Agent, window, cx),
        }
        self.make_room_for_a_chat(cx);
        let mut agent = shown.or_else(|| {
            self.items_of::<glint_tabs::items::tools::AgentItem>(cx)
                .into_iter()
                .next()
        });
        if new_chat
            && let Some(current) = agent.clone()
            && !current.read(cx).tool().read(cx).takes_a_chat()
        {
            // A chat of its own, beside the one in sight and running as it does (in a
            // worktree of its own, after a worktree chat).
            let place = (current.read(cx).tool().read(cx).place()
                == glint_agent_ui::agent::Place::Worktree)
                .then_some(glint_agent_ui::agent::Place::Worktree);
            agent = self.chat_beside(&current, place, window, cx).or(agent);
        }
        agent
    }

    /// A new blank chat beside `current`, in front.
    fn chat_beside(
        &mut self,
        current: &Entity<glint_tabs::items::tools::AgentItem>,
        place: Option<glint_agent_ui::agent::Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<glint_tabs::items::tools::AgentItem>> {
        let current = current.entity_id();
        self.open_agent_chat_beside(Some(current), None, None, place, window, cx);
        self.items_of::<glint_tabs::items::tools::AgentItem>(cx)
            .into_iter()
            .find(|item| item.entity_id() != current && self.is_shown(item.entity_id(), cx))
    }

    /// The chat for what is about the project's folder here: the one Add to Chat picks. When that
    /// one works on another machine, or is to go to one with its first message, a new one beside it
    /// that works in the folder: a chat goes only where the person sent it.
    pub(super) fn chat_for_this_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<glint_tabs::items::tools::AgentItem>> {
        use glint_agent_ui::agent::Place;
        let none = self
            .items_of::<glint_tabs::items::tools::AgentItem>(cx)
            .is_empty();
        let chat = self.chat_for_reference(false, window, cx)?;
        let view = chat.read(cx).tool().clone();
        if !view.read(cx).runs_elsewhere() {
            return Some(chat);
        }
        if none {
            // Made just now, for this.
            view.update(cx, |view, cx| view.start_in(Place::Local, cx));
            return Some(chat);
        }
        self.chat_beside(&chat, Some(Place::Local), window, cx)
    }

    /// A chat needs more room than an outline: widens a side panel that shows one and still has
    /// the narrow default.
    pub(super) fn make_room_for_a_chat(&mut self, cx: &mut Context<Self>) {
        for dock in [
            glint_base::tools::Dock::Left,
            glint_base::tools::Dock::Right,
        ] {
            let state = &mut self.docks[dock.index()];
            let shows_agent = state
                .pane
                .read(cx)
                .active_item()
                .is_some_and(|item| item.tool_id(cx) == Some(ToolId::Agent));
            if shows_agent && state.size < AGENT_MIN_WIDTH {
                state.size = AGENT_WIDTH;
                cx.notify();
            }
        }
    }

    /// Gives `folder`'s comments on changed lines to a chat: the chat of the worktree a Review tab
    /// is bound to (`worktree`), else a chat working in the worktree at `folder`, else the chat Add
    /// to Chat picks (in sight, the first, a new one), and never one that works on another machine
    /// or is to go to one, which does not have these lines. The chat comes to the front. When no chat can take them, a
    /// toast says so and they stay.
    pub(crate) fn send_review_comments(
        &mut self,
        folder: &Path,
        order: Option<Vec<PathBuf>>,
        worktree: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = glint_git_ui::diff::comments::existing_comments(folder, cx) else {
            return;
        };
        if store.read(cx).is_empty() {
            return;
        }
        let chat = match &worktree {
            Some(path) => self.worktree_chat(path, cx),
            None => self.worktree_chat(folder, cx),
        };
        let chat = match chat {
            Some(chat) => {
                self.focus_item(chat.entity_id(), window, cx);
                Some(chat)
            }
            // A Review tab's chat is that worktree's only.
            None if worktree.is_some() => None,
            None => self.chat_for_this_folder(window, cx),
        };
        let into_field =
            config::settings(cx).glint.review_send == glint_settings::settings::ReviewSend::Field;
        let given = chat.is_some_and(|chat| {
            let view = chat.read(cx).tool().clone();
            glint_agent_ui::agent::give::comments(
                &store,
                &view,
                order.as_deref(),
                into_field,
                window,
                cx,
            )
        });
        if !given {
            let locale = glint_ui::locale(cx);
            self.notify(
                Notification::warning(glint_l10n::tr!(locale, "No chat can take the comments"))
                    .message(glint_l10n::tr!(
                        locale,
                        "They are kept. Open the chat and send them again."
                    )),
                cx,
            );
        }
    }

    /// Find Issues: the chat that reviews `folder`'s changes is asked, as the person, and comes to
    /// the front. It is the chat review comments go to, as long as it works in `folder`: see
    /// [`Self::findings_chat`]. When no chat can ask, a toast says so.
    pub(crate) fn find_issues(
        &mut self,
        folder: &Path,
        worktree: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self.findings_chat(folder, worktree.as_deref(), window, cx);
        let asked = chat.is_some_and(|chat| {
            self.focus_item(chat.entity_id(), window, cx);
            let view = chat.read(cx).tool().clone();
            view.update(cx, |view, cx| view.find_issues(cx))
        });
        if !asked {
            let locale = glint_ui::locale(cx);
            self.notify(
                Notification::warning(glint_l10n::tr!(locale, "No chat can find issues here"))
                    .message(glint_l10n::tr!(
                        locale,
                        "Open a chat that works in this folder and ask again."
                    )),
                cx,
            );
        }
    }

    /// Find Issues and Fix All Issues of the palette. With the keyboard in a Changes tab or a diff,
    /// Find Issues does what its button there does. Otherwise both act on the chat in front,
    /// wherever the keyboard is (the one with it, else the one that had it last, else the first
    /// shown), else on the chat Add to Chat picks (in sight, the first, a new one). `false`: `id`
    /// is not one of them.
    pub(super) fn run_findings_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use glint_tabs::items::tools::{ChangesItem, DiffItem};
        const FIND: &str = "glint.review.findIssues";
        if id != FIND && id != "glint.review.fixAllFindings" {
            return false;
        }
        if id == FIND {
            let focused = self.all_panes().into_iter().find_map(|(_, pane)| {
                let item = pane.read(cx).active_item()?;
                item.focus_handle(cx)
                    .contains_focused(window, cx)
                    .then(|| item.to_any_entity())
            });
            // Only one with the button: a diff of what is committed reviews nothing.
            if let Some(item) = focused {
                if let Ok(changes) = item.clone().downcast::<ChangesItem>() {
                    let tool = changes.read(cx).tool().clone();
                    if tool.read(cx).find_issues_button(cx).is_some() {
                        tool.update(cx, |tool, cx| tool.find_issues(cx));
                        return true;
                    }
                }
                if let Ok(diff) = item.downcast::<DiffItem>() {
                    let view = diff.read(cx).view().clone();
                    if view.read(cx).find_issues_button(cx).is_some() {
                        view.update(cx, |view, cx| view.find_issues(cx));
                        return true;
                    }
                }
            }
        }
        let chat = match self.chat_in_front(false, window, cx) {
            Some(chat) => {
                self.focus_item(chat.entity_id(), window, cx);
                Some(chat)
            }
            // Fix All with no chat open: the project's open findings go as a diff's Fix
            // gives them (to the chat that found them, else to one that reviews the
            // folder); with none, no chat is opened for nothing.
            None if id != FIND => {
                match self.project_open_findings(cx) {
                    Some((folder, ids)) => self.fix_findings(&folder, &ids, None, window, cx),
                    None => {
                        let locale = glint_ui::locale(cx);
                        self.notify(
                            Notification::info(glint_l10n::tr!(locale, "No issues to fix")),
                            cx,
                        );
                    }
                }
                return true;
            }
            None => self.chat_for_this_folder(window, cx),
        };
        // Issues are looked for here, so a blank chat that is to go to another machine is left as
        // it is. One at work there says why it cannot.
        let chat = match chat {
            Some(chat) if chat.read(cx).tool().read(cx).is_to_go_elsewhere() => {
                self.chat_for_this_folder(window, cx)
            }
            chat => chat,
        };
        let Some(chat) = chat else {
            return true;
        };
        let view = chat.read(cx).tool().clone();
        let done = view.update(cx, |view, cx| {
            if id == FIND {
                view.find_issues(cx)
            } else {
                view.fix_all_findings(cx)
            }
        });
        // This chat found nothing to fix: the folder's open findings of other chats go as a
        // diff's Fix gives them, rather than a toast saying none while Changes counts them.
        let others = (!done && id != FIND)
            .then(|| view.update(cx, |view, cx| view.folder_open_findings(cx)))
            .flatten();
        if let Some((folder, ids)) = others {
            self.fix_findings(&folder, &ids, None, window, cx);
            return true;
        }
        if !done {
            let locale = glint_ui::locale(cx);
            let notification = if id == FIND {
                let why = match view.read(cx).runs_elsewhere() {
                    true => glint_l10n::tr!(locale, "It works on another machine."),
                    false => glint_l10n::tr!(
                        locale,
                        "Its folder is not in a Git repository, or its worktree is gone."
                    ),
                };
                Notification::warning(glint_l10n::tr!(locale, "This chat cannot find issues"))
                    .message(why)
            } else {
                Notification::info(glint_l10n::tr!(locale, "No issues to fix"))
            };
            self.notify(notification, cx);
        }
        true
    }

    /// The open findings of the project's repository, in Changes' order, and its folder; `None`
    /// when it has none (or the project is no repository).
    fn project_open_findings(&self, cx: &App) -> Option<(PathBuf, Vec<u64>)> {
        let root = self.root(cx)?;
        let repository = glint_project::git::Repository::discover_with(
            &root,
            glint_project::git::GitOptions::default(),
        )
        .ok()
        .flatten()?;
        let folder = repository.work_dir().to_path_buf();
        let store = glint_git_ui::diff::findings::existing_findings(&folder, cx)?;
        let ids: Vec<u64> = store
            .read(cx)
            .open()
            .iter()
            .map(|finding| finding.id)
            .collect();
        (!ids.is_empty()).then_some((folder, ids))
    }

    /// Fix of a finding's card in a diff: the open findings among `ids` go, as one message, to the
    /// chat that found them while it is open here, else to the chat that reviews `folder`
    /// ([`Self::findings_chat`]), which comes to the front. When no chat can take them, a toast
    /// says so and they stay open.
    pub(crate) fn fix_findings(
        &mut self,
        folder: &Path,
        ids: &[u64],
        worktree: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        let Some(store) = glint_git_ui::diff::findings::existing_findings(folder, cx) else {
            return;
        };
        if store.read(cx).open_among(ids).is_empty() {
            return;
        }
        let finder = ids
            .iter()
            .find_map(|id| store.read(cx).get(*id))
            .map(|(review, _)| review.chat.clone());
        let found_by = finder.and_then(|name| {
            self.items_of::<AgentItem>(cx).into_iter().find(|chat| {
                glint_agent_ui::agent::AgentView::findings_name(chat.read(cx).tool(), cx) == name
            })
        });
        let chat = match found_by {
            Some(chat) => Some(chat),
            None => self.findings_chat(folder, worktree.as_deref(), window, cx),
        };
        let given = chat.is_some_and(|chat| {
            self.focus_item(chat.entity_id(), window, cx);
            let view = chat.read(cx).tool().clone();
            glint_agent_ui::agent::give::findings(&store, ids, &view, cx)
        });
        if !given {
            let locale = glint_ui::locale(cx);
            self.notify(
                Notification::warning(glint_l10n::tr!(locale, "No chat can take the issues"))
                    .message(glint_l10n::tr!(
                        locale,
                        "They are kept. Open the chat and fix them again."
                    )),
                cx,
            );
        }
    }

    /// The chat that reviews `folder`: the chat of the worktree a Review tab is bound to
    /// (`worktree`), else the chat working in the worktree at `folder`, else a chat working in
    /// `folder`'s repository (the one in sight first), else a new chat beside the one in sight. A
    /// chat that works elsewhere is never it: it would review its own folder. `None`: a Review
    /// tab's worktree chat is closed, or a new chat does not work in `folder` either.
    fn findings_chat(
        &mut self,
        folder: &Path,
        worktree: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<glint_tabs::items::tools::AgentItem>> {
        use glint_tabs::items::tools::AgentItem;
        if let Some(path) = worktree {
            // A Review tab's chat is that worktree's only.
            return self.worktree_chat(path, cx);
        }
        if let Some(chat) = self.worktree_chat(folder, cx) {
            return Some(chat);
        }
        let folder = glint_git_ui::diff::comments::tidy(folder);
        let reviews = |chat: &Entity<AgentItem>, cx: &mut App| {
            let view = chat.read(cx).tool().clone();
            view.update(cx, |view, _| view.findings_folder())
                .is_some_and(|at| glint_git_ui::diff::comments::tidy(&at) == folder)
        };
        let agents = self.items_of::<AgentItem>(cx);
        let mut reviewing = Vec::new();
        for chat in &agents {
            if reviews(chat, cx) {
                reviewing.push(chat.clone());
            }
        }
        if let Some(chat) = reviewing
            .iter()
            .find(|chat| self.is_shown(chat.entity_id(), cx))
            .or(reviewing.first())
        {
            return Some(chat.clone());
        }
        // None works there: a new chat, beside the one in sight. It starts in the
        // project's folder when it is asked (not in a worktree of its own).
        let before: Vec<gpui_kit::EntityId> = agents.iter().map(|chat| chat.entity_id()).collect();
        let from = agents
            .iter()
            .find(|chat| self.is_shown(chat.entity_id(), cx))
            .or(agents.first())
            .map(|chat| chat.entity_id());
        if from.is_some() {
            self.open_agent_chat_beside(from, None, None, None, window, cx);
        } else {
            self.focus_tool(ToolId::Agent, window, cx);
        }
        let new = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|chat| !before.contains(&chat.entity_id()))?;
        let view = new.read(cx).tool().clone();
        if view.read(cx).is_to_go_elsewhere() {
            view.update(cx, |view, cx| {
                view.start_in(glint_agent_ui::agent::Place::Local, cx)
            });
        }
        reviews(&new, cx).then_some(new)
    }

    /// Show in Changes of a chat's Issues card: the Review tab of the chat's worktree, else the
    /// project's Changes, in front at the first open finding.
    pub(crate) fn show_findings(
        &mut self,
        worktree: Option<glint_agent_ui::agent::WorktreeInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::ChangesItem;
        let item = match worktree {
            Some(worktree) => {
                let path = worktree.path.clone();
                self.review_worktree(worktree, window, cx);
                self.items_of::<ChangesItem>(cx).into_iter().find(|item| {
                    item.read(cx)
                        .worktree()
                        .is_some_and(|bound| bound.path == path)
                })
            }
            None => {
                let project = |this: &Self, cx: &App| {
                    this.items_of::<ChangesItem>(cx)
                        .into_iter()
                        .find(|item| item.read(cx).worktree().is_none())
                };
                match project(self, cx) {
                    Some(item) => self.focus_item(item.entity_id(), window, cx),
                    None => {
                        // Made where it sits; a worktree's Review tab is not it.
                        self.focus_tool(ToolId::Changes, window, cx);
                        if project(self, cx).is_none() {
                            self.new_tool(ToolId::Changes, None, window, cx);
                        }
                    }
                }
                project(self, cx)
            }
        };
        if let Some(item) = item {
            let tool = item.read(cx).tool().clone();
            tool.update(cx, |tool, cx| tool.show_first_finding(cx));
        }
    }

    /// The agent of the chat that `folder`'s comments would go to from here, if there is
    /// one yet: the worktree's chat, else the chat in sight, else the first. A worktree
    /// whose Review tab is here sends to its own chat only (as
    /// [`Self::send_review_comments`] does): with that chat closed, there is none.
    pub(crate) fn review_target(&self, folder: &Path, cx: &App) -> Option<glint_agent::Agent> {
        let chat = match self.worktree_chat(folder, cx) {
            Some(chat) => chat,
            None if self.reviews_worktree(folder, cx) => return None,
            None => {
                let agents = self.items_of::<glint_tabs::items::tools::AgentItem>(cx);
                agents
                    .iter()
                    .find(|agent| self.is_shown(agent.entity_id(), cx))
                    .or_else(|| agents.first())
                    // A new chat gets them, then.
                    .filter(|agent| !agent.read(cx).tool().read(cx).runs_elsewhere())
                    .cloned()?
            }
        };
        Some(chat.read(cx).tool().read(cx).agent())
    }

    /// Whether a Changes tab here is the Review of the worktree at `path`.
    fn reviews_worktree(&self, path: &Path, cx: &App) -> bool {
        let path = glint_git_ui::diff::comments::tidy(path);
        self.items_of::<glint_tabs::items::tools::ChangesItem>(cx)
            .iter()
            .any(|item| {
                item.read(cx)
                    .worktree()
                    .is_some_and(|bound| glint_git_ui::diff::comments::tidy(&bound.path) == path)
            })
    }

    /// "Agent: Claude", "Agent: Codex", "Agent: Cursor" (⇧⌘P): a chat with
    /// `agent`. The chat in sight takes it while it is blank; one with a
    /// conversation keeps its own, and the new chat opens beside it.
    pub fn open_agent_chat_with(
        &mut self,
        agent: glint_agent::Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        self.open_agent_chat(window, cx);
        let agents = self.items_of::<AgentItem>(cx);
        let Some(shown) = agents
            .iter()
            .find(|item| self.is_shown(item.entity_id(), cx))
            .or_else(|| agents.first())
            .cloned()
        else {
            return;
        };
        let view = shown.read(cx).tool().clone();
        if view.read(cx).takes_a_chat() {
            view.update(cx, |view, cx| {
                view.set_agent(agent, window, cx);
                view.focus_prompt(window, cx);
            });
        } else {
            self.open_agent_chat_beside(
                Some(shown.entity_id()),
                None,
                Some(agent),
                None,
                window,
                cx,
            );
        }
    }

    /// Runs `command` in the terminal: the one in front of the bottom panel
    /// (opened, or made, as ⌃` does), as if typed there and entered.
    pub fn run_in_terminal(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        use glint_tabs::items::terminal::TerminalTool;
        self.focus_tool(ToolId::Terminal, window, cx);
        let terminals = self.items_of::<TerminalTool>(cx);
        let terminal = terminals
            .iter()
            .find(|terminal| self.is_shown(terminal.entity_id(), cx))
            .or_else(|| terminals.first());
        let Some(view) = terminal.and_then(|terminal| terminal.read(cx).view().cloned()) else {
            return;
        };
        view.update(cx, |view, cx| view.run_command(command, cx));
    }

    /// Whether `item` is the tab in front of its island, with the island open. A maximized island
    /// can still be over it: [`Self::is_in_sight`].
    pub fn is_shown(&self, item: gpui_kit::EntityId, cx: &App) -> bool {
        self.island_showing(item, cx).is_some()
    }

    /// Whether `item` is on the screen: shown, with no other island maximized over its own.
    pub fn is_in_sight(&self, item: gpui_kit::EntityId, cx: &App) -> bool {
        self.island_showing(item, cx)
            .is_some_and(|island| !self.is_covered(island))
    }

    /// No island stays maximized over the one that shows `item`.
    pub(super) fn uncover_item(&mut self, item: gpui_kit::EntityId, cx: &mut Context<Self>) {
        if let Some(island) = self.island_showing(item, cx) {
            self.uncover(island, cx);
        }
    }

    /// The open island whose tab in front is `item`.
    fn island_showing(&self, item: gpui_kit::EntityId, cx: &App) -> Option<super::IslandRef> {
        self.all_panes().into_iter().find_map(|(island, pane)| {
            let open = match island {
                super::IslandRef::Dock(dock) => self.docks[dock.index()].open,
                super::IslandRef::Editor(_) => true,
            };
            let in_front = pane
                .read(cx)
                .active_item()
                .is_some_and(|active| active.item_id() == item);
            (open && in_front).then_some(island)
        })
    }

    /// A Several Agents chat sent its first message: a chat for each other run opens right after
    /// it, in its order, and starts with the same message. The chat that sent stays in front.
    pub fn start_agent_runs(
        &mut self,
        from: Option<gpui_kit::EntityId>,
        request: &glint_agent_ui::agent::RunsRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        let place = from.and_then(|id| {
            self.all_panes().into_iter().find_map(|(_, pane)| {
                let index = pane.read(cx).index_of(id)?;
                Some((pane, index + 1))
            })
        });
        let (pane, mut index) = match place {
            Some((pane, index)) => (pane, Some(index)),
            None => {
                let dock = cx
                    .global::<glint_base::tools::ToolRegistry>()
                    .get(ToolId::Agent)
                    .map_or(ToolId::Agent.default_dock(), |tool| tool.dock);
                self.docks[dock.index()].open = true;
                self.populate_dock(dock, window, cx);
                (self.docks[dock.index()].pane.clone(), None)
            }
        };
        for run in 1..request.picks.len() {
            let ctx = self.tool_context(cx);
            let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
            let boxed = Box::new(item.clone()) as Box<dyn ItemHandle>;
            let id = item.entity_id();
            pane.update(cx, |pane, cx| {
                pane.add_item(boxed, false, index, false, window, cx);
            });
            // The next run goes right after this one, wherever the pane put it.
            index = pane.read(cx).index_of(id).map(|index| index + 1);
            let view = item.read(cx).tool().clone();
            view.update(cx, |view, cx| view.start_run(request, run, cx));
        }
        self.schedule_save(cx);
    }

    /// The Compare tab of the group `group`: focused if open, else opened in the editor area.
    pub fn compare_agent_runs(&mut self, group: &str, window: &mut Window, cx: &mut Context<Self>) {
        use glint_tabs::items::compare::CompareItem;
        if let Some(open) = self
            .items_of::<CompareItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).group(cx) == group)
        {
            self.focus_item(open.entity_id(), window, cx);
            return;
        }
        let group = group.to_owned();
        let item = cx.new(|cx| CompareItem::new(group, cx));
        // In the editor area, after its active tab: a table of every run needs the width a
        // panel beside the chats has not.
        let boxed = Box::new(item) as Box<dyn ItemHandle>;
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = Some(pane.active_index() + 1);
            pane.add_item(boxed, true, index, true, window, cx);
        });
        pane::focus(&pane, window, cx);
        cx.notify();
    }

    /// Opens a Changes tab bound to an agent chat's worktree: its base is where the chat started,
    /// its newer side the worktree with what is not committed yet. A tab that shows that worktree
    /// already is brought to the front.
    pub fn review_worktree(
        &mut self,
        worktree: glint_agent_ui::agent::WorktreeInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = worktree.path.clone();
        self.show_review(&path, window, cx, |ctx, window, cx| {
            glint_tabs::items::tools::ChangesItem::for_worktree(ctx, worktree, window, cx)
        });
    }

    /// The Changes tab bound to `path`, a worktree or a chat's work on another machine: the one that
    /// is open, or a new one that `make` makes.
    fn show_review(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
        make: impl FnOnce(
            &glint_base::tools::ToolContext,
            &mut Window,
            &mut Context<glint_tabs::items::tools::ChangesItem>,
        ) -> glint_tabs::items::tools::ChangesItem,
    ) {
        use glint_tabs::items::tools::ChangesItem;
        if let Some(open) = self.items_of::<ChangesItem>(cx).into_iter().find(|item| {
            item.read(cx)
                .worktree()
                .is_some_and(|bound| bound.path == path)
        }) {
            self.focus_item(open.entity_id(), window, cx);
            return;
        }
        let ctx = self.tool_context(cx);
        let chat = self
            .worktree_chat(path, cx)
            .map(|chat| chat.read(cx).tool().clone());
        let item = cx.new(|cx| make(&ctx, window, cx));
        // Its header shows the chat's Pull Request place.
        if let Some(chat) = chat {
            let tool = item.read(cx).tool().clone();
            tool.update(cx, |tool, cx| tool.follow_chat(&chat, cx));
        }
        let dock = cx
            .global::<glint_base::tools::ToolRegistry>()
            .get(ToolId::Changes)
            .map_or(ToolId::Changes.default_dock(), |tool| tool.dock);
        self.docks[dock.index()].open = true;
        self.populate_dock(dock, window, cx);
        let pane = self.docks[dock.index()].pane.clone();
        let boxed = Box::new(item) as Box<dyn ItemHandle>;
        pane.update(cx, |pane, cx| {
            pane.add_item(boxed, true, None, true, window, cx)
        });
        self.uncover(super::IslandRef::Dock(dock), cx);
        self.schedule_save(cx);
    }

    /// Opens a Changes tab with what a chat did on another machine; the one that shows that chat's
    /// already is brought to the front. It follows the chat: what it does there meanwhile shows.
    pub fn review_there(
        &mut self,
        work: glint_agent_ui::agent::WorkThere,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = work.key.clone();
        self.show_review(&key, window, cx, |ctx, window, cx| {
            glint_tabs::items::tools::ChangesItem::for_work_there(ctx, work, window, cx)
        });
    }

    /// The Changes tab of a worktree asked to merge it: its chat comes to the front with
    /// its merge card open (the merge is done from the chat, in one place).
    pub fn merge_worktree_from_changes(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(chat) = self.worktree_chat(path, cx) {
            self.focus_item(chat.entity_id(), window, cx);
            let view = chat.read(cx).tool().clone();
            view.update(cx, |view, cx| view.open_merge_card(window, cx));
        }
    }

    /// The Pull Request place in a worktree's Changes tab: its chat comes to the front and
    /// does what its own place does (the card, the push form, the pull request on GitHub).
    pub fn pull_request_from_changes(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(chat) = self.worktree_chat(path, cx) {
            self.focus_item(chat.entity_id(), window, cx);
            let view = chat.read(cx).tool().clone();
            view.update(cx, |view, cx| view.click_pull_place(window, cx));
        }
    }

    /// The chat that works in the worktree at `path`, or on another machine under that name
    /// (`AgentView::branch_key`).
    pub(crate) fn worktree_chat(
        &self,
        path: &Path,
        cx: &App,
    ) -> Option<Entity<glint_tabs::items::tools::AgentItem>> {
        self.items_of::<glint_tabs::items::tools::AgentItem>(cx)
            .into_iter()
            .find(|chat| {
                chat.read(cx)
                    .tool()
                    .read(cx)
                    .branch_key()
                    .is_some_and(|key| key == path)
            })
    }

    /// `chat` as a tab in front, focused ("Open in Project Window", ⇧⌘A in the Agents window): the
    /// tab that shows it already, else a new tab where chats live. The chat is the same one:
    /// nothing restarts, and every other window that shows it goes on showing it.
    pub fn show_chat(
        &mut self,
        chat: Entity<glint_agent_ui::agent::AgentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        if let Some(open) = self
            .items_of::<AgentItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).tool() == &chat)
        {
            self.focus_item(open.entity_id(), window, cx);
            return;
        }
        let dock = cx
            .global::<glint_base::tools::ToolRegistry>()
            .get(ToolId::Agent)
            .map_or(ToolId::Agent.default_dock(), |tool| tool.dock);
        self.docks[dock.index()].open = true;
        self.populate_dock(dock, window, cx);
        let pane = self.docks[dock.index()].pane.clone();
        let item = cx.new(|cx| AgentItem::with_chat(chat, window, cx));
        let boxed = Box::new(item.clone()) as Box<dyn ItemHandle>;
        pane.update(cx, |pane, cx| {
            pane.add_item(boxed, false, None, true, window, cx)
        });
        self.focus_item(item.entity_id(), window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Does what an item of another window asked that only a project window does (the
    /// Agents window's chats and tools: Git, a commit, the GitHub sign-in, the Agents
    /// picker), as if one of this window's tabs had asked it.
    pub fn take_event(
        &mut self,
        event: glint_base::item::ItemEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_item_event(None, event, window, cx);
    }

    /// An agent chat asked for a chat beside it ([`Request::OpenAgentChat`]).
    /// A new chat always gets a tab of its own. A past chat that a tab shows
    /// already is that tab; a blank chat it was picked in takes it. Otherwise
    /// it opens in a new tab right after the one it came from, running as that
    /// one does (agent, mode, model, effort) — or with `agent`, when the
    /// person picked the other agent there. The chat it came from goes on
    /// working in its tab.
    pub fn open_agent_chat_beside(
        &mut self,
        from: Option<gpui_kit::EntityId>,
        session: Option<glint_agent::history::SessionSummary>,
        agent: Option<glint_agent::Agent>,
        place: Option<glint_agent_ui::agent::Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = agent.map(glint_tools::agents::Pick::agent);
        self.open_agent_chat_beside_as(from, session, agent, place, window, cx);
    }

    /// [`Self::open_agent_chat_beside`], with a profile of the agent.
    pub fn open_agent_chat_beside_as(
        &mut self,
        from: Option<gpui_kit::EntityId>,
        session: Option<glint_agent::history::SessionSummary>,
        agent: Option<glint_tools::agents::Pick>,
        place: Option<glint_agent_ui::agent::Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        let agents = self.items_of::<AgentItem>(cx);
        if let Some(session) = &session
            && let Some(open) = agents.iter().find(|agent| {
                agent.read(cx).tool().read(cx).known_session() == Some(session.id.as_str())
            })
        {
            self.focus_item(open.entity_id(), window, cx);
            return;
        }
        let source =
            from.and_then(|id| agents.iter().find(|agent| agent.entity_id() == id).cloned());
        let target = match &source {
            Some(source) if session.is_some() && source.read(cx).tool().read(cx).takes_a_chat() => {
                source.clone()
            }
            _ => {
                let ctx = self.tool_context(cx);
                let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
                if let Some(source) = &source {
                    let preferences = source.read(cx).tool().read(cx).preferences();
                    item.read(cx)
                        .tool()
                        .clone()
                        .update(cx, |view, cx| view.set_preferences(&preferences, cx));
                }
                if let Some(agent) = agent {
                    item.read(cx)
                        .tool()
                        .clone()
                        .update(cx, |view, cx| view.set_pick(agent, window, cx));
                }
                // A Worktree chat's New Chat works in a worktree of its own.
                if let Some(place) = place {
                    item.read(cx)
                        .tool()
                        .clone()
                        .update(cx, |view, cx| view.start_in(place, cx));
                }
                // Next to the tab it came from; else where the chat lives.
                let place = source.as_ref().and_then(|source| {
                    self.all_panes().into_iter().find_map(|(_, pane)| {
                        let index = pane.read(cx).index_of(source.entity_id())?;
                        Some((pane, index + 1))
                    })
                });
                let (pane, index) = match place {
                    Some((pane, index)) => (pane, Some(index)),
                    None => {
                        let dock = cx
                            .global::<glint_base::tools::ToolRegistry>()
                            .get(ToolId::Agent)
                            .map_or(ToolId::Agent.default_dock(), |tool| tool.dock);
                        self.docks[dock.index()].open = true;
                        self.populate_dock(dock, window, cx);
                        (self.docks[dock.index()].pane.clone(), None)
                    }
                };
                let boxed = Box::new(item.clone()) as Box<dyn ItemHandle>;
                pane.update(cx, |pane, cx| {
                    pane.add_item(boxed, false, index, true, window, cx);
                });
                self.schedule_save(cx);
                item
            }
        };
        let view = target.read(cx).tool().clone();
        view.update(cx, |view, cx| {
            if let Some(session) = &session {
                view.open_session(session, cx);
            }
        });
        self.focus_item(target.entity_id(), window, cx);
        view.update(cx, |view, cx| view.focus_prompt(window, cx));
    }

    /// A chat forked itself ([`Request::OpenForkedChat`]): the fork opens in a new tab right after
    /// the chat's, in front. The chat goes on as it was.
    pub fn open_fork_beside(
        &mut self,
        from: Option<gpui_kit::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        let Some(source) = from.and_then(|id| {
            self.items_of::<AgentItem>(cx)
                .into_iter()
                .find(|agent| agent.entity_id() == id)
        }) else {
            return;
        };
        let Some(fork) = source
            .read(cx)
            .tool()
            .clone()
            .update(cx, |chat, _| chat.take_fork())
        else {
            return;
        };
        let place = self.all_panes().into_iter().find_map(|(_, pane)| {
            let index = pane.read(cx).index_of(source.entity_id())?;
            Some((pane, index + 1))
        });
        let Some((pane, index)) = place else {
            return;
        };
        // The fork is of the chat's folder, the window's own or a guest's.
        let folder = source
            .read(cx)
            .tool()
            .read(cx)
            .root()
            .map(Path::to_path_buf);
        let ctx = self.tool_context_for(folder.as_deref(), cx);
        let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
        item.read(cx)
            .tool()
            .clone()
            .update(cx, |view, cx| view.adopt_fork(fork, window, cx));
        let boxed = Box::new(item.clone()) as Box<dyn ItemHandle>;
        pane.update(cx, |pane, cx| {
            pane.add_item(boxed, false, Some(index), true, window, cx);
        });
        self.focus_item(item.entity_id(), window, cx);
        let view = item.read(cx).tool().clone();
        view.update(cx, |view, cx| view.focus_prompt(window, cx));
        self.schedule_save(cx);
        cx.notify();
    }

    /// A chat went on in another agent ([`Request::OpenContinuedChat`]): the new chat opens in a
    /// tab right after the chat's, in front, its field focused, and the chat learns where it went
    /// on. Until then the chat is as it was: should the new chat not open, nothing of it is lost.
    pub fn open_continuation_beside(
        &mut self,
        from: Option<gpui_kit::EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::tools::AgentItem;
        let Some(source) = from.and_then(|id| {
            self.items_of::<AgentItem>(cx)
                .into_iter()
                .find(|agent| agent.entity_id() == id)
        }) else {
            return;
        };
        let old = source.read(cx).tool().clone();
        let Some(continuation) = old.update(cx, |chat, _| chat.take_continuation()) else {
            return;
        };
        let place = self.all_panes().into_iter().find_map(|(_, pane)| {
            let index = pane.read(cx).index_of(source.entity_id())?;
            Some((pane, index + 1))
        });
        let Some((pane, index)) = place else {
            return;
        };
        // A main chat works in its project, whichever window it goes on in.
        let main = old.read(cx).main_chat().map(|main| main.project.clone());
        let ctx = match &main {
            Some(project) => self.tool_context_for(Some(project), cx),
            None => self.tool_context(cx),
        };
        let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
        let view = item.read(cx).tool().clone();
        let agent = continuation.agent();
        view.update(cx, |view, cx| {
            view.adopt_continuation(continuation, window, cx)
        });
        let new_chat = view.entity_id();
        old.update(cx, |chat, cx| chat.continued_as(agent, new_chat, cx));
        // The project's main chat is the new one now.
        if let Some(main) = view.read(cx).main_chat().cloned() {
            glint_tabs::main_chat::keep(&main.project, &view, cx);
        }
        let boxed = Box::new(item.clone()) as Box<dyn ItemHandle>;
        pane.update(cx, |pane, cx| {
            pane.add_item(boxed, false, Some(index), true, window, cx);
        });
        self.focus_item(item.entity_id(), window, cx);
        view.update(cx, |view, cx| view.focus_prompt(window, cx));
        self.schedule_save(cx);
        cx.notify();
    }

    /// A fork's "Forked from" link ([`Request::ShowAgentChat`]): the chat it came from in front,
    /// its tab here or a tab of it here when another window shows it; a chat that ended opens again
    /// from its session, beside the fork, as Past Chats opens it.
    pub fn show_agent_chat(
        &mut self,
        from: Option<gpui_kit::EntityId>,
        chat: Option<gpui_kit::EntityId>,
        session: Option<glint_agent::history::SessionSummary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = glint_agent_ui::agent::chats_list::chats(cx)
            .read(cx)
            .live()
            .into_iter()
            .find(|live| Some(live.entity_id()) == chat);
        match (live, session) {
            (Some(chat), _) => self.show_chat(chat, window, cx),
            (None, Some(session)) => {
                self.open_agent_chat_beside(from, Some(session), None, None, window, cx)
            }
            (None, None) => {}
        }
    }

    // ----- editors and documents -----

    /// A new editor tab for `path`, sharing the document with other tabs of it.
    pub(super) fn repository_for(
        &self,
        path: &Path,
        cx: &App,
    ) -> Option<Arc<glint_project::git::Repository>> {
        // The repository of the folder the file is in: the window's own, or a guest's.
        self.host_of_path(path, cx)
            .read(cx)
            .project()
            .or(self.project.as_ref())
            .and_then(|p| p.read(cx).project().repository().cloned())
            .filter(|repo| path.starts_with(repo.work_dir()))
    }

    /// The repository a diff of `path` reads: an agent worktree's own when the file is in
    /// one (its index, not the main checkout's), else the repository of its folder.
    fn diff_repository(
        &self,
        path: &Path,
        cx: &App,
    ) -> Option<Arc<glint_project::git::Repository>> {
        if let Some((folder, _)) = self.worktree_of(path, cx) {
            let options = self
                .repository_for(path, cx)
                .map(|repo| repo.options().clone())
                .unwrap_or_default();
            return glint_project::git::Repository::discover_with(&folder, options)
                .ok()
                .flatten()
                .map(Arc::new);
        }
        self.repository_for(path, cx)
    }

    pub(super) fn new_editor(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorItem> {
        let (document, git, shown_before) = self.take_document(path, window, cx);
        let root = self.root(cx);
        let options = glint_tabs::items::editor::options_in(&document, root.as_deref(), cx);
        let worktree = self.worktree_of(path, cx);
        let item = cx.new(|cx| EditorItem::new(document, git, root, options, window, cx));
        if let Some((folder, branch)) = worktree {
            item.update(cx, |item, _| item.set_worktree(folder, branch.into()));
            self.follow_worktree_files(cx);
        }
        // A document read already (another tab, the preview) gives the new view its links; a new
        // one finds them when it is read.
        if shown_before {
            self.links_new_view(&item, cx);
        }
        item
    }

    /// The document of `path`, heard by this window, its change bars, and whether it was open
    /// already.
    pub(super) fn take_document(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Entity<Document>,
        Option<Entity<glint_tabs::items::editor::GitGutter>>,
        bool,
    ) {
        // A guest folder's file is its host's document, as its own window's is: opened there, then
        // taken here. Held until this window has it.
        let _guest_document = self.open_in_guest_host(path, cx);
        self.join_holder(path, window, cx);
        let repo = self.repository_for(path, cx);
        let gutter = glint_project_host::documents::gutter_enabled(cx);
        let (document, git, opened) = self.folder.documents.open(path, repo, gutter, cx);
        self.subscribe_document(&document, window, cx);
        (document, git, !opened)
    }

    /// A second view of `original`'s document (split), with the same selections.
    pub(super) fn clone_editor(
        &mut self,
        original: &Entity<EditorItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorItem> {
        let (document, gutter, selections, options) = {
            let item = original.read(cx);
            let editor = item.editor().read(cx);
            (
                editor.document().clone(),
                item.gutter().cloned(),
                editor.selections().clone(),
                editor.options().clone(),
            )
        };
        let root = self.root(cx);
        let item = cx.new(|cx| EditorItem::new(document, gutter, root, options, window, cx));
        item.update(cx, |item, cx| {
            item.editor()
                .update(cx, |e, cx| e.set_selections(selections, cx))
        });
        self.links_new_view(&item, cx);
        item
    }

    /// Hears `document`, once: also one another window opened first (a host's document is shared).
    pub(super) fn subscribe_document(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .folder
            .document_subscriptions
            .contains_key(&document.entity_id())
        {
            return;
        }
        let subscription = cx.subscribe_in(
            document,
            window,
            |this, document, event: &DocumentEvent, window, cx| {
                this.on_document_event(document, event, window, cx)
            },
        );
        self.folder
            .document_subscriptions
            .insert(document.entity_id(), subscription);
        // The folder's host serves it too: its language server and linters, in any window.
        // One that another folder's host serves already, as a file of that folder (a
        // worktree's), stays with it.
        let path = document.read(cx).path().map(Path::to_path_buf);
        let served = glint_project_host::project_host::ProjectHost::serving(document, cx)
            .is_some_and(|host| {
                host != self.folder.host
                    && host.read(cx).root().is_some_and(|root| {
                        path.as_ref().is_some_and(|path| path.starts_with(root))
                    })
            });
        if !served {
            // A guest folder's file is that folder's host's to serve, with its servers.
            let own = self.root(cx);
            let host = path
                .as_deref()
                .and_then(|path| self.folder_of_path(path, cx))
                .filter(|folder| Some(folder) != own.as_ref())
                .and_then(|folder| self.guest_host(&folder))
                .unwrap_or_else(|| self.folder.host.clone());
            host.update(cx, |host, cx| host.track(document, cx));
        }
    }

    fn on_document_event(
        &mut self,
        document: &Entity<Document>,
        event: &DocumentEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = document.read(cx).title();
        // What a window asks about the file is asked in the window in front that shows it,
        // and never here once the last tab of it closed here while another window has one.
        if matches!(
            event,
            DocumentEvent::ConflictChanged(true) | DocumentEvent::SaveFailed(_)
        ) && (self
            .other_in_front(cx)
            .is_some_and(|other| other.read(cx).shows_document(document, cx))
            || (!self.shows_document(document, cx)
                && !crate::workspace::pane::tabs_showing(document, cx).is_empty()))
        {
            return;
        }
        match event {
            DocumentEvent::PathChanged => {
                // Save As, a rename: the document now answers for its new path (and
                // no longer for the old one, which opens as itself again).
                let repo = document
                    .read(cx)
                    .path()
                    .and_then(|p| self.repository_for(p, cx));
                let gutter = glint_project_host::documents::gutter_enabled(cx);
                if let Some(created) = self.folder.documents.repath(document, repo, gutter, cx) {
                    for editor in self.items_of::<EditorItem>(cx) {
                        if editor.read(cx).document(cx) == *document {
                            let created = created.clone();
                            editor.update(cx, |e, _| e.set_gutter(created));
                        }
                    }
                }
                self.schedule_save(cx);
                cx.notify();
            }
            DocumentEvent::Edited { .. } | DocumentEvent::DirtyChanged(_) => {
                self.schedule_buffers(cx)
            }
            DocumentEvent::ConflictChanged(true) => {
                let path = document
                    .read(cx)
                    .path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                self.notify(
                    Notification::warning(format!("{title} changed on disk"))
                        .message("The editor has unsaved changes. Reload discards them.")
                        .action_with("Reload", REVERT_COMMAND, path.clone())
                        .secondary_with("Keep Mine", KEEP_COMMAND, path),
                    cx,
                );
            }
            DocumentEvent::SaveFailed(message) => self.notify(
                Notification::error(format!("Cannot save {title}")).message(message.clone()),
                cx,
            ),
            // A refused file (too large, binary) explains itself in its tab.
            DocumentEvent::LoadFailed(_) if document.read(cx).load_refusal().is_some() => {}
            DocumentEvent::LoadFailed(message) => self.notify(
                Notification::error(format!("Cannot open {title}")).message(message.clone()),
                cx,
            ),
            DocumentEvent::Saved => {
                if let Some(path) = document.read(cx).path().map(Path::to_path_buf) {
                    self.refresh_diffs(Some(&path), cx);
                    if glint_extensions_ui::snippets::is_snippet_file(&path, cx) {
                        glint_extensions_ui::snippets::reload(cx);
                    }
                }
            }
            _ => {}
        }
    }

    /// Whether a tab of this window shows `document`: a file's or a working-tree diff's.
    fn shows_document(&self, document: &Entity<Document>, cx: &App) -> bool {
        self.file_tab_of(document, cx).is_some()
            || self
                .items_of::<DiffItem>(cx)
                .iter()
                .any(|diff| diff.read(cx).document() == Some(document))
    }

    /// Drops bookkeeping of documents whose last tab closed.
    pub(super) fn prune_documents(&mut self, cx: &mut Context<Self>) {
        let alive: Vec<gpui_kit::EntityId> = self
            .folder
            .documents
            .all()
            .into_iter()
            .map(|(_, d)| d.entity_id())
            .collect();
        self.folder
            .document_subscriptions
            .retain(|id, _| alive.contains(id));
        self.follow_worktree_files(cx);
    }

    /// The open document of `path`.
    pub fn document(&self, path: &Path) -> Option<Entity<Document>> {
        self.folder.documents.get(path).map(|(d, _)| d)
    }

    /// Watcher batch: linters and links follow (the folder's host makes the open documents
    /// check the disk: a clean one reloads, a dirty one gets a conflict).
    pub(super) fn on_files_changed(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        // The open documents follow the disk, and the linters their configurations, in the folder's
        // host. A file that appears or goes may make an import a link, or not.
        let created_or_removed = events.iter().any(|event| match event {
            ProjectEvent::Created { .. }
            | ProjectEvent::Removed { .. }
            | ProjectEvent::Renamed { .. }
            | ProjectEvent::Rescan { .. } => true,
            // What the resolver reads: aliases and packages.
            ProjectEvent::Modified { path } => path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name == "package.json"
                        || name == "jsconfig.json"
                        || (name.starts_with("tsconfig") && name.ends_with(".json"))
                }),
            _ => false,
        });
        if created_or_removed {
            self.links_files_changed(cx);
        }
        // A task's file, of the window's own folder.
        self.work_files_changed(events, cx);
    }

    /// Window activation: every open document checks its file.
    pub(super) fn check_documents_on_disk(&mut self, cx: &mut Context<Self>) {
        for (_, document) in self.folder.documents.all() {
            document.update(cx, |doc, cx| doc.check_disk(cx));
        }
    }

    /// Git state changed (watcher, commit, checkout): gutters re-read `HEAD`, diff
    /// tabs re-read both sides.
    pub(super) fn refresh_git_views(&mut self, cx: &mut Context<Self>) {
        for gutter in self.folder.documents.gutters() {
            gutter.update(cx, |g, cx| g.refresh_base(cx));
        }
        // A chat's start note, changes bar and merge card follow the project's git.
        for chat in self.items_of::<glint_tabs::items::tools::AgentItem>(cx) {
            let view = chat.read(cx).tool().clone();
            view.update(cx, |view, cx| view.git_changed(cx));
        }
        for changes in self.items_of::<glint_tabs::items::tools::ChangesItem>(cx) {
            changes.update(cx, |c, cx| c.refresh(cx));
        }
        self.refresh_diffs(None, cx);
    }

    fn revert_document(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let document = match path {
            Some(path) => self.document(path),
            None => self.document_in_front(cx),
        };
        if let Some(document) = document {
            document.update(cx, |doc, cx| doc.reload(cx));
        }
    }

    fn keep_document(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let document = match path {
            Some(path) => self.document(path),
            None => self.document_in_front(cx),
        };
        if let Some(document) = document {
            document.update(cx, |doc, cx| doc.keep_local(cx));
        }
    }

    /// Runs a notification button: the conflict buttons act on their file, other
    /// buttons run their command.
    pub fn run_notification_action(
        &mut self,
        command: &str,
        argument: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = argument.map(PathBuf::from);
        match command {
            REVERT_COMMAND => self.revert_document(path.as_deref(), cx),
            KEEP_COMMAND => self.keep_document(path.as_deref(), cx),
            // A crash notice's buttons act on its report.
            crate::crash_notice::OPEN_REPORT_COMMAND if path.is_some() => {
                if let Some(path) = path.as_deref() {
                    self.open_path(path, OpenMode::Permanent, None, window, cx);
                }
            }
            crate::crash_notice::REPORT_ON_GITHUB_COMMAND if path.is_some() => {
                if let Some(path) = path.as_deref() {
                    self.report_crash_on_github(path, cx);
                }
            }
            super::extension_code::ANSWER_COMMAND => self.answer_extension(argument, cx),
            super::clone::CANCEL_CLONE_COMMAND => self.cancel_clone(argument, cx),
            // A removed worktree's Undo, and the list of those that stayed.
            glint_work::host::UNDO_COMMAND => self.undo_worktree_removal(argument, cx),
            glint_work::host::SHOW_KEPT_COMMAND => self.show_kept_worktrees(argument, window, cx),
            // A connector's notification: its server in MCP Servers, or its token.
            "glint.mcp.showServers" if argument.is_some() => {
                self.show_mcp_server(argument.unwrap_or_default(), window, cx)
            }
            "glint.mcp.useToken" if argument.is_some() => {
                self.run_mcp_server_command(command, argument.unwrap_or_default(), window, cx)
            }
            // A notice's Trust Folder trusts the folder it was about.
            super::trust::TRUST_COMMAND => self.trust_folder(path.as_deref(), cx),
            // A commit message's Sign In: the agent's own sign-in, in the terminal.
            glint_git_ui::git::write_message::SIGN_IN_COMMAND => {
                let command =
                    glint_git_ui::git::write_message::sign_in_command(argument.unwrap_or_default());
                self.run_in_terminal(command, window, cx);
            }
            // A tool's Install button acts on its tool.
            _ if argument.is_some() && self.run_tool_button(command, argument, window, cx) => {}
            // An extension's Try Again acts on its extension.
            _ if argument.is_some()
                && self.run_extension_command(command, argument, None, window, cx) => {}
            _ => self.run_command(command, window, cx),
        }
    }

    /// ⌘N: an untitled editor tab.
    pub fn new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let item = glint_tabs::items::editor::untitled(root, window, cx);
        // Tracked from the start, so Save As gives it an entry (and a gutter).
        let document = item.read(cx).document(cx);
        self.folder.documents.adopt(&document, cx);
        self.subscribe_document(&document, window, cx);
        let item: Box<dyn ItemHandle> = Box::new(item);
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = Some(pane.active_index() + 1);
            pane.add_item(item, false, index, true, window, cx);
        });
        pane::focus(&pane, window, cx);
        cx.notify();
    }

    /// ⇧⌘S on the active editor.
    pub fn save_active_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor(cx) {
            editor.update(cx, |e, cx| e.save_as_prompt(window, cx));
        } else if let Some(view) = self.active_file_view(cx) {
            view.update(cx, |view, cx| view.save_as(cx));
        }
    }

    // ----- Structure and Search -----

    /// Feeds every Structure tool from the active editor (outline + caret).
    pub(super) fn sync_structure(&mut self, cx: &mut Context<Self>) {
        let tools = self.items_of::<StructureItem>(cx);
        if tools.is_empty() {
            return;
        }
        let (id, symbols, caret) = match self.active_editor(cx) {
            Some(editor) => {
                let item = editor.read(cx);
                (
                    Some(editor.entity_id()),
                    item.symbols().clone(),
                    Some(item.caret_range(cx)),
                )
            }
            None => (None, self.empty_outline.clone(), None),
        };
        for tool in tools {
            tool.update(cx, |t, cx| t.show(id, &symbols, caret.clone(), cx));
        }
    }

    fn schedule_buffers(&mut self, cx: &mut Context<Self>) {
        self.closing.buffers_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BUFFERS_DEBOUNCE).await;
            this.update(cx, |this, cx| this.push_buffers(cx)).ok();
        }));
    }

    /// Hands the unsaved buffers to every Search tool (searched instead of the files).
    pub(super) fn push_buffers(&mut self, cx: &mut Context<Self>) {
        self.closing.buffers_task = None;
        let tools = self.items_of::<SearchItem>(cx);
        if tools.is_empty() {
            return;
        }
        let buffers: HashMap<PathBuf, Arc<str>> = self
            .folder
            .documents
            .all()
            .into_iter()
            .filter(|(_, d)| d.read(cx).is_dirty() && d.read(cx).len() <= BUFFERS_SIZE_LIMIT)
            .map(|(path, d)| (path, Arc::from(d.read(cx).text().to_string())))
            .collect();
        for tool in tools {
            tool.update(cx, |t, cx| t.set_buffers(buffers.clone(), cx));
        }
    }

    /// Hands new tools what the workspace feeds them (outline, buffers, the
    /// file in front).
    pub(super) fn feed_tools(&mut self, cx: &mut Context<Self>) {
        self.sync_structure(cx);
        self.push_buffers(cx);
        self.feed_work(cx);
        // A Files tree opened just now has not seen the file yet.
        self.folder.revealed = None;
        self.auto_reveal(cx);
    }

    /// `explorer.autoReveal` (VS Code's, on by default): the Files tree follows
    /// the file in front — wherever it was opened from — by opening its
    /// folders, selecting its row and scrolling to it. The tree does not take
    /// the focus and is not opened for this; a file outside the project is
    /// not in it. It follows only when the file changes, so a tree the person
    /// has scrolled or folded stays as they left it.
    pub(super) fn auto_reveal(&mut self, cx: &mut Context<Self>) {
        if !config::settings(cx).explorer.auto_reveal {
            return;
        }
        let path = self.active_item(cx).and_then(|item| item.project_path(cx));
        if path == self.folder.revealed {
            return;
        }
        let Some(path) = path else {
            self.folder.revealed = None;
            return;
        };
        let mut shown = false;
        for files in self.files_items(cx) {
            shown |= files.update(cx, |files, cx| files.reveal(&path, cx));
        }
        // Not shown (no tree yet, or not loaded): the next change tries again.
        self.folder.revealed = shown.then_some(path);
    }

    // ----- requests from tools -----

    pub(super) fn on_request(
        &mut self,
        item: Option<gpui_kit::EntityId>,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            Request::Work(event) => self.on_work_event(*event, window, cx),
            Request::ShowTask { number } => self.show_main_chats_task(number, window, cx),
            Request::Chats(request) => self.chats_request(item, *request, window, cx),
            Request::OpenMarkdownLink { path, anchor } => {
                self.open_markdown_link(item, &path, anchor, window, cx)
            }
            Request::ShowSource { line } => {
                let preview = item.and_then(|id| {
                    self.markdown_previews(cx)
                        .into_iter()
                        .find(|p| p.entity_id() == id)
                });
                if let Some(preview) = preview {
                    self.markdown_source(&preview, line, window, cx);
                }
            }
            Request::OpenAsText { path } => self.open_as_text(item, &path, window, cx),
            Request::AddToChat { path } => {
                let root = self.root(cx);
                let shown = root
                    .as_deref()
                    .and_then(|root| path.strip_prefix(root).ok())
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                self.add_reference_to_chat(Some(format!("@{shown} ")), false, window, cx);
            }
            Request::OpenAgentChat {
                agent,
                profile,
                place,
            } => {
                // The profile goes with the agent.
                let pick = agent.map(|agent| glint_tools::agents::Pick {
                    agent,
                    profile: profile
                        .as_deref()
                        .and_then(|id| glint_tools::agents::profile(id, cx))
                        .filter(|profile| profile.agent == agent),
                });
                self.open_agent_chat_beside_as(item, None, pick, place, window, cx)
            }
            // Forking a chat.
            Request::OpenForkedChat => self.open_fork_beside(item, window, cx),
            Request::OpenContinuedChat => self.open_continuation_beside(item, window, cx),
            Request::ShowAgentChat { chat, session } => {
                self.show_agent_chat(item, chat, session, window, cx)
            }
            // What a chat remembers in the settings for the next chat.
            Request::StartAgentRuns { request } => {
                self.start_agent_runs(item, &request, window, cx)
            }
            Request::BringToFront => {
                if let Some(item) = item {
                    self.focus_item(item, window, cx);
                }
            }
            Request::CompareAgentRuns { group } => self.compare_agent_runs(&group, window, cx),
            // Following the agent through its files.
            Request::FollowAgent { chat, path, line } => {
                self.follow_agent(chat, &path, line, window, cx)
            }
            Request::OpenRemoteFile {
                machine,
                name,
                path,
                shown,
                line,
            } => self.open_remote_file(machine, name, path, shown, line, window, cx),
            Request::FollowChanged => {
                self.follow_baseline(cx);
                self.schedule_save(cx);
            }
            request @ (Request::AgentPlacePicked { .. }
            | Request::AgentMachinePicked { .. }
            | Request::AgentRunsPicked { .. }
            | Request::AgentPullRequestDraft { .. }
            | Request::AgentPullRequestAutoFix { .. }
            | Request::AgentPullRequestMergeMethod { .. }
            | Request::DictationLanguageChanged { .. }
            | Request::AgentUsageLimitsAsk
            | Request::AgentModelPicked { .. }
            | Request::AgentUltracodePicked { .. }
            | Request::AgentModePicked { .. }) => {
                if let Err(notification) = remember_chat_choice(&request, cx) {
                    self.notify(*notification, cx);
                }
            }
            Request::PullRequestFromChanges { path } => {
                self.pull_request_from_changes(&path, window, cx)
            }
            Request::SendReviewComments {
                folder,
                order,
                worktree,
            } => self.send_review_comments(&folder, order, worktree, window, cx),
            // Find Issues.
            Request::FindIssues { folder, worktree } => {
                self.find_issues(&folder, worktree, window, cx)
            }
            Request::FixFindings {
                folder,
                ids,
                worktree,
            } => self.fix_findings(&folder, &ids, worktree, window, cx),
            Request::ShowFindings { worktree } => self.show_findings(worktree, window, cx),
            Request::ReviewWorktree { worktree } => self.review_worktree(worktree, window, cx),
            Request::ReviewThere { work } => self.review_there(work, window, cx),
            Request::OpenFolderInNewWindow { path } => self.open_workspace(path, window, cx),
            Request::OpenGit => self.focus_tool(ToolId::Git, window, cx),
            Request::RevealPath { path } => (self.reveal.clone())(&path, cx),
            Request::MergeWorktreeFromChanges { path } => {
                self.merge_worktree_from_changes(&path, window, cx)
            }
            Request::RunInTerminal { command } => self.run_in_terminal(&command, window, cx),
            // A chat's dev servers run in this window's bottom panel.
            Request::Preview(request) => glint_tabs::preview::request(
                request,
                std::rc::Rc::new(super::windows::WorkspaceWindow(cx.entity().downgrade())),
                window,
                cx,
            ),
            Request::SignInInTerminal {
                title,
                program,
                args,
                env,
                cwd,
                chat,
            } => {
                let ended = Box::new(move |code: Option<i32>, cx: &mut gpui_kit::App| {
                    chat.update(cx, |chat, cx| chat.terminal_sign_in_ended(code, cx))
                        .ok();
                });
                self.open_program_terminal(title, cwd, &program, &args, &env, ended, window, cx);
            }
            Request::McpUseToken { server } => self.open_mcp_dialog(
                glint_extensions_ui::mcp_form::McpDialogMode::UseToken { server },
                window,
                cx,
            ),
            Request::PickHistoryRefs => {
                self.open_branch_picker(glint_pickers::branches::BranchStart::History, window, cx)
            }
            Request::FindAction { query } => {
                self.toggle_popup(glint_pickers::popup::PopupMode::Actions, &query, window, cx)
            }
            Request::OpenRange {
                path,
                start,
                end,
                preview,
            } => {
                let mode = if preview {
                    OpenMode::Preview
                } else {
                    OpenMode::Permanent
                };
                self.open_path(&path, mode, None, window, cx);
                if let Some(item) = self.active_item(cx)
                    && item.project_path(cx).as_deref() == Some(path.as_path())
                {
                    item.select_range(start, end, window, cx);
                }
            }
            Request::Renamed { from, to } => {
                // `PathChanged` re-keys each document (see `on_document_event`).
                for (document, new) in self.folder.documents.renamed(&from, &to) {
                    document.update(cx, |doc, cx| doc.set_path(new, cx));
                }
                self.rename_recent(&from, &to, cx);
                cx.notify();
            }
            Request::Deleted { path } => {
                self.forget_recent(&path, cx);
                self.close_deleted(&path, window, cx)
            }
            Request::OpenDiff {
                path,
                staged,
                preview,
            } => {
                let mode = if preview {
                    OpenMode::Preview
                } else {
                    OpenMode::Permanent
                };
                self.open_diff(&path, staged, mode, window, cx)
            }
            Request::OpenFileHistory { path } => self.open_file_history(&path, window, cx),
            Request::OpenCommitFileDiff {
                revision,
                previous_path,
                preview,
            } => {
                let mode = if preview {
                    OpenMode::Preview
                } else {
                    OpenMode::Permanent
                };
                self.open_commit_file_diff(revision, previous_path, mode, window, cx)
            }
            Request::OpenFileAtCommit { revision } => {
                self.open_file_at_commit(revision, window, cx)
            }
            Request::ShowCommit { oid, preview } => {
                let mode = if preview {
                    OpenMode::Preview
                } else {
                    OpenMode::Permanent
                };
                self.open_commit(&oid, mode, window, cx)
            }
            Request::ApplyPatch {
                patch,
                cached,
                reverse,
                path,
            } => self.stage_patch(patch, cached, reverse, path, window, cx),
            Request::RevertHunk {
                path,
                patch,
                edit,
                based_on,
            } => self.revert_hunk(path, patch, edit, based_on, window, cx),
            Request::DiffModeChanged { side_by_side } => {
                for diff in self.items_of::<DiffItem>(cx) {
                    diff.update(cx, |d, cx| d.set_side_by_side(side_by_side, cx));
                }
                for commit in self.items_of::<CommitItem>(cx) {
                    commit.update(cx, |c, cx| c.set_side_by_side(side_by_side, cx));
                }
                for diff in self.items_of::<glint_tabs::items::revision::RevisionDiffItem>(cx) {
                    diff.update(cx, |d, cx| d.set_side_by_side(side_by_side, cx));
                }
                if let Err(notification) = save_diff_layout(side_by_side, cx) {
                    self.notify(*notification, cx);
                }
            }
            Request::GitChanged => {
                if let Some(project) = self.project.clone() {
                    project.update(cx, |p, cx| p.refresh_git(cx));
                }
                self.refresh_git_views(cx);
            }
            Request::InitRepository => self.init_repository(window, cx),
            Request::RevealInEditor { range, name_range } => {
                if let Some(editor) = self.active_editor(cx) {
                    editor.update(cx, |e, cx| {
                        e.editor().update(cx, |e, cx| e.reveal_range(range, cx));
                        e.select_bytes(name_range, cx);
                    });
                    let pane = self.active_pane().clone();
                    pane::focus(&pane, window, cx);
                }
            }
            Request::FilesReplaced {
                paths,
                replacements,
            } => {
                for path in &paths {
                    if let Some(document) = self.document(path) {
                        document.update(cx, |doc, cx| {
                            if doc.is_dirty() {
                                doc.check_disk(cx);
                            } else {
                                doc.reload(cx);
                            }
                        });
                    }
                }
                let files = paths.len();
                self.notify(
                    Notification::success(format!(
                        "Replaced {replacements} match{} in {files} file{}",
                        if replacements == 1 { "" } else { "es" },
                        if files == 1 { "" } else { "s" }
                    )),
                    cx,
                );
            }
            Request::SelectTheme {
                dark,
                accent,
                base,
                style,
            } => self.preview_theme(dark, accent, base, style, cx),
            Request::ConfigWritten => reload_config_files(cx),
            Request::OpenSettingsJson { workspace, key } => {
                self.open_settings_json(workspace, key.as_deref(), window, cx)
            }
            Request::SettingWritten { workspace } => {
                if workspace {
                    config::reload_project_settings(cx);
                } else {
                    reload_config_files(cx);
                }
            }
        }
    }

    /// `path` relative to the open folder, as recent files are kept.
    fn recent_key(&self, path: &Path, cx: &App) -> Option<PathBuf> {
        let root = self.root(cx)?;
        path.strip_prefix(&root).ok().map(Path::to_path_buf)
    }

    /// Drops a deleted file (or everything under a deleted folder) from the recent
    /// files, so ⌘P no longer offers it.
    fn forget_recent(&mut self, deleted: &Path, cx: &mut Context<Self>) {
        let Some(key) = self.recent_key(deleted, cx) else {
            return;
        };
        self.recents
            .files
            .retain(|rel| !Path::new(rel).starts_with(&key));
        self.schedule_save(cx);
    }

    /// Follows a rename in the recent files (a folder renames everything under it).
    fn rename_recent(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (self.recent_key(from, cx), self.recent_key(to, cx)) else {
            return;
        };
        for rel in &mut self.recents.files {
            if let Ok(rest) = Path::new(rel.as_str()).strip_prefix(&from) {
                *rel = to.join(rest).to_string_lossy().into_owned();
            }
        }
        self.schedule_save(cx);
    }

    fn close_deleted(&mut self, deleted: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let mut doomed = Vec::new();
        for (_, pane) in self.all_panes() {
            for tab in pane.read(cx).tabs() {
                if let Some(path) = tab.item.project_path(cx)
                    && path.starts_with(deleted)
                    && !tab.item.is_dirty(cx)
                {
                    doomed.push(tab.item.item_id());
                }
            }
        }
        for id in doomed {
            self.close_item(id, window, cx);
        }
    }

    /// Shows the first-run look before it is written: the Nova theme of
    /// `accent` in its look, on `base`'s grays, in `style`'s shape.
    fn preview_theme(
        &mut self,
        dark: bool,
        accent: glint_theme::AccentColor,
        base: glint_theme::BaseColor,
        style: glint_theme::Style,
        cx: &mut Context<Self>,
    ) {
        preview_setup_theme(dark, accent, base, style, cx);
    }

    fn init_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let task = git_init(root.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.notify(Notification::success("Initialized a git repository"), cx);
                    // Discover the new repository in place: re-opening the folder
                    // would drop every tab (and unsaved text with it).
                    let trusted = glint_base::persistence::is_trusted(&root);
                    if let Some(project) = this.project.clone() {
                        project.update(cx, |p, cx| p.reload_repository(trusted, cx));
                    }
                    let _ = window;
                }
                Err(error) => this.notify(
                    Notification::error("Cannot initialize a repository")
                        .message(error.to_string()),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    // ----- diffs -----

    /// Opens (or focuses and refreshes) the diff tab of `path`.
    /// Opens (or focuses) the diff tab of `path`: index ↔ working tree, or HEAD ↔
    /// index when `staged`. A [`OpenMode::Preview`] diff takes the pane's
    /// replaceable preview tab, as a click in VS Code's or Cursor's Source Control
    /// does; the next preview (a file or another diff) replaces it.
    pub fn open_diff(
        &mut self,
        path: &Path,
        staged: bool,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.diff_repository(path, cx) else {
            return;
        };
        let existing = self
            .items_of::<DiffItem>(cx)
            .into_iter()
            .find(|d| d.read(cx).path() == path && d.read(cx).staged() == staged);
        let item = match existing {
            Some(item) => {
                self.focus_item(item.entity_id(), window, cx);
                if mode == OpenMode::Permanent {
                    for (_, pane) in self.all_panes() {
                        pane.update(cx, |pane, cx| pane.pin(item.entity_id(), cx));
                    }
                }
                item
            }
            None => {
                let repo_path = repo
                    .relative_path(path)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| path.display().to_string());
                let side_by_side = config::settings(cx).workbench.diff_side_by_side;
                let root = self.folder_of_path(path, cx);
                let owned = path.to_path_buf();
                let item = cx.new(|cx| {
                    DiffItem::new(owned, staged, repo_path, root, side_by_side, window, cx)
                });
                // A working-tree diff edits the file itself (side by side, as in VS Code and
                // Cursor): its right side is the file's document. Its lines take comments for the
                // agent.
                if !staged {
                    if let Ok(relative) = repo.relative_path(path) {
                        let folder = repo.work_dir().to_path_buf();
                        item.update(cx, |item, cx| item.set_review(&folder, relative, cx));
                    }
                    // A guest's file is its folder's document.
                    let _guest_document = self.open_in_guest_host(path, cx);
                    self.join_holder(path, window, cx);
                    let repo = self.repository_for(path, cx);
                    let gutter = glint_project_host::documents::gutter_enabled(cx);
                    let (document, ..) = self.folder.documents.open(path, repo, gutter, cx);
                    self.subscribe_document(&document, window, cx);
                    let root = self.folder_of_path(path, cx);
                    let options =
                        glint_tabs::items::editor::options_in(&document, root.as_deref(), cx);
                    item.update(cx, |item, cx| item.set_document(document, options, cx));
                }
                self.add_tab(Box::new(item.clone()), mode, window, cx);
                item
            }
        };
        self.refresh_diff(&item, cx);
        cx.notify();
    }

    /// Adds `item` to the active pane after the active tab; a [`OpenMode::Preview`]
    /// item takes the pane's replaceable preview tab. Opened from a panel (the Git
    /// tool), the keyboard stays there.
    fn add_tab(
        &mut self,
        item: Box<dyn ItemHandle>,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active_pane().clone();
        let preview = mode == OpenMode::Preview;
        let replace = preview
            .then(|| pane.read(cx).preview_index())
            .flatten()
            .map(|ix| (ix, pane.read(cx).tabs()[ix].item.item_id()));
        pane.update(cx, |pane, cx| {
            let index = match replace {
                // The previous preview (a file, a diff, a commit) gives its slot up;
                // that is not a close (no ⇧⌘T entry).
                Some((ix, old)) => {
                    pane.take_item_quiet(old);
                    Some(ix)
                }
                None => Some(pane.active_index() + 1),
            };
            pane.add_item(item, preview, index, true, window, cx);
        });
        self.uncover(super::IslandRef::Editor(self.active_pane), cx);
        let from_panel = self.docks.iter().any(|dock| {
            dock.pane
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        });
        if !from_panel {
            pane::focus(&pane, window, cx);
        }
        self.schedule_save(cx);
    }

    /// Replaces the tab `item` (a media viewer) with the text editor on `path`, the
    /// file opened anyway (read-only when binary), in the same place.
    pub(super) fn open_as_text(
        &mut self,
        item: Option<gpui_kit::EntityId>,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Asked twice (its extension went, and the settings changed), or closed meanwhile: the tab
        // is gone, and reading the file anyway would throw away what is not saved.
        if item.is_some_and(|item| self.island_of(item, cx).is_none()) {
            return;
        }
        if let Some(finished) = item.and_then(|id| self.finish_view_input(id, cx)) {
            let path = path.to_owned();
            cx.spawn_in(window, async move |this, cx| {
                if finished.await.is_ok() {
                    this.update_in(cx, |this, window, cx| {
                        this.open_as_text(item, &path, window, cx)
                    })
                    .ok();
                }
            })
            .detach();
            return;
        }
        // A view of the file has its document, with what is not saved: the editor takes it as it is.
        let view = item.filter(|item| self.is_file_view(*item, cx));
        let editor = self.new_editor(path, window, cx);
        if let Some(view) = view {
            self.replace_tab(view, Box::new(editor), window, cx);
            return;
        }
        let document = editor.read(cx).document(cx);
        document.update(cx, |d, cx| d.open_anyway(cx));
        if let Some(item) = item {
            self.replace_tab(item, Box::new(editor.clone()), window, cx);
            self.focus_item(editor.entity_id(), window, cx);
            return;
        }
        let pane = self.active_pane().clone();
        let index = pane.read(cx).active_index() + 1;
        pane.update(cx, |pane, cx| {
            pane.add_item(Box::new(editor), false, Some(index), true, window, cx)
        });
        pane::focus(&pane, window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    // ----- commits -----

    /// Opens (or focuses) the details tab of commit `oid`: message, author, parents,
    /// the changed files and their diffs against the first parent. A
    /// [`OpenMode::Preview`] tab is replaced by the next preview, as diffs are.
    pub fn open_commit(
        &mut self,
        oid: &str,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self
            .project
            .clone()
            .and_then(|p| p.read(cx).project().repository().cloned())
        else {
            return;
        };
        let existing = self
            .items_of::<CommitItem>(cx)
            .into_iter()
            .find(|c| c.read(cx).oid(cx) == oid);
        if let Some(item) = existing {
            self.focus_item(item.entity_id(), window, cx);
            if mode == OpenMode::Permanent {
                for (_, pane) in self.all_panes() {
                    pane.update(cx, |pane, cx| pane.pin(item.entity_id(), cx));
                }
            }
            cx.notify();
            return;
        }
        let side_by_side = config::settings(cx).workbench.diff_side_by_side;
        let options = Self::commit_diff_options(cx);
        let oid = oid.to_string();
        let item = cx.new(|cx| CommitItem::new(repo, oid, side_by_side, options, window, cx));
        self.add_tab(Box::new(item), mode, window, cx);
        cx.notify();
    }

    // ----- a file's history -----

    /// Shows the Git tool's History filtered to `path` (absolute).
    pub fn open_file_history(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_tool(ToolId::Git, window, cx);
        for git in self.items_of::<glint_tabs::items::tools::GitItem>(cx) {
            let tool = git.read(cx).tool().clone();
            tool.update(cx, |tool, cx| {
                tool.show_file_history(path.to_path_buf(), cx)
            });
        }
        cx.notify();
    }

    /// `git.viewFileHistory`: History filtered to the file in front. A file git does not
    /// track says so instead.
    pub fn view_file_history_of_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_item(cx).and_then(|item| item.project_path(cx)) else {
            return;
        };
        if self.tracks_in_git(&path, cx) {
            self.open_file_history(&path, window, cx);
        } else {
            let locale = glint_ui::locale(cx);
            self.notify(
                Notification::info(glint_l10n::tr!(locale, "Not in git").to_string()),
                cx,
            );
        }
    }

    /// Whether git tracks the file at `path`: the entry points of a file's history are
    /// dimmed for a file it does not ("Not in git"). Callers pass the file of a tab, so this
    /// asks the disk nothing (it runs while menus render, on the foreground thread).
    pub fn tracks_in_git(&self, path: &Path, cx: &App) -> bool {
        self.tracks_in_git_beside(path, None, cx)
    }

    /// [`Self::tracks_in_git`], asked by a pane while it draws: that pane is being updated,
    /// so its tabs are not read here (it looks through its own for Files itself).
    pub(crate) fn tracks_in_git_beside(
        &self,
        path: &Path,
        asking: Option<gpui_kit::EntityId>,
        cx: &App,
    ) -> bool {
        let Some(state) = self.project.as_ref().map(|p| p.read(cx)) else {
            return false;
        };
        let Some(repo) = state.project().repository() else {
            return false;
        };
        if repo.relative_path(path).is_err() {
            return false;
        }
        let untracked = matches!(
            state.git_status(path),
            Some(
                glint_project::git::ChangeKind::Untracked | glint_project::git::ChangeKind::Ignored
            )
        );
        // The status leaves ignored files out; Files knows them (dimmed there).
        let ignored = self
            .all_panes()
            .into_iter()
            .filter(|(_, pane)| Some(pane.entity_id()) != asking)
            .any(|(_, pane)| {
                pane.read(cx)
                    .tabs()
                    .iter()
                    .filter_map(|t| t.item.to_any_entity().downcast::<FilesItem>().ok())
                    .any(|files| files_ignore(&files, path, cx))
            });
        !untracked && !ignored
    }

    /// Opens (or focuses) what commit `revision` did to its file. A
    /// [`OpenMode::Preview`] tab is replaced by the next preview, as diffs are.
    pub fn open_commit_file_diff(
        &mut self,
        revision: glint_tabs::items::revision::Revision,
        previous_path: String,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::revision::RevisionDiffItem;
        let Some(repo) = self
            .project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned())
        else {
            return;
        };
        let existing = self
            .items_of::<RevisionDiffItem>(cx)
            .into_iter()
            .find(|item| *item.read(cx).revision() == revision);
        if let Some(item) = existing {
            self.focus_item(item.entity_id(), window, cx);
            if mode == OpenMode::Permanent {
                for (_, pane) in self.all_panes() {
                    pane.update(cx, |pane, cx| pane.pin(item.entity_id(), cx));
                }
            }
            cx.notify();
            return;
        }
        let side_by_side = config::settings(cx).workbench.diff_side_by_side;
        let options = Self::commit_diff_options(cx);
        let item = cx.new(|cx| {
            RevisionDiffItem::new(
                repo,
                revision,
                previous_path,
                side_by_side,
                options,
                window,
                cx,
            )
        });
        self.add_tab(Box::new(item), mode, window, cx);
        cx.notify();
    }

    /// Opens (or focuses) the file as commit `revision` left it, read-only.
    pub fn open_file_at_commit(
        &mut self,
        revision: glint_tabs::items::revision::Revision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::revision::RevisionFileItem;
        let Some(repo) = self
            .project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned())
        else {
            return;
        };
        let existing = self
            .items_of::<RevisionFileItem>(cx)
            .into_iter()
            .find(|item| *item.read(cx).revision() == revision);
        if let Some(item) = existing {
            self.focus_item(item.entity_id(), window, cx);
            cx.notify();
            return;
        }
        let item = cx.new(|cx| RevisionFileItem::new(repo, revision, window, cx));
        self.add_tab(Box::new(item), OpenMode::Permanent, window, cx);
        cx.notify();
    }

    /// A file on another machine, read-only in a tab of its own; the tab it has already comes to
    /// the front, at `line` when the chat named one.
    #[allow(clippy::too_many_arguments)]
    pub fn open_remote_file(
        &mut self,
        machine: glint_platform::remote::Machine,
        name: String,
        path: String,
        shown: PathBuf,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::remote_file::RemoteFileItem;
        let existing = self
            .items_of::<RemoteFileItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).is_file(&name, &path, cx));
        let item = match existing {
            Some(item) => {
                self.focus_item(item.entity_id(), window, cx);
                item
            }
            None => {
                let options = Self::commit_diff_options(cx);
                let item = cx
                    .new(|cx| RemoteFileItem::new(machine, name, path, shown, options, window, cx));
                self.add_tab(Box::new(item.clone()), OpenMode::Permanent, window, cx);
                item
            }
        };
        if let Some(line) = line {
            let view = item.read(cx).view().clone();
            view.update(cx, |view, cx| view.go_to_line(line, cx));
        }
        cx.notify();
    }

    /// Editor options of a commit's side-by-side diff (read-only either way).
    pub(crate) fn commit_diff_options(cx: &App) -> glint_editor::EditorOptions {
        let mut options = glint_tabs::items::editor::editor_options(&config::settings(cx));
        glint_base::word_wrap::apply(&mut options, cx);
        options
    }

    /// Re-reads both sides of the diff tabs (of `path`, or all).
    pub(super) fn refresh_diffs(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        for diff in self.items_of::<DiffItem>(cx) {
            if path.is_none_or(|p| diff.read(cx).path() == p) {
                self.refresh_diff(&diff, cx);
            }
        }
    }

    fn refresh_diff(&mut self, item: &Entity<DiffItem>, cx: &mut Context<Self>) {
        let (path, staged) = {
            let diff = item.read(cx);
            (diff.path().to_path_buf(), diff.staged())
        };
        let Some(repo) = self.diff_repository(&path, cx) else {
            return;
        };
        // The working-tree side is the editor's buffer when the file is open.
        let buffer = (!staged)
            .then(|| self.document(&path))
            .flatten()
            .filter(|d| !d.read(cx).is_loading())
            .map(|d| d.read(cx).text().to_string());
        let load = cx.background_spawn(async move {
            if staged {
                let old = repo.head_text(&path).ok().flatten().unwrap_or_default();
                let new = repo.index_text(&path).ok().flatten().unwrap_or_default();
                (old, new)
            } else {
                let old = repo.index_text(&path).ok().flatten().unwrap_or_default();
                let new =
                    buffer.unwrap_or_else(|| std::fs::read_to_string(&path).unwrap_or_default());
                (old, new)
            }
        });
        let item = item.downgrade();
        self.git.ops.push(cx.spawn(async move |_, cx| {
            let (old, new) = load.await;
            item.update(cx, |item, cx| item.set_texts(&old, &new, cx))
                .ok();
        }));
        self.git.ops.retain(|t| !t.is_ready());
    }

    /// Stage / unstage from a diff tab. Staging a hunk of a file with unsaved edits
    /// saves it first, so the index never holds text the file on disk never had.
    fn stage_patch(
        &mut self,
        patch: Arc<str>,
        cached: bool,
        reverse: bool,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved = (cached && !reverse)
            .then(|| self.document(&path))
            .flatten()
            .filter(|d| d.read(cx).is_dirty());
        // In a tab of the file, or in the diff itself: its right side edits the file too.
        let save = unsaved.and_then(|document| {
            if let Some(tab) = self.file_tab_of(&document, cx) {
                return Some(tab.save(window, cx));
            }
            let diff = self
                .items_of::<DiffItem>(cx)
                .into_iter()
                .find(|diff| diff.read(cx).document() == Some(&document))?;
            Some(ItemHandle::save(&diff, window, cx))
        });
        let Some(save) = save else {
            self.apply_patch(patch, cached, reverse, path, cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            if save.await.is_ok() {
                this.update(cx, |this, cx| {
                    this.apply_patch(patch, cached, reverse, path, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Reverts a hunk of an index ↔ working-tree diff: in the open buffer (one undo
    /// step) when the diff was computed against it, otherwise on the file. The hunk of a new
    /// file is the file itself: it is removed, after a question.
    fn revert_hunk(
        &mut self,
        path: PathBuf,
        patch: Arc<str>,
        edit: Option<(std::ops::Range<usize>, String)>,
        based_on: Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.diff_repository(&path, cx) else {
            return;
        };
        let target = path.clone();
        let status = cx.background_spawn(async move { repo.file_status(&target) });
        cx.spawn_in(window, async move |this, cx| {
            // A status that git does not tell is one more error of the patch below.
            let new = matches!(
                status.await,
                Ok(Some(entry)) if entry.worktree == glint_project::git::FileState::Untracked
            );
            if !new {
                this.update(cx, |this, cx| {
                    this.revert_changed_hunk(path, patch, edit, based_on, cx)
                })
                .ok();
                return;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            // The words of Discard in the Git tool, which does the same.
            let Ok(answer) = cx.update(|window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    &format!("Discard changes in '{name}'?"),
                    Some("The untracked file will be deleted. This cannot be undone."),
                    &["Discard", "Cancel"],
                    cx,
                )
            }) else {
                return;
            };
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| {
                    this.apply_patch(patch, false, true, path, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// [`Self::revert_hunk`] in a file that git tracks.
    fn revert_changed_hunk(
        &mut self,
        path: PathBuf,
        patch: Arc<str>,
        edit: Option<(std::ops::Range<usize>, String)>,
        based_on: Arc<str>,
        cx: &mut Context<Self>,
    ) {
        // The document of a deleted file has no text to edit.
        let Some(document) = self
            .document(&path)
            .filter(|d| *d.read(cx).load_state() == glint_editor::LoadState::Ready)
        else {
            self.apply_patch(patch, false, true, path, cx);
            return;
        };
        let current = {
            let doc = document.read(cx);
            (doc.len() == based_on.len()).then(|| doc.text().to_string())
        };
        match (edit, current) {
            (Some((range, text)), Some(current)) if *current == *based_on => {
                document.update(cx, |doc, cx| {
                    doc.edit(glint_text::ChangeSet::replace(range, text), cx)
                });
                self.refresh_diffs(Some(&path), cx);
            }
            _ => {
                // The buffer moved on since the diff was drawn.
                self.refresh_diffs(Some(&path), cx);
                self.notify(
                    Notification::info("The file changed")
                        .message("The diff was refreshed; revert the hunk again."),
                    cx,
                );
            }
        }
    }

    /// Stages, unstages or reverts one hunk with `git apply`, then refreshes git
    /// state, diffs and gutters (a reverted file reloads or flags a conflict).
    pub(super) fn apply_patch(
        &mut self,
        patch: Arc<str>,
        cached: bool,
        reverse: bool,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.diff_repository(&path, cx) else {
            return;
        };
        let target = path.clone();
        let task = cx.background_spawn(async move {
            use glint_git_ui::git::ops;
            let done = match (cached, reverse) {
                (true, false) => ops::stage_hunk(&repo, &target, &patch),
                (true, true) => ops::unstage_hunk(&repo, &target, &patch),
                (false, true) => ops::revert_hunk(&repo, &target, &patch),
                (false, false) => ops::apply_patch(&repo, &patch, false, false),
            };
            done.map_err(|e| e.to_string())
        });
        self.git.ops.push(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if !cached && let Some(document) = this.document(&path) {
                            document.update(cx, |doc, cx| doc.check_disk(cx));
                        }
                    }
                    Err(message) => {
                        let what = match (cached, reverse) {
                            (true, false) => "stage",
                            (true, true) => "unstage",
                            _ => "revert",
                        };
                        this.notify(
                            Notification::error(format!("Cannot {what} the hunk")).message(message),
                            cx,
                        );
                    }
                }
                if let Some(project) = this.project.clone() {
                    project.update(cx, |p, cx| p.refresh_git(cx));
                }
                for git in this.items_of::<GitItem>(cx) {
                    git.update(cx, |g, cx| g.refresh(cx));
                }
                this.refresh_git_views(cx);
            })
            .ok();
        }));
    }

    // ----- settings -----

    pub(super) fn new_settings_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SettingsItem>> {
        let user = glint_settings::ConfigPaths::user()?.settings();
        let workspace = self
            .root(cx)
            .map(|root| glint_settings::paths::project_settings_path(&root));
        let extensions =
            glint_project_host::extension_host::settings_sections(self.root(cx).as_deref(), cx);
        Some(cx.new(|cx| {
            let item = SettingsItem::new(SettingsPaths { user, workspace }, window, cx);
            item.set_extensions(extensions, window, cx);
            item
        }))
    }

    /// Opens the Release Notes tab on `page`, or shows `page` in the one this
    /// window already has.
    pub fn open_release_notes(
        &mut self,
        page: glint_tabs::items::release_notes::NotesPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_tabs::items::release_notes::ReleaseNotesItem;
        if let Some(existing) = self.items_of::<ReleaseNotesItem>(cx).into_iter().next() {
            existing.update(cx, |item, cx| item.show(page, cx));
            self.focus_item(existing.entity_id(), window, cx);
            return;
        }
        let item = cx.new(|cx| ReleaseNotesItem::new(page, cx));
        let handle: Box<dyn ItemHandle> = Box::new(item);
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = Some(pane.active_index() + 1);
            pane.add_item(handle, false, index, true, window, cx);
        });
        pane::focus(&pane, window, cx);
        cx.notify();
    }

    /// Whether the active tab is the Release Notes tab (the status bar's
    /// version item lights up).
    pub fn release_notes_active(&self, cx: &App) -> bool {
        use glint_tabs::items::release_notes::ReleaseNotesItem;
        let Some(active) = self.active_item(cx) else {
            return false;
        };
        self.items_of::<ReleaseNotesItem>(cx)
            .iter()
            .any(|item| item.entity_id() == active.item_id())
    }

    /// ⌘,: the settings editor (one tab, focused when already open).
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing) = self.items_of::<SettingsItem>(cx).into_iter().next() {
            self.focus_item(existing.entity_id(), window, cx);
            return;
        }
        let Some(item) = self.new_settings_item(window, cx) else {
            self.open_config_file(super::render::ConfigFile::Settings, window, cx);
            return;
        };
        let handle: Box<dyn ItemHandle> = Box::new(item);
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = Some(pane.active_index() + 1);
            pane.add_item(handle, false, index, true, window, cx);
        });
        pane::focus(&pane, window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Opens a settings.json, revealing `key` when it is set there.
    // Settings files are small JSON files in Glint's config folders, and callers need the value
    // now; reading them in the background would let a setting race the code that asked for it.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn open_settings_json(
        &mut self,
        workspace: bool,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = if workspace {
            super::render::ConfigFile::Project
        } else {
            super::render::ConfigFile::Settings
        };
        let Some(path) = self.open_config_file(file, window, cx) else {
            return;
        };
        let Some(key) = key else { return };
        let needle = format!("\"{key}\"");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        if let Some(offset) = text.find(&needle) {
            let line = saturate::<u32>(text[..offset].matches('\n').count());
            let column = saturate::<u32>(offset - text[..offset].rfind('\n').map_or(0, |i| i + 1));
            if let Some(item) = self.active_item(cx) {
                let end = (line, column + saturate::<u32>(needle.len()));
                item.select_range((line, column), end, window, cx);
            }
        }
    }

    // ----- the native Edit menu -----

    /// Routes an Edit menu command to whatever has focus: the editor text, the
    /// terminal, or a text field (GPUI Kit input).
    pub fn route_edit(
        &mut self,
        command: EditCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_editor::actions as e;
        use glint_terminal::actions as t;
        use gpui_kit::base::input as i;
        // Text selected in a tool with the pointer (a reply, a code block of
        // the agent chat) is what is in sight to copy, wherever the keyboard
        // is: a click anywhere else drops that selection.
        if command == EditCommand::Copy {
            let selected = gpui_kit::base::TextSelection::selected_text(window, cx);
            if !selected.is_empty() {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(selected));
                return;
            }
        }
        let editor_focused = self.items_of::<EditorItem>(cx).iter().any(|item| {
            item.read(cx)
                .editor()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        });
        let terminal_focused = self
            .items_of::<glint_tabs::items::terminal::TerminalTool>(cx)
            .iter()
            .any(|term| term.read(cx).focus_handle(cx).contains_focused(window, cx));
        let action: Box<dyn gpui_kit::Action> = if editor_focused {
            match command {
                EditCommand::Undo => Box::new(e::Undo),
                EditCommand::Redo => Box::new(e::Redo),
                EditCommand::Cut => Box::new(e::Cut),
                EditCommand::Copy => Box::new(e::Copy),
                EditCommand::Paste => Box::new(e::Paste),
                EditCommand::SelectAll => Box::new(e::SelectAll),
            }
        } else if terminal_focused {
            match command {
                EditCommand::Copy => Box::new(t::CopySelection),
                EditCommand::Paste => Box::new(t::Paste),
                EditCommand::SelectAll => Box::new(t::SelectAll),
                EditCommand::Undo | EditCommand::Redo | EditCommand::Cut => return,
            }
        } else {
            match command {
                EditCommand::Undo => Box::new(i::Undo),
                EditCommand::Redo => Box::new(i::Redo),
                EditCommand::Cut => Box::new(i::Cut),
                EditCommand::Copy => Box::new(i::Copy),
                EditCommand::Paste => Box::new(i::Paste),
                EditCommand::SelectAll => Box::new(i::SelectAll),
            }
        };
        window.dispatch_action(action, cx);
    }

    // ----- commands owned by tools -----

    /// Before a command of a tool runs from the palette or a button, focus that
    /// tool (opening it) so the action reaches it. Returns whether it gave the
    /// command an owner to start from.
    pub(super) fn focus_owner(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let owner = cx
            .global::<glint_base::command_hub::CommandHub>()
            .context_of(id)
            .map(glint_base::command_hub::base_context);
        let tool = match owner {
            Some("Files") => Some(ToolId::Files),
            Some("Git") => Some(ToolId::Git),
            Some("Search") => Some(ToolId::Search),
            Some("Structure") => Some(ToolId::Structure),
            Some("Problems") => Some(ToolId::Problems),
            Some("Changes") => Some(ToolId::Changes),
            Some("Terminal") => Some(ToolId::Terminal),
            Some("Editor") => {
                let Some(editor) = self.active_editor(cx) else {
                    return false;
                };
                let handle = editor.read(cx).editor().read(cx).focus_handle(cx);
                if !handle.contains_focused(window, cx) {
                    super::pane::focus(&self.active_pane().clone(), window, cx);
                }
                return true;
            }
            Some("DiffView") => {
                let Some(diff) = self.items_of::<DiffItem>(cx).into_iter().next() else {
                    return false;
                };
                self.focus_item(diff.entity_id(), window, cx);
                return true;
            }
            Some(glint_tabs::items::extension_panel::KEY_CONTEXT) => {
                let Some(panel) = self.panel_in_front(cx) else {
                    return false;
                };
                if !panel.read(cx).focus_handle(cx).contains_focused(window, cx) {
                    self.focus_item(panel.entity_id(), window, cx);
                }
                return true;
            }
            _ => None,
        };
        if let Some(tool) = tool {
            let focused = self.all_panes().into_iter().any(|(_, pane)| {
                pane.read(cx).active_item().is_some_and(|item| {
                    item.tool_id(cx) == Some(tool)
                        && item.focus_handle(cx).contains_focused(window, cx)
                })
            });
            if !focused {
                self.focus_tool(tool, window, cx);
            }
            return true;
        }
        false
    }

    /// The Files tool tabs (reveal).
    pub(super) fn files_items(&self, cx: &App) -> Vec<Entity<FilesItem>> {
        self.items_of::<FilesItem>(cx)
    }

    /// ⇧⌘F with a selection: the Search tool searches for it.
    pub fn search_in_tool(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_tool(ToolId::Search, window, cx);
        for search in self.items_of::<SearchItem>(cx) {
            search.update(cx, |s, cx| s.search(query, window, cx));
        }
    }
}

/// Shows the theme the setup's theme step picks, without keeping it: a project window's Get Started
/// tab and the Agents window's.
pub(crate) fn preview_setup_theme(
    dark: bool,
    accent: glint_theme::AccentColor,
    base: glint_theme::BaseColor,
    style: glint_theme::Style,
    cx: &mut App,
) {
    use glint_settings::settings::ThemeBaseColor as B;
    let mut settings = (*config::settings(cx)).clone();
    let appearance = if dark {
        glint_theme::Appearance::Dark
    } else {
        glint_theme::Appearance::Light
    };
    settings.workbench.color_theme = glint_theme::Theme::nova_name(appearance, accent);
    settings.glint.theme_base_color = match base {
        glint_theme::BaseColor::Neutral => B::Neutral,
        glint_theme::BaseColor::Stone => B::Stone,
        glint_theme::BaseColor::Zinc => B::Zinc,
        glint_theme::BaseColor::Gray => B::Gray,
        glint_theme::BaseColor::Slate => B::Slate,
    };
    settings.glint.theme_style = glint_extensions_ui::themes::style_setting(style);
    settings.workbench.auto_detect_color_scheme = false;
    let files = glint_extensions_ui::themes::file_themes(
        glint_extensions_ui::themes::themes_dir(cx).as_deref(),
    );
    let mut theme =
        glint_extensions_ui::themes::build_theme(&settings, dark, cx.reduce_motion(), &files);
    if cx.global::<config::AppConfig>().force_static {
        theme.motion.animations = false;
    }
    glint_extensions_ui::themes::install_theme(theme, cx);
}

/// Re-reads the user settings and keymap files and applies them (after onboarding
/// or the settings editor wrote them).
// Settings files are small JSON files in Glint's config folders, and callers need the value now;
// reading them in the background would let a setting race the code that asked for it.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub(crate) fn reload_config_files(cx: &mut App) {
    let Some(paths) = cx.global::<config::AppConfig>().paths().cloned() else {
        return;
    };
    if let Ok(text) = std::fs::read_to_string(paths.settings()) {
        config::set_user_settings_text(&text, cx);
    }
    if let Ok(text) = std::fs::read_to_string(paths.keymap()) {
        config::set_keymap_text(&text, cx);
    }
}

/// What a project window and the Agents window say of a command Glint does not have yet
/// (`id`, named as the palette names it when it is listed).
pub(crate) fn not_available(id: &str, cx: &App) -> Notification {
    let platform = glint_theme::platform(cx);
    let title = cx
        .global::<glint_base::command_hub::CommandHub>()
        .registry()
        .get(id)
        .map(|c| c.palette_label_on(platform))
        .unwrap_or_else(|| id.to_string());
    Notification::info(format!("{title} is not available yet"))
        .message("It needs a language server or a feature Glint does not have yet.")
}

/// Keeps the diff layout (Inline or Side by side) in `diffEditor.renderSideBySide`, for a project
/// window and the Agents window alike. A settings file that cannot be written leaves what to tell
/// the person.
pub(crate) fn save_diff_layout(side_by_side: bool, cx: &mut App) -> Result<(), Box<Notification>> {
    config::write_user_setting(
        "diffEditor.renderSideBySide",
        serde_json::Value::Bool(side_by_side),
        cx,
    )
    .map_err(|error| {
        Box::new(
            Notification::error("Cannot save the diff layout")
                .message(format!("settings.json was left unchanged: {error}")),
        )
    })
}

/// Keeps a chat's choice in the settings, where the next chat finds it, for a project window and
/// the Agents window alike. A settings file that cannot be written leaves what to tell the person.
pub(crate) fn remember_chat_choice(
    request: &Request,
    cx: &mut App,
) -> Result<(), Box<Notification>> {
    let unchanged = |title: &str, error: &dyn std::fmt::Display| {
        Box::new(
            Notification::error(title.to_string())
                .message(format!("settings.json was left unchanged: {error}")),
        )
    };
    match request {
        Request::AgentPlacePicked { worktree } => {
            // A machine kept from an earlier chat would win over it.
            let kept = !config::settings(cx).glint.agent_machine.is_empty();
            let cleared = if kept {
                config::remove_user_setting("glint.agent.machine", cx)
            } else {
                Ok(())
            };
            cleared
                .and_then(|()| {
                    config::write_user_setting(
                        "glint.agent.worktree",
                        serde_json::Value::Bool(*worktree),
                        cx,
                    )
                })
                .map_err(|error| unchanged("Cannot remember Local or Worktree", &error))
        }
        Request::AgentMachinePicked { id } => config::write_user_setting(
            "glint.agent.machine",
            serde_json::Value::String(id.clone()),
            cx,
        )
        .map_err(|error| unchanged("Cannot remember where the chat works", &error)),
        Request::AgentRunsPicked { runs } => {
            glint_agent_ui::agent::set_kept_runs(runs.clone(), cx);
            let value = serde_json::Value::Array(
                runs.iter()
                    .map(|run| serde_json::json!({ "agent": run.agent.as_str(), "model": run.model }))
                    .collect(),
            );
            glint_base::config::write_user_setting("glint.agent.runs", value, cx)
                .map_err(|error| unchanged("Cannot remember the runs", &error))
        }
        Request::AgentPullRequestDraft { draft } => glint_base::config::write_user_setting(
            "glint.agent.pullRequestDraft",
            serde_json::Value::Bool(*draft),
            cx,
        )
        .map_err(|error| unchanged("Cannot remember the Draft choice", &error)),
        Request::AgentPullRequestAutoFix { on } => glint_base::config::write_user_setting(
            "glint.agent.pullRequestAutoFix",
            serde_json::Value::Bool(*on),
            cx,
        )
        .map_err(|error| unchanged("Cannot remember the Auto-Fix CI choice", &error)),
        Request::AgentPullRequestMergeMethod { method } => glint_base::config::write_user_setting(
            "glint.agent.pullRequestMergeMethod",
            serde_json::Value::String(method.clone()),
            cx,
        )
        .map_err(|error| unchanged("Cannot remember the merge method", &error)),
        // The chats ask Anthropic only once the setting is written: a failed write leaves
        // the mode as it was, as its error says.
        Request::AgentUsageLimitsAsk => config::write_user_setting(
            "glint.agent.usageLimits",
            serde_json::Value::String("ask".into()),
            cx,
        )
        .map(|()| {
            glint_agent_ui::agent::usage::set_mode(glint_settings::settings::UsageLimits::Ask, cx);
        })
        .map_err(|error| unchanged("Cannot turn on usage numbers between turns", &error)),
        Request::DictationLanguageChanged { language } => config::write_user_setting(
            "glint.agent.dictationLanguage",
            serde_json::Value::String(language.clone()),
            cx,
        )
        .map_err(|error| unchanged("Cannot save the dictation language", &error)),
        Request::AgentModelPicked { agent, choice } => {
            // Only what changed: the other key stays as it is written.
            let settings = config::settings(cx);
            let glint = &settings.glint;
            let (model, effort) = match agent {
                glint_agent::Agent::Claude => (
                    glint.agent_claude_model.clone(),
                    glint.agent_claude_effort.clone(),
                ),
                glint_agent::Agent::Codex => (
                    glint.agent_codex_model.clone(),
                    glint.agent_codex_effort.clone(),
                ),
                glint_agent::Agent::Cursor => (
                    glint.agent_cursor_model.clone(),
                    glint.agent_cursor_effort.clone(),
                ),
                // An added agent's are entries of the object keys.
                glint_agent::Agent::Added(added) => (
                    glint.agent_models.get(added.id()).cloned(),
                    glint.agent_efforts.get(added.id()).cloned(),
                ),
            };
            let text =
                |value: Option<&str>| value.map_or(serde_json::Value::Null, |value| value.into());
            let mut writes = Vec::new();
            if model.as_deref() != choice.named_model() {
                writes.push((agent.model_setting(), text(choice.named_model())));
            }
            if effort.as_deref() != choice.effort.as_deref() {
                writes.push((agent.effort_setting(), text(choice.effort.as_deref())));
            }
            for (key, value) in writes {
                config::write_agent_setting(*agent, key, value, cx)
                    .map_err(|error| unchanged("Cannot remember the model", &error))?;
            }
            Ok(())
        }
        Request::AgentUltracodePicked { on } => {
            if config::settings(cx).glint.agent_claude_ultracode == Some(*on) {
                return Ok(());
            }
            config::write_user_setting("glint.agent.claudeUltracode", (*on).into(), cx)
                .map_err(|error| unchanged("Cannot remember Ultracode", &error))
        }
        Request::AgentModePicked { agent, mode } => match agent.mode_setting() {
            Some(key) => config::write_user_setting(key, mode.as_str().into(), cx)
                .map_err(|error| unchanged("Cannot remember the mode", &error)),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// Whether the Files tool `files` shows `path` as ignored by git (the status leaves
/// ignored files out, Files knows them).
pub(crate) fn files_ignore(files: &Entity<FilesItem>, path: &Path, cx: &App) -> bool {
    files.read(cx).tool().read(cx).decoration(path) == Some(glint_ui::GitStatus::Ignored)
}
