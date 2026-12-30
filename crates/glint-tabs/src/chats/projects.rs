//! The projects Chats knows: the folders of open windows, the recent folders (`recent.json`), the
//! folders of the open chats and those listed before while the app runs. Each one's past chats are
//! a [`FolderChats`]: Claude Code's read from the disk, and Codex, Cursor and the added agents
//! asked, one folder at a time so that opening a window does not start every agent of every folder
//! at once. A folder that no longer exists is left out.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use glint_agent_ui::agent::FolderChats;
use glint_agent_ui::agent::chats_list;
use gpui_kit::{App, AppContext as _, Entity};

/// The known projects and what is read of each.
#[derive(Default)]
pub(super) struct Projects {
    /// The recent folders that exist, as read when the list was made or its window came back.
    recent: Vec<PathBuf>,
    /// Each known folder's past chats.
    chats: HashMap<PathBuf, Entity<FolderChats>>,
    /// The folders whose agents wait to be asked for their chats, the next first.
    to_ask: VecDeque<PathBuf>,
}

impl Projects {
    pub(super) fn new() -> Self {
        Self {
            recent: recent_folders(),
            ..Self::default()
        }
    }

    /// Reads the recent folders again (the window came back to the front).
    pub(super) fn reload_recent(&mut self) {
        self.recent = recent_folders();
    }

    /// Every known project: the open windows' first, then the recent folders, then the
    /// folders of the open chats, then those listed before; each once.
    pub(super) fn known(&self, cx: &mut App) -> Vec<PathBuf> {
        let live: Vec<PathBuf> = {
            let registry = chats_list::chats(cx);
            let chats = registry.read(cx);
            chats
                .live()
                .iter()
                .filter_map(|chat| chats.snapshot(chat)?.project.clone())
                .collect()
        };
        let mut known = Vec::new();
        let mut seen = HashSet::new();
        // A folder listed once stays listed while the app runs: closing its last chat does
        // not take its rows away.
        let listed: Vec<PathBuf> = self
            .chats
            .keys()
            .filter(|folder| folder.is_dir())
            .cloned()
            .collect();
        let candidates = glint_base::windows::open_roots(cx)
            .into_iter()
            .chain(self.recent.iter().cloned())
            .chain(live)
            .chain(listed);
        for folder in candidates {
            if seen.insert(canonical(&folder)) {
                known.push(folder);
            }
        }
        known
    }

    /// The past chats of `folder`: Claude Code's read from the disk the first time they are
    /// asked for; its other agents asked in turn. The second value is the folder's chats when
    /// they were made now: the list hears them.
    pub(super) fn chats_of(
        &mut self,
        folder: &Path,
        cx: &mut App,
    ) -> (Entity<FolderChats>, Option<Entity<FolderChats>>) {
        if let Some(chats) = self.chats.get(folder) {
            return (chats.clone(), None);
        }
        let (codex, cursor) = programs(cx);
        let owned = folder.to_path_buf();
        let chats = cx.new(|cx| FolderChats::new(owned, codex, cursor, cx));
        self.chats.insert(folder.to_path_buf(), chats.clone());
        self.to_ask.push_back(folder.to_path_buf());
        self.ask_next(cx);
        (chats.clone(), Some(chats))
    }

    /// The past chats read so far of `folder`, if it was asked about.
    pub(super) fn read(&self, folder: &Path) -> Option<&Entity<FolderChats>> {
        self.chats.get(folder)
    }

    /// Asks the agents of the next folder in turn for its chats, unless a folder's agents are
    /// being asked now.
    pub(super) fn ask_next(&mut self, cx: &mut App) {
        if self.chats.values().any(|chats| chats.read(cx).asking()) {
            return;
        }
        let Some(folder) = self.to_ask.pop_front() else {
            return;
        };
        let Some(chats) = self.chats.get(&folder).cloned() else {
            return;
        };
        let (codex, cursor) = programs(cx);
        chats.update(cx, |chats, cx| chats.ask_agents(codex, cursor, cx));
    }

    /// Asks `folder`'s agents again for its chats, in turn (a chat of an agent other than
    /// Claude Code ended there: it is a past chat now).
    pub(super) fn ask_again(&mut self, folder: &Path, cx: &mut App) {
        if self.chats.contains_key(folder) && !self.to_ask.iter().any(|known| known == folder) {
            self.to_ask.push_back(folder.to_path_buf());
        }
        self.ask_next(cx);
    }

    /// Reads every known folder's Claude Code chats again from the disk, behind the list.
    pub(super) fn read_again(&mut self, cx: &mut App) {
        for chats in self.chats.values() {
            chats.update(cx, |chats, cx| chats.read_again(cx));
        }
    }
}

/// The recent folders that exist.
fn recent_folders() -> Vec<PathBuf> {
    glint_base::persistence::load_recent()
        .into_iter()
        .map(|recent| recent.path)
        .filter(|path| path.is_dir())
        .collect()
}

/// Codex's and Cursor's binaries, as the settings name them (empty: find them).
pub(super) fn programs(cx: &App) -> (Option<String>, Option<String>) {
    let settings = glint_base::config::settings(cx);
    let glint = &settings.glint;
    (
        Some(glint.agent_codex_path.clone().unwrap_or_default()),
        Some(glint.agent_cursor_path.clone().unwrap_or_default()),
    )
}

/// `path` with its links resolved (`~/p` and `/Users/me/p/` are one folder).
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
