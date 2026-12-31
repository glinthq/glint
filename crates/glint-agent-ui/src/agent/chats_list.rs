//! The list of chats: every chat the app has open, in any window, and the past chats of every known
//! project, in the order the Agents window shows them.
//!
//! - **Live chats.** Each [`AgentView`] puts itself in the app's [`Chats`] as it is made and
//!   leaves it when it ends. A chat is one session drawn in every window that shows it, so
//!   the list holds it once however many windows show it.
//! - **Order.** Open and past chats are one list by their places, the newest first. A chat's place is when the person last wrote in it; opening it,
//!   closing it, its state and its agent's work leave it where it is, as in Claude (see
//!   [`in_place`]).
//! - **Pinned.** The chats the person pinned stand above the others, in the order the person
//!   gave them by hand (see [`super::pins`]).
//! - **One state.** The state is the chat's [`Activity`], which its tab's "!" and "●", the
//!   title bar's count and a notification also read, so they never disagree.
//! - **Found by their text**. A search also finds the chats whose conversation says the query
//!   ([`super::chat_search`]): they follow the chats found by their titles, under "Found in
//!   conversations", each with the line where it says it ([`add_found`]).
//!
//! [`Chats`] is an entity, not a plain global: a view that reads it while drawing is drawn
//! again when a chat comes, goes or changes state.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use glint_agent::Agent;
use glint_agent::history::SessionSummary;
use glint_agent::search::Snippet;
use std::collections::{HashMap, HashSet};

use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Global, Subscription, WeakEntity};

use super::chat_search::Found;
use super::pins::{Part, Pins};
use super::{Activity, AgentView};

/// Every live chat of the app, each with what the list shows of it.
#[derive(Default)]
pub struct Chats {
    live: Vec<WeakEntity<AgentView>>,
    /// What each live chat looked like when it last changed, by its entity: the list and
    /// the title bar's count read these, not the chats, so a chat that streams a reply
    /// does not draw every window again.
    pub(super) shown: HashMap<EntityId, Snapshot>,
    /// The tasks waiting at a gate (a plan to approve, a review, a failed take), by the project
    /// window that runs them: the title bar's count and the badge count them with the chats.
    gates: HashMap<u64, usize>,
    /// How many agents of tasks work on each other machine, by the runner that has them there
    /// ([`super::places`]).
    pub(super) task_places: HashMap<u64, HashMap<String, usize>>,
    /// Where each live chat stands in the lists, by its entity.
    places: HashMap<EntityId, Place>,
    /// Where the chats closed in this run stood: each stays there as a past chat.
    closed: HashMap<(Agent, String), ClosedPlace>,
    /// The chats the person pinned.
    pub(super) pins: Pins,
    /// The session each live chat went back from, until its next one starts: its pin waits
    /// for that one.
    went_back: HashMap<EntityId, (Agent, String)>,
}

/// Where a live chat stands in the lists.
#[derive(Clone, Copy, Debug)]
struct Place {
    at: SystemTime,
    /// The person wrote in it, or its record's time is known: nothing but their next
    /// message moves it.
    settled: bool,
}

/// Where a chat stood as it was closed.
#[derive(Clone, Copy, Debug)]
struct ClosedPlace {
    at: SystemTime,
    closed: SystemTime,
}

/// How long after a chat is closed its agent may still write its record. A record written
/// later was gone on with elsewhere (in a terminal), and stands by its own time.
const LAST_WRITES: Duration = Duration::from_secs(10);

/// Says that the project window `owner` has `count` tasks waiting for the person at a gate; the
/// count and the badge hear of it only when it changed.
pub fn set_task_gates(owner: u64, count: usize, cx: &mut App) {
    let registry = chats(cx);
    registry.update(cx, |chats, cx| {
        let before = chats.gates.get(&owner).copied().unwrap_or(0);
        if before != count {
            if count == 0 {
                chats.gates.remove(&owner);
            } else {
                chats.gates.insert(owner, count);
            }
            cx.notify();
        }
    });
}

/// What the list shows of a live chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Its title (its first message), `None` while it has none.
    pub title: Option<String>,
    /// What it is doing.
    pub activity: Activity,
    /// Its project's folder (`None`: a chat with no folder).
    pub project: Option<PathBuf>,
    /// The branch of the worktree it works in.
    pub branch: Option<String>,
    /// The name of the other machine it works on.
    pub machine: Option<String>,
    /// The other machine it takes a place of, by its id: its agent runs there, or is about to.
    pub place: Option<String>,
    /// Its agent.
    pub agent: Agent,
    /// Its agent's session, once it has one.
    pub session: Option<String>,
    /// Nothing happened in it yet and nothing is typed in it (a new chat): the list leaves
    /// it out.
    pub blank: bool,
    /// The group and place of the run it is, when it is one of several agents' runs: the list shows
    /// the runs under the first.
    pub run: Option<(String, usize)>,
    /// The family it is the parent of, once its agent started a chat.
    pub family: Option<String>,
    /// The family another chat started it in, and its number there.
    pub child: Option<(String, usize)>,
    /// It is a project's main chat.
    pub main: Option<MainMark>,
    /// A terminal chat's: its row's mark and the failed mark.
    pub terminal: Option<TerminalMark>,
    /// When its running turn started, to the second; `None` while no turn runs. Work's whose-turn
    /// chip counts an agent's time from it.
    pub working_since: Option<SystemTime>,
}

/// What a main chat's row shows besides its state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MainMark {
    /// The project's main checkout.
    pub project: PathBuf,
    /// Nothing was sent to it yet.
    pub is_new: bool,
    /// How many of the chats and tasks it started have something it has not heard and is not
    /// told by itself.
    pub waiting: usize,
}

/// What a terminal chat's row shows besides its title and state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalMark {
    /// It runs an agent Glint knows (Claude Code, Codex, Cursor): the row has its mark;
    /// otherwise the terminal's.
    pub known_agent: bool,
    /// Its program ended with an exit code other than 0.
    pub failed: bool,
}

impl Snapshot {
    /// What the list shows of `view`.
    pub fn of(view: &AgentView, cx: &App) -> Self {
        let (family, child) = view.family_place();
        Snapshot {
            title: view.title(),
            activity: view.activity(),
            project: view.root().map(Path::to_path_buf),
            branch: view.chat_worktree().map(|worktree| worktree.branch.clone()),
            machine: view.session.there().map(|there| there.name.clone()),
            place: view.takes_place_on().map(str::to_owned),
            agent: view.agent(),
            session: view.known_session().map(str::to_string),
            blank: view.is_untouched(),
            run: view
                .run_member()
                .map(|member| (member.group.clone(), member.index)),
            family,
            child,
            main: view.main_chat().map(|main| MainMark {
                project: main.project.clone(),
                is_new: view.holds_nothing() && view.known_session().is_none(),
                waiting: view.news_rows(cx).len(),
            }),
            terminal: view.terminal_launch().map(|launch| TerminalMark {
                known_agent: launch
                    .program
                    .as_deref()
                    .and_then(super::terminal_chat::known_agent)
                    .is_some(),
                failed: view.terminal_failed(),
            }),
            working_since: working_since(view),
        }
    }
}

/// When `view`'s running turn started, as a wall-clock time cut to the second: the thread
/// keeps it as an `Instant`, and the second keeps the row equal from one read to the next.
fn working_since(view: &AgentView) -> Option<SystemTime> {
    let elapsed = view.session.thread().elapsed(std::time::Instant::now())?;
    turn_start(SystemTime::now(), elapsed)
}

/// The wall-clock start of a turn that has run `elapsed` by `now`, cut to the second.
fn turn_start(now: SystemTime, elapsed: std::time::Duration) -> Option<SystemTime> {
    let start = now.checked_sub(elapsed)?;
    let secs = start.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
}

/// Where the app keeps its [`Chats`].
struct Registry(Entity<Chats>);

impl Global for Registry {}

/// The app's live chats (made the first time it is asked for).
pub fn chats(cx: &mut App) -> Entity<Chats> {
    if let Some(registry) = cx.try_global::<Registry>() {
        return registry.0.clone();
    }
    let chats = cx.new(|_| Chats {
        pins: Pins::load(),
        ..Chats::default()
    });
    cx.set_global(Registry(chats.clone()));
    chats
}

/// The app's live chats, read from a shared context: `None` while no chat was ever made.
pub fn chats_read(cx: &App) -> Option<&Chats> {
    cx.try_global::<Registry>()
        .map(|registry| registry.0.read(cx))
}

/// Puts the chat being made in the app's list; it leaves the list as it ends.
pub(super) fn register(cx: &mut Context<AgentView>) -> Subscription {
    let registry = chats(cx);
    let chat = cx.weak_entity();
    let id = cx.entity_id();
    registry.update(cx, |chats, cx| {
        chats.live.push(chat);
        chats.places.insert(
            id,
            Place {
                at: SystemTime::now(),
                settled: false,
            },
        );
        cx.notify();
    });
    cx.on_release(move |_, cx| {
        // Later, so a chat that ends while the list is being updated does not update it
        // inside that update.
        cx.defer(move |cx| {
            registry.update(cx, |chats, cx| {
                chats.live.retain(|chat| chat.upgrade().is_some());
                chats.went_back.remove(&id);
                let place = chats.places.remove(&id);
                let shown = chats.shown.remove(&id);
                if let Some(place) = place.filter(|place| place.settled)
                    && let Some(shown) = shown
                    && let Some(session) = shown.session
                {
                    let closed = ClosedPlace {
                        at: place.at,
                        closed: SystemTime::now(),
                    };
                    chats.closed.insert((shown.agent, session), closed);
                }
                cx.notify();
            })
        });
    })
}

/// Puts the live chat `chat` right after the live chat `after` in the order the chats were made,
/// and at its place (a fork, under the chat it came from): the lists keep that order within one
/// place. Nothing moves when either one is not live.
pub(super) fn place_after(chat: EntityId, after: EntityId, cx: &mut App) {
    let Some(registry) = cx.try_global::<Registry>() else {
        return;
    };
    registry.0.clone().update(cx, |chats, cx| {
        let Some(from) = chats.live.iter().position(|live| live.entity_id() == chat) else {
            return;
        };
        if !chats.live.iter().any(|live| live.entity_id() == after) {
            return;
        }
        let moved = chats.live.remove(from);
        let at = chats
            .live
            .iter()
            .position(|live| live.entity_id() == after)
            .map_or(chats.live.len(), |at| at + 1);
        chats.live.insert(at, moved);
        if let Some(place) = chats.places.get(&after).copied() {
            // A moment older, so that it stays under that one also once one of them closes.
            let settled = Place {
                settled: true,
                at: place.at - Duration::from_micros(1),
            };
            chats.places.insert(chat, settled);
        }
        cx.notify();
    });
}

/// The person wrote in the live chat `chat`: it comes to the top of the lists. Nothing else
/// brings a chat up.
pub(super) fn wrote(chat: EntityId, cx: &mut App) {
    put_at(chat, SystemTime::now(), cx);
}

/// The live chat `chat` goes on with the past chat `summary`: it stays where that one stood.
pub(super) fn reopened(chat: EntityId, summary: &SessionSummary, cx: &mut App) {
    let registry = chats(cx);
    let at = registry.read(cx).place_of_past(summary);
    // Another chat from here on: a pin of the one it showed stays with that one.
    registry.update(cx, |chats, _| {
        if let Some(shown) = chats.shown.get_mut(&chat) {
            shown.session = None;
        }
    });
    put_at(chat, at, cx);
}

/// The live chat `chat` went back in its conversation, `agent`'s session `session`: it has no
/// session until its next message starts one, and keeps the pin of this one meanwhile.
pub(super) fn went_back(chat: EntityId, agent: Agent, session: String, cx: &mut App) {
    chats(cx).update(cx, |chats, _| {
        chats.went_back.insert(chat, (agent, session));
    });
}

/// The live chat `chat` holds another conversation now: a pin of the one before stays with
/// that one.
pub(super) fn replaced(chat: EntityId, cx: &mut App) {
    chats(cx).update(cx, |chats, _| {
        chats.went_back.remove(&chat);
    });
}

/// The live chat `chat` came back after a restart with the place [`Chats::settled_place`]
/// gave for it.
pub(super) fn came_back(chat: EntityId, at: SystemTime, cx: &mut App) {
    put_at(chat, at, cx);
}

fn put_at(chat: EntityId, at: SystemTime, cx: &mut App) {
    chats(cx).update(cx, |chats, cx| {
        chats.places.insert(chat, Place { at, settled: true });
        cx.notify();
    });
}

/// The past chats `listed` were read: an open chat that goes on with one of them (it came
/// back with its window, known only by its session) stands where that one does, once.
pub(super) fn listed(listed: &[SessionSummary], cx: &mut App) {
    let Some(registry) = cx.try_global::<Registry>() else {
        return;
    };
    registry.0.clone().update(cx, |chats, cx| {
        let mut moved = false;
        if chats.pins.read(listed) {
            chats.pins.save(cx);
            moved = true;
        }
        for (id, shown) in &chats.shown {
            let Some(place) = chats.places.get_mut(id).filter(|place| !place.settled) else {
                continue;
            };
            let summary = listed.iter().find(|summary| {
                summary.agent == shown.agent && shown.session.as_deref() == Some(&summary.id)
            });
            if let Some(summary) = summary {
                // A chat begun here is older than its record: it keeps its own time.
                moved |= summary.modified < place.at;
                *place = Place {
                    at: place.at.min(summary.modified),
                    settled: true,
                };
            }
        }
        if moved {
            cx.notify();
        }
    });
}

/// Tells the list what chat `id` looks like now; whoever shows the list hears of it only
/// when that changed.
pub(super) fn changed(id: EntityId, snapshot: Snapshot, cx: &mut App) {
    if let Some(registry) = cx.try_global::<Registry>() {
        registry.0.clone().update(cx, |chats, cx| {
            // A chat closed in this run that comes back with its window, by its session.
            if let Some(session) = &snapshot.session
                && let Some(place) = chats.places.get_mut(&id).filter(|place| !place.settled)
                && let Some(closed) = chats.closed.get(&(snapshot.agent, session.clone()))
            {
                *place = Place {
                    at: closed.at,
                    settled: true,
                };
            }
            // One that went back in its conversation goes on in a new session.
            if let Some(to) = &snapshot.session
                && let Some((agent, from)) = chats.went_back.remove(&id)
                && agent == snapshot.agent
                && chats.pins.went_on(agent, &from, to)
            {
                chats.pins.save(cx);
            }
            if chats.shown.get(&id) != Some(&snapshot) {
                chats.shown.insert(id, snapshot);
                cx.notify();
            }
        });
    }
}

impl Chats {
    /// The chats the person pinned.
    pub fn pins(&self) -> &Pins {
        &self.pins
    }

    /// The live chats, in the order they were made.
    pub fn live(&self) -> Vec<Entity<AgentView>> {
        self.live.iter().filter_map(WeakEntity::upgrade).collect()
    }

    /// What the list shows of the live chat `chat`, as it last changed.
    pub fn snapshot(&self, chat: &Entity<AgentView>) -> Option<&Snapshot> {
        self.shown.get(&chat.entity_id())
    }

    /// Where the live chat `chat` stands in the lists: when the person last wrote in it.
    pub fn place(&self, chat: &Entity<AgentView>) -> Option<SystemTime> {
        self.places.get(&chat.entity_id()).map(|place| place.at)
    }

    /// Its place, to keep with its tab over a restart: `None` while only a guess is known.
    pub fn settled_place(&self, chat: &Entity<AgentView>) -> Option<SystemTime> {
        let place = self.places.get(&chat.entity_id())?;
        place.settled.then_some(place.at)
    }

    /// Where the past chat `summary` stands in the lists: when it was last touched, or where
    /// it stood as it was closed in this run.
    pub fn place_of_past(&self, summary: &SessionSummary) -> SystemTime {
        match self.closed.get(&(summary.agent, summary.id.clone())) {
            Some(closed) if summary.modified <= closed.closed + LAST_WRITES => closed.at,
            _ => summary.modified,
        }
    }

    /// The row of the live chat `chat`, as it last changed, at its place.
    pub fn row(&self, chat: &Entity<AgentView>, snapshot: &Snapshot) -> Row {
        let row = Row::live(chat, snapshot);
        // Pinned, and gone back in its conversation: known by its pin until its next session.
        let pinned = self
            .went_back
            .get(&chat.entity_id())
            .filter(|(agent, id)| self.pins.place(*agent, id).is_some())
            .map(|(_, id)| id.clone());
        Row {
            place: self.place(chat),
            session: row.session.clone().or(pinned),
            ..row
        }
    }

    /// The row of a past chat of the project at `project`, at its place.
    pub fn past_row(&self, summary: &SessionSummary, project: &Path) -> Row {
        Row {
            place: Some(self.place_of_past(summary)),
            ..Row::past(summary, project)
        }
    }

    /// How many chats wait for the person (the title bar's count): a permission or an
    /// answer, in any project.
    pub fn waiting(&self) -> usize {
        self.live()
            .iter()
            .filter_map(|chat| self.snapshot(chat))
            .filter(|snapshot| snapshot.activity == Activity::Waiting)
            .count()
            + self.gates.values().sum::<usize>()
    }

    /// The live chat of `agent`'s session `id`, if one is open in any window.
    pub fn with_session(&self, agent: Agent, id: &str) -> Option<Entity<AgentView>> {
        self.live().into_iter().find(|chat| {
            self.snapshot(chat).is_some_and(|snapshot| {
                snapshot.agent == agent && snapshot.session.as_deref() == Some(id)
            })
        })
    }
}

/// Where a chat stands in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    /// Waiting for a permission or an answer.
    NeedsYou,
    /// A turn is running.
    Working,
    /// A turn ended since the chat was last shown.
    Unseen,
    /// Nothing going on.
    Idle,
}

impl State {
    /// The state of a chat whose activity is `activity`.
    pub fn of(activity: Activity) -> Self {
        match activity {
            Activity::Waiting => State::NeedsYou,
            Activity::Working => State::Working,
            Activity::Finished => State::Unseen,
            Activity::Idle => State::Idle,
        }
    }

    /// What the list says of it, in English (`None`: nothing); the list shows it in the
    /// interface's language (`glint_l10n::translate`).
    pub fn label(self) -> Option<&'static str> {
        match self {
            State::NeedsYou => Some(glint_l10n::en!("Needs you")),
            State::Working => Some(glint_l10n::en!("Working")),
            State::Unseen => Some(glint_l10n::en!("Unseen")),
            State::Idle => None,
        }
    }
}

/// What a row of the list is about.
#[derive(Clone, Debug)]
pub enum Item {
    /// A chat open now, in any window.
    Live(Entity<AgentView>),
    /// A chat recorded by its agent, not open.
    Past(SessionSummary),
    /// The main chat of this project (its main checkout), not opened in this run: only its record
    /// is known, and there may be none yet.
    Main(PathBuf),
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Item::Live(a), Item::Live(b)) => a.entity_id() == b.entity_id(),
            (Item::Past(a), Item::Past(b)) => a.agent == b.agent && a.id == b.id,
            (Item::Main(a), Item::Main(b)) => a == b,
            _ => false,
        }
    }
}

/// One row of the list.
#[derive(Clone, PartialEq)]
pub struct Row {
    /// The chat.
    pub item: Item,
    /// Its title (its first message), "New Chat" while it has none.
    pub title: String,
    /// It has no title yet: the row says "New Chat", in the interface's language.
    pub untitled: bool,
    /// Its project's folder (`None`: a chat with no folder, in the home folder).
    pub project: Option<PathBuf>,
    /// The worktree's branch it runs in, when it has one.
    pub branch: Option<String>,
    /// The name of the other machine it works on.
    pub machine: Option<String>,
    /// Its agent.
    pub agent: Agent,
    /// Its agent's session, once it has one.
    pub session: Option<String>,
    /// Its state: a live chat's; `None` for a past one.
    pub state: Option<State>,
    /// When it was last touched: a past chat's.
    pub modified: Option<SystemTime>,
    /// Where it stands in the lists, and the age its row says: when the person last wrote
    /// in it, as far as is known (`None`: its place is not asked for).
    pub place: Option<SystemTime>,
    /// For a chat found by its text: where it says the query.
    pub found: Option<FoundAt>,
    /// The group and place of the run it is: a run after the first is shown under the first.
    pub run: Option<(String, usize)>,
    /// The family it is the parent of: the chats it started stand under it.
    pub family: Option<String>,
    /// The family it was started in, and its number there.
    pub child: Option<(String, usize)>,
    /// It is listed under its group's first run, or the chat that started it, which the row
    /// shows by standing in.
    pub under_first: bool,
    /// It is a project's main chat.
    pub main: Option<MainMark>,
    /// It is the main chat of the window's own project: the first row, whatever its state.
    pub pinned: bool,
    /// A terminal chat's mark.
    pub terminal: Option<TerminalMark>,
    /// When its running turn started (a live chat's), to the second.
    pub working_since: Option<SystemTime>,
}

/// Where a chat found by its text says the query.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundAt {
    /// The words around the first place its conversation says the query, which the row
    /// shows under its own lines.
    pub snippet: Snippet,
    /// The query it was found for, as typed: the chat opens with its find bar on it, also
    /// while the list searches a newer query and still shows the row.
    pub query: String,
}

impl FoundAt {
    fn of(found: &Found) -> Self {
        FoundAt {
            snippet: found.snippet.clone(),
            query: found.query.clone(),
        }
    }
}

impl Row {
    /// The row of a live chat, as it last changed.
    pub fn live(chat: &Entity<AgentView>, snapshot: &Snapshot) -> Self {
        Row {
            item: Item::Live(chat.clone()),
            title: snapshot
                .title
                .clone()
                .unwrap_or_else(|| glint_l10n::en!("New Chat").to_string()),
            untitled: snapshot.title.is_none(),
            project: snapshot.project.clone(),
            branch: snapshot.branch.clone(),
            machine: snapshot.machine.clone(),
            agent: snapshot.agent,
            session: snapshot.session.clone(),
            state: Some(State::of(snapshot.activity)),
            modified: None,
            place: None,
            found: None,
            run: snapshot.run.clone(),
            family: snapshot.family.clone(),
            child: snapshot.child.clone(),
            under_first: false,
            main: snapshot.main.clone(),
            pinned: false,
            terminal: snapshot.terminal,
            working_since: snapshot.working_since,
        }
    }

    /// The row of a past chat of the project at `project`.
    pub fn past(summary: &SessionSummary, project: &Path) -> Self {
        Row {
            item: Item::Past(summary.clone()),
            title: summary.title.clone(),
            untitled: false,
            project: Some(project.to_path_buf()),
            branch: summary.branch.clone(),
            machine: summary.machine.clone(),
            agent: summary.agent,
            session: Some(summary.id.clone()),
            state: None,
            modified: Some(summary.modified),
            place: Some(summary.modified),
            found: None,
            run: None,
            family: None,
            child: None,
            under_first: false,
            main: None,
            pinned: false,
            terminal: None,
            working_since: None,
        }
    }

    /// The row of a project's main chat that was not opened in this run, whose agent is, or
    /// would be, `agent`; `family`: the chats it started, while its record names them.
    pub fn main(mark: MainMark, agent: Agent, family: Option<String>) -> Self {
        Row {
            item: Item::Main(mark.project.clone()),
            title: super::main_chat::TITLE.to_owned(),
            untitled: false,
            project: Some(mark.project.clone()),
            branch: None,
            machine: None,
            agent,
            session: None,
            state: Some(State::Idle),
            modified: None,
            place: None,
            found: None,
            run: None,
            family,
            child: None,
            under_first: false,
            main: Some(mark),
            pinned: false,
            terminal: None,
            working_since: None,
        }
    }

    /// The row of a chat found by its text, with the line where it says the query: a past
    /// chat of its project (an open one is opened where it is shown).
    pub fn found(found: &Found) -> Self {
        let project = found
            .project
            .clone()
            .unwrap_or_else(|| found.summary.folder.clone());
        Row {
            found: Some(FoundAt::of(found)),
            ..Row::past(&found.summary, &project)
        }
    }

    /// The project's name, as the row shows it ("No Folder" for a chat in the home
    /// folder).
    pub fn project_name(&self) -> String {
        match &self.project {
            Some(project) => project
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| project.display().to_string()),
            None => glint_l10n::en!("No Folder").to_string(),
        }
    }
}

/// A part of the list under its heading.
#[derive(Clone, PartialEq)]
pub struct Section {
    /// The heading ([`PINNED_HEADING`], [`RECENTS_HEADING`], [`FOUND_HEADING`]); none for a
    /// list with nothing pinned, and for the main chat above the pinned ones.
    pub heading: Option<&'static str>,
    /// It is folded: how many rows it hides.
    pub folded: Option<usize>,
    /// Its rows, in order; none while it is folded.
    pub rows: Vec<Row>,
}

impl Section {
    /// How many rows it has, folded or not.
    pub fn count(&self) -> usize {
        self.folded.unwrap_or(self.rows.len())
    }

    /// Itself with its rows hidden, when it `folds`.
    pub fn folded_if(mut self, folds: bool) -> Self {
        if folds && self.folded.is_none() {
            self.folded = Some(self.rows.len());
            self.rows.clear();
        }
        self
    }
}

/// Moves each run after the first of its group to just under the first, in the order of the runs,
/// so that a group reads as one block. A run whose first is not listed (closed, or filtered out)
/// keeps its own place.
fn runs_under_the_first(rows: Vec<Row>) -> Vec<Row> {
    let firsts: std::collections::HashSet<String> = rows
        .iter()
        .filter_map(|row| match &row.run {
            Some((group, 0)) => Some(group.clone()),
            _ => None,
        })
        .collect();
    let moved = |row: &Row| matches!(&row.run, Some((group, index)) if *index > 0 && firsts.contains(group));
    let (mut later, rest): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(moved);
    later.sort_by_key(|row| row.run.as_ref().map(|(_, index)| *index));
    let mut ordered = Vec::with_capacity(rest.len() + later.len());
    for row in rest {
        let group = match &row.run {
            Some((group, 0)) => Some(group.clone()),
            _ => None,
        };
        ordered.push(row);
        if let Some(group) = group {
            let (mine, others): (Vec<Row>, Vec<Row>) = later
                .into_iter()
                .partition(|row| row.run.as_ref().is_some_and(|(g, _)| *g == group));
            ordered.extend(mine.into_iter().map(|row| Row {
                under_first: true,
                ..row
            }));
            later = others;
        }
    }
    ordered
}

/// Moves each chat another started to under that one, in the order they were started; those of a
/// main chat, which has many, by their places, the newest first. One whose parent is not listed
/// (closed, or filtered out) keeps its own place.
fn children_under_their_parent(rows: Vec<Row>) -> Vec<Row> {
    let parents: HashSet<String> = rows.iter().filter_map(|row| row.family.clone()).collect();
    let moved = |row: &Row| matches!(&row.child, Some((family, _)) if parents.contains(family) && row.family.as_ref() != Some(family));
    let (mut children, rest): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(moved);
    if children.is_empty() {
        return rest;
    }
    children.sort_by_key(|row| row.child.as_ref().map(|(_, number)| *number));
    fn put(row: Row, children: &mut Vec<Row>, ordered: &mut Vec<Row>) {
        let (family, is_main) = (row.family.clone(), row.main.is_some());
        ordered.push(row);
        let Some(family) = family else { return };
        let (mut mine, others): (Vec<Row>, Vec<Row>) = std::mem::take(children)
            .into_iter()
            .partition(|row| row.child.as_ref().is_some_and(|(of, _)| *of == family));
        *children = others;
        if is_main {
            mine.sort_by_key(|row| std::cmp::Reverse(row.place));
        }
        for child in mine {
            let child = Row {
                under_first: true,
                ..child
            };
            put(child, children, ordered);
        }
    }
    let mut ordered = Vec::with_capacity(rest.len() + children.len());
    for row in rest {
        put(row, &mut children, &mut ordered);
    }
    // None is lost, whatever the records say.
    ordered.append(&mut children);
    ordered
}

/// `rows`, open and past alike, in the one order every list of chats has: the main chat of
/// the window's project ([`Row::pinned`]), then by their places ([`Row::place`]), the newest
/// first, each run under its group's first and each chat under the one that started it.
/// Opening a chat, closing it and what its agent does move no row (the owner, 2026-12-29:
/// as in Claude); the row shows its state.
pub fn in_place(mut rows: Vec<Row>) -> Vec<Row> {
    // Stable: of two at one place the one listed first stays first.
    rows.sort_by_key(|row| (!row.pinned, std::cmp::Reverse(row.place)));
    children_under_their_parent(runs_under_the_first(rows))
}

/// The heading of the pinned chats, in English, as [`FOUND_HEADING`].
pub const PINNED_HEADING: &str = glint_l10n::en!("Pinned");

/// The heading of the other chats under the pinned ones, in English.
pub const RECENTS_HEADING: &str = glint_l10n::en!("Recents");

/// The list as Chats shows it (the owner, 2026-12-29: as in Claude): the main chat of the
/// window's project with the chats it started, the chats of `pins` in the person's order, then
/// every other one [`in_place`], with no days between them. A pinned chat leaves the one that
/// started it and takes those it started along. The headings are there while something is
/// pinned. A search keeps the rows whose title has every word of `query`, pinned or not, as
/// one list; none left, no section.
pub fn order(live: Vec<Row>, past: Vec<Row>, query: &str, pins: &Pins) -> Vec<Section> {
    let keep = |row: &Row| {
        let matches = |title: &str| glint_agent::history::title_matches(title, query);
        // The main chat's title is Glint's own, drawn in the interface's language.
        matches(&row.title)
            || (row.main.is_some() && matches(glint_l10n::tr!(glint_l10n::Locale::Ru, "Main Chat")))
    };
    let mut rows: Vec<Row> = live.into_iter().chain(past).filter(keep).collect();
    let pin = |row: &Row| {
        let id = row.session.as_deref().filter(|_| row.main.is_none())?;
        pins.place(row.agent, id)
    };
    let mut pinned: Vec<(usize, Vec<Row>)> = Vec::new();
    let (mut main, mut rest) = (Vec::new(), Vec::new());
    if query.trim().is_empty() {
        for row in rows.iter_mut().filter(|row| pin(row).is_some()) {
            row.child = None;
            row.run = row.run.take().filter(|(_, index)| *index == 0);
        }
        // The part the block being read goes to: its first row says.
        enum Block {
            Main,
            Pinned,
            Rest,
        }
        let mut part = Block::Rest;
        for row in in_place(rows) {
            if !row.under_first {
                part = match pin(&row) {
                    _ if row.pinned => Block::Main,
                    Some(at) => {
                        pinned.push((at, Vec::new()));
                        Block::Pinned
                    }
                    None => Block::Rest,
                };
            }
            match (&part, pinned.last_mut()) {
                (Block::Pinned, Some((_, block))) => block.push(row),
                (Block::Main, _) => main.push(row),
                _ => rest.push(row),
            }
        }
    } else {
        rest = in_place(rows);
    }
    let section = |heading, rows: Vec<Row>| Section {
        heading,
        folded: None,
        rows,
    };
    let mut sections = Vec::new();
    if pinned.is_empty() {
        main.append(&mut rest);
        sections.push(section(None, main));
    } else {
        pinned.sort_by_key(|(at, _)| *at);
        let rows: Vec<Row> = pinned.into_iter().flat_map(|(_, block)| block).collect();
        sections.push(section(None, main));
        for (heading, rows, part) in [
            (PINNED_HEADING, rows, Part::Pinned),
            (RECENTS_HEADING, rest, Part::Recents),
        ] {
            sections.push(section(Some(heading), rows).folded_if(pins.folded(part)));
        }
    }
    sections.retain(|section| section.count() > 0);
    sections
}

/// The heading of the chats found by their text, in English; the list shows it in the
/// interface's language (`glint_l10n::translate`).
pub const FOUND_HEADING: &str = glint_l10n::en!("Found in conversations");

/// Adds the chats found by their text to the list `sections`: after the rest, under
/// [`FOUND_HEADING`], in the order they were found (the newest first), leaving out the chats the
/// list shows already, at most `limit` of them. A chat open as one of `live` (every open chat's
/// row, found by its title or not) is listed as that open chat, with its state and an open chat's
/// menu. Says whether more were found than it added.
pub fn add_found(sections: &mut Vec<Section>, live: &[Row], found: &[Found], limit: usize) -> bool {
    let shown: HashSet<(Agent, &str)> = sections
        .iter()
        .flat_map(|section| &section.rows)
        .filter_map(|row| Some((row.agent, row.session.as_deref()?)))
        .collect();
    let open = |found: &Found| {
        live.iter().find(|row| {
            row.agent == found.summary.agent && row.session.as_deref() == Some(&found.summary.id)
        })
    };
    let mut more = found
        .iter()
        .filter(|found| !shown.contains(&(found.summary.agent, found.summary.id.as_str())));
    let rows: Vec<Row> = more
        .by_ref()
        .take(limit)
        .map(|found| match open(found) {
            Some(row) => Row {
                found: Some(FoundAt::of(found)),
                ..row.clone()
            },
            None => Row::found(found),
        })
        .collect();
    let more = more.next().is_some();
    if !rows.is_empty() {
        sections.push(Section {
            heading: Some(FOUND_HEADING),
            folded: None,
            rows,
        });
    }
    more
}

/// The past chats in `past` that are not open as one of `live` (their snapshots): a chat
/// opened again is listed once, as the open chat.
pub fn not_open(past: Vec<Row>, live: &[&Snapshot]) -> Vec<Row> {
    past.into_iter()
        .filter(|row| match &row.item {
            Item::Past(summary) => !live.iter().any(|snapshot| {
                snapshot.agent == summary.agent && snapshot.session.as_deref() == Some(&summary.id)
            }),
            Item::Live(_) | Item::Main(_) => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    const MINUTE: Duration = Duration::from_secs(60);

    /// When the lists are looked at: twenty past twelve, UTC. No time zone had midnight in the
    /// five minutes before.
    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_766_924_400)
    }

    /// The past chat whose session and title are `title`, last touched `age` ago.
    fn past(title: &str, age: Duration) -> Row {
        let summary = SessionSummary {
            id: title.to_string(),
            title: title.to_string(),
            modified: now() - age,
            path: PathBuf::from(format!("{title}.jsonl")),
            agent: Agent::Claude,
            folder: PathBuf::from("/p"),
            branch: None,
            profile: None,
            machine: None,
        };
        Row::past(&summary, Path::new("/p"))
    }

    /// The open chat `title`, `age` minutes after the person last wrote in it.
    fn aged(title: &str, age: u32) -> Row {
        Row {
            state: Some(State::Idle),
            ..past(title, age * MINUTE)
        }
    }

    /// The chat `number` that the one with the family `family` started.
    fn child(title: &str, age: u32, family: &str, number: usize) -> Row {
        Row {
            child: Some((family.to_string(), number)),
            ..aged(title, age)
        }
    }

    /// The list of `live` and `past` with no pins.
    fn unpinned(live: Vec<Row>, past: Vec<Row>, query: &str) -> Vec<Section> {
        order(live, past, query, &Pins::default())
    }

    /// The rows' titles, a main chat's with its project; those that stand under another moved
    /// in.
    fn titles(rows: &[Row]) -> Vec<String> {
        let title = |row: &Row| {
            let under = if row.under_first { "  " } else { "" };
            let project = row.main.as_ref().map(|main| main.project.display());
            let project = project.map(|project| format!(" of {project}"));
            format!("{under}{}{}", row.title, project.unwrap_or_default())
        };
        rows.iter().map(title).collect()
    }

    /// The past chats' sections: the heading, then the titles, each with the words it was
    /// found by.
    fn listed(sections: &[Section]) -> Vec<String> {
        let row = |row: &Row| match &row.found {
            Some(found) => format!("{} ({})", row.title, found.snippet.text),
            None => row.title.clone(),
        };
        let section = |section: &Section| {
            let rows: Vec<String> = section.rows.iter().map(row).collect();
            format!(
                "{}: {}",
                section.heading.unwrap_or_default(),
                rows.join(", ")
            )
        };
        sections.iter().map(section).collect()
    }

    /// The owner, 2026-12-29: open and past chats are one list by when the person last wrote
    /// in each, with no days between them. Whatever an open chat does, and whether it is open at
    /// all, moves no row. The search keeps the rows whose title has every word.
    #[test]
    fn a_state_moves_no_row() {
        let day = 24 * 60;
        let chats = || {
            vec![
                past("Explain the caret blink", 40 * day * MINUTE),
                past("Fix the parser", 5 * MINUTE),
                past("Rename the config loader", 3 * day * MINUTE),
                past("Fix the caret glide", 12 * MINUTE),
            ]
        };
        let expected = [
            ": Fix the parser, Fix the caret glide, Rename the config loader, \
             Explain the caret blink",
        ];
        assert_eq!(listed(&unpinned(Vec::new(), chats(), "")), expected);
        for state in [State::NeedsYou, State::Working, State::Unseen, State::Idle] {
            for open in chats() {
                let title = &open.title;
                let (mut live, rest): (Vec<Row>, Vec<Row>) =
                    chats().into_iter().partition(|row| row.title == *title);
                live[0].state = Some(state);
                let shown = listed(&unpinned(live, rest, ""));
                assert_eq!(shown, expected, "{title} is {state:?}");
            }
        }
        let found = unpinned(Vec::new(), chats(), "caret fix");
        assert_eq!(listed(&found), [": Fix the caret glide"]);
    }

    /// The owner, 2026-12-29: as in Claude, the pinned chats stand above the others in the
    /// person's order, whatever their times; one another chat started leaves it, and those it
    /// started come along. Folded, they are counted; a search shows one list.
    #[test]
    fn pinned_chats_stand_above_the_others() {
        let rows = || {
            let family = |name: &str| Some(name.to_string());
            let main = Row {
                pinned: true,
                ..Row::main(MainMark::default(), Agent::Claude, None)
            };
            vec![
                Row {
                    family: family("f"),
                    ..aged("parent", 1)
                },
                Row {
                    family: family("g"),
                    ..child("child", 2, "f", 1)
                },
                child("grandchild", 3, "g", 1),
                main,
                aged("old", 90_000),
            ]
        };
        let shown = |pins: &Pins, query: &str| order(Vec::new(), rows(), query, pins);
        let mut pins = Pins::of(&["old", "child"]);
        assert_eq!(
            listed(&shown(&pins, "")),
            [
                ": Main Chat",
                "Pinned: old, child, grandchild",
                "Recents: parent"
            ]
        );
        assert_eq!(listed(&shown(&pins, "child")), [": child, grandchild"]);
        pins.fold(Part::Pinned);
        let folded = shown(&pins, "");
        assert_eq!(
            listed(&folded),
            [": Main Chat", "Pinned: ", "Recents: parent"]
        );
        assert_eq!(folded[1].folded, Some(3));
        // A pin of a chat that is not listed makes no part.
        assert_eq!(shown(&Pins::of(&["elsewhere"]), "").len(), 1);
    }

    /// Several agents' runs are listed as one block: the runs after the first stand under the
    /// first, in their order, whatever place each has. So do the chats an agent started, under its
    /// chat, and the block stands where that chat does. One whose first run or parent is not listed
    /// stands alone.
    #[test]
    fn chats_stand_under_the_one_they_belong_to() {
        let shown = |rows: Vec<Row>| titles(&in_place(rows));
        let run = |title: &str, age: u32, group: &str, index: usize| Row {
            run: Some((group.to_string(), index)),
            ..aged(title, age)
        };
        let runs = vec![
            aged("other", 3),
            run("run-2", 1, "g", 2),
            run("run-0", 4, "g", 0),
            run("run-1", 9, "g", 1),
            run("lone", 2, "h", 1),
        ];
        let block = ["lone", "other", "run-0", "  run-1", "  run-2"];
        assert_eq!(shown(runs), block);

        let family = vec![
            aged("other", 5),
            child("chat-10", 1, "f", 10),
            child("chat-2", 2, "f", 2),
            Row {
                family: Some("f".to_string()),
                ..aged("parent", 9)
            },
            child("chat-1", 3, "f", 1),
        ];
        let block = ["other", "parent", "  chat-1", "  chat-2", "  chat-10"];
        assert_eq!(shown(family.clone()), block);
        // Without the parent each stands by its own place.
        let orphans = family.into_iter().filter(|row| row.title != "parent");
        let alone = ["chat-10", "chat-2", "chat-1", "other"];
        assert_eq!(shown(orphans.collect()), alone);

        // Records that name each other, or themselves, as their parents lose no row and do not
        // hang.
        let odd = |title: &str, age: u32, family: &str, parent: &str| Row {
            family: Some(family.to_string()),
            ..child(title, age, parent, 1)
        };
        let odd = vec![
            odd("a", 1, "x", "y"),
            odd("b", 2, "y", "x"),
            odd("c", 3, "z", "z"),
        ];
        assert_eq!(shown(odd).len(), 3);
    }

    /// The window's own main chat is first, under no heading, with its open chats under it, the
    /// newest first, and theirs under them; another project's is an ordinary row, marked.
    #[test]
    fn the_main_chat_is_first() {
        let main = |project: &str, pinned: bool, age: u32| Row {
            pinned,
            place: Some(now() - age * MINUTE),
            ..Row::main(
                MainMark {
                    project: PathBuf::from(project),
                    ..MainMark::default()
                },
                Agent::Claude,
                Some(project.to_string()),
            )
        };
        let live = vec![
            aged("a chat", 0),
            child("the older", 8, "/p", 1),
            child("the newer", 2, "/p", 2),
            Row {
                family: Some("reviews".to_string()),
                ..child("has a review", 4, "/p", 3)
            },
            child("the review", 1, "reviews", 1),
            main("/other", false, 1),
            main("/p", true, 9),
        ];
        let shown = [
            "Main Chat of /p",
            "  the newer",
            "  has a review",
            "  the review",
            "  the older",
            "a chat",
            "Main Chat of /other",
        ];
        let sections = unpinned(live.clone(), Vec::new(), "");
        assert_eq!(sections[0].heading, None);
        assert_eq!(titles(&sections[0].rows), shown);
        // A search finds it as any chat, by its name in the interface's language too.
        for query in ["main chat", "главный"] {
            let found = unpinned(live.clone(), Vec::new(), query);
            let rows: usize = found.iter().map(|section| section.rows.len()).sum();
            assert_eq!(rows, 2, "{query}");
            assert!(found[0].rows[0].pinned);
        }
    }

    /// The chats found by their text follow the rest under their heading, in the order found,
    /// without the chats shown already, at most the limit; each row keeps its line, and its project
    /// is the one it was found in.
    #[test]
    fn chats_found_by_their_text_follow() {
        let found = |title: &str, said: &str| {
            let Item::Past(mut summary) = past(title, 3 * MINUTE).item else {
                unreachable!("a past row");
            };
            summary.folder = PathBuf::from("/p/.worktrees/x");
            Found {
                summary,
                project: Some(PathBuf::from("/p")),
                snippet: Snippet {
                    text: said.to_string(),
                    matched: 0..6,
                },
                query: "parser".to_string(),
            }
        };
        let all = [
            found("Fix the parser", "parser"),
            found("Explain the caret blink", "parser does it"),
            found("Rename the config loader", "parser reads"),
            found("Tidy the imports", "parser stays"),
        ];
        let shown = vec![past("Fix the parser", MINUTE)];
        let mut sections = unpinned(Vec::new(), shown.clone(), "parser");
        let more = add_found(&mut sections, &[], &all, 2);
        assert!(more, "one more found than added");
        let lines = [
            ": Fix the parser",
            "Found in conversations: Explain the caret blink (parser does it), \
             Rename the config loader (parser reads)",
        ];
        assert_eq!(listed(&sections), lines);
        assert_eq!(sections[1].rows[0].project, Some(PathBuf::from("/p")));
        // Nothing left to add: no heading.
        let mut sections = unpinned(Vec::new(), shown, "parser");
        assert!(!add_found(&mut sections, &[], &all[..1], 10));
        assert_eq!(sections.len(), 1);
    }

    /// A turn's start is its own (now less what it has run), not when a list first saw it, and
    /// stays the same second from one read to the next.
    #[test]
    fn a_turn_starts_when_it_started() {
        let now = now() + Duration::from_millis(500);
        let start = turn_start(now, 14 * MINUTE);
        assert_eq!(start, Some(super::tests::now() - 14 * MINUTE));
        let step = Duration::from_millis(300);
        assert_eq!(turn_start(now + step, 14 * MINUTE + step), start);
        assert_eq!(turn_start(UNIX_EPOCH, Duration::from_secs(1)), None);
    }
}
