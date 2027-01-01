//! Chats, a tool of every window: every known project's chats, as the Agents window's left column
//! listed them.
//!
//! - **What it lists.** The open chats of every window and the known projects' past chats, one list
//!   by when the person last wrote in each ([`chats_list::order`]), with a search that also finds
//!   chats by what they say. The known projects are the open windows' folders, the recent folders
//!   and the folders of the open chats.
//! - **Pinned** ([`glint_agent_ui::agent::pins`]). The chats the person pinned stand above the
//!   others, in a part that folds: pinned from the row's menu or by dragging, and moved there
//!   only by dragging.
//! - **What a row does.** A row chosen opens its chat as a tab of the window: a live chat's tab
//!   comes to the front, a past chat is continued in a new tab. The window does it, asked
//!   with [`ChatsRequest`]; the list only says what was chosen.
//! - **Its window.** The window tells the list which chat is in front and which it shows
//!   ([`ChatsList::set_window_chats`]): the first is the row drawn selected, the others have
//!   × and Close Chat.

mod drag;
mod list;
mod picker;
mod projects;
mod row_menu;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::FolderChats;
use glint_agent_ui::agent::chat_search::{Scope, TextSearch, Transcripts};
use glint_agent_ui::agent::chats_list::{self, Item, Row, Section};
use glint_agent_ui::agent::pins::Part;
use glint_l10n::tr;
use glint_platform::num::step_round;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div,
};

pub use glint_base::item::ChatsRequest;
use glint_base::item::{ItemEvent, Request, TabIcon, TabItem};
use glint_base::notifications::Notification;
use glint_base::persistence::SerializedItem;
use glint_base::tool_id::ToolId;

pub use picker::{ChatInFront, PickProject, ProjectPicker, choices as project_choices};
pub use row_menu::{RowAction, RowActionKind};

/// How many past chats the list shows, newest first.
const PAST_LIMIT: usize = 200;

/// A live chat as the list last saw it.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    agent: glint_agent::Agent,
    folder: Option<PathBuf>,
    /// It has a session: once it ends, it is a past chat.
    session: bool,
}

impl Seen {
    fn of(snapshot: &chats_list::Snapshot) -> Self {
        Seen {
            agent: snapshot.agent,
            folder: snapshot.project.clone(),
            session: snapshot.session.is_some(),
        }
    }
}

/// The chats seen `before` and gone `now` that had a session: they are past chats now. A
/// new chat let go with nothing in it ended nothing.
fn ended<K: Eq + std::hash::Hash>(before: &HashMap<K, Seen>, now: &HashMap<K, Seen>) -> Vec<Seen> {
    before
        .iter()
        .filter(|(id, seen)| seen.session && !now.contains_key(id))
        .map(|(_, seen)| seen.clone())
        .collect()
}

/// The past chat `row`, as the main chat it is when a project's goes on in it; `None` for that of
/// the window's `own` project, which has the first row.
fn main_or_past(row: Row, own: Option<&std::path::Path>, cx: &App) -> Option<Row> {
    if !crate::main_chat::is_on(cx) {
        return Some(row);
    }
    let project = match &row.item {
        Item::Past(summary) => crate::main_chat::project_of_session(summary.agent, &summary.id, cx),
        _ => None,
    };
    match project {
        None => Some(row),
        Some(project) if Some(project.as_path()) == own => None,
        Some(project) => Some(Row {
            state: None,
            modified: row.modified,
            place: row.place,
            ..crate::main_chat::row(&project, cx)
        }),
    }
}

/// How often the ages in the list ("5m") change.
const AGES_GO: Duration = Duration::from_secs(60);

/// The Chats tool. See the [module docs](self).
pub struct ChatsList {
    /// The list's keyboard focus (⇧⌘A).
    focus: FocusHandle,
    /// The search field.
    query: Entity<InputState>,
    /// The search by what chats say.
    text: Entity<TextSearch>,
    /// More chats were found by their text than the list shows.
    found_more: bool,
    /// The known projects' past chats.
    projects: projects::Projects,
    /// The known projects as last looked at.
    known: Vec<PathBuf>,
    /// The projects a screenshot lists in place of the known ones.
    only: Option<Vec<PathBuf>>,
    /// The projects' past chats as worked out last (`None`: something they show changed).
    list: Option<Vec<Row>>,
    /// How many times the past chats were worked out.
    lists_made: usize,
    /// The live chats the list last saw: one gone ended.
    live_seen: HashMap<EntityId, Seen>,
    /// The row the arrows put the keyboard on.
    cursor: Option<usize>,
    /// A row's menu and its rename.
    row_menu: row_menu::RowMenu,
    /// The chat being dragged over the list, and where it would go.
    drag: drag::Drag,
    /// The chat in front of the window (the row drawn selected).
    selected: Option<EntityId>,
    /// The chats the window has tabs of (× and Close Chat).
    shown: Vec<EntityId>,
    /// The project of the window, whose main chat is the first row.
    main_project: Option<PathBuf>,
    /// Draws the list again once a minute, for the ages of its chats.
    clock: glint_ui::Clock,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for ChatsList {}

impl Focusable for ChatsList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ChatsList {
    /// A list of every known project's chats.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Esc closes a row's menu, or ends a rename with the title as it was, even
        // while the list sits in a side panel whose own Esc would take the key first.
        glint_ui::escape::register(cx.weak_entity(), window, cx, |this, window, cx| {
            if this.row_menu_open() {
                this.close_row_menu(cx);
                return true;
            }
            // In the search, it empties it first.
            if this.is_search_focused(window, cx) && !this.query.read(cx).value().is_empty() {
                this.query
                    .update(cx, |query, cx| query.set_value("", window, cx));
                this.searched_for(cx);
                return true;
            }
            let renaming = this
                .renaming_field()
                .is_some_and(|field| field.read(cx).focus_handle(cx).contains_focused(window, cx));
            if renaming {
                this.cancel_rename(window, cx);
            }
            renaming
        });
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!(glint_ui::locale(cx), "Search chats…"))
        });
        let text = cx.new(TextSearch::new);
        let registry = chats_list::chats(cx);
        let subscriptions = vec![
            cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.searched_for(cx);
                }
            }),
            // The chats found by their text come as they are read.
            cx.observe(&text, |_, _, cx| cx.notify()),
            // A chat came or went, or changed state: the list follows. A chat that ended is a
            // past chat now: Claude Code's are read again from the disk, and another agent's
            // folder is asked again.
            cx.observe(&registry, |this, registry, cx| {
                let live: HashMap<EntityId, Seen> = {
                    let chats = registry.read(cx);
                    chats
                        .live()
                        .iter()
                        .filter_map(|chat| {
                            let snapshot = chats.snapshot(chat)?;
                            Some((chat.entity_id(), Seen::of(snapshot)))
                        })
                        .collect()
                };
                let ended = ended(&this.live_seen, &live);
                if !ended.is_empty() {
                    this.projects.read_again(cx);
                }
                for chat in ended {
                    if let Some(folder) = chat.folder
                        && chat.agent != glint_agent::Agent::Claude
                    {
                        this.projects.ask_again(&folder, cx);
                    }
                }
                this.live_seen = live;
                this.refresh_known(cx);
                this.list_changed();
                cx.notify();
            }),
            // Back in front: folders were opened meanwhile, and chats ended elsewhere.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.projects.reload_recent();
                    this.refresh_known(cx);
                    this.projects.read_again(cx);
                }
            }),
        ];
        let this = Self {
            focus: cx.focus_handle(),
            query,
            text,
            found_more: false,
            projects: projects::Projects::new(),
            known: Vec::new(),
            only: None,
            list: None,
            lists_made: 0,
            live_seen: HashMap::new(),
            cursor: None,
            row_menu: row_menu::RowMenu::default(),
            drag: drag::Drag::default(),
            selected: None,
            shown: Vec::new(),
            main_project: None,
            clock: glint_ui::Clock::default(),
            _subscriptions: subscriptions,
        };
        // The folders of the open windows are read once this list is made: a window that
        // restores its layout makes it while that window's workspace is being updated.
        cx.defer_in(window, |this, _, cx| {
            this.refresh_known(cx);
            cx.notify();
        });
        this
    }

    /// What the window shows: the chat in front (`selected`) and the chats it has tabs of.
    /// The list draws again only when that changed.
    pub fn set_window_chats(
        &mut self,
        selected: Option<EntityId>,
        shown: Vec<EntityId>,
        cx: &mut Context<Self>,
    ) {
        if self.selected != selected || self.shown != shown {
            self.selected = selected;
            self.shown = shown;
            cx.notify();
        }
    }

    /// The project whose main chat comes first; `None`: the window has none.
    pub fn set_main_project(&mut self, project: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.main_project != project {
            self.main_project = project;
            self.list_changed();
            cx.notify();
        }
    }

    /// The chat drawn selected: the one in front of the window.
    pub fn selected(&self) -> Option<EntityId> {
        self.selected
    }

    /// Whether `chat` is closed from here: its row has × and Close Chat. The window has a tab of
    /// it, or none has: an agent started it, and it works in no tab.
    pub fn closes(&self, chat: &Entity<AgentView>, cx: &App) -> bool {
        self.shown.contains(&chat.entity_id())
            || (glint_agent_ui::agent::children::is_held(chat, cx)
                && glint_base::windows::windows_showing(chat, cx) == 0)
    }

    /// The search field.
    pub fn query(&self) -> &Entity<InputState> {
        &self.query
    }

    /// The search field takes the keyboard (`/history`, Past Chats).
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |query, cx| query.focus(window, cx));
        cx.notify();
    }

    /// Whether the list has the keyboard (not its search field).
    pub fn is_list_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The search says something else now: the search by text goes with it.
    fn searched_for(&mut self, cx: &mut Context<Self>) {
        let typed = self.query.read(cx).value().to_string();
        self.text.update(cx, |text, cx| text.set_query(&typed, cx));
        self.cursor = None;
        cx.notify();
    }

    /// Whether the search field has the keyboard.
    pub fn is_search_focused(&self, window: &Window, cx: &App) -> bool {
        self.query.read(cx).focus_handle(cx).is_focused(window)
    }

    /// The projects the list knows.
    pub fn known_projects(&self) -> &[PathBuf] {
        &self.known
    }

    /// Lists `projects` in place of the known ones (screenshots: what the sandbox knows from
    /// other scenes is not the scene's).
    pub fn show_projects(&mut self, projects: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.only = Some(projects);
        self.refresh_known(cx);
        cx.notify();
    }

    /// Looks at the known projects again: windows opened, folders were opened, chats came.
    fn refresh_known(&mut self, cx: &mut App) {
        let known = match &self.only {
            Some(only) => only.clone(),
            None => self.projects.known(cx),
        };
        if known != self.known {
            self.known = known;
            self.list_changed();
        }
    }

    /// Something the list shows changed: its past chats are gathered again when it is drawn
    /// next.
    fn list_changed(&mut self) {
        self.list = None;
    }

    // ----- the list -----

    /// The list as drawn: the open chats of every window and the known projects' past chats
    /// by their places, filtered by the search.
    pub fn sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let registry = chats_list::chats(cx);
        // What each live chat looked like as it last changed: the list does not read the
        // chats themselves, so a chat streaming its reply does not draw it again.
        let live: Vec<(Row, chats_list::Snapshot)> = {
            let chats = registry.read(cx);
            chats
                .live()
                .into_iter()
                .filter_map(|chat| {
                    let snapshot = chats.snapshot(&chat)?.clone();
                    Some((chats.row(&chat, &snapshot), snapshot))
                })
                .collect()
        };
        let own = self.main_project.clone();
        let is_own = |row: &Row| {
            row.main.is_some() && row.main.as_ref().map(|mark| &mark.project) == own.as_ref()
        };
        let mains = crate::main_chat::is_on(cx);
        let mut rows: Vec<Row> = live
            .iter()
            // A main chat's row is there before its first message: the window's own project's.
            .map(|(row, snapshot)| (snapshot.blank, row.clone()))
            .filter(|(blank, row)| match &row.main {
                Some(_) => mains && (!blank || is_own(row)),
                None => !blank,
            })
            .map(|(_, row)| Row {
                pinned: is_own(&row),
                ..row
            })
            .collect();
        if let Some(project) = &own
            && !rows.iter().any(|row| row.pinned)
        {
            rows.push(Row {
                pinned: true,
                ..crate::main_chat::row(project, cx)
            });
        }
        let snapshots: Vec<&chats_list::Snapshot> =
            live.iter().map(|(_, snapshot)| snapshot).collect();
        let past = self
            .past_rows(&snapshots, cx)
            .into_iter()
            // The session a pinned open chat went back from: that chat stands at its pin.
            .filter(|past| {
                !rows
                    .iter()
                    .any(|row| row.agent == past.agent && row.session == past.session)
            })
            .filter_map(|row| main_or_past(row, own.as_deref(), cx))
            .collect();
        let query = self.query.read(cx).value().to_string();
        let live_rows = rows.clone();
        let mut sections = chats_list::order(rows, past, &query, registry.read(cx).pins());
        // Then the chats found by what they say, as many as the list shows.
        let text = self.text.read(cx);
        self.found_more = text.is_active()
            && chats_list::add_found(&mut sections, &live_rows, text.found(), PAST_LIMIT);
        if registry.read(cx).pins().folded(Part::Found)
            && let Some(at) = sections
                .iter()
                .position(|section| section.heading == Some(chats_list::FOUND_HEADING))
        {
            let found = sections.remove(at).folded_if(true);
            sections.insert(at, found);
        }
        sections
    }

    /// The list's rows as drawn, one after another.
    pub fn rows(&mut self, cx: &mut Context<Self>) -> Vec<Row> {
        self.sections(cx)
            .into_iter()
            .flat_map(|section| section.rows)
            .collect()
    }

    /// The known projects' past chats that are not open, the newest first: as worked out
    /// last, unless something they show changed since.
    fn past_rows(&mut self, open: &[&chats_list::Snapshot], cx: &mut Context<Self>) -> Vec<Row> {
        if let Some(past) = &self.list {
            return past.clone();
        }
        self.lists_made += 1;
        let mut past = Vec::new();
        let registry = chats_list::chats(cx);
        for folder in self.known.clone() {
            let chats = self.folder_chats(&folder, cx);
            let places = registry.read(cx);
            past.extend(
                chats
                    .read(cx)
                    .sessions()
                    .iter()
                    .map(|summary| places.past_row(summary, &folder)),
            );
        }
        // A pinned chat is listed however old it is, and wherever its project went.
        let places = registry.read(cx);
        for (summary, project) in places.pins().listed(cx) {
            if !past.iter().any(|row| {
                row.agent == summary.agent && row.session.as_deref() == Some(&summary.id)
            }) {
                past.push(places.past_row(&summary, &project));
            }
        }
        let is_pinned = |row: &Row| {
            let id = row.session.as_deref();
            id.is_some_and(|id| places.pins().place(row.agent, id).is_some())
        };
        let mut past = chats_list::not_open(past, open);
        past.sort_by_key(|row| (!is_pinned(row), std::cmp::Reverse(row.place)));
        let pinned = past.iter().filter(|row| is_pinned(row)).count();
        past.truncate(PAST_LIMIT + pinned);
        self.list = Some(past.clone());
        self.set_search_scope(cx);
        past
    }

    /// What the list's search by text covers: every chat of the known projects.
    fn set_search_scope(&mut self, cx: &mut Context<Self>) {
        let mut listed = Vec::new();
        for folder in &self.known {
            if let Some(chats) = self.projects.read(folder) {
                listed.extend(chats.read(cx).listings());
            }
        }
        let scope = Scope {
            transcripts: Some(Transcripts::Projects(self.known.clone())),
            listed,
            codex: projects::programs(cx).0.unwrap_or_default(),
        };
        self.text.update(cx, |text, cx| text.set_scope(scope, cx));
    }

    /// The past chats read so far of `folder`, asked for the first time now if it was not.
    pub fn folder_chats(
        &mut self,
        folder: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Entity<FolderChats> {
        let (chats, new) = self.projects.chats_of(folder, cx);
        if let Some(chats) = new {
            // A folder done answering lets the next one be asked.
            self._subscriptions.push(cx.observe(&chats, |this, _, cx| {
                this.list_changed();
                this.projects.ask_next(cx);
                cx.notify();
            }));
        }
        chats
    }

    /// How many times the past chats were worked out (tests: not on every frame).
    pub fn lists_made(&self) -> usize {
        self.lists_made
    }

    /// The lines at the list's end about its search by text.
    pub fn search_notes(&self, cx: &App) -> Vec<String> {
        let locale = glint_ui::locale(cx);
        let text = self.text.read(cx);
        let mut notes = Vec::new();
        if text.is_active() && self.found_more {
            notes.push(glint_l10n::trn!(
                locale,
                PAST_LIMIT,
                "The {n} newest chat found is shown",
                "The {n} newest chats found are shown"
            ));
        }
        notes.extend(text.notes(locale));
        notes
    }

    /// Whether the search by text has chats still to read.
    fn is_searching_text(&self, cx: &App) -> bool {
        self.text.read(cx).is_searching()
    }

    /// What the list says while a project's chats are read, what was left unasked in an
    /// untrusted folder, and what failed: `(project, line, failed)`. A failure is said once.
    pub fn list_notes(&self, cx: &App) -> Vec<(String, String, bool)> {
        let locale = glint_ui::locale(cx);
        let mut notes = Vec::new();
        let mut failures: Vec<(glint_agent::Agent, String)> = Vec::new();
        let mut unlisted = std::collections::BTreeSet::new();
        for folder in &self.known {
            let Some(chats) = self.projects.read(folder) else {
                continue;
            };
            let chats = chats.read(cx);
            let name = folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| folder.display().to_string());
            for agent in chats.reading_first() {
                notes.push((
                    name.clone(),
                    tr!(locale, "Reading {agent}'s chats…", agent = agent.product()),
                    false,
                ));
            }
            if !chats.untrusted().is_empty() {
                notes.push((
                    name.clone(),
                    tr!(
                        locale,
                        "Not listed until you trust this folder: chats with {agents}.",
                        agents = chats.untrusted().join(", ")
                    ),
                    false,
                ));
            }
            // The same agent in every project: said once.
            let keep = chats.unlisted().iter();
            unlisted.extend(keep.map(|agent| agent.to_string()));
            for (agent, why) in chats.failures() {
                if failures
                    .iter()
                    .any(|(said, reason)| said == agent && reason == why)
                {
                    continue;
                }
                failures.push((*agent, why.clone()));
                notes.push((
                    name.clone(),
                    tr!(
                        locale,
                        "{agent} could not list its chats: {why}",
                        agent = agent.product(),
                        why = why
                    ),
                    true,
                ));
            }
        }
        if !unlisted.is_empty() {
            let agents: Vec<String> = unlisted.into_iter().collect();
            notes.push((
                String::new(),
                tr!(
                    locale,
                    "Not listed, as no other app is given them: chats with {agents}.",
                    agents = agents.join(", ")
                ),
                false,
            ));
        }
        notes
    }

    // ----- choosing -----

    /// Opens the row at `index` of the list as it is drawn.
    pub fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows(cx).get(index).cloned() {
            self.open_row(&row, cx);
        }
    }

    /// Opens a row: a live chat comes to the front, a past one is continued here. A chat
    /// found by its text opens at the first place it says the query it was found for.
    fn open_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        let find = row.found.as_ref().map(|found| found.query.clone());
        match &row.item {
            Item::Live(chat) => self.ask(
                ChatsRequest::Show {
                    chat: chat.clone(),
                    find,
                },
                cx,
            ),
            Item::Main(project) => self.ask(
                ChatsRequest::ShowMain {
                    project: project.clone(),
                    find,
                },
                cx,
            ),
            Item::Past(summary) => {
                let project = row
                    .project
                    .clone()
                    .unwrap_or_else(|| summary.folder.clone());
                self.ask(
                    ChatsRequest::OpenPast {
                        summary: summary.clone(),
                        project,
                        find,
                    },
                    cx,
                );
            }
        }
    }

    /// The open chat `delta` rows from the one in front in the list (⌘] ⌘[): a past chat is
    /// opened only by choosing it. `None` when the list has no open chat.
    pub fn step_from(&mut self, delta: isize, cx: &mut Context<Self>) -> Option<Entity<AgentView>> {
        let rows: Vec<Row> = self
            .rows(cx)
            .into_iter()
            .filter(|row| matches!(row.item, Item::Live(_)))
            .collect();
        if rows.is_empty() {
            return None;
        }
        let at = self.selected.and_then(|selected| {
            rows.iter().position(
                |row| matches!(&row.item, Item::Live(chat) if chat.entity_id() == selected),
            )
        });
        let next = match at {
            Some(at) => step_round(at, delta, rows.len())?,
            None if delta < 0 => rows.len() - 1,
            None => 0,
        };
        match &rows[next].item {
            Item::Live(chat) => Some(chat.clone()),
            Item::Past(_) | Item::Main(_) => None,
        }
    }

    /// Asks the window for what a choice needs.
    fn ask(&self, request: ChatsRequest, cx: &mut Context<Self>) {
        cx.emit(ItemEvent::Request(Request::Chats(Box::new(request))));
    }

    /// Says `said` in a toast of the window, as an error when `failed`.
    fn say_note(&self, said: String, failed: bool, cx: &mut Context<Self>) {
        let notification = if failed {
            Notification::error(said)
        } else {
            Notification::info(said)
        };
        cx.emit(ItemEvent::Notify(notification));
    }
}

impl Render for ChatsList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        glint_ui::Clock::wake(self, |list| &mut list.clock, AGES_GO, cx);
        let t = glint_theme::theme(cx).clone();
        div()
            // Chats' own keys (⌘N, ⌘], ⌘[, ⌘F) work with the keyboard in it.
            .key_context("Chats")
            .size_full()
            .bg(t.surface.panel)
            // It fills its island's body down to the island's rounded bottom.
            .rounded_b(glint_ui::island_inner_radius(cx))
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .child(self.render_chats(window, cx))
    }
}

impl TabItem for ChatsList {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Chats.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Chats.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Chats)
    }

    fn serialize(&self, _: &App) -> Option<SerializedItem> {
        Some(SerializedItem::Tool {
            tool: ToolId::Chats.as_str().into(),
            state: None,
        })
    }
}
