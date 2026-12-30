//! Tabs of other folders.
//!
//! A window is its own folder (or none), and everything in it acts there: the title and its branch,
//! the tools (Files, Changes, Git, Search, Problems, Structure, Terminal, Run, Work and the task
//! panel), ⌘P, ⇧⌘F, Run ▶, ⚡ and New Chat. A chat or a file of another project still opens as a tab
//! here, a guest, and nothing follows it (as VS Code does with a file from outside its folder). A
//! window with no folder is VS Code's empty window: its tools that need a folder show none.
//!
//! - **Guests.** The window holds the host of each guest folder a tab here is of, so a guest file
//!   has its folder's documents, language server, linters, formatter, trust and preview, the ones
//!   its own window has.
//! - **Worktrees** are folders inside their project: a chat's tab is of its project.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Context, Entity, EntityId, Window};

use super::Workspace;
use glint_base::item::ItemHandle;
use glint_base::tools::ToolContext;
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::tools::{AgentItem, DiffItem};

/// What a window knows of the guest folders of its tabs.
#[derive(Default)]
pub(crate) struct Front {
    /// The guest folders' hosts, held while a tab of theirs is here (`None`: the folder could
    /// not be opened, and is not tried again).
    hosts: HashMap<PathBuf, Option<Entity<ProjectHost>>>,
    /// What the window hears of each guest host it holds (its problems, its notices), by
    /// the host's id.
    heard: HashMap<EntityId, [gpui_kit::Subscription; 2]>,
}

impl Workspace {
    /// The title bar's name: the window's own folder's.
    pub fn title_name(&self, cx: &App) -> Option<String> {
        let own = self.root(cx)?;
        Some(
            own.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| own.display().to_string()),
        )
    }

    /// The host this window holds for the guest folder `folder`.
    pub fn guest_host(&self, folder: &Path) -> Option<Entity<ProjectHost>> {
        self.folder.front.hosts.get(folder).cloned().flatten()
    }

    /// The guest folders' hosts this window holds.
    pub(crate) fn guest_hosts(&self) -> Vec<Entity<ProjectHost>> {
        self.folder
            .front
            .hosts
            .values()
            .flatten()
            .cloned()
            .collect()
    }

    /// The host of `folder`: the window's own, or a guest's, held from now on.
    pub(crate) fn host_for(
        &mut self,
        folder: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ProjectHost>> {
        if self.root(cx).as_deref() == Some(folder) {
            return Some(self.folder.host.clone());
        }
        if let Some(host) = self.folder.front.hosts.get(folder) {
            return host.clone();
        }
        let host =
            match ProjectHost::of_folder(folder, self.options.watch, self.options.persist, cx) {
                Ok(host) => Some(host),
                Err(error) => {
                    log::warn!("{}: {error}", folder.display());
                    None
                }
            };
        self.folder
            .front
            .hosts
            .insert(folder.to_path_buf(), host.clone());
        host
    }

    /// The tool context of `folder`: its project state, the window's own or a guest's.
    pub(crate) fn tool_context_for(
        &mut self,
        folder: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> ToolContext {
        let own = self.root(cx);
        match folder {
            Some(folder) if own.as_deref() != Some(folder) => ToolContext {
                project: self
                    .host_for(folder, cx)
                    .and_then(|host| host.read(cx).project().cloned()),
                settings: glint_base::config::settings(cx),
                github: None,
            },
            _ => self.tool_context(cx),
        }
    }

    /// The folder `item` is of: a chat's project (a worktree is inside its project); a
    /// file's folder; `None` for a tab that has none.
    fn folder_of_item(&self, item: &dyn ItemHandle, cx: &App) -> Option<PathBuf> {
        if let Ok(chat) = item.to_any_entity().downcast::<AgentItem>() {
            return chat.read(cx).tool().read(cx).root().map(Path::to_path_buf);
        }
        // A diff is of the folder its file is in.
        if let Ok(diff) = item.to_any_entity().downcast::<DiffItem>() {
            return self.folder_of_path(diff.read(cx).path(), cx);
        }
        let path = item.project_path(cx).or_else(|| item.status_path(cx))?;
        self.folder_of_path(&path, cx)
    }

    /// Opens `path` in its guest folder's host, when it is under a guest folder this window
    /// holds and no window has it open: the document is the folder's, with its repository.
    pub(crate) fn open_in_guest_host(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Entity<glint_editor::Document>> {
        let own = self.root(cx);
        let folder = self.folder_of_path(path, cx)?;
        if Some(&folder) == own.as_ref() {
            return None;
        }
        let host = self.guest_host(&folder)?;
        // A file another folder's host has open already is that one document: this window joins it
        // instead.
        if ProjectHost::holding_path(path, cx).is_some_and(|holder| holder != host) {
            return None;
        }
        let repo = host
            .read(cx)
            .project()
            .and_then(|project| project.read(cx).project().repository().cloned())
            .filter(|repo| path.starts_with(repo.work_dir()));
        let gutter = glint_project_host::documents::gutter_enabled(cx);
        let documents = host.read(cx).documents().clone();
        let (document, _, _) = documents.open(path, repo, gutter, cx);
        Some(document)
    }

    /// The folder `path` is in: the deepest of the window's own and the guest folders it
    /// holds that `path` is under (a chat's worktree lies inside its project's folder), else
    /// the window's own.
    pub(crate) fn folder_of_path(&self, path: &Path, cx: &App) -> Option<PathBuf> {
        let own = self.root(cx);
        own.iter()
            .chain(self.folder.front.hosts.keys())
            .filter(|folder| path.starts_with(folder))
            .max_by_key(|folder| folder.as_os_str().len())
            .cloned()
            .or(own)
    }

    /// Holds the host of each guest folder a tab here is of, and lets go of the others. Nothing
    /// else changes with the tabs: the window stays on its own folder.
    pub(crate) fn sync_guests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.root(cx);
        let mut used: Vec<PathBuf> = Vec::new();
        for (_, pane) in self.all_panes() {
            for tab in pane.read(cx).tabs() {
                if let Some(folder) = self.folder_of_item(tab.item.as_ref(), cx)
                    && Some(&folder) != own.as_ref()
                    && !used.contains(&folder)
                {
                    used.push(folder);
                }
            }
        }
        for folder in &used {
            self.host_for(folder, cx);
        }
        self.folder
            .front
            .hosts
            .retain(|folder, _| used.contains(folder));
        let held: Vec<EntityId> = self
            .folder
            .front
            .hosts
            .values()
            .flatten()
            .map(Entity::entity_id)
            .collect();
        self.folder.front.heard.retain(|id, _| held.contains(id));
        // A guest folder's host is heard as the window's own is: its servers' problems,
        // what it asks, the files it fixed.
        let hosts: Vec<Entity<ProjectHost>> = self
            .folder
            .front
            .hosts
            .values()
            .flatten()
            .cloned()
            .collect();
        for host in hosts {
            self.folder
                .front
                .heard
                .entry(host.entity_id())
                .or_insert_with(|| Self::hear_host(&host, window, cx));
        }
    }

    /// Whether this window holds `host` for a guest folder.
    pub(crate) fn holds_guest(&self, host: &Entity<ProjectHost>) -> bool {
        self.folder.front.heard.contains_key(&host.entity_id())
    }

    /// Whether a tab here shows `chat`.
    pub fn shows_chat(&self, chat: &Entity<glint_agent_ui::agent::AgentView>, cx: &App) -> bool {
        self.items_of::<AgentItem>(cx)
            .iter()
            .any(|item| item.read(cx).tool() == chat)
    }

    /// The ids of the chats shown here, and the one in front of the island in focus (else
    /// in front of the active editor island).
    pub(crate) fn chats_here(&self, cx: &App) -> (Option<EntityId>, Vec<EntityId>) {
        let shown: Vec<EntityId> = self
            .items_of::<AgentItem>(cx)
            .iter()
            .map(|item| item.read(cx).tool().entity_id())
            .collect();
        let front = |pane: Option<Entity<super::Pane>>| {
            let pane = pane?;
            let item = pane.read(cx).active_item()?.to_any_entity();
            let chat = item.downcast::<AgentItem>().ok()?;
            Some(chat.read(cx).tool().entity_id())
        };
        let selected = front(self.island_pane(self.last_island))
            .or_else(|| front(Some(self.active_pane().clone())));
        (selected, shown)
    }
}
