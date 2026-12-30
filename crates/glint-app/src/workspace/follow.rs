//! Following the agent through its files, the window's side.
//!
//! A chat that follows its agent asks its window to open each new step's file
//! ([`Request::FollowAgent`](glint_base::item::Request::FollowAgent)). The window opens it as a
//! preview tab in the editor group it last used for a file (beside the chat, when that group
//! is the chat's own), at the step's line, and leaves the keyboard where it was.
//!
//! The person's own move stops it: typing in an editor or moving its caret by hand, or
//! picking another tab in the group the files open in. The chats that follow in this window
//! stop, and the info bar says "Stopped following the agent" for [`NOTE_SHOWN`]. What the
//! agent or the app does to an editor is no move: a file the agent wrote read in again (its
//! text changes, and it stays unchanged on disk), a gutter or an outline refreshed (the caret
//! stays), following's own jump to a step's line.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use glint_agent_ui::agent::AgentView;
use glint_platform::num::saturate;
use glint_text::RopeExt as _;
use gpui_kit::{App, Context, EntityId, Focusable as _, Task, WeakEntity, Window};

use super::Workspace;
use super::split::{Direction, PaneId};
use glint_base::item::OpenMode;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::AgentItem;

/// How long the info bar says that following stopped.
pub const NOTE_SHOWN: Duration = Duration::from_secs(3);

/// What the window knows of the chats that follow their agent into it.
#[derive(Default)]
pub(super) struct FollowState {
    /// The chats that opened a file here while following.
    chats: Vec<WeakEntity<AgentView>>,
    /// The editor group the last file opened in.
    pane: Option<PaneId>,
    /// The tab that file is in, and the line (0-based) it opened at.
    front: Option<(EntityId, u32)>,
    /// The info bar's "Stopped following the agent", while it shows.
    note: Option<Task<()>>,
    /// Each editor's text version and caret, as last seen while a chat followed: what
    /// changed since tells the person's move from the agent's.
    seen: HashMap<EntityId, (u64, usize)>,
}

impl Workspace {
    /// A following chat's step is about `path`: it opens as a preview tab at `line`
    /// (1-based), in the group this window last used for a file, the keyboard left where it
    /// was.
    pub(super) fn follow_agent(
        &mut self,
        chat: WeakEntity<AgentView>,
        path: &Path,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = chat.upgrade() else { return };
        if !view.read(cx).is_following() {
            return;
        }
        if !self
            .follow
            .chats
            .iter()
            .any(|known| known.entity_id() == view.entity_id())
        {
            self.follow.chats.push(chat);
        }
        let target = self.follow_target(view.entity_id(), window, cx);
        let row = line.map_or(0, |line| line.saturating_sub(1));
        let focused = window.focused(cx);
        let opened = self.open_path_in(
            path,
            OpenMode::Preview,
            Some((row, 0)),
            Some(target),
            window,
            cx,
        );
        // The keyboard stays in the chat's field (or wherever it was).
        if let Some(focused) = focused
            && window.focused(cx).as_ref() != Some(&focused)
        {
            window.focus(&focused, cx);
        }
        if let Some((pane, item)) = opened {
            self.follow.pane = Some(pane);
            self.follow.front = Some((item, row));
        }
        self.follow_baseline(cx);
        cx.notify();
    }

    /// Notes where every editor stands now: a later change is someone's move. Done when a
    /// chat here starts following, and after each file following opens.
    pub(super) fn follow_baseline(&mut self, cx: &App) {
        for editor in self.items_of::<EditorItem>(cx) {
            let at = editor_state(&editor, cx);
            self.follow.seen.insert(editor.entity_id(), at);
        }
    }

    /// The chats in this window that follow their agent.
    fn following_chats(&self, window: &Window, cx: &App) -> Vec<gpui_kit::Entity<AgentView>> {
        let here = window.window_handle();
        let mut chats: Vec<gpui_kit::Entity<AgentView>> = Vec::new();
        for item in self.items_of::<AgentItem>(cx) {
            let chat = item.read(cx).tool().clone();
            let read = chat.read(cx);
            if read.is_following()
                && read.acting_window() == Some(here)
                && !chats
                    .iter()
                    .any(|known| known.entity_id() == chat.entity_id())
            {
                chats.push(chat);
            }
        }
        chats
    }

    /// The editor group a followed file opens in: the one whose file tab was active last;
    /// with none, the active group. A group whose tab in front is the chat itself gets a
    /// group beside it, so the chat stays in sight.
    fn follow_target(
        &mut self,
        chat: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneId {
        let centre = self.center.panes();
        let last_file = self
            .recents
            .editors
            .iter()
            .rev()
            .find_map(|editor| self.pane_of(*editor, cx).filter(|id| centre.contains(id)));
        let target = last_file
            .or_else(|| {
                centre
                    .contains(&self.active_pane)
                    .then_some(self.active_pane)
            })
            .or_else(|| centre.first().copied())
            .unwrap_or(self.active_pane);
        let shows_chat = self.panes.get(&target).is_some_and(|pane| {
            pane.read(cx)
                .active_item()
                .and_then(|item| item.to_any_entity().downcast::<AgentItem>().ok())
                .is_some_and(|item| item.read(cx).tool().entity_id() == chat)
        });
        if shows_chat {
            self.pane_beside(target, Direction::Right, window, cx)
        } else {
            target
        }
    }

    /// Whether `item`'s event is the person's own move in an editor while a chat here
    /// follows its agent: it is a file tab with the keyboard, and since it was last seen its
    /// text changed into unsaved text (typing), or its caret moved with the text the same and
    /// not to where following put it. A text read in again from disk (the agent wrote the
    /// file) leaves it unchanged on disk, and a refresh moves no caret: neither is a move.
    pub(super) fn follow_moved_in_editor(
        &mut self,
        item: EntityId,
        window: &Window,
        cx: &App,
    ) -> bool {
        if self.following_chats(window, cx).is_empty() {
            self.follow.seen.clear();
            return false;
        }
        let Some(editor) = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|editor| editor.entity_id() == item)
        else {
            return false;
        };
        let (version, head) = editor_state(&editor, cx);
        let before = self.follow.seen.insert(item, (version, head));
        let editor = editor.read(cx);
        if !editor
            .editor()
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            return false;
        }
        // Not seen yet (the chat followed from its start): only unsaved text is a move.
        let Some((was_version, was_head)) = before else {
            return editor.document(cx).read(cx).is_dirty();
        };
        if version != was_version {
            return editor.document(cx).read(cx).is_dirty();
        }
        if head == was_head {
            return false;
        }
        match self.follow.front {
            Some((front, row)) if front == item => {
                let at = editor.document(cx).read(cx).text().offset_to_point(head);
                saturate::<u32>(at.row) != row || at.column != 0
            }
            _ => true,
        }
    }

    /// Whether the group the followed files open in now shows another tab than the one
    /// following put there: the person picked it.
    pub(super) fn follow_tab_picked(&self, pane: PaneId, cx: &App) -> bool {
        if self.follow.pane != Some(pane) {
            return false;
        }
        let Some((front, _)) = self.follow.front else {
            return false;
        };
        self.panes
            .get(&pane)
            .and_then(|pane| pane.read(cx).active_item().map(|item| item.item_id()))
            .is_some_and(|active| active != front)
    }

    /// The person moved: every chat that followed into this window stops, and the info bar
    /// says so for [`NOTE_SHOWN`] when one was following.
    pub fn stop_following(&mut self, window: &Window, cx: &mut Context<Self>) {
        let mut chats: Vec<_> = std::mem::take(&mut self.follow.chats)
            .into_iter()
            .filter_map(|chat| chat.upgrade())
            .collect();
        for chat in self.following_chats(window, cx) {
            if !chats
                .iter()
                .any(|known| known.entity_id() == chat.entity_id())
            {
                chats.push(chat);
            }
        }
        self.follow.front = None;
        self.follow.pane = None;
        self.follow.seen.clear();
        let mut stopped = false;
        for chat in chats {
            stopped |= chat.update(cx, |chat, cx| chat.stop_following(cx));
        }
        if !stopped {
            return;
        }
        let executor = cx.background_executor().clone();
        self.follow.note = Some(cx.spawn(async move |this, cx| {
            executor.timer(NOTE_SHOWN).await;
            this.update(cx, |this, cx| {
                this.follow.note = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Whether the info bar says "Stopped following the agent".
    pub fn follow_stopped_note(&self) -> bool {
        self.follow.note.is_some()
    }
}

/// An editor's text version and caret (a byte offset).
fn editor_state(editor: &gpui_kit::Entity<EditorItem>, cx: &App) -> (u64, usize) {
    let editor = editor.read(cx);
    let version = editor.document(cx).read(cx).version();
    let head = editor.editor().read(cx).selections().primary().head;
    (version, head)
}
