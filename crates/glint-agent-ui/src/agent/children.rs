//! Chats an agent starts: a chat's agent starts, writes to, waits for, reads and stops other chats
//! through the tools of Glint's own MCP server ([`glint_agent::children`]), and Glint tells it what
//! came of them.
//!
//! - **Handing the tools over.** Every chat that may start chats ([`policy`], the one place
//!   that says it) is given Glint's server beside the person's ([`AgentView::glints_server`]),
//!   with a token of its own: a call is known to be that chat's.
//! - **A started chat** ("child") is an ordinary [`AgentView`] the app opens in no tab
//!   ([`open_chats_with`]). The app's record keeps it alive, so its agent works with nobody
//!   looking; the person's Close Chat lets it go ([`let_go`]).
//! - **What came of a child** is looked at each time its thread changes
//!   (`AgentView::family_synced`) and kept in the [`Family`] until its parent was told: in
//!   the answer of a tool that waits, or in a message Glint writes to it once it is idle and
//!   its last turn ended well (`AgentView::hear`). A stopped, failed or just reopened chat
//!   is not woken: what it has not heard stands as rows over its field.
//! - **The record** is on disk (`<data dir>/child-chats.json`), so a closed parent and a
//!   restart lose no result; a chat opened again finds its place by its agent's session.

pub(super) mod about;
mod calls;
mod cards;
mod refused;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_agent::children::access::{self, Step};
use glint_agent::children::family::{Family, State};
use glint_agent::children::letters::{self, Came};
use glint_agent::children::server::{self, Offer, Request, Server, ServerError};
use glint_agent::children::{Policy, main_tools, tools};
use glint_agent::main_chat::Told as ToldFirst;
use glint_agent::mcp::{McpServer, Origin};
use glint_agent::{Agent, EntryId, EntryKind, FollowUp, Level, Signal, Went, tools as agent_tools};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Subscription, Task, WeakEntity};
use serde_json::{Value, json};

use super::main_chat::{self, MainChat};
use super::{AgentEvent, AgentView};
use glint_tools::agents;

use about::About;
use refused::Refused;

pub use calls::called;
pub use cards::NewsRow;
pub(super) use cards::from_words;

/// How long a child waits for the person before its parent is told: a permission the person
/// answers at once is no news.
pub const WAITS_AFTER: Duration = Duration::from_secs(30);

/// How many families with no chat open are kept, the newest: a past chat's children and
/// their last words stay readable for about as long as anyone goes back to it.
const KEPT_CLOSED: usize = 50;

/// How many of the chats a main chat started it remembers at least: it starts them for as long as
/// its project lives.
const KEPT_OF_MAIN: usize = 50;

/// How many characters of a command a child asks to run its parent is told.
const COMMAND_AT_MOST: usize = 300;

/// How many characters of a prompt name a child started without a title.
const TITLE_AT_MOST: usize = 60;

/// Opens a chat for the chat given, in its project and set up as the app sets up every chat,
/// with no tab. `None`: there is no window to make it in.
pub type OpenChat = Rc<dyn Fn(&Entity<AgentView>, &mut App) -> Option<Entity<AgentView>>>;

/// What the settings and the app say of started chats. Apart from the [`Registry`], which
/// changes with every child: a chat hands its servers over again when this changes.
#[derive(Clone, Default)]
struct Offered {
    /// `glint.agent.childChats`.
    on: bool,
    /// `glint.agent.maxChildChats`.
    running: usize,
    /// The server that answers the tools, and the program agents reach it through.
    server: Option<(Rc<Server>, String)>,
}

impl gpui_kit::Global for Offered {}

/// The chats that start chats, those they started, and what is still to be told.
#[derive(Default)]
struct Registry {
    open: Option<OpenChat>,
    /// Every chat, by its token.
    chats: HashMap<String, WeakEntity<AgentView>>,
    families: Vec<Family>,
    /// The parents open now, by their family.
    parents: HashMap<String, WeakEntity<AgentView>>,
    /// The children open now, by their family and id.
    children: HashMap<ChildKey, OpenChild>,
    /// The calls of `wait_for_chats` not answered yet.
    waits: Vec<calls::Wait>,
    /// How many of them there ever were: the next one's number.
    waited: u64,
    /// Where the families are kept; in memory only without one (tests).
    file: Option<PathBuf>,
    /// The last write of the file: each waits for the one before.
    writing: Option<Task<()>>,
}

impl gpui_kit::Global for Registry {}

/// A child in the record: its family and its id in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ChildKey {
    family: String,
    child: String,
}

/// A child open now.
struct OpenChild {
    chat: WeakEntity<AgentView>,
    /// Keeps a child its parent started in this run at work with no tab showing it, until the
    /// person closes it. One the person opened from the past chats is theirs, as any chat is.
    hold: Option<Entity<AgentView>>,
}

fn registry(cx: &mut App) -> &mut Registry {
    cx.default_global::<Registry>()
}

pub(super) fn family<'a>(id: &str, cx: &'a App) -> Option<&'a Family> {
    cx.try_global::<Registry>()?
        .families
        .iter()
        .find(|family| family.id == id)
}

/// The families of main chats.
pub(super) fn main_families(cx: &App) -> impl Iterator<Item = &Family> {
    cx.try_global::<Registry>()
        .into_iter()
        .flat_map(|registry| &registry.families)
        .filter(|family| family.is_main)
}

pub(super) fn family_mut<'a>(id: &str, cx: &'a mut App) -> Option<&'a mut Family> {
    registry(cx)
        .families
        .iter_mut()
        .find(|family| family.id == id)
}

// ----- what the app sets up -----

/// Whether chats may start chats (`glint.agent.childChats`), and how many of one chat's may
/// work at once (`glint.agent.maxChildChats`).
pub fn set_child_chats(on: bool, running: usize, cx: &mut App) {
    let offered = cx.try_global::<Offered>().cloned().unwrap_or_default();
    if offered.on != on || offered.running != running {
        cx.set_global(Offered {
            on,
            running,
            ..offered
        });
    }
}

/// How the app opens a chat with no tab.
pub fn open_chats_with(open: OpenChat, cx: &mut App) {
    registry(cx).open = Some(open);
}

/// Starts the server the tools come from. `program` is Glint's own program: an agent runs it
/// with [`server::HELPER_ARG`] to reach the server.
pub fn serve(program: String, cx: &mut App) -> Result<(), ServerError> {
    let signal = Signal::new();
    let (calls, taken) = std::sync::mpsc::channel();
    let woken = signal.clone();
    let server = Server::start(move |request| {
        // Nobody takes it once Glint quits: the request says so as it is dropped.
        if calls.send(request).is_ok() {
            woken.notify();
        }
    })?;
    cx.spawn(async move |cx| {
        loop {
            signal.wait().await;
            let now: Vec<Request> = taken.try_iter().collect();
            cx.update(|cx| {
                for request in now {
                    called(request, cx);
                }
            });
        }
    })
    .detach();
    let offered = cx.try_global::<Offered>().cloned().unwrap_or_default();
    cx.set_global(Offered {
        server: Some((Rc::new(server), program)),
        ..offered
    });
    Ok(())
}

/// Keeps who started whom in `file` (`<data dir>/child-chats.json`) from now on, reading what
/// it holds: the app names it as it starts, before any chat opens. A child that worked when
/// Glint quit was cut short, which its parent is told once it is opened.
pub fn keep_child_chats_in(file: Option<PathBuf>, cx: &mut App) {
    let families = file.as_deref().map(read_families).unwrap_or_default();
    let registry = registry(cx);
    registry.file = file;
    registry.families = families;
}

/// The families kept in `file`, as they are after a restart. One that does not read is left
/// out, and the log says which and why.
fn read_families(file: &Path) -> Vec<Family> {
    let unread = |why: &dyn std::fmt::Display| {
        log::warn!("agent chat: {}: {why}", file.display());
    };
    let kept: Vec<Value> = match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .inspect_err(|error| unread(error))
            .unwrap_or_default(),
        // No chat has started another yet.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            unread(&error);
            Vec::new()
        }
    };
    kept.iter()
        .filter_map(|family| {
            Family::from_json(family)
                .inspect_err(|error| unread(error))
                .ok()
        })
        .map(|mut family| {
            family.after_a_restart();
            family
        })
        .collect()
}

/// Writes the families to their file, off the UI thread, each write after the one before.
pub(super) fn save(cx: &mut App) {
    let registry = registry(cx);
    // The families of closed chats go, the oldest first; a main chat's stays.
    let open = |family: &Family| {
        family.is_main
            || registry
                .parents
                .get(&family.id)
                .is_some_and(|parent| parent.upgrade().is_some())
            || registry
                .children
                .iter()
                .any(|(key, child)| key.family == family.id && child.chat.upgrade().is_some())
    };
    let closed: Vec<String> = registry
        .families
        .iter()
        .filter(|family| !open(family))
        .map(|family| family.id.clone())
        .collect();
    let over = closed.len().saturating_sub(KEPT_CLOSED);
    registry
        .families
        .retain(|family| !closed[..over].contains(&family.id));
    let Some(file) = registry.file.clone() else {
        return;
    };
    let families = registry.families.clone();
    let before = registry.writing.take();
    let writing = cx.background_spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        let families: Vec<Value> = families.iter().map(Family::to_json).collect();
        let written = serde_json::to_vec(&families)
            .map_err(std::io::Error::from)
            .and_then(|bytes| {
                if let Some(folder) = file.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                // Written beside and renamed, so a crash mid-write leaves the old file whole.
                let temporary = file.with_extension("json.tmp");
                std::fs::write(&temporary, bytes)?;
                std::fs::rename(&temporary, &file)
            });
        if let Err(error) = written {
            log::warn!(
                "agent chat: the started chats are not kept in {}: {error}",
                file.display()
            );
        }
    });
    self::registry(cx).writing = Some(writing);
}

// ----- the policy -----

/// What `chat` may do with chats of its own: the one place that says it. An ordinary chat starts
/// one level of them, as many at once as the setting allows, and a chat it started one level fewer;
/// a project's main chat starts two. A terminal chat has no MCP server of Glint's, and an agent on
/// another machine cannot reach this one's.
pub fn policy(chat: &AgentView, cx: &App) -> Policy {
    let none = Policy {
        running: 0,
        levels: 0,
    };
    let Some(offered) = cx.try_global::<Offered>().filter(|offered| offered.on) else {
        return none;
    };
    if chat.is_terminal() || chat.remote().is_some() {
        return none;
    }
    if chat.is_main_chat() {
        return Policy::of_a_main_chat(offered.running);
    }
    match &chat.children.of {
        Some(of) => {
            family(&of.key.family, cx).map_or(none, |family| family.policy.of_its_children())
        }
        None => Policy::of_a_chat(offered.running),
    }
}

// ----- the chats -----

/// What a chat keeps of the chats it started, and of the one that started it.
pub(super) struct ChatChildren {
    /// What Glint's server knows the chat by.
    token: String,
    /// The family it is the parent of, once it started a chat.
    pub(super) family: Option<String>,
    /// The chat that started it.
    of: Option<ChildOf>,
    /// Up to where its parent knows what came of its turns: the newest entry when it last
    /// rested, or when the conversation came.
    told_to: Option<EntryId>,
    /// A turn of this conversation ended since it came: a chat only opened again is not woken.
    ended_here: bool,
    /// Its parent stopped the turn that runs.
    stopped_by_parent: bool,
    /// The end of the turn before that stop, when only a workflow was at work.
    stopped_after: Option<EntryId>,
    /// The end of the last turn its parent stopped.
    parents_stop: Option<EntryId>,
    /// Its first message, its parent's, has come to nothing yet.
    begins: bool,
    /// What its parent wrote came back to the field since it last rested, and never went.
    letter_back: bool,
    /// It waits for the person: for what, and the timer after which its parent is told.
    waiting: Option<(String, Task<()>)>,
    /// The session, title, account and branch its record names it by.
    pub(super) kept: Option<[String; 4]>,
    /// The project it is the main chat of.
    pub(super) main: Option<MainChat>,
    /// The person's queued message goes out: with nothing of Glint's before it.
    pub(super) sends_queued: bool,
    /// The main chat's conversation could not be read back.
    pub(super) unread: bool,
    /// What its agent is told beside Glint's other instructions: a main chat, and the chats under
    /// it.
    pub(super) told: Option<ToldFirst>,
    /// The result cards the person opened, by message and place in it.
    open_results: std::collections::HashSet<(EntryId, usize)>,
}

/// A child's place.
#[derive(Clone, Debug)]
struct ChildOf {
    key: ChildKey,
    /// It has a worktree of its own, not its parent's: what it did is found there.
    own_worktree: bool,
}

/// Whether a child works, waits for the person, or rests.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Stands {
    Works,
    /// For this.
    Waits(String),
    Rests,
}

/// Makes the chat known to Glint's server; it is forgotten as the chat ends.
pub(super) fn register(cx: &mut Context<AgentView>) -> (ChatChildren, Vec<Subscription>) {
    let token = server::token();
    let chat = cx.weak_entity();
    registry(cx).chats.insert(token.clone(), chat);
    let of_token = token.clone();
    let subscriptions = vec![
        cx.observe_global::<Offered>(|chat, cx| chat.refresh_mcp_now(cx)),
        // Whatever changed the chat is over by then: a turn that ended has gone on with a
        // queued message or another account, or it has not.
        cx.observe_self(|chat, cx| {
            chat.family_synced(cx);
            chat.hear(cx);
        }),
        cx.on_release(move |chat, cx| {
            registry(cx).chats.remove(&of_token);
            if let Some((server, _)) = cx
                .try_global::<Offered>()
                .and_then(|offered| offered.server.as_ref())
            {
                server.withdraw(&of_token);
            }
            chat.closed(cx);
        }),
    ];
    let children = ChatChildren {
        token,
        family: None,
        of: None,
        told_to: None,
        ended_here: false,
        stopped_by_parent: false,
        stopped_after: None,
        parents_stop: None,
        begins: false,
        letter_back: false,
        waiting: None,
        kept: None,
        main: None,
        sends_queued: false,
        unread: false,
        told: None,
        open_results: std::collections::HashSet::new(),
    };
    (children, subscriptions)
}

/// Whether the record keeps `chat` alive: a started chat, which works on with no tab.
pub fn is_held(chat: &Entity<AgentView>, cx: &App) -> bool {
    cx.try_global::<Registry>().is_some_and(|registry| {
        registry
            .children
            .values()
            .any(|child| child.hold.as_ref() == Some(chat))
    })
}

/// The person closed `chat`: a started chat is no longer kept alive, and ends with its last
/// tab. Returns whether it was kept.
pub fn let_go(chat: &Entity<AgentView>, cx: &mut App) -> bool {
    let held = registry(cx)
        .children
        .values_mut()
        .find(|child| child.hold.as_ref() == Some(chat));
    // Dropped after the record is let go of: the chat's end changes it.
    let hold = held.and_then(|child| child.hold.take());
    hold.is_some()
}

/// Something came of a child of `family`: the calls that wait are answered, the parent hears
/// the rest when it can, and the record is kept.
pub(super) fn tell(family: &str, cx: &mut App) {
    calls::answer_waits(family, cx);
    if let Some(parent) = registry(cx)
        .parents
        .get(family)
        .and_then(WeakEntity::upgrade)
    {
        parent.update(cx, |parent, cx| {
            parent.hear(cx);
            cx.notify();
        });
    }
    save(cx);
}

/// What the parent of `family` was told changed: the rows over its field and its cards say so.
fn redraw_parent(family: &str, cx: &mut App) {
    let parent = open_parent(family, cx);
    // Later: the parent may be what runs now.
    cx.defer(move |cx| {
        if let Some(parent) = parent {
            parent.update(cx, |_, cx| cx.notify());
        }
    });
}

/// The title of the parent of `family` changed: its children say who started them.
fn redraw_children(family: &str, cx: &mut App) {
    let children: Vec<WeakEntity<AgentView>> = registry(cx)
        .children
        .iter()
        .filter(|(key, _)| key.family == family)
        .map(|(_, child)| child.chat.clone())
        .collect();
    cx.defer(move |cx| {
        for child in children {
            child.update(cx, |_, cx| cx.notify()).ok();
        }
    });
}

/// [`tell`], once what runs now is done: a child tells from inside its own update.
fn tell_later(family: &str, cx: &mut App) {
    let family = family.to_owned();
    cx.defer(move |cx| tell(&family, cx));
}

/// Something was told: the calls that wait for `family` have less to wait for.
pub(super) fn answer_waits_later(family: &str, cx: &mut App) {
    let family = family.to_owned();
    cx.defer(move |cx| calls::answer_waits(&family, cx));
}

/// The mode of its agent's own that `chat` is in: an added agent's, which the person picked.
/// What it does without asking only that agent knows.
fn own_mode(chat: &AgentView) -> Option<&str> {
    chat.session
        .agent_mode()
        .filter(|_| matches!(chat.agent(), Agent::Added(_)))
}

/// How far `chat` goes without asking, at least: what a parent may pass on. In a mode of its
/// agent's own that is nothing, for all Glint knows.
fn may_do(chat: &AgentView) -> Step {
    match own_mode(chat) {
        Some(_) => Step::Read,
        None => access::step(chat.agent(), chat.session.mode()),
    }
}

/// How far `chat` may go without asking, at most: what its parent must not be below to write
/// to it. In a mode of its agent's own that may be anything.
fn may_do_at_most(chat: &AgentView) -> Step {
    match own_mode(chat) {
        Some(_) => Step::All,
        None => access::step(chat.agent(), chat.session.mode()),
    }
}

/// Whether `parent` may act through `child`: it does no more without asking than the parent.
/// The same agent in the same mode of its own does the same.
fn may_write_to(parent: &AgentView, child: &AgentView) -> bool {
    let same_own_mode = own_mode(parent).is_some()
        && parent.agent() == child.agent()
        && own_mode(parent) == own_mode(child);
    same_own_mode || may_do_at_most(child) <= may_do(parent)
}

impl AgentView {
    // ----- the tools -----

    /// What Glint's server knows this chat by (tests call the tools with it).
    pub fn chats_token(&self) -> &str {
        &self.children.token
    }

    /// Glint's own server, for this chat's agent: what it offers is set first. `taken` are the
    /// names of the servers given with it. `None`: this chat starts no chats.
    pub(super) fn glints_server(&self, taken: &[&str], cx: &App) -> Option<McpServer> {
        let (server, program) = cx.try_global::<Offered>()?.server.as_ref()?;
        let token = &self.children.token;
        let policy = policy(self, cx);
        let (instructions, tools) = if self.is_main_chat() {
            // The memory and the tasks are its own, whether or not chats may start chats.
            (
                main_tools::instructions(policy),
                main_tools::list(policy, &startable(cx)),
            )
        } else if policy.starts_chats() {
            (
                tools::instructions(policy),
                tools::list(policy, &startable(cx)),
            )
        } else {
            server.withdraw(token);
            return None;
        };
        server.offer(
            token,
            Offer {
                instructions,
                tools,
            },
        );
        let is_taken = |name: &str| taken.iter().any(|taken| taken.eq_ignore_ascii_case(name));
        let name = std::iter::once("glint".to_owned())
            .chain(std::iter::once("glint-chats".to_owned()))
            .chain((2..).map(|n| format!("glint-chats-{n}")))
            .find(|name| !is_taken(name))?;
        let mut given = McpServer::local(&name, program, &[server::HELPER_ARG]);
        given.origin = Origin::Glint;
        given.env = [
            (server::PORT_VAR.to_owned(), server.port().to_string()),
            (server::TOKEN_VAR.to_owned(), token.clone()),
        ]
        .into();
        Some(given)
    }

    /// The name Glint's own server has in this chat, when it was given.
    pub(super) fn glints_server_name(&self) -> Option<&str> {
        self.session
            .mcp()
            .servers
            .iter()
            .find(|server| server.origin == Origin::Glint)
            .map(|server| server.name.as_str())
    }

    // ----- as a child: what its parent is told -----

    /// The chat changed: its parent hears what came of it, and its record names the session
    /// it goes on in.
    fn family_synced(&mut self, cx: &mut Context<Self>) {
        self.keep_place(cx);
        self.settle_what_was_told(cx);
        self.tell_parent(cx);
    }

    /// The record names this chat's session, title, account and folder: how it is found again.
    fn keep_place(&mut self, cx: &mut Context<Self>) {
        if self.children.family.is_none() && self.children.of.is_none() {
            return;
        }
        let pick = self.pick();
        let worktree = self.chat_worktree();
        let summary = self.summary();
        let now = [
            summary.as_ref().map(|summary| summary.id.clone()),
            self.title(),
            Some(pick.id().to_owned()),
            worktree.map(|worktree| worktree.branch.clone()),
        ]
        .map(Option::unwrap_or_default);
        if self.children.kept.as_ref() == Some(&now) {
            return;
        }
        let place = worktree
            .map(|worktree| format!("{}, branch {}", worktree.cwd.display(), worktree.branch));
        let title = now[1].clone();
        self.children.kept = Some(now);
        let session = summary.as_ref().map(super::rewind::kept_session);
        if let Some(family) = self
            .children
            .family
            .as_deref()
            .and_then(|id| family_mut(id, cx))
        {
            family.title = title.clone();
            // A chat that has no session yet keeps the one it was found by.
            if let Some(session) = &session {
                family.session = session.clone();
            }
        }
        let agent_name = pick.title(cx);
        if let Some(of) = &self.children.of
            && let Some(child) =
                family_mut(&of.key.family, cx).and_then(|family| family.child_mut(&of.key.child))
        {
            child.title = title;
            child.agent = pick.id().to_owned();
            child.agent_name = agent_name;
            if let Some(session) = session {
                child.session = session;
            }
            if of.own_worktree
                && let Some(place) = place
            {
                child.place = place;
            }
        }
        // The other side draws this one's title.
        if let Some(of) = &self.children.of {
            redraw_parent(&of.key.family, cx);
        }
        if let Some(family) = self.children.family.clone() {
            redraw_children(&family, cx);
        }
        save(cx);
    }

    /// What this chat is doing, as its parent sees it.
    pub(super) fn stands(&self) -> Stands {
        if let Some(about) = self.waits_for_the_person() {
            return Stands::Waits(about);
        }
        let thread = self.session.thread();
        // A message queued behind a turn that ended well goes at once.
        let goes_on = !self.session.queued().is_empty()
            && thread.last_turn_went_well()
            && self.worktree_ended().is_none();
        // A workflow of its own that runs is its work too.
        let works = self.is_working()
            || self.switching()
            || self.messages_wait()
            || self.setup_running()
            || !self.ready.waiting.is_empty()
            || goes_on;
        if works { Stands::Works } else { Stands::Rests }
    }

    /// What the person has to do before this chat goes on, in words for its parent.
    fn waits_for_the_person(&self) -> Option<String> {
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(pending) = self.session.thread().pending_permissions().first() {
            let request = &pending.request;
            let question =
                agent_tools::permission_question(&request.tool_name, &request.input, self.root());
            return Some(match request.tool_name.as_str() {
                "AskUserQuestion" => match request.input["questions"][0]["question"].as_str() {
                    Some(question) => one_line(question),
                    None => About::Question.to_string(),
                },
                "Bash" => {
                    let command = one_line(request.input["command"].as_str().unwrap_or_default());
                    let cut: String = command.chars().take(COMMAND_AT_MOST).collect();
                    format!("{question} {cut}").trim_end().to_owned()
                }
                _ => question,
            });
        }
        if let Some(question) = self.session.thread().pending_mcp_questions().first() {
            let asks = About::Asks {
                server: question.server.clone(),
                message: one_line(&question.message),
            };
            return Some(asks.to_string());
        }
        if self.setup_has_messages() && !self.setup_running() {
            return Some(About::Setup.to_string());
        }
        if self.ready.waiting.is_empty() {
            return None;
        }
        if self.offers_trust_card() {
            return Some(About::Trust.to_string());
        }
        (self.lacks().is_some() && !self.is_downloading())
            .then(|| About::NotReady(self.session.agent().label().to_owned()).to_string())
    }

    /// Tells the record what this chat, started by another, came to.
    fn tell_parent(&mut self, cx: &mut Context<Self>) {
        let Some(of) = self.children.of.clone() else {
            return;
        };
        let stands = self.stands();
        self.tell_earlier_ends(&of.key, &stands, cx);
        let Some(state) = family(&of.key.family, cx)
            .and_then(|family| family.child(&of.key.child))
            .map(|child| child.state)
        else {
            return;
        };
        match stands {
            Stands::Works => {
                if self.children.waiting.take().is_some() {
                    // Its card says at once what it does.
                    redraw_parent(&of.key.family, cx);
                }
                self.now_works(&of.key, state, cx);
            }
            Stands::Waits(about) => {
                let known = self
                    .children
                    .waiting
                    .as_ref()
                    .is_some_and(|(waiting, _)| *waiting == about);
                if known {
                    return;
                }
                // It worked, or its parent was told of another question.
                self.now_works(&of.key, state, cx);
                redraw_parent(&of.key.family, cx);
                let timer = cx.background_executor().timer(WAITS_AFTER);
                let still = about.clone();
                let of = of.clone();
                let task = cx.spawn(async move |this, cx| {
                    timer.await;
                    this.update(cx, |_, cx| {
                        if let Some(family) = family_mut(&of.key.family, cx) {
                            family.waits(&of.key.child, &still);
                        }
                        tell_later(&of.key.family, cx);
                    })
                    .ok();
                });
                self.children.waiting = Some((about, task));
            }
            Stands::Rests => {
                self.children.waiting = None;
                let told_to = self.children.told_to;
                let ended = self.last_end() > told_to;
                let came = self.came_after(told_to);
                self.children.told_to = self.last_entry();
                if !ended && !state.is_working() {
                    return;
                }
                let stopped = std::mem::take(&mut self.children.stopped_by_parent);
                let begins = std::mem::take(&mut self.children.begins);
                let letter = std::mem::take(&mut self.children.letter_back) || begins;
                let reply = self.last_reply();
                // What it rests after when nothing new came: its last turn, already told.
                let (before, why) = match self.came_after(None) {
                    Some(_)
                        if self.children.parents_stop.is_some()
                            && self.last_end() == self.children.parents_stop =>
                    {
                        (Came::StoppedByParent, String::new())
                    }
                    Some(before) => before,
                    None => (Came::Stopped, String::new()),
                };
                // Its workflow was stopped after its last turn ended: no turn says so.
                let after = self.children.stopped_after.take();
                let workflow_stopped = stopped && after.is_some() && after == self.last_end();
                if workflow_stopped || (stopped && matches!(came, Some((Came::Stopped, _)))) {
                    self.children.parents_stop = self.last_end();
                }
                let Some(family) = family_mut(&of.key.family, cx) else {
                    return;
                };
                let child = &of.key.child;
                match came {
                    // Its parent's stop, before any turn ran: whatever stands in the thread is
                    // no error.
                    _ if stopped && (!ended || workflow_stopped) => {
                        family.ended(child, Came::Stopped, "", &reply, true);
                    }
                    Some((came, about)) => {
                        let by_parent = stopped && came == Came::Stopped;
                        family.ended(child, came, &about, &reply, by_parent);
                    }
                    // The person took back what it was to go on with. Its parent waits for
                    // what came of its own words, not of the person's.
                    None => family.taken_back(child, before, &why, letter),
                }
                tell_later(&of.key.family, cx);
            }
        }
    }

    /// Tells of the turns that ended since the parent was last told and were followed by more: a
    /// queued message, the person's next one. Every turn's words count, not only the last one's.
    /// One that failed or was cut off and went on by itself (another account, Send Now) came to
    /// nothing yet: what it goes on to is told. Neither did one that left a workflow behind: Claude
    /// Code goes on with no message when the workflow ends, and both turns are told as one.
    fn tell_earlier_ends(&mut self, key: &ChildKey, stands: &Stands, cx: &mut Context<Self>) {
        let thread = self.session.thread();
        let entries = thread.entries();
        // Since when a workflow may have ended a turn that Claude Code goes on from by itself.
        let launched = entries.iter().position(|entry| {
            Some(entry.id) > self.children.told_to
                && matches!(&entry.kind, EntryKind::Tool(tool) if tool.workflow.is_some())
        });
        let mut ends: Vec<usize> = Vec::new();
        // Whether a message that starts a turn came after the entry looked at.
        let mut followed = false;
        // At rest, the newest is the one it rests after.
        let mut newest = *stands == Stands::Rests;
        for (at, entry) in entries.iter().enumerate().rev() {
            if Some(entry.id) <= self.children.told_to {
                break;
            }
            match &entry.kind {
                EntryKind::User { .. } if !thread.is_steered(entry.id) => followed = true,
                EntryKind::TurnEnd(end) => {
                    let goes_on_alone = !followed
                        && launched.is_some_and(|launched| launched < at)
                        && !end.stopped
                        && end.error.is_none();
                    if !std::mem::take(&mut newest) && !goes_on_alone {
                        ends.push(at);
                    }
                    followed = false;
                }
                _ => {}
            }
        }
        let Some(last) = ends.first().and_then(|at| entries.get(*at)) else {
            return;
        };
        self.children.told_to = Some(last.id);
        self.children.begins = false;
        let well: Vec<String> = ends
            .iter()
            .rev()
            .filter(|at| {
                matches!(&entries[**at].kind, EntryKind::TurnEnd(end)
                    if !end.stopped && end.error.is_none())
            })
            .map(|at| self.reply_before(*at))
            .collect();
        if well.is_empty() {
            return;
        }
        if let Some(family) = family_mut(&key.family, cx) {
            for reply in &well {
                family.ended(&key.child, Came::Finished, "", reply, false);
            }
            family.works(&key.child);
        }
        tell_later(&key.family, cx);
    }

    /// The record's child `key` was `state` and works now; the parent draws it so.
    fn now_works(&self, key: &ChildKey, state: State, cx: &mut Context<Self>) {
        if state == State::Works {
            return;
        }
        if let Some(family) = family_mut(&key.family, cx) {
            family.works(&key.child);
        }
        redraw_parent(&key.family, cx);
    }

    /// The newest end of a turn in the thread.
    fn last_end(&self) -> Option<EntryId> {
        self.session
            .thread()
            .entries()
            .iter()
            .rev()
            .find(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
            .map(|entry| entry.id)
    }

    /// The newest entry of the thread.
    fn last_entry(&self) -> Option<EntryId> {
        self.session.thread().entries().last().map(|entry| entry.id)
    }

    /// What became of the last turn after the entry `known`, and the error it failed with.
    /// `None`: no turn ran, and nothing says that one could not.
    pub(super) fn came_after(&self, known: Option<EntryId>) -> Option<(Came, String)> {
        let thread = self.session.thread();
        let since = thread
            .entries()
            .iter()
            .rev()
            .take_while(|entry| Some(entry.id) > known);
        for entry in since {
            match &entry.kind {
                EntryKind::TurnEnd(summary) if summary.stopped => {
                    return Some((Came::Stopped, String::new()));
                }
                EntryKind::TurnEnd(summary) => match &summary.error {
                    None => return Some((Came::Finished, String::new())),
                    Some(why) if !why.trim().is_empty() => {
                        return Some((Came::Failed, why.clone()));
                    }
                    // The notice above it says why.
                    Some(_) => {}
                },
                EntryKind::Notice {
                    level: Level::Error,
                    text,
                } => return Some((Came::Failed, text.clone())),
                EntryKind::User { .. } if !thread.is_steered(entry.id) => break,
                _ => {}
            }
        }
        if self.offers_install() {
            let agent = self.session.agent().product().to_owned();
            return Some((Came::Failed, About::NotInstalled(agent).to_string()));
        }
        None
    }

    /// The last words of the last turn: what it said after its last step, or before it when it
    /// said nothing after.
    fn last_reply(&self) -> String {
        self.reply_before(self.session.thread().entries().len())
    }

    /// The last words of the turn whose entries end before the one at `end`.
    fn reply_before(&self, end: usize) -> String {
        let thread = self.session.thread();
        let mut said: Vec<&str> = Vec::new();
        for entry in thread.entries().iter().take(end).rev() {
            match &entry.kind {
                EntryKind::Text { text, .. } if !text.trim().is_empty() => said.push(text.trim()),
                EntryKind::Tool(_) if !said.is_empty() => break,
                EntryKind::User { .. } if !thread.is_steered(entry.id) => break,
                _ => {}
            }
        }
        said.reverse();
        said.join("\n\n")
    }

    /// The chat ends (its last tab closed and nothing keeps it): a turn that ran ends with it,
    /// which its parent hears.
    fn closed(&mut self, cx: &mut App) {
        if let Some(id) = &self.children.family {
            // Nobody is there to read what it waited for: the results are kept for later.
            registry(cx).waits.retain(|wait| !wait.is_of(id));
        }
        let Some(of) = self.children.of.take() else {
            return;
        };
        registry(cx).children.remove(&of.key);
        let reply = self.last_reply();
        let Some(family) = family_mut(&of.key.family, cx) else {
            return;
        };
        if family
            .child(&of.key.child)
            .is_some_and(|child| child.state.is_working())
        {
            family.ended(&of.key.child, Came::Stopped, "", &reply, false);
            tell_later(&of.key.family, cx);
        }
    }

    /// Whether `entry` is what Glint wrote about the chats this one started: a card.
    pub(super) fn is_results(&self, entry: EntryId) -> bool {
        self.session
            .thread()
            .entries()
            .iter()
            .find(|e| e.id == entry)
            .is_some_and(|e| matches!(&e.kind, EntryKind::User { text, .. } if letters::said(text).is_none()))
    }

    // ----- as a parent: hearing of its children -----

    /// The person went back to a message of this chat: it is not woken before they went on,
    /// since what it was doing is no longer there.
    pub(super) fn family_went_back(&mut self) {
        self.children.ended_here = false;
    }

    /// A turn of this chat ended.
    pub(super) fn family_turn_ended(&mut self) {
        self.children.ended_here = true;
    }

    /// Whether Glint may write to this chat by itself now: it is idle, its last turn ended well and
    /// in this run, and nothing of the person's goes first. A main chat only while a window of its
    /// project is open.
    fn may_be_woken(&self, cx: &App) -> bool {
        let thread = self.session.thread();
        self.children.ended_here
            && self.has_a_window(cx)
            && !self.is_working()
            && thread.last_turn_went_well()
            && self.session.queued().is_empty()
            && !self.switching()
            && !self.messages_wait()
            && !self.setup_holds_messages()
            && !self.is_going_back()
            && self.worktree_ended().is_none()
            && self.ready.waiting.is_empty()
            && self.usage.retry.is_none()
            && self.opening.is_none()
            && self.resuming.is_none()
            && !self.reopen_pending()
    }

    /// Writes to this chat what came of the chats it started, all of it in one message, when
    /// it may be woken; else it waits.
    fn hear(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.children.family.clone() else {
            return;
        };
        if !family(&id, cx).is_some_and(Family::has_news) {
            return;
        }
        if !self.has_a_window(cx) {
            // It goes with the person's next message, not as a window opens.
            self.children.ended_here = false;
        }
        if !self.may_be_woken(cx) {
            return;
        }
        let news = family_mut(&id, cx)
            .map(Family::take_news)
            .unwrap_or_default();
        self.send_letter(&letters::results(&news), cx);
        answer_waits_later(&id, cx);
        save(cx);
    }

    /// Sends what Glint, not the person, writes to this chat's agent, leaving the field and
    /// what is attached there alone. It does not make the agent the one the person used last.
    fn send_letter(&mut self, text: &str, cx: &mut Context<Self>) {
        let attached = std::mem::take(&mut self.attachments);
        self.send_now(text, cx);
        self.attachments = attached;
        cx.notify();
    }

    /// Takes what its parent wrote: into the turn that runs where the agent can take it, else
    /// after it; a chat that rests starts a turn. The error is why it cannot.
    fn take_letter(&mut self, text: &str, cx: &mut Context<Self>) -> Result<Taken, Refused> {
        if let Some(ended) = self.worktree_ended() {
            return Err(Refused::Ended(ended.clone()));
        }
        if self.is_going_back() {
            return Err(Refused::GoingBack);
        }
        if !self.turn_runs() {
            self.send_letter(text, cx);
            // It works from now on: another call that comes with this one counts it.
            self.family_synced(cx);
            return Ok(Taken::Sent);
        }
        if self.children.stopped_by_parent {
            // The turn its parent stopped is still ending, and takes nothing in: this goes as
            // soon as it has.
            self.session.send_after_the_stop(text);
            cx.notify();
            return Ok(Taken::Queued);
        }
        let went = self
            .session
            .follow_up(text, &[], FollowUp::Steer, Instant::now());
        self.after_follow_up(cx);
        Ok(match went {
            Went::Steered(_) | Went::Ran => Taken::Steered,
            Went::Queued(_) => Taken::Queued,
        })
    }

    /// Something is written to this chat: what comes of it is news, though its parent had
    /// stopped what went before.
    pub(super) fn family_goes_on(&mut self) {
        self.children.stopped_by_parent = false;
    }

    /// What a message that did not go leaves for the field: the person's and another chat's
    /// words. What came of chats this one started is no words of theirs: it is news again,
    /// as rows over the field.
    pub(super) fn words_back(&mut self, text: &str, cx: &mut Context<Self>) -> Option<String> {
        // Results that went with the person's own words, or alone.
        let with_words = letters::split_words(text);
        let results = with_words.map_or(text, |(results, _)| results);
        if let Some(told) = letters::read_results(results) {
            if let Some(family) = self
                .children
                .family
                .as_deref()
                .and_then(|id| family_mut(id, cx))
            {
                family.put_back(&told);
            }
            // The person took it back: it is not sent again by itself.
            self.children.ended_here = false;
            save(cx);
            return with_words.map(|(_, words)| words.to_owned());
        }
        self.children.letter_back |= letters::read_from_parent(text).is_some();
        Some(letters::said(text).map_or_else(|| text.to_owned(), |said| said.into_owned()))
    }

    /// The chat that started this one, or that this one started, `id`: brought to the front, or
    /// opened from the past chats.
    fn show_family_chat(&self, chat: Option<EntityId>, session: &Value, cx: &mut Context<Self>) {
        let session = super::rewind::read_kept_session(session, cx);
        if chat.is_some() || session.is_some() {
            cx.emit(AgentEvent::ShowChat { chat, session });
        }
    }

    /// Opens the chat this one started, `id` (its card's title).
    pub fn open_child_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(family_id) = self.children.family.clone() else {
            return;
        };
        let key = ChildKey {
            family: family_id,
            child: id.to_owned(),
        };
        let open = open_child(&key, cx).map(|chat| chat.entity_id());
        let session = family(&key.family, cx)
            .and_then(|family| family.child(id))
            .map(|child| child.session.clone())
            .unwrap_or_default();
        self.show_family_chat(open, &session, cx);
    }

    /// Opens the chat that started this one (`glint.agent.openParentChat`). `false`: none did.
    pub fn open_parent_chat(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(of) = self.children.of.clone() else {
            return false;
        };
        let open = open_parent(&of.key.family, cx).map(|chat| chat.entity_id());
        let session = family(&of.key.family, cx)
            .map(|family| family.session.clone())
            .unwrap_or_default();
        self.show_family_chat(open, &session, cx);
        true
    }

    /// Whether another chat started this one.
    pub fn is_child(&self) -> bool {
        self.children.of.is_some()
    }

    /// Whether the chat that started this one is open.
    pub fn parent_is_open(&self, cx: &App) -> bool {
        self.children
            .of
            .as_ref()
            .is_some_and(|of| open_parent(&of.key.family, cx).is_some())
    }

    /// Whether the chat that started this one goes on from its end by itself, so that the
    /// person needs no word of it: that chat is open, and works or may be woken. One that was
    /// stopped, failed or was only opened again keeps the result as a row over its field, and
    /// says nothing by itself.
    pub fn parent_goes_on(&self, cx: &App) -> bool {
        self.children
            .of
            .as_ref()
            .and_then(|of| open_parent(&of.key.family, cx))
            .is_some_and(|parent| {
                let parent = parent.read(cx);
                parent.stands() != Stands::Rests || parent.may_be_woken(cx)
            })
    }

    /// The family this chat is the parent of, and its place in the one it was started in: the
    /// list shows it under its parent.
    pub(super) fn family_place(&self) -> (Option<String>, Option<(String, usize)>) {
        let of = self.children.of.as_ref().map(|of| {
            let number = of
                .key
                .child
                .rsplit('-')
                .next()
                .and_then(|number| number.parse().ok())
                .unwrap_or(0);
            (of.key.family.clone(), number)
        });
        (self.children.family.clone(), of)
    }

    // ----- a chat opened again, and one that goes on in another agent -----

    /// The conversation was replaced: the ends it came with are old, and it is not woken
    /// before a turn of it ends.
    pub(super) fn family_thread_replaced(&mut self) {
        self.children.told_to = self.last_entry();
        self.children.ended_here = false;
        self.children.stopped_by_parent = false;
        self.children.parents_stop = None;
        self.children.begins = false;
        self.children.letter_back = false;
        self.children.open_results.clear();
    }

    /// What the tab keeps of the chat's place among chats that start chats.
    pub(super) fn saved_family(&self) -> (Value, Value) {
        let of = self.children.of.as_ref().map(|of| {
            json!({
                "family": of.key.family,
                "chat": of.key.child,
                "ownWorktree": of.own_worktree,
            })
        });
        (json!(self.children.family), json!(of))
    }

    /// Takes back what [`saved_family`](Self::saved_family) kept.
    pub(super) fn restore_family(&mut self, state: &Value, cx: &mut Context<Self>) {
        if let Some(id) = state.get("family").and_then(Value::as_str) {
            self.be_parent_of(id.to_owned(), cx);
        }
        if let Some(of) = state.get("startedBy")
            && let (Some(family), Some(child)) = (of["family"].as_str(), of["chat"].as_str())
        {
            let key = ChildKey {
                family: family.to_owned(),
                child: child.to_owned(),
            };
            self.be_child(key, of["ownWorktree"] == true, cx);
        }
    }

    /// The conversation `id` came back into this chat: it takes its place again, as a parent
    /// and as a child, unless another open chat has it.
    pub(super) fn find_family(&mut self, agent: Agent, id: &str, cx: &mut Context<Self>) {
        let is_it = |session: &Value| {
            session["id"].as_str() == Some(id) && session["agent"].as_str() == Some(agent.as_str())
        };
        let mut parent = None;
        let mut child = None;
        for family in cx
            .try_global::<Registry>()
            .map(|registry| registry.families.as_slice())
            .unwrap_or_default()
        {
            // A main chat's is found by its own record.
            if is_it(&family.session) && !family.is_main {
                parent = Some(family.id.clone());
            }
            if let Some(found) = family.children().iter().find(|child| is_it(&child.session)) {
                let key = ChildKey {
                    family: family.id.clone(),
                    child: found.id.clone(),
                };
                child = Some((key, !found.place.is_empty(), found.title.clone()));
            }
        }
        if let Some(family) = parent.filter(|_| self.children.family.is_none()) {
            self.be_parent_of(family, cx);
        }
        if let Some((key, own_worktree, title)) = child.filter(|_| self.children.of.is_none())
            && self.be_child(key, own_worktree, cx)
            && self.custom_title.is_none()
            && !title.is_empty()
        {
            self.custom_title = Some(title);
        }
    }

    /// This chat is the parent of `family` from now on, unless another open chat is.
    fn be_parent_of(&mut self, id: String, cx: &mut Context<Self>) {
        let other = open_parent(&id, cx).is_some_and(|open| open.entity_id() != cx.entity_id());
        if other || family(&id, cx).is_none() {
            return;
        }
        let me = cx.weak_entity();
        registry(cx).parents.insert(id.clone(), me);
        self.children.family = Some(id);
        self.children.kept = None;
        // The lists put its children under it.
        self.check_tab(cx);
        cx.notify();
    }

    /// This chat is the child `key` from now on, unless another open chat is. Returns whether
    /// it is.
    fn be_child(&mut self, key: ChildKey, own_worktree: bool, cx: &mut Context<Self>) -> bool {
        let other = open_child(&key, cx).is_some_and(|open| open.entity_id() != cx.entity_id());
        let known =
            family(&key.family, cx).is_some_and(|family| family.child(&key.child).is_some());
        if other || !known {
            return false;
        }
        let me = cx.weak_entity();
        registry(cx).children.insert(
            key.clone(),
            OpenChild {
                chat: me,
                hold: None,
            },
        );
        let told = memory_for(&key.family, cx);
        self.set_told(told, cx);
        self.children.of = Some(ChildOf { key, own_worktree });
        self.children.kept = None;
        // It may start fewer chats than an ordinary one, or none.
        self.refresh_mcp_now(cx);
        self.check_tab(cx);
        cx.notify();
        true
    }

    /// The chat goes on in another one: its children go with it.
    pub(super) fn hand_family_over(&mut self) -> Option<String> {
        self.children.family.clone()
    }

    /// Takes the children of the chat this one goes on from.
    pub(super) fn take_family(&mut self, id: String, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        registry(cx).parents.insert(id.clone(), me);
        self.children.family = Some(id);
        self.children.kept = None;
        // The lists put its children under it.
        self.check_tab(cx);
        cx.notify();
    }

    /// The chat went on in another one, which has its children now.
    pub(super) fn family_handed_over(&mut self, cx: &mut Context<Self>) {
        let gone = self.children.family.as_deref().is_some_and(|id| {
            open_parent(id, cx).is_some_and(|now| now.entity_id() != cx.entity_id())
        });
        if gone {
            self.children.family = None;
            self.check_tab(cx);
        }
    }
}

/// The record has a family for the main chat `main`.
pub(super) fn keep_main_family(main: &MainChat, cx: &mut App) {
    if family(&main.id, cx).is_some() {
        return;
    }
    let mut family = Family::new(
        main.id.clone(),
        main_chat::TITLE.to_owned(),
        Policy::of_a_main_chat(0),
    );
    family.is_main = true;
    family.project = Some(main.project.clone());
    registry(cx).families.push(family);
}

/// What a chat started in `family` is told: the project's memory, under its main chat.
fn memory_for(id: &str, cx: &App) -> Option<ToldFirst> {
    let project = family(id, cx)?.project.clone()?;
    Some(ToldFirst {
        project,
        is_main: false,
    })
}

/// How a child took what its parent wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// Into the turn that runs.
    Steered,
    /// It goes when the turn has ended.
    Queued,
    /// A turn starts with it, or once what it waits for is there.
    Sent,
}

/// The parent of `family`, while it is open.
fn open_parent(family: &str, cx: &App) -> Option<Entity<AgentView>> {
    cx.try_global::<Registry>()?.parents.get(family)?.upgrade()
}

/// The child `key`, while it is open.
fn open_child(key: &ChildKey, cx: &App) -> Option<Entity<AgentView>> {
    cx.try_global::<Registry>()?
        .children
        .get(key)?
        .chat
        .upgrade()
}

/// The agents and profiles a chat can start.
fn startable(cx: &App) -> Vec<tools::Startable> {
    agents::picks(cx)
        .iter()
        .map(|pick| tools::Startable {
            id: pick.id().to_owned(),
            name: pick.title(cx),
        })
        .collect()
}
