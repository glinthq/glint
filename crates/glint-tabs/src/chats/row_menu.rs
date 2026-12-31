//! A chat's row menu in Chats. A right click on a row, or its "…", opens it.
//!
//! - **Every chat** with a conversation: Rename… and Move to Trash (Archive for Codex). A
//!   rename is the agent's own (Claude Code's `/rename`, Codex's thread name), so its other
//!   apps see it too. An ACP agent keeps its chats itself: neither.
//! - **Pin** (the owner, 2026-12-29: as in Claude), or Unpin, first, for every chat of any
//!   agent once it has a conversation: it goes to the end of the Pinned part.
//! - **An open chat** also: Close Chat when this window shows it. It goes to the Trash closed
//!   first, its conversation then moved. A chat another window shows, or one its agent is
//!   working in, says why it waits.
//! - **A project's main chat**: Close Chat, Start Over… and Open Project Memory.
//! - **A worktree chat** also: Open in New Window, Reveal, Copy Path and Remove Worktree…. Merge
//!   and the pull request stay in the chat and its Changes. While its pull request is open, the
//!   rows of its checks come first: Fix CI, Auto-Fix CI (ticked while on), and Merge When Ready… or
//!   Cancel Auto-Merge.
//! - **A worktree chat to the Trash** takes its worktree with it, asked first when something
//!   would be lost: the question is a chat's card. An open chat asks in its own; a past one in
//!   the chat in front when it is of the same project, else in a new chat there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glint_agent::Agent;
use glint_agent::codex;
use glint_agent::history::{self, SessionSummary};
use glint_agent::remote_chat::Record;
use glint_agent_ui::agent::chats_list::{self, Item, Row};
use glint_agent_ui::agent::{AgentEvent, AgentView, ChecksRow, Remover, to_the_trash, trash};
use glint_l10n::{en, tr, translate};
use glint_ui::menu::{danger_row, dimmed_row, fit_menu, plain_row};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, Pixels, Point, Subscription,
    Window, px,
};

use super::{ChatsList, ChatsRequest};
use glint_base::open_menu::{OpenMenu, room};

/// A row, known by the chat it shows rather than by where it is: the list reorders as chats
/// change state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowKey {
    /// An open chat.
    Live(EntityId),
    /// A past chat: its agent's session.
    Past { agent: Agent, id: String },
    /// The main chat of this project, not opened in this run.
    Main(PathBuf),
}

impl RowKey {
    /// The key of `row`.
    pub(super) fn of(row: &Row) -> Self {
        match &row.item {
            Item::Live(chat) => RowKey::Live(chat.entity_id()),
            Item::Past(summary) => RowKey::Past {
                agent: summary.agent,
                id: summary.id.clone(),
            },
            Item::Main(project) => RowKey::Main(project.clone()),
        }
    }
}

/// What a command of a row's menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowActionKind {
    /// Close Chat: closes it in this window.
    Close,
    /// Start Over…: an empty conversation for the project's main chat, asked first.
    StartOver,
    /// Open Project Memory: the project's `.glint/memory.md` in the editor.
    OpenMemory,
    /// Pin: to the end of the Pinned part.
    Pin,
    /// Unpin: back among the others.
    Unpin,
    /// Rename…: the row's title becomes a field.
    Rename,
    /// Move to Trash, or Archive for a Codex chat.
    Trash,
    /// The worktree as a project of its own, in a new window.
    OpenInNewWindow,
    /// The worktree's folder in the system's file manager.
    Reveal,
    /// The worktree's folder, copied.
    CopyPath,
    /// Remove Worktree…, asked first when something would be lost.
    RemoveWorktree,
    /// Fix CI: the pull request's failed checks go to the agent.
    FixChecks,
    /// Auto-Fix CI, on or off for the chat.
    ToggleAutoFix,
    /// Merge When Ready…: the chat's merge card.
    MergePullRequest,
    /// Cancel Auto-Merge.
    CancelAutoMerge,
}

impl RowActionKind {
    /// The group the command is drawn in; a line parts one group from the next.
    fn group(self) -> u8 {
        match self {
            RowActionKind::Close => 0,
            RowActionKind::Pin
            | RowActionKind::Unpin
            | RowActionKind::Rename
            | RowActionKind::Trash
            | RowActionKind::StartOver
            | RowActionKind::OpenMemory => 1,
            RowActionKind::FixChecks
            | RowActionKind::ToggleAutoFix
            | RowActionKind::MergePullRequest
            | RowActionKind::CancelAutoMerge => 2,
            RowActionKind::OpenInNewWindow | RowActionKind::Reveal | RowActionKind::CopyPath => 3,
            RowActionKind::RemoveWorktree => 4,
        }
    }
}

/// A command of a row's menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAction {
    /// What it does.
    pub kind: RowActionKind,
    /// What it says, in English: drawn in the interface's language.
    pub label: String,
    /// Why it cannot act now: it is dimmed, and this shows on hover.
    pub dimmed: Option<String>,
    /// It removes something (in the error color).
    pub destructive: bool,
    /// Ticked at the right (Auto-Fix CI while it is on).
    pub ticked: bool,
}

/// The row menu's state in the window.
pub(super) struct RowMenu {
    /// The row whose menu is open, and where.
    open: Option<(RowKey, Point<Pixels>)>,
    /// The menu itself, made when `open` is first drawn.
    shown: Option<Shown>,
    /// The row being renamed, its field, and what hears the field's Enter.
    renaming: Option<(RowKey, Entity<InputState>, Subscription)>,
    /// How a Claude Code chat's conversation leaves.
    remover: Remover,
    /// The worktree chats on their way to the Trash, by session, each with what hears the
    /// chat that asks about it.
    watching: HashMap<String, Subscription>,
}

/// A row's menu on the screen.
struct Shown {
    key: RowKey,
    position: Point<Pixels>,
    menu: OpenMenu,
}

impl Default for RowMenu {
    fn default() -> Self {
        Self {
            open: None,
            shown: None,
            renaming: None,
            watching: HashMap::new(),
            remover: to_the_trash(),
        }
    }
}

/// Whether `agent` lets Glint rename its chats and move them away: Claude Code and Codex do;
/// an ACP agent keeps its chats itself.
fn keeps_names(agent: Agent) -> bool {
    matches!(agent, Agent::Claude | Agent::Codex)
}

/// Move to Trash, as the system calls it, for a Claude Code chat; Archive for a Codex one:
/// Codex keeps an archived thread, and brings it back. What there is here of a chat on another
/// machine is Glint's own (`there`): it goes to the Trash.
fn trash_label(agent: Agent, there: bool, platform: glint_theme::Platform) -> String {
    match agent {
        _ if there => platform.move_to_trash_label().to_owned(),
        Agent::Claude => platform.move_to_trash_label().to_owned(),
        Agent::Codex | Agent::Cursor | Agent::Added(_) => en!("Archive").to_owned(),
    }
}

impl ChatsList {
    /// The list's rows as drawn.
    fn drawn_rows(&mut self, cx: &mut Context<Self>) -> Vec<Row> {
        self.sections(cx)
            .into_iter()
            .flat_map(|section| section.rows)
            .collect()
    }

    /// The row drawn for `key`, if it is still listed.
    fn row_of_key(&mut self, key: &RowKey, cx: &mut Context<Self>) -> Option<Row> {
        self.drawn_rows(cx)
            .into_iter()
            .find(|row| RowKey::of(row) == *key)
    }

    /// The commands of the menu of the row at `index`, as drawn.
    pub fn row_actions(&mut self, index: usize, cx: &mut Context<Self>) -> Vec<RowAction> {
        match self.drawn_rows(cx).get(index) {
            Some(row) => self.actions_of(row, cx),
            None => Vec::new(),
        }
    }

    /// The commands of `row`'s menu, each dimmed with why when it cannot act now.
    pub(super) fn actions_of(&self, row: &Row, cx: &App) -> Vec<RowAction> {
        let platform = glint_theme::platform(cx);
        let action = |kind, label: &str, dimmed: Option<String>, destructive| RowAction {
            kind,
            label: label.to_owned(),
            dimmed,
            destructive,
            ticked: false,
        };
        let mut actions = Vec::new();
        // The project's main chat keeps its name and its place: neither Rename nor the Trash.
        if let Some(main) = &row.main {
            if let Item::Live(chat) = &row.item
                && self.closes(chat, cx)
            {
                actions.push(action(RowActionKind::Close, en!("Close Chat"), None, false));
            }
            if !main.is_new {
                actions.push(action(
                    RowActionKind::StartOver,
                    en!("Start Over…"),
                    None,
                    false,
                ));
            }
            actions.push(action(
                RowActionKind::OpenMemory,
                en!("Open Project Memory"),
                None,
                false,
            ));
            return actions;
        }
        match &row.item {
            Item::Main(_) => {}
            Item::Live(chat) => {
                let closes = self.closes(chat, cx);
                if closes {
                    actions.push(action(RowActionKind::Close, en!("Close Chat"), None, false));
                }
                let view = chat.read(cx);
                let agent = view.agent();
                actions.extend(self.pin_action(row, cx));
                // A terminal chat keeps its name in Glint alone: there is no conversation to rename
                // or to move to the Trash.
                if view.is_terminal() {
                    actions.push(action(RowActionKind::Rename, en!("Rename…"), None, false));
                } else if keeps_names(agent) && view.known_session().is_some() {
                    actions.push(action(RowActionKind::Rename, en!("Rename…"), None, false));
                    // It goes closed first: another window showing it would keep a chat whose
                    // conversation is in the Trash.
                    let elsewhere = glint_base::windows::windows_showing(chat, cx)
                        > usize::from(self.shown.contains(&chat.entity_id()));
                    let dimmed = if elsewhere {
                        Some(en!("Another window shows this chat. Close it there first.").into())
                    } else {
                        view.trash_blocked()
                    };
                    actions.push(action(
                        RowActionKind::Trash,
                        &trash_label(agent, view.session().there().is_some(), platform),
                        dimmed,
                        false,
                    ));
                }
                // Its pull request's checks, in words that do not name the pull request, which the
                // chat's bar does.
                for (row, ticked, dimmed) in view.checks_rows() {
                    let (kind, label) = match row {
                        ChecksRow::FixChecks => (RowActionKind::FixChecks, en!("Fix CI")),
                        ChecksRow::ToggleAutoFix => {
                            (RowActionKind::ToggleAutoFix, en!("Auto-Fix CI"))
                        }
                        ChecksRow::MergeWhenReady => {
                            (RowActionKind::MergePullRequest, en!("Merge When Ready…"))
                        }
                        ChecksRow::CancelAutoMerge => {
                            (RowActionKind::CancelAutoMerge, en!("Cancel Auto-Merge"))
                        }
                    };
                    actions.push(RowAction {
                        ticked,
                        ..action(kind, label, dimmed, false)
                    });
                }
                // What can be done with its worktree outside the chat.
                let kinds = [
                    RowActionKind::OpenInNewWindow,
                    RowActionKind::Reveal,
                    RowActionKind::CopyPath,
                    RowActionKind::RemoveWorktree,
                ];
                if let Some(rows) = view.worktree_rows(platform) {
                    actions.extend(kinds.into_iter().zip(rows).map(|(kind, row)| RowAction {
                        kind,
                        label: row.label,
                        dimmed: row.dimmed,
                        destructive: row.destructive,
                        ticked: row.ticked,
                    }));
                }
            }
            Item::Past(summary) => {
                actions.extend(self.pin_action(row, cx));
                if keeps_names(summary.agent) {
                    actions.push(action(RowActionKind::Rename, en!("Rename…"), None, false));
                    actions.push(action(
                        RowActionKind::Trash,
                        &trash_label(summary.agent, summary.machine.is_some(), platform),
                        None,
                        false,
                    ));
                }
            }
        }
        actions
    }

    /// Opens the menu of the row at `index` at `position`; the keyboard stays where it is
    /// (tests and scenes).
    pub fn open_row_menu(&mut self, index: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(row) = self.drawn_rows(cx).get(index) {
            self.want_menu_of(RowKey::of(row), position, cx);
        }
    }

    /// Opens the menu of the row of `key` at `position` with the keyboard in it (a right
    /// click, its "…").
    pub(super) fn open_menu_of(
        &mut self,
        key: RowKey,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.want_menu_of(key, position, cx);
        self.sync_row_menu(window, cx);
        if let Some(shown) = &self.row_menu.shown {
            shown.menu.take_keyboard(window, cx);
        }
    }

    /// The menu of the row of `key` is to be open at `position`, when it has commands.
    fn want_menu_of(&mut self, key: RowKey, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(row) = self.row_of_key(&key, cx) else {
            return;
        };
        if self.actions_of(&row, cx).is_empty() {
            return;
        }
        self.row_menu.open = Some((key, position));
        cx.notify();
    }

    /// Whether a row's menu is open.
    pub fn row_menu_open(&self) -> bool {
        self.row_menu.open.is_some()
    }

    /// Whether the menu of the row of `key` is open: its controls stay in sight.
    pub(super) fn row_menu_open_on(&self, key: &RowKey) -> bool {
        self.row_menu
            .open
            .as_ref()
            .is_some_and(|(open, _)| open == key)
    }

    /// Closes the row's menu.
    pub(super) fn close_row_menu(&mut self, cx: &mut Context<Self>) {
        if self.row_menu.open.take().is_some() {
            cx.notify();
        }
    }

    /// Runs `kind` of the menu of the row at `index`, as a click on it does. A command the
    /// row does not offer, or one dimmed now, does nothing.
    pub fn run_row_action(
        &mut self,
        index: usize,
        kind: RowActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.drawn_rows(cx).get(index).cloned() {
            self.run_on(&row, kind, window, cx);
        }
    }

    /// Runs `kind` of `row`'s menu.
    fn run_on(
        &mut self,
        row: &Row,
        kind: RowActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_menu.open = None;
        let offered = self
            .actions_of(row, cx)
            .into_iter()
            .any(|action| action.kind == kind && action.dimmed.is_none());
        if !offered {
            cx.notify();
            return;
        }
        match (&row.item, kind) {
            (_, RowActionKind::StartOver | RowActionKind::OpenMemory) => {
                if let Some(project) = row.main.as_ref().map(|main| main.project.clone()) {
                    let request = match kind {
                        RowActionKind::StartOver => ChatsRequest::StartMainOver { project },
                        _ => ChatsRequest::OpenMemory { project },
                    };
                    self.ask(request, cx);
                }
            }
            (Item::Live(chat), RowActionKind::Close) => self.ask(
                ChatsRequest::Close {
                    chat: chat.clone(),
                    keep: true,
                },
                cx,
            ),
            (_, RowActionKind::Pin) => self.pin_row(row, None, cx),
            (_, RowActionKind::Unpin) => self.unpin_row(row, cx),
            (_, RowActionKind::Rename) => self.start_rename(row, window, cx),
            (Item::Live(chat), RowActionKind::Trash) => self.trash_open(chat, window, cx),
            (Item::Past(summary), RowActionKind::Trash) => {
                self.trash_past(row, summary, window, cx)
            }
            (Item::Live(chat), RowActionKind::OpenInNewWindow) => {
                chat.update(cx, |chat, cx| chat.open_worktree_in_new_window(cx))
            }
            (Item::Live(chat), RowActionKind::Reveal) => {
                chat.update(cx, |chat, cx| chat.reveal_worktree(cx))
            }
            (Item::Live(chat), RowActionKind::CopyPath) => {
                chat.update(cx, |chat, cx| chat.copy_worktree_path(cx))
            }
            // It asks in the chat's card: the chat comes to the front for it.
            (Item::Live(chat), RowActionKind::RemoveWorktree) => {
                self.show(chat, cx);
                chat.update(cx, |chat, cx| chat.ask_remove_worktree(cx));
            }
            (Item::Live(chat), RowActionKind::FixChecks) => {
                chat.update(cx, |chat, cx| chat.run_checks_row(ChecksRow::FixChecks, cx))
            }
            (Item::Live(chat), RowActionKind::ToggleAutoFix) => chat.update(cx, |chat, cx| {
                chat.run_checks_row(ChecksRow::ToggleAutoFix, cx)
            }),
            // The merge card is the chat's: the chat comes to the front for it.
            (Item::Live(chat), RowActionKind::MergePullRequest) => {
                self.show(chat, cx);
                chat.update(cx, |chat, cx| {
                    chat.run_checks_row(ChecksRow::MergeWhenReady, cx)
                });
            }
            (Item::Live(chat), RowActionKind::CancelAutoMerge) => chat.update(cx, |chat, cx| {
                chat.run_checks_row(ChecksRow::CancelAutoMerge, cx)
            }),
            _ => {}
        }
        cx.notify();
    }

    // ----- renaming -----

    /// Turns `row`'s title into a field with the title in it, selected.
    fn start_rename(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let title = super::list::title_text(row, glint_ui::locale(cx));
        let field = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let subscription =
            cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.finish_rename(window, cx);
                }
            });
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        self.row_menu.renaming = Some((RowKey::of(row), field, subscription));
        cx.notify();
    }

    /// The field of the row being renamed.
    pub fn renaming_field(&self) -> Option<Entity<InputState>> {
        self.row_menu
            .renaming
            .as_ref()
            .map(|(_, field, _)| field.clone())
    }

    /// Whether `row` is the one being renamed.
    pub(super) fn is_renaming(&self, row: &RowKey) -> bool {
        self.row_menu
            .renaming
            .as_ref()
            .is_some_and(|(key, _, _)| key == row)
    }

    /// Ends a rename whose row is not among `drawn` any more: nothing is renamed.
    pub(super) fn drop_rename_without_row(&mut self, mut drawn: impl Iterator<Item = RowKey>) {
        let gone = self
            .row_menu
            .renaming
            .as_ref()
            .is_some_and(|(key, _, _)| !drawn.any(|drawn| drawn == *key));
        if gone {
            self.row_menu.renaming = None;
        }
    }

    /// Esc in the field: the title stays.
    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.row_menu.renaming.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Enter in the field: the chat takes the name typed.
    pub fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, field, _)) = self.row_menu.renaming.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        cx.notify();
        let title = field.read(cx).value().trim().to_string();
        let Some(row) = self.row_of_key(&key, cx) else {
            return;
        };
        if title.is_empty() || (!row.untitled && title == row.title) {
            return;
        }
        match &row.item {
            Item::Live(chat) => self.rename_open(chat, &title, cx),
            Item::Main(_) => {}
            Item::Past(summary) => {
                let project = row
                    .project
                    .clone()
                    .unwrap_or_else(|| summary.folder.clone());
                self.rename_past(summary, &project, &title, cx)
            }
        }
    }

    /// Renames an open chat: its row and its tab say so at once.
    fn rename_open(&mut self, chat: &Entity<AgentView>, title: &str, cx: &mut Context<Self>) {
        if chat.read(cx).is_terminal() {
            chat.update(cx, |chat, cx| chat.show_renamed(title, cx));
            return;
        }
        let Some(summary) = chat.read(cx).summary() else {
            return;
        };
        if rename_there(&summary, title) {
            chat.update(cx, |chat, cx| chat.show_renamed(title, cx));
            return;
        }
        match summary.agent {
            Agent::Claude => match history::rename(&summary, title) {
                Ok(()) => chat.update(cx, |chat, cx| chat.show_renamed(title, cx)),
                Err(error) => self.say_rename_failed(&error.to_string(), cx),
            },
            // Codex names its threads itself: the chat shows the name at once and takes the
            // old one back if Codex refuses.
            Agent::Codex => {
                let old = chat.read(cx).title();
                chat.update(cx, |chat, cx| chat.show_renamed(title, cx));
                let chat = chat.downgrade();
                let renamed = codex_rename(&summary, title, &summary.folder, cx);
                cx.spawn(async move |this, cx| {
                    let Err(error) = renamed.await else { return };
                    this.update(cx, |this, cx| {
                        if let (Some(chat), Some(old)) = (chat.upgrade(), old) {
                            chat.update(cx, |chat, cx| chat.show_renamed(&old, cx));
                        }
                        this.say_rename_failed(&error.to_string(), cx);
                    })
                    .ok();
                })
                .detach();
            }
            Agent::Cursor | Agent::Added(_) => {}
        }
    }

    /// Renames a past chat of `project`: its row says so at once.
    fn rename_past(
        &mut self,
        summary: &SessionSummary,
        project: &Path,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let chats = self.projects.read(project).cloned();
        let show = |chats: &Option<Entity<glint_agent_ui::agent::FolderChats>>,
                    title: &str,
                    cx: &mut App| {
            if let Some(chats) = chats {
                chats.update(cx, |chats, cx| {
                    chats.show_renamed(summary.agent, &summary.id, title, cx)
                });
            }
        };
        if rename_there(summary, title) {
            show(&chats, title, cx);
            return;
        }
        match summary.agent {
            Agent::Claude => match history::rename(summary, title) {
                Ok(()) => show(&chats, title, cx),
                Err(error) => self.say_rename_failed(&error.to_string(), cx),
            },
            Agent::Codex => {
                show(&chats, title, cx);
                let renamed = codex_rename(summary, title, project, cx);
                let (old, agent, id) = (summary.title.clone(), summary.agent, summary.id.clone());
                cx.spawn(async move |this, cx| {
                    let Err(error) = renamed.await else { return };
                    this.update(cx, |this, cx| {
                        if let Some(chats) = chats {
                            chats.update(cx, |chats, cx| chats.show_renamed(agent, &id, &old, cx));
                        }
                        this.say_rename_failed(&error.to_string(), cx);
                    })
                    .ok();
                })
                .detach();
            }
            Agent::Cursor | Agent::Added(_) => {}
        }
    }

    /// Says that a rename failed, and why.
    fn say_rename_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let said = tr!(locale, "Cannot rename the chat: {error}", error = error);
        self.say_note(said, true, cx);
    }

    // ----- to the Trash -----

    /// Removes chats' conversations with `remover` instead of moving them to the Trash
    /// (tests).
    pub fn set_remover(&mut self, remover: Remover) {
        self.row_menu.remover = remover;
    }

    /// An open chat to the Trash. One in a worktree Glint made, still there, asks in its own
    /// card first, as Remove Worktree… does; it closes here once its worktree and
    /// conversation are gone. Any other closes here first, with nothing kept for ⇧⌘T, and its
    /// conversation then goes: a worktree made elsewhere, or gone already, is not touched.
    fn trash_open(
        &mut self,
        chat: &Entity<AgentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = chat.read(cx);
        let Some(summary) = view.summary() else {
            return;
        };
        let project = view.root().map(Path::to_path_buf);
        let asks = view.worktree_ended().is_none()
            && (summary.machine.is_some()
                || view
                    .chat_worktree()
                    .is_some_and(|worktree| worktree.made_by_glint && worktree.path.exists()));
        if asks {
            self.show(chat, cx);
            self.trash_in(chat, summary, project, true, window, cx);
            return;
        }
        self.close_trashed(chat, cx);
        self.remove_conversation(summary, project, cx);
    }

    /// A past chat of `row` to the Trash. One of a worktree that is still there asks first in a
    /// chat of its project: the chat in front when it is of that project, else a new chat there.
    // One stat of the chat's folder on the user's click, to word the menu item.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    fn trash_past(
        &mut self,
        row: &Row,
        summary: &SessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = row
            .project
            .clone()
            .unwrap_or_else(|| summary.folder.clone());
        // A worktree that is gone has nothing to ask about, and no chat is made for it. Whether one
        // on another machine is, only that machine says.
        let gone = summary.branch.is_none() || !summary.folder.exists();
        if summary.machine.is_none() && gone {
            self.remove_conversation(summary.clone(), Some(project), cx);
            return;
        }
        let in_front = self.selected.and_then(|selected| {
            chats_list::chats(cx)
                .read(cx)
                .live()
                .into_iter()
                .find(|chat| chat.entity_id() == selected)
        });
        match in_front.filter(|chat| chat.read(cx).root() == Some(project.as_path())) {
            Some(asking) => {
                self.trash_in(&asking, summary.clone(), Some(project), false, window, cx)
            }
            // The window opens a chat there, and has it ask ([`Self::trash_in`]).
            None => self.ask(
                ChatsRequest::TrashInNewChat {
                    summary: summary.clone(),
                    project,
                },
                cx,
            ),
        }
    }

    /// Has `asking` move `summary`'s conversation to the Trash with its worktree, asked in its
    /// card when something would be lost, and hears how it ended: the row leaves the list of
    /// `project`, `asking` closes here when it is the chat that went (`closes`), and a failure is
    /// said in a toast.
    pub fn trash_in(
        &mut self,
        asking: &Entity<AgentView>,
        summary: SessionSummary,
        project: Option<PathBuf>,
        closes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = summary.id.clone();
        let heard = id.clone();
        let subscription = cx.subscribe_in(
            asking,
            window,
            move |this, chat, event: &AgentEvent, _window, cx| {
                let (summary, failed) = match event {
                    AgentEvent::ChatTrashed(summary) => (summary, None),
                    AgentEvent::ChatTrashFailed { summary, error } => (summary, Some(&**error)),
                    _ => return,
                };
                if summary.id != heard {
                    return;
                }
                this.row_menu.watching.remove(&heard);
                this.conversation_went(summary, project.as_deref(), failed, cx);
                if closes && failed.is_none() && this.closes(chat, cx) {
                    this.close_trashed(chat, cx);
                }
            },
        );
        self.row_menu.watching.insert(id, subscription);
        // The conversation leaves as every one from this window does.
        let remover = self.row_menu.remover.clone();
        asking.update(cx, |chat, cx| {
            chat.set_remover(remover);
            chat.trash_with_worktree(summary, cx);
        });
    }

    /// Closes `chat` here as it goes to the Trash: nothing is kept for ⇧⌘T, its conversation
    /// being in the Trash.
    fn close_trashed(&mut self, chat: &Entity<AgentView>, cx: &mut Context<Self>) {
        self.ask(
            ChatsRequest::Close {
                chat: chat.clone(),
                keep: false,
            },
            cx,
        );
    }

    /// `chat` in front of its window, for a card it asks in.
    fn show(&mut self, chat: &Entity<AgentView>, cx: &mut Context<Self>) {
        self.ask(
            ChatsRequest::Show {
                chat: chat.clone(),
                find: None,
            },
            cx,
        );
    }

    /// `summary`'s conversation went: its row leaves the list of `project`. When it could not go,
    /// `failed` is why, and a toast says it.
    fn conversation_went(
        &mut self,
        summary: &SessionSummary,
        project: Option<&Path>,
        failed: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(why) = failed {
            self.say_trash_failed(summary, why, cx);
        } else {
            glint_agent_ui::agent::pins::unpin(summary.agent, &summary.id, cx);
            if let Some(chats) = project.and_then(|project| self.projects.read(project).cloned()) {
                chats.update(cx, |chats, cx| chats.forget(summary.agent, &summary.id, cx));
            }
        }
        cx.notify();
    }

    /// Says that the chat `summary` could not go to the Trash (or be archived), and why.
    fn say_trash_failed(&mut self, summary: &SessionSummary, error: &str, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let trashed = summary.agent == Agent::Claude || summary.machine.is_some();
        let said = match trashed {
            // Each system's name for it.
            true if glint_theme::platform(cx).is_windows() => tr!(
                locale,
                "Cannot move the chat to the Recycle Bin: {error}",
                error = error
            ),
            true => tr!(
                locale,
                "Cannot move the chat to the Trash: {error}",
                error = error
            ),
            false => tr!(locale, "Cannot archive the chat: {error}", error = error),
        };
        self.say_note(said, true, cx);
    }

    /// Moves `summary`'s conversation, of a chat of `project`, to the Trash (or archives it), in
    /// the background.
    fn remove_conversation(
        &mut self,
        summary: SessionSummary,
        project: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let remover = self.row_menu.remover.clone();
        let codex = super::projects::programs(cx).0.unwrap_or_default();
        let folder = project.as_deref().unwrap_or(&summary.folder);
        let gone = trash(summary.clone(), folder, codex, remover, cx);
        cx.spawn(async move |this, cx| {
            let failed = gone.await.err().map(|error| error.to_string());
            this.update(cx, |this, cx| {
                this.conversation_went(&summary, project.as_deref(), failed.as_deref(), cx)
            })
            .ok();
        })
        .detach();
    }

    // ----- drawing -----

    /// The open row menu, over everything, where it was opened.
    pub(super) fn render_row_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_row_menu(window, cx);
        self.row_menu
            .shown
            .as_ref()
            .map(|shown| shown.menu.at(shown.position))
    }

    /// Makes the menu on the screen follow `open`: builds it, or closes the one that is no
    /// longer open (its row may be gone).
    fn sync_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = match self.row_menu.open.clone() {
            Some((key, _)) => self.row_of_key(&key, cx),
            None => None,
        };
        if row.is_none() {
            self.row_menu.open = None;
        }
        let same = match (&self.row_menu.shown, &self.row_menu.open) {
            (Some(shown), Some((key, position))) => {
                shown.key == *key && shown.position == *position
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(shown) = self.row_menu.shown.take() {
            shown.menu.close(window, cx);
        }
        let (Some((key, position)), Some(row)) = (self.row_menu.open.clone(), row) else {
            return;
        };
        // As the chat stands when the menu opens.
        let actions = self.actions_of(&row, cx);
        let locale = glint_ui::locale(cx);
        let list = cx.entity().downgrade();
        let menu = OpenMenu::new(
            window,
            cx,
            |menu, before, window, _| {
                let mut menu = fit_menu(menu.min_w(px(200.)), room(window));
                let mut group = None;
                for (index, action) in actions.into_iter().enumerate() {
                    if group.is_some_and(|group| group != action.kind.group()) {
                        menu = menu.separator();
                    }
                    group = Some(action.kind.group());
                    let id = ("agents-row-menu-item", index);
                    // The system's word for its Trash is in a table of its own.
                    let label = translate(locale, &action.label);
                    let label = glint_l10n::platform_word(locale, label).to_string();
                    let item = match &action.dimmed {
                        Some(reason) => {
                            dimmed_row(id, label, translate(locale, reason).to_string())
                        }
                        None => {
                            let item = if action.destructive {
                                danger_row(id, label)
                            } else {
                                plain_row(id, label)
                            };
                            let (key, kind) = (key.clone(), action.kind);
                            item.on_click(before.then(&list, move |this, window, cx| {
                                this.row_menu.open = None;
                                if let Some(row) = this.row_of_key(&key, cx) {
                                    this.run_on(&row, kind, window, cx);
                                }
                                cx.notify();
                            }))
                        }
                    };
                    menu = menu.item(item.checked(action.ticked));
                }
                menu
            },
            |this: &mut Self, _| this.row_menu.open = None,
        );
        self.row_menu.shown = Some(Shown {
            key,
            position,
            menu,
        });
    }
}

/// Renames the chat `summary` if it is one on another machine: Glint keeps its name here.
fn rename_there(summary: &SessionSummary, title: &str) -> bool {
    let record = (summary.machine.is_some())
        .then(|| Record::of(&summary.path))
        .flatten();
    if let Some(record) = &record {
        record.rename(title);
    }
    record.is_some()
}

/// Renames Codex's thread of `summary` in the background (Codex names its threads itself).
fn codex_rename(
    summary: &SessionSummary,
    title: &str,
    cwd: &Path,
    cx: &mut Context<ChatsList>,
) -> gpui_kit::Task<std::io::Result<()>> {
    let program = super::projects::programs(cx).0.unwrap_or_default();
    let (id, title, cwd) = (summary.id.clone(), title.to_string(), cwd.to_path_buf());
    cx.background_spawn(async move { codex::history::rename(&program, &id, &title, &cwd) })
}
