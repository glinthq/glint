//! The project's main chat in a window: its tab, its commands, and the tasks it made, as this
//! window's Work knows them. Which chat it is, and its record, are `glint_tabs::main_chat`'s.

use std::path::{Path, PathBuf};

use glint_agent::children::server::Request;
use glint_agent_ui::agent::AgentView;
use glint_l10n::tr;
use glint_work_ui::Turn;
use glint_work_ui::list::chats_of;
use gpui_kit::{App, AppContext as _, Context, Entity, Window};

use super::Workspace;
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use glint_tabs::items::tools::AgentItem;
use glint_tabs::main_chat;

/// The main chat's commands: ⇧⌘P lists them only in a window with a folder, while projects
/// have main chats.
pub(super) const MAIN_CHAT_COMMANDS: &[&str] = &[
    "glint.agents.showMainChat",
    "glint.agents.startMainChatOver",
    "glint.agents.openProjectMemory",
];

impl Workspace {
    /// The project whose main chat this window has, by its main checkout; `None`: the window
    /// has no folder, or projects have no main chats.
    pub fn main_project(&self) -> Option<&Path> {
        self.work_window.main_project.as_deref()
    }

    /// Looks again at which project's main chat the window has.
    pub(super) fn sync_main_project(&mut self, cx: &mut Context<Self>) {
        let project = self
            .root(cx)
            .filter(|_| main_chat::is_on(cx))
            .map(|root| main_chat::project_of(&root, cx));
        if self.work_window.main_project != project {
            self.work_window.main_project = project;
            main_chat::windows_changed(cx);
        }
    }

    /// The main chat of `project`, made from its record when it was not opened in this run.
    /// No agent starts. `None`: projects have no main chats.
    pub(super) fn main_chat_of(
        &mut self,
        project: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<AgentView>> {
        if !main_chat::is_on(cx) {
            return None;
        }
        let project = main_chat::project_of(project, cx);
        if let Some(chat) = main_chat::open_chat(&project, cx) {
            return Some(chat);
        }
        let ctx = self.tool_context_for(Some(&project), cx);
        let chat = cx
            .new(|cx| AgentItem::new(&ctx, window, cx))
            .read(cx)
            .tool()
            .clone();
        main_chat::begin(&project, &chat, cx);
        Some(chat)
    }

    /// The main chat of `project` for a tab that comes back with `state`. What was picked in it
    /// before its first message is only there: such a chat has no record yet.
    pub(super) fn main_chat_of_tab(
        &mut self,
        project: &Path,
        state: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<AgentView>> {
        let known = main_chat::project_of(project, cx);
        let is_open = main_chat::open_chat(&known, cx).is_some();
        let chat = self.main_chat_of(project, window, cx)?;
        if !is_open && !main_chat::has_begun(&known, cx) && state["session"].is_null() {
            chat.update(cx, |chat, cx| chat.restore_state(state, cx));
        }
        Some(chat)
    }

    /// Agents: Show Main Chat, and its row: its tab in front, with the keyboard in its field.
    pub fn show_main_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<AgentView>> {
        self.sync_main_project(cx);
        let project = self.work_window.main_project.clone()?;
        self.show_main_chat_of(&project, None, window, cx)
    }

    /// The main chat of `project` in front here. With `find`, its find bar opens at the first
    /// place it says that.
    pub(super) fn show_main_chat_of(
        &mut self,
        project: &Path,
        find: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<AgentView>> {
        let chat = self.main_chat_of(project, window, cx)?;
        self.show_chat_here(&chat, find, window, cx);
        self.sync_chats_lists(cx);
        Some(chat)
    }

    /// Agents: Start Main Chat Over…, asked first: an empty conversation for the main chat of
    /// `project` (the window's own without one). A chat nothing was sent to is as it would be.
    pub fn start_main_chat_over(
        &mut self,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_main_project(cx);
        let Some(project) = project.or_else(|| self.work_window.main_project.clone()) else {
            return;
        };
        let Some(chat) = self.show_main_chat_of(&project, None, window, cx) else {
            return;
        };
        if chat.read(cx).is_blank() {
            return;
        }
        let locale = glint_ui::locale(cx);
        let answer = window.prompt(
            gpui_kit::PromptLevel::Warning,
            tr!(locale, "Start the main chat over?"),
            Some(tr!(
                locale,
                "It gets an empty conversation. The one so far becomes a past chat. The project's memory stays, and the chats it started go on."
            )),
            &[
                gpui_kit::PromptButton::ok(tr!(locale, "Start Over")),
                gpui_kit::PromptButton::cancel(tr!(locale, "Cancel")),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(0)) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                chat.update(cx, |chat, cx| {
                    chat.start_main_chat_over(window, cx);
                    chat.focus_prompt(window, cx);
                });
                this.sync_chats_lists(cx);
                this.schedule_save(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Agents: Open Project Memory: `.glint/memory.md` of `project` (the window's own without
    /// one) in the editor, or a note that nothing is remembered yet.
    pub fn open_project_memory(
        &mut self,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_main_project(cx);
        let Some(project) = project.or_else(|| self.work_window.main_project.clone()) else {
            return;
        };
        let file = glint_agent::main_chat::memory_file(&project);
        // The file is on disk, so it is looked for off the main thread.
        let looked = file.clone();
        let found = cx.background_spawn(async move { looked.is_file() });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                if found {
                    this.open_path(&file, OpenMode::Permanent, None, window, cx);
                } else {
                    this.notify(
                        Notification::info(tr!(
                            glint_ui::locale(cx),
                            "Nothing is remembered about this project yet."
                        )),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// The record of the project's main chat did not read, and is kept at `aside`.
    pub(crate) fn say_main_chat_unread(&mut self, aside: &Path, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        self.notify(
            Notification::error(tr!(
                locale,
                "The main chat could not be read, so your next message starts a new conversation."
            ))
            .message(tr!(
                locale,
                "Its file is kept as {file}.",
                file = aside.display()
            )),
            cx,
        );
    }

    // ----- its tasks -----

    /// The window's own folder's task folder and numbering, as the settings have them: where
    /// the tasks are is for [`glint_tasks::place::resolve`] to say, as the window may not have
    /// read them yet.
    pub(crate) fn own_work_config(&self, cx: &App) -> glint_tasks::Config {
        self.work_config_unplaced(&self.work_settings(cx).glint, cx)
    }

    /// Reads the tasks of the window's own folder again, following them from now on: the main
    /// chat made or moved one, or waits to hear of those it made.
    pub fn follow_own_work(&mut self, cx: &mut Context<Self>) {
        let own = self.own_work_id();
        self.with_work(own, cx, |this, cx| {
            // Started now, it is being read already.
            let was = this.work_reads();
            if this.start_work(cx) && (was > 0 || !this.work.main_chat_asks.is_empty()) {
                this.read_work(cx);
            }
        });
    }

    /// Answers `request`, the main chat's `list_tasks`, once the tasks are read.
    pub(crate) fn list_tasks_for(&mut self, request: Request, cx: &mut Context<Self>) {
        let own = self.own_work_id();
        self.with_work(own, cx, |this, _| this.work.main_chat_asks.push(request));
        self.follow_own_work(cx);
    }

    /// The tasks were read, or their chats changed: the project's main chat hears of those it
    /// made, and its questions are answered after a read (`read`).
    pub(super) fn tell_main_chat(&mut self, read: bool, cx: &mut Context<Self>) {
        // A guest folder's tasks are told by its own window.
        if !self.work.read_once || self.work.root.is_some() {
            return;
        }
        let Some(root) = self.root(cx) else {
            return;
        };
        let chats = self.work_chats(cx);
        let links = self.chat_links();
        let snapshot = &self.work.snapshot;
        let turn = |entry: &glint_work_ui::TaskEntry| {
            Turn::of(entry, &chats_of(entry.number(), &chats, &links), snapshot)
        };
        // A read that began before the question may lack what was just made: the next one answers.
        if read && !self.work.again && !self.work.main_chat_asks.is_empty() {
            let turns: Vec<Turn> = snapshot.tasks.iter().map(turn).collect();
            let listed = main_chat::tasks_text(snapshot, &turns);
            for request in std::mem::take(&mut self.work.main_chat_asks) {
                match &listed {
                    Ok(text) => request.answer(text),
                    Err(why) => request.refuse(&why.to_string()),
                }
            }
        }
        // A failed read says nothing of any task.
        let snapshot = &self.work.snapshot;
        if snapshot.problem.is_some() {
            return;
        }
        main_chat::report_tasks(
            &root,
            root.join(&snapshot.folder),
            |number| {
                let entry = snapshot.task(number)?;
                let of_task = chats_of(number, &chats, &links);
                Some((
                    entry.task.title.clone(),
                    entry.stage(),
                    Turn::of(entry, &of_task, snapshot),
                ))
            },
            cx,
        );
    }

    /// A link of the main chat's to the task `number`: the task's panel.
    pub(super) fn show_main_chats_task(
        &mut self,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_work(cx);
        self.show_task_panel(number, true, window, cx);
    }
}
