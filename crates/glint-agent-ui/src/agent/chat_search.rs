//! Searching chats by what they say, for the list in Chats.
//!
//! - [`ChatSearch`]: the app's one search service. It keeps the text of every chat it read
//!   ([`Index`]): in `<data dir>/chat-search/` once the app names that folder
//!   ([`keep_text_in`]), in memory where it names none (tests, screenshots). It reads the
//!   chats the lists ask for in the background, newest first, a few at a time, so a list
//!   shows what it found as reading goes on; a chat is read again only when the file its
//!   text came from changed. An ACP agent's chat is not read: Glint keeps the text it
//!   showed, when a turn ends and when the chat is loaded ([`keep_shown`]). With
//!   `glint.agent.searchChatText` off ([`set_enabled`]) nothing is read or kept, and what
//!   was kept is deleted.
//! - [`TextSearch`]: one list's search by text: the chats it covers ([`Scope`]: every chat of
//!   its projects, not only the newest the list shows), the query, the chats found by their
//!   text in order, how far reading has got, and the ACP chats it could search by their
//!   titles only.
//!
//! Reading goes newest first and a list searches only the chats from the newest down to the
//! first one not read yet, so a chat found by its text joins the end of what was found:
//! nothing found before it moves.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use glint_agent::Agent;
use glint_agent::acp;
use glint_agent::codex;
use glint_agent::history::{self, SessionSummary};
use glint_agent::remote_chat;
use glint_agent::search::{self, Index, Indexed, Part, Query, Record, Snippet, Source, Who};
use gpui_kit::{
    AnyElement, App, AppContext as _, AvailableSpace, Bounds, Context, Div, Element, ElementId,
    Entity, Global, GlobalElementId, HighlightStyle, Hsla, InspectorElementId, InteractiveElement,
    IntoElement, LayoutId, ParentElement, Pixels, SharedString, Style, Styled, StyledText,
    Subscription, Task, Window, div, point, px, size,
};

use super::paired::machines_of;

/// A chat, by its agent and its session.
type Key = (Agent, String);

fn key_of(summary: &SessionSummary) -> Key {
    (summary.agent, summary.id.clone())
}

/// How many transcripts are read in one go, at most: a list shows what it found after each
/// go.
const TRANSCRIPTS_AT_A_TIME: usize = 16;

/// How many bytes of transcripts are read in one go, at most (the first is read however
/// long it is).
const BYTES_AT_A_TIME: u64 = 4 << 20;

/// How many Codex threads one Codex server reads in one go.
const THREADS_AT_A_TIME: usize = 32;

/// How long before a listing was taken a chat may have changed and still be missing from it:
/// Codex gives a thread's time in whole seconds, so a thread that came just after the listing
/// was taken may carry a time just before it. Its kept text stays until a later listing.
const LISTING_SLACK: Duration = Duration::from_secs(2);

/// A chat a list searches by its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// The chat, as its list (or the transcripts' folder) names it.
    pub summary: SessionSummary,
    /// The known project it is a chat of, where the list names one: a chat of a linked
    /// worktree is its repository's project's. `None` for a folder of transcripts.
    pub project: Option<PathBuf>,
    /// The file its text is read from, as it was when the list looked: the chat is read
    /// again when it changes. `None` for an ACP agent's chat, whose text Glint keeps as it
    /// showed it.
    pub source: Option<Source>,
    /// Codex's binary (empty: find `codex`), for a Codex thread.
    pub codex: String,
}

impl Candidate {
    fn key(&self) -> Key {
        key_of(&self.summary)
    }

    /// Its text is read from a file (Claude Code's transcript, Codex's thread); an ACP
    /// agent's is kept as Glint showed it, or is not known.
    fn readable(&self) -> bool {
        !self.summary.agent.speaks_acp()
    }
}

// ----- the service -----

/// The app's search in what chats say. See the [module docs](self).
pub struct ChatSearch {
    /// `glint.agent.searchChatText`.
    on: bool,
    /// Where text is kept (`None`: in memory only).
    dir: Option<PathBuf>,
    /// The kept text, once read from its folder (`None` until then), shared with the work
    /// running in the background.
    index: Arc<Mutex<Option<Index>>>,
    /// The chats waiting to be read, newest first.
    queue: Vec<Candidate>,
    /// Each chat looked at, by its agent and session, with the source it was read (or found
    /// current) with: one whose source is still that, or older, is "settled", its text as
    /// kept.
    settled: HashMap<Agent, HashMap<String, Option<Source>>>,
    /// The chats that went (to the Trash, or archived) since the kept text was last let go
    /// of, by agent, with when they went: there is nothing of them to read, and a list that
    /// still names one counts it as read and finds nothing in it. A listing taken after one
    /// went that names it brings it back (put back from the Trash, unarchived).
    gone: HashMap<Agent, HashMap<String, Instant>>,
    /// The chats whose text could not be read, by agent: settled, so a search does not wait
    /// for them, and not searched; the lists say so. One read later drops out.
    unread: HashMap<Agent, HashSet<String>>,
    /// Text of chats Glint showed, waiting to be kept.
    to_keep: Vec<Record>,
    /// Chats whose kept text is to go (they went to the Trash, or were archived, or their
    /// agent no longer lists them).
    to_forget: Vec<Key>,
    /// Complete listings taken before the kept text was read in, with when their list
    /// started: the chats they no longer name are forgotten once it is.
    unlisted: Vec<(Vec<Complete>, Instant)>,
    /// Everything kept is to go: the setting was turned off.
    to_forget_all: bool,
    /// Counts the changes to kept text that were not reading (text kept as shown, a chat
    /// forgotten): a list searches everything again after one.
    changes: u64,
    /// Counts the times the kept text was let go of (the setting turned off, another folder):
    /// what a step begun before found is not this text's.
    epoch: u64,
    /// The step running in the background.
    working: Option<Task<()>>,
    /// Chats waiting stay unread (see [`hold_reading`]).
    held: bool,
}

/// Where the app keeps its [`ChatSearch`].
struct Registry(Entity<ChatSearch>);

impl Global for Registry {}

/// The app's search service (made the first time it is asked for, on, in memory).
pub fn service(cx: &mut App) -> Entity<ChatSearch> {
    if let Some(registry) = cx.try_global::<Registry>() {
        return registry.0.clone();
    }
    let service = cx.new(|_| ChatSearch {
        on: true,
        dir: None,
        index: Arc::default(),
        queue: Vec::new(),
        settled: HashMap::new(),
        gone: HashMap::new(),
        unread: HashMap::new(),
        to_keep: Vec::new(),
        to_forget: Vec::new(),
        unlisted: Vec::new(),
        to_forget_all: false,
        changes: 0,
        epoch: 0,
        working: None,
        held: false,
    });
    cx.set_global(Registry(service.clone()));
    service
}

/// Keeps searched text in `dir` (`<data dir>/chat-search/`) from now on: the app names it as
/// it starts. With none, text is kept in memory only.
pub fn keep_text_in(dir: Option<PathBuf>, cx: &mut App) {
    let service = service(cx);
    service.update(cx, |service, cx| {
        if service.dir == dir {
            return;
        }
        service.dir = dir;
        // What was read from the other folder is not this one's.
        service.let_go(cx);
    });
}

/// Turns the search by text on or off (`glint.agent.searchChatText`). Off, the lists find
/// chats by their titles only, nothing is read or kept, and what was kept is deleted.
pub fn set_enabled(on: bool, cx: &mut App) {
    let service = service(cx);
    service.update(cx, |service, cx| {
        // The settings change for many other keys: the same value again changes nothing.
        if service.on == on {
            return;
        }
        service.on = on;
        service.changes += 1;
        cx.notify();
        if !on {
            // Whatever was kept goes, also a folder a run with the setting on left: the
            // service starts on, so the app turning it off as it starts deletes that too.
            service.let_go(cx);
            service.to_forget_all = true;
            service.work(cx);
        }
    });
}

/// Holds the chats waiting to be read where they are, or lets them be read. glint-shot's
/// scenes show a list while chats are read ("Reading chats… N of M"), which in a scene ends
/// before its picture is taken.
pub fn hold_reading(held: bool, cx: &mut App) {
    let service = service(cx);
    service.update(cx, |service, cx| {
        service.held = held;
        service.work(cx);
    });
}

/// Whether chats are searched by their text (`glint.agent.searchChatText`).
pub fn is_enabled(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_none_or(|registry| registry.0.read(cx).on)
}

/// The text kept of `agent`'s chat `session`, once the kept text was read (tests).
pub fn kept(agent: Agent, session: &str, cx: &App) -> Option<Vec<Part>> {
    let registry = cx.try_global::<Registry>()?;
    let service = registry.0.read(cx);
    let index = service.lock();
    Some(
        index
            .as_ref()?
            .get(agent.as_str(), session)?
            .record
            .parts
            .clone(),
    )
}

/// Keeps `parts` as the text of the chat `summary` names, as Glint showed it (an ACP agent's
/// chat, when one of its turns ended or it was loaded): an agent's reply is its Markdown,
/// kept as the text it shows. Nothing is kept with the setting off.
///
/// `summary.modified` is when the chat last changed, as far as the caller knows
/// (`UNIX_EPOCH`: not known); a later time kept before stands, since reading a chat back is
/// no change of it. A listing cut at its newest chats tells the older ones past it by that
/// time.
pub fn keep_shown(summary: &SessionSummary, parts: Vec<Part>, cx: &mut App) {
    let service = service(cx);
    service.update(cx, |service, cx| {
        if !service.on {
            return;
        }
        let record = Record::of(summary, None, parts);
        service
            .to_keep
            .retain(|kept| kept.agent != record.agent || kept.session != record.session);
        service.to_keep.push(record);
        // Shown, it is back if it went, and its text is as kept: an ACP chat has no file. A
        // forgetting that waits for the work before it would come after this keeping.
        if let Some(gone) = service.gone.get_mut(&summary.agent) {
            gone.remove(&summary.id);
        }
        service
            .to_forget
            .retain(|(agent, session)| *agent != summary.agent || *session != summary.id);
        service
            .settled
            .entry(summary.agent)
            .or_default()
            .insert(summary.id.clone(), None);
        service.work(cx);
    });
}

/// Forgets the kept text of `agent`'s chat `session`: it went to the Trash, or was archived.
/// The lists stop showing it as found at once.
pub fn forget(agent: Agent, session: &str, cx: &mut App) {
    let service = service(cx);
    service.update(cx, |service, cx| {
        if let Some(settled) = service.settled.get_mut(&agent) {
            settled.remove(session);
        }
        service
            .gone
            .entry(agent)
            .or_default()
            .insert(session.to_string(), Instant::now());
        cx.notify();
        service.queue.retain(|candidate| {
            candidate.summary.agent != agent || candidate.summary.id != session
        });
        service
            .to_keep
            .retain(|kept| kept.agent != agent.as_str() || kept.session != session);
        service.to_forget.push((agent, session.to_string()));
        service.work(cx);
    });
}

/// A step of the work the service does in the background, one at a time.
enum Step {
    /// Delete everything kept (the setting is off).
    ForgetAll(Option<PathBuf>),
    /// Read the kept text from its folder.
    Open(Option<PathBuf>),
    /// Keep text Glint showed, and forget chats.
    Keep {
        dir: Option<PathBuf>,
        keep: Vec<Record>,
        forget: Vec<Key>,
    },
    /// Read these chats (newest first) unless what is kept of them is current, and keep
    /// them.
    Read {
        dir: Option<PathBuf>,
        chats: Vec<Candidate>,
    },
}

/// What a step did.
enum Done {
    /// The kept text, read from its folder.
    Opened(Index),
    /// Kept text changed other than by reading.
    Changed,
    /// These chats are settled, each with the source it was read with, and whether its
    /// text was read.
    Read(Vec<(Key, Option<Source>, bool)>),
}

impl ChatSearch {
    fn lock(&self) -> MutexGuard<'_, Option<Index>> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the setting is on.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether the kept text was read from its folder: until then no chat is settled.
    pub fn is_open(&self) -> bool {
        self.lock().is_some()
    }

    /// Counts the changes to kept text other than reading (see [`Self::changes`]).
    fn changes(&self) -> u64 {
        self.changes
    }

    /// Whether `candidate`'s text is as kept: read (or found current) with its source as the
    /// list saw it or a newer one (another list saw the file later), or, for an ACP chat,
    /// looked at once the kept text was read. A chat that went is settled: there is nothing
    /// to read.
    fn is_settled(&self, candidate: &Candidate) -> bool {
        let summary = &candidate.summary;
        if self.is_gone(summary) {
            return true;
        }
        self.settled
            .get(&summary.agent)
            .and_then(|settled| settled.get(summary.id.as_str()))
            .is_some_and(|kept| covers(*kept, candidate.source))
    }

    /// Whether the text of the chat `summary` names could not be read when it was last
    /// looked at.
    fn is_unread(&self, summary: &SessionSummary) -> bool {
        self.unread
            .get(&summary.agent)
            .is_some_and(|unread| unread.contains(summary.id.as_str()))
    }

    /// Whether the chat `summary` names went (to the Trash, or archived).
    fn is_gone(&self, summary: &SessionSummary) -> bool {
        self.gone
            .get(&summary.agent)
            .is_some_and(|gone| gone.contains_key(summary.id.as_str()))
    }

    /// The chats a listing taken at `listed_at` named that went before it (a transcript put
    /// back from the Trash, a thread unarchived in its agent's own app) are back: read again
    /// when asked for, and found.
    fn listed_again(&mut self, candidates: &[Candidate], listed_at: Instant) {
        for candidate in candidates {
            let summary = &candidate.summary;
            if let Some(gone) = self.gone.get_mut(&summary.agent)
                && gone
                    .get(summary.id.as_str())
                    .is_some_and(|went| *went < listed_at)
            {
                gone.remove(summary.id.as_str());
            }
        }
    }

    /// Forgets the kept text of the chats that `complete` listings no longer name: deleted outside
    /// Glint, as a transcript removed by hand, a thread archived in Codex's own app or a chat
    /// deleted in Cursor. A chat a list started at `listed_at` still names counts as gone, as one
    /// sent to the Trash: read, with nothing found in it. A listing taken later that names it
    /// brings it back, read again when asked for (an ACP chat: kept again when it is shown). Until
    /// the kept text is read in, the listings wait.
    fn forget_unlisted(
        &mut self,
        complete: Vec<Complete>,
        listed_at: Instant,
        cx: &mut Context<Self>,
    ) {
        if !self.on || complete.is_empty() {
            return;
        }
        let found = self.lock().as_ref().map(|index| unlisted(&complete, index));
        let Some(mut unlisted) = found else {
            self.unlisted.push((complete, listed_at));
            return;
        };
        // Text Glint just showed, waiting to be kept: the chat is there.
        unlisted.retain(|(agent, session)| {
            !self
                .to_keep
                .iter()
                .any(|kept| kept.agent == agent.as_str() && kept.session == *session)
        });
        if unlisted.is_empty() {
            return;
        }
        for (agent, session) in &unlisted {
            if let Some(settled) = self.settled.get_mut(agent) {
                settled.remove(session);
            }
            if let Some(unread) = self.unread.get_mut(agent) {
                unread.remove(session);
            }
            self.gone
                .entry(*agent)
                .or_default()
                .insert(session.clone(), listed_at);
        }
        self.queue
            .retain(|candidate| !unlisted.contains(&candidate.key()));
        self.to_forget.extend(unlisted);
        self.changes += 1;
        cx.notify();
        self.work(cx);
    }

    /// Lets go of the kept text in memory: what was read, and what waits to be read. The
    /// lists search anew.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        *self.lock() = None;
        self.epoch += 1;
        self.queue.clear();
        self.to_keep.clear();
        self.to_forget.clear();
        self.unlisted.clear();
        self.settled.clear();
        self.gone.clear();
        self.unread.clear();
        self.changes += 1;
        cx.notify();
    }

    /// Asks for `candidates` (newest first) to be read, those not settled: they join the
    /// chats waiting, all of them newest first.
    fn want(&mut self, candidates: &[Candidate], cx: &mut Context<Self>) {
        if !self.on {
            return;
        }
        let mut queued: HashMap<Key, usize> = self
            .queue
            .iter()
            .enumerate()
            .map(|(at, candidate)| (candidate.key(), at))
            .collect();
        let mut added = false;
        for candidate in candidates {
            if self.is_settled(candidate) {
                continue;
            }
            match queued.get(&candidate.key()) {
                // Two lists saw the file at different times: the newer one is read.
                Some(&at) => {
                    if !covers(self.queue[at].source, candidate.source) {
                        self.queue[at] = candidate.clone();
                    }
                }
                None => {
                    queued.insert(candidate.key(), self.queue.len());
                    self.queue.push(candidate.clone());
                    added = true;
                }
            }
        }
        if added {
            self.queue
                .sort_by_key(|candidate| std::cmp::Reverse(candidate.summary.modified));
        }
        self.work(cx);
    }

    /// The next step to run: deleting everything first, then reading the kept text in when
    /// there is work for it, keeping and forgetting, then reading the newest chats waiting.
    fn next_step(&mut self) -> Option<Step> {
        let dir = self.dir.clone();
        if self.to_forget_all {
            self.to_forget_all = false;
            *self.lock() = None;
            return Some(Step::ForgetAll(dir));
        }
        if !self.on {
            return None;
        }
        let work = !self.queue.is_empty() || !self.to_keep.is_empty() || !self.to_forget.is_empty();
        if !work {
            return None;
        }
        if self.lock().is_none() {
            return Some(Step::Open(dir));
        }
        if !self.to_keep.is_empty() || !self.to_forget.is_empty() {
            return Some(Step::Keep {
                dir,
                keep: std::mem::take(&mut self.to_keep),
                forget: std::mem::take(&mut self.to_forget),
            });
        }
        if self.held {
            return None;
        }
        let first = self.queue.first()?;
        let take = match first.summary.agent {
            // An ACP chat is only looked up: every one waiting at once.
            agent if agent.speaks_acp() => self
                .queue
                .iter()
                .take_while(|candidate| candidate.summary.agent.speaks_acp())
                .count(),
            // One Codex server reads the threads of one folder, a few dozen in one go.
            Agent::Codex => {
                let (codex, folder) = (first.codex.clone(), first.summary.folder.clone());
                self.queue
                    .iter()
                    .take(THREADS_AT_A_TIME)
                    .take_while(|candidate| {
                        candidate.summary.agent == Agent::Codex
                            && candidate.codex == codex
                            && candidate.summary.folder == folder
                    })
                    .count()
            }
            _ => {
                let mut bytes = 0;
                self.queue
                    .iter()
                    .take(TRANSCRIPTS_AT_A_TIME)
                    .take_while(|candidate| {
                        let first = bytes == 0;
                        bytes += candidate.source.map_or(0, |source| source.size).max(1);
                        candidate.summary.agent == Agent::Claude
                            && (first || bytes <= BYTES_AT_A_TIME)
                    })
                    .count()
            }
        };
        let chats: Vec<Candidate> = self.queue.drain(..take.max(1)).collect();
        Some(Step::Read { dir, chats })
    }

    /// Runs the next step in the background, unless one runs; each that ends starts the
    /// next.
    fn work(&mut self, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        let Some(step) = self.next_step() else {
            return;
        };
        let index = self.index.clone();
        let epoch = self.epoch;
        let running = cx.background_spawn(async move { run(step, &index) });
        self.working = Some(cx.spawn(async move |this, cx| {
            let done = running.await;
            this.update(cx, |this, cx| {
                this.working = None;
                // Begun before the kept text was let go of: not this text's.
                let current = this.epoch == epoch;
                match done {
                    Done::Opened(index) if current => {
                        *this.lock() = Some(index);
                        this.changes += 1;
                        for (complete, listed_at) in std::mem::take(&mut this.unlisted) {
                            this.forget_unlisted(complete, listed_at, cx);
                        }
                    }
                    Done::Opened(_) => {}
                    Done::Changed => this.changes += 1,
                    Done::Read(settled) if current => {
                        for ((agent, id), source, read) in settled {
                            // Settled already with the file as it was later (another list
                            // looked later, and its read came first): that stands.
                            let settled = this.settled.entry(agent).or_default();
                            let later =
                                |kept: &Option<Source>| *kept != source && covers(*kept, source);
                            if settled.get(&id).is_some_and(later) {
                                continue;
                            }
                            settled.insert(id.clone(), source);
                            let unread = this.unread.entry(agent).or_default();
                            if read {
                                unread.remove(&id);
                            } else {
                                unread.insert(id);
                            }
                        }
                    }
                    Done::Read(_) => {}
                }
                cx.notify();
                this.work(cx);
            })
            .ok();
        }));
    }
}

fn lock(index: &Mutex<Option<Index>>) -> MutexGuard<'_, Option<Index>> {
    index.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether text read from the file as it was at `kept` is current for a list that saw the
/// file at `listed`: the same file, or a newer one (a list that looked earlier is not behind
/// what another list read later). An ACP chat has no file.
fn covers(kept: Option<Source>, listed: Option<Source>) -> bool {
    match (kept, listed) {
        (None, None) => true,
        (Some(kept), Some(listed)) => kept == listed || kept.modified > listed.modified,
        _ => false,
    }
}

/// The chats `index` keeps text of that `complete` listings no longer name: of a listing's
/// agent, in one of its folders, last changed before it was taken. A chat several listings
/// cover goes only if none names it.
fn unlisted(complete: &[Complete], index: &Index) -> Vec<Key> {
    index
        .chats()
        .filter_map(|chat| {
            let record = &chat.record;
            let mut agent = None;
            for listing in complete.iter().filter(|listing| {
                listing.agent.as_str() == record.agent && listing.folders.contains(&record.folder)
            }) {
                if listing.named.contains(&record.session) || record.modified >= listing.before {
                    return None;
                }
                agent = Some(listing.agent);
            }
            Some((agent?, record.session.clone()))
        })
        .collect()
}

/// Runs `step` (in the background).
fn run(step: Step, index: &Mutex<Option<Index>>) -> Done {
    match step {
        Step::ForgetAll(dir) => {
            if let Some(dir) = dir
                && let Err(error) = search::forget_all(&dir)
            {
                log::warn!("chat search: cannot delete {}: {error}", dir.display());
            }
            Done::Changed
        }
        Step::Open(dir) => Done::Opened(match &dir {
            Some(dir) => Index::open(dir),
            None => Index::in_memory(),
        }),
        Step::Keep { dir, keep, forget } => {
            for record in keep {
                // An agent's reply is kept as the text it shows.
                let parts = record
                    .parts
                    .into_iter()
                    .map(|part| match part.who {
                        Who::Agent => Part::agent(search::plain(&part.text)),
                        Who::Person => part,
                    })
                    .filter(|part| !part.text.trim().is_empty())
                    .collect();
                // Read back, a chat is as old as when it last changed: the later time stands.
                let kept = lock(index).as_ref().and_then(|index| {
                    let chat = index.get(&record.agent, &record.session)?;
                    Some(chat.record.modified)
                });
                let modified = kept.map_or(record.modified, |kept| kept.max(record.modified));
                let record = Record {
                    parts,
                    modified,
                    ..record
                };
                if let Some(dir) = &dir
                    && let Err(error) = Index::write(dir, &record)
                {
                    log::warn!("chat search: cannot keep {}: {error}", record.session);
                }
                let chat = Indexed::of(record);
                if let Some(index) = lock(index).as_mut() {
                    index.hold(chat);
                }
            }
            for (agent, session) in forget {
                if let Some(index) = lock(index).as_mut() {
                    index.forget(agent.as_str(), &session);
                }
            }
            Done::Changed
        }
        Step::Read { dir, chats } => Done::Read(read(dir.as_deref(), chats, index)),
    }
}

/// Reads `chats` whose kept text is not current, keeps them, and says each is settled with
/// its source. One that cannot be read is settled too: it is read again once its file
/// changes.
fn read(
    dir: Option<&std::path::Path>,
    chats: Vec<Candidate>,
    index: &Mutex<Option<Index>>,
) -> Vec<(Key, Option<Source>, bool)> {
    // Kept as read from the file as the list saw it, or as it was later (another list
    // looked later, and its read came first).
    let current = |candidate: &Candidate| {
        lock(index).as_ref().is_some_and(|index| {
            let summary = &candidate.summary;
            index
                .get(summary.agent.as_str(), &summary.id)
                .is_some_and(|kept| covers(kept.record.source, candidate.source))
        })
    };
    let mut unread: HashSet<Key> = HashSet::new();
    let mut records = Vec::new();
    let mut codex: Vec<&Candidate> = Vec::new();
    for candidate in &chats {
        if !candidate.readable() || current(candidate) {
            continue;
        }
        let text = match candidate.summary.agent {
            // Glint keeps it itself: its agent's own transcript is on that machine.
            _ if candidate.summary.machine.is_some() => {
                search::read_kept(&candidate.summary, candidate.source)
                    .map_err(|error| error.to_string())
            }
            Agent::Claude => search::read_transcript(&candidate.summary, candidate.source)
                .map_err(|error| error.to_string()),
            _ => {
                codex.push(candidate);
                continue;
            }
        };
        match text {
            Ok(record) => records.push(record),
            Err(error) => {
                log::debug!(
                    "chat search: cannot read {}: {error}",
                    candidate.summary.path.display()
                );
                unread.insert(candidate.key());
            }
        }
    }
    if let Some(first) = codex.first() {
        let ids: Vec<String> = codex
            .iter()
            .map(|candidate| candidate.summary.id.clone())
            .collect();
        let folder = match first.summary.folder.as_os_str().is_empty() {
            true => std::env::temp_dir(),
            false => first.summary.folder.clone(),
        };
        let texts = codex::history::threads_text(&first.codex, &folder, &ids);
        for (candidate, (_, text)) in codex.iter().zip(texts) {
            match text {
                Ok(parts) => records.push(Record::of(&candidate.summary, candidate.source, parts)),
                Err(error) => {
                    log::debug!(
                        "chat search: cannot read Codex thread {}: {error}",
                        candidate.summary.id
                    );
                    unread.insert(candidate.key());
                }
            }
        }
    }
    for record in records {
        if let Some(dir) = dir
            && let Err(error) = Index::write(dir, &record)
        {
            log::warn!("chat search: cannot keep {}: {error}", record.session);
        }
        let chat = Indexed::of(record);
        if let Some(index) = lock(index).as_mut() {
            index.hold(chat);
        }
    }
    chats
        .iter()
        .map(|candidate| {
            let key = candidate.key();
            let read = !unread.contains(&key);
            (key, candidate.source, read)
        })
        .collect()
}

// ----- one list's search -----

/// How much of a found chat's line the words before the place may take, at most.
const BEFORE_SHARE: f32 = 1. / 3.;

/// A found chat's line, as both lists draw it: the words before the place, at most a third of the
/// line, giving way a whole word at a time from their start with "…" in their place
/// ([`words_before_that_fit`]); then the query in `matched`'s color and the words after it, cut at
/// their end. However narrow the row, the query shows: the words before it give way first.
/// `selector` names the line for tests, and its parts `{selector}-before` and `{selector}-at`;
/// [`shown_before`] tells what it drew before the query.
pub fn found_line(snippet: &Snippet, matched: Hsla, selector: String) -> Div {
    let (before, at) = snippet.text.split_at(snippet.matched.start);
    let line = FoundLine {
        before: SharedString::from(before.to_string()),
        at: SharedString::from(at.to_string()),
        query: snippet.matched.len(),
        matched,
        selector: selector.clone(),
    };
    div()
        .debug_selector(move || selector)
        .flex()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(line)
}

/// What of `before`, the words before a found place, fits in `room`, as `width` measures a text the
/// way the line draws it: all of it when it fits; else "…" and the last whole words that fit, never
/// a part of a word; "…" alone when not even the last word fits, and nothing when "…" does not
/// either.
pub fn words_before_that_fit(before: &str, room: Pixels, width: impl Fn(&str) -> Pixels) -> String {
    if width(before) <= room {
        return before.to_string();
    }
    let ellipsis = width("…");
    // The words, without the "…" the snippet put where it cut them: one "…" is drawn.
    let words = before.strip_prefix('…').unwrap_or(before);
    // From the first word on, each next word starts after a blank; the first of them whose
    // words to the end fit wins.
    for (blank, _) in words.match_indices(' ') {
        let rest = &words[blank + 1..];
        if rest.trim().is_empty() {
            break;
        }
        if ellipsis + width(rest) <= room {
            return format!("…{rest}");
        }
    }
    if ellipsis <= room {
        "…".to_string()
    } else {
        String::new()
    }
}

thread_local! {
    /// What each found line drew before its place at its last frame, by the line's
    /// selector ([`shown_before`]).
    static SHOWN_BEFORE: RefCell<HashMap<String, String>> = RefCell::default();
}

/// What the found line named `selector` drew of the words before its place, at its last
/// frame on this thread (tests): `None` when it was not drawn.
pub fn shown_before(selector: &str) -> Option<String> {
    SHOWN_BEFORE.with(|shown| shown.borrow().get(selector).cloned())
}

/// A found chat's line, laid out at the width it is drawn at: how many of the words before
/// the place fit is known only then ([`found_line`]).
struct FoundLine {
    /// The words before the place.
    before: SharedString,
    /// The query, as the chat says it, and the words after it.
    at: SharedString,
    /// The query's length at the start of `at`.
    query: usize,
    /// The query's color.
    matched: Hsla,
    /// The line's selector, which names its parts.
    selector: String,
}

impl Element for FoundLine {
    type RequestLayoutState = ();
    /// The words before the place that fit, then the rest, each laid out where it is drawn.
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // One line of text, as wide as the row lets it be.
        let height = window.text_style().line_height_in_pixels(window.rem_size());
        let mut style = Style {
            flex_grow: 1.,
            flex_shrink: 1.,
            ..Style::default()
        };
        style.min_size.width = px(0.).into();
        style.size.height = height.into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let system = window.text_system().clone();
        let shown = words_before_that_fit(&self.before, bounds.size.width * BEFORE_SHARE, |text| {
            system
                .shape_line(
                    SharedString::from(text.to_string()),
                    font_size,
                    &[style.to_run(text.len())],
                    None,
                )
                .width()
        });
        SHOWN_BEFORE.with(|drawn| {
            drawn
                .borrow_mut()
                .insert(self.selector.clone(), shown.clone())
        });
        let height = AvailableSpace::Definite(bounds.size.height);
        let mut parts = Vec::with_capacity(2);
        let mut taken = px(0.);
        if !shown.is_empty() {
            let selector = format!("{}-before", self.selector);
            let mut before = div()
                .debug_selector(move || selector)
                .flex_none()
                .whitespace_nowrap()
                .child(shown)
                .into_any_element();
            taken = before
                .layout_as_root(size(AvailableSpace::MaxContent, height), window, cx)
                .width
                .min(bounds.size.width);
            before.prepaint_at(bounds.origin, window, cx);
            parts.push(before);
        }
        let rest = (bounds.size.width - taken).max(px(0.));
        let selector = format!("{}-at", self.selector);
        let mut at = div()
            .debug_selector(move || selector)
            .w(rest)
            .min_w_0()
            .truncate()
            .child(StyledText::new(self.at.clone()).with_highlights([(
                0..self.query,
                HighlightStyle {
                    color: Some(self.matched),
                    ..Default::default()
                },
            )]))
            .into_any_element();
        at.prepaint_as_root(
            point(bounds.origin.x + taken, bounds.origin.y),
            size(AvailableSpace::Definite(rest), height),
            window,
            cx,
        );
        parts.push(at);
        parts
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        parts: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for part in parts {
            part.paint(window, cx);
        }
    }
}

/// Where a list's Claude Code chats are.
#[derive(Clone, Debug, PartialEq)]
pub enum Transcripts {
    /// The transcripts of these projects, each with the linked worktrees of its repository.
    Projects(Vec<PathBuf>),
    /// The transcripts in one folder (tests, screenshots).
    Folder(PathBuf),
}

/// The chats a list searches by their text.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    /// Claude Code's chats: every transcript there, not only the newest the list shows.
    pub transcripts: Option<Transcripts>,
    /// The other agents' chats, each agent's as it listed them for a project (Claude Code's
    /// here are left out when `transcripts` names where they are). Of a project Codex
    /// listed, every thread is listed again for the search, page by page; past an ACP
    /// agent's cut listing, the text Glint kept of its older chats there is searched, and
    /// the agent is asked for every chat it has there.
    pub listed: Vec<Listing>,
    /// Codex's binary (empty: find `codex`), to list and read its threads with.
    pub codex: String,
}

impl Scope {
    /// The known projects whose chats these are, each once.
    fn projects(&self) -> Vec<PathBuf> {
        let mut projects = match &self.transcripts {
            Some(Transcripts::Projects(projects)) => projects.clone(),
            Some(Transcripts::Folder(_)) | None => Vec::new(),
        };
        projects.extend(self.listed.iter().map(|listing| listing.project.clone()));
        projects.sort();
        projects.dedup();
        projects
    }
}

/// One agent's chats of one project, as the agent listed them for a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    /// The known project they are chats of.
    pub project: PathBuf,
    /// The agent that listed them.
    pub agent: Agent,
    /// Every chat it gave, newest first: not only those among the newest the list shows.
    pub chats: Vec<SessionSummary>,
    /// It may have older chats than it gave: it gave as many as it was asked for, or an ACP
    /// agent's pages were left unasked.
    pub cut: bool,
    /// It names every chat the agent has of the project: an ACP agent's answer that went to its
    /// last page in every folder of the project and left none out past the list's limit. The text
    /// Glint kept of a chat such a listing no longer names is deleted. Codex's threads and Claude
    /// Code's transcripts are listed again for the search, which tells it for them: theirs is not
    /// read.
    pub complete: bool,
    /// How the ACP agent that listed them starts. Where its listing was cut, the search lists every
    /// chat it has of the project through it: the text Glint kept of an older chat it no longer
    /// names is deleted. `None` for Claude Code and Codex.
    pub acp: Option<glint_agent::acp::AcpAgent>,
    /// The folders the agent was asked about for them: the project's folder and its linked
    /// worktrees' as they were then. A listing that names every chat names those of these
    /// folders only: a worktree linked since was not asked about.
    pub folders: Vec<PathBuf>,
}

/// A chat found by its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The chat, titled as Past Chats titles it.
    pub summary: SessionSummary,
    /// The known project it is a chat of (see [`Candidate::project`]).
    pub project: Option<PathBuf>,
    /// The words around the first place it says the query.
    pub snippet: Snippet,
    /// The query it was found for, as typed: opened from its row, the chat finds that,
    /// also while the list searches a newer query and still shows this row.
    pub query: String,
}

/// One list's search by text. See the [module docs](self).
pub struct TextSearch {
    service: Entity<ChatSearch>,
    /// What the list covers, as last named.
    scope: Option<Scope>,
    /// The scope the candidates are listed of (or are being listed of): chats are listed
    /// once the list searches by text, not each time it opens.
    listed: Option<Scope>,
    /// The chats listed of it, newest first.
    listed_chats: Arc<Vec<Candidate>>,
    /// Where an ACP agent's listing was cut: its older chats whose text is kept are searched
    /// too.
    beyond: Vec<Beyond>,
    /// The ACP agents asked for every chat they have of a project, past their cut listings, as last
    /// asked.
    every: Vec<Every>,
    /// They were asked in this search: a list that lists its chats again while it searches
    /// (a chat ended a turn, one went to the Trash) does not start them again.
    every_asked: bool,
    /// Asking them, in the background, after the candidates were listed. What they no longer
    /// name loses its kept text, and its row goes; the rest of the search does not wait.
    listing_every: Option<Task<()>>,
    /// The chats in it, newest first, once listed: those listed, and those past a cut
    /// listing whose text is kept.
    candidates: Arc<Vec<Candidate>>,
    /// The candidates were handed to the service to be read.
    asked: bool,
    /// Listing the chats of the scope, in the background.
    listing: Option<Task<()>>,
    /// The query as typed.
    query: String,
    /// What is searched for: `None` when the list finds by titles only (a query of one
    /// character, blanks, the setting off).
    searcher: Option<Query>,
    /// Counts the searches started anew (a new query, new chats, kept text changed).
    generation: u64,
    /// The generation whose search [`Self::found`] holds the results of.
    found_for: Option<u64>,
    /// The service's changes as last seen.
    changes: u64,
    /// How many of the candidates, from the newest, were searched for the query.
    searched: usize,
    /// What was found in them, in their order.
    found: Vec<Found>,
    /// How many of the candidates whose text is read are read, and how many there are.
    read: (usize, usize),
    /// Every candidate is settled: read, or found current.
    settled_all: bool,
    /// The ACP chats of the scope Glint has no text of, per agent.
    by_title: Vec<(Agent, usize)>,
    /// The chats of the scope whose text could not be read, per agent.
    unread: Vec<(Agent, usize)>,
    /// The agents that stopped listing a project's chats partway, past a list cut at its
    /// newest: the older ones are not searched.
    short: Vec<Agent>,
    /// The search running in the background, and whether to search again once it ends.
    searching: Option<Task<()>>,
    again: bool,
    _service: Subscription,
}

impl TextSearch {
    /// A list's search, with nothing to search yet.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let service = service(cx);
        let watch = cx.observe(&service, |this, _, cx| this.service_changed(cx));
        let changes = service.read(cx).changes();
        Self {
            service,
            scope: None,
            listed: None,
            listed_chats: Arc::default(),
            beyond: Vec::new(),
            every: Vec::new(),
            every_asked: false,
            listing_every: None,
            candidates: Arc::default(),
            asked: false,
            listing: None,
            query: String::new(),
            searcher: None,
            generation: 0,
            found_for: None,
            changes,
            searched: 0,
            found: Vec::new(),
            read: (0, 0),
            settled_all: true,
            by_title: Vec::new(),
            unread: Vec::new(),
            short: Vec::new(),
            searching: None,
            again: false,
            _service: watch,
        }
    }

    /// The list covers `scope` from now on. Its chats are listed (their files looked at,
    /// none read) in the background as a search by text starts, and again when the scope
    /// changes while one goes on.
    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.scope.as_ref() == Some(&scope) {
            return;
        }
        self.scope = Some(scope);
        if self.searcher.is_some() {
            self.list(cx);
        }
    }

    /// Lists the chats of the scope in the background, then searches them anew.
    fn list(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        self.listed = Some(scope.clone());
        let listed_at = Instant::now();
        let records = machines_of(cx).and_then(|machines| machines.records());
        let listed = cx.background_spawn(async move { candidates_of(scope, records.as_deref()) });
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listed.await;
            this.update(cx, |this, cx| {
                this.listing = None;
                let Listed {
                    candidates,
                    beyond,
                    short,
                    complete,
                    every,
                } = listed;
                this.service.update(cx, |service, cx| {
                    service.listed_again(&candidates, listed_at);
                    service.forget_unlisted(complete, listed_at, cx);
                });
                this.listed_chats = Arc::new(candidates);
                this.beyond = beyond;
                this.short = short;
                this.list_every(every, cx);
                this.add_kept_beyond(cx);
                this.asked = false;
                this.start_over(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// Asks each ACP agent whose listing was cut for every chat it has of the project, in the
    /// background, once a search: the text Glint kept of an older chat one no longer names is
    /// deleted, and its row goes. The chats past the cut listings are searched meanwhile, by the
    /// text Glint kept of them, so no row waits for the agent and none comes later to push the
    /// others down.
    fn list_every(&mut self, every: Vec<Every>, cx: &mut Context<Self>) {
        if self.every_asked && self.every == every {
            return;
        }
        self.every = every.clone();
        self.every_asked = !every.is_empty();
        if every.is_empty() {
            self.listing_every = None;
            return;
        }
        let listed_at = Instant::now();
        let listed = cx.background_spawn(async move { every_listed(every) });
        self.listing_every = Some(cx.spawn(async move |this, cx| {
            let complete = listed.await;
            this.update(cx, |this, cx| {
                this.listing_every = None;
                // What it no longer names goes: the lists hear of it from the service.
                this.service.update(cx, |service, cx| {
                    service.forget_unlisted(complete, listed_at, cx);
                });
            })
            .ok();
        }));
    }

    /// The candidates: the chats listed, and the ACP chats past a cut listing whose text is
    /// kept now, all newest first. A chat that went is none.
    fn add_kept_beyond(&mut self, cx: &App) {
        let kept = {
            let service = self.service.read(cx);
            let index = service.lock();
            let mut kept = match index.as_ref() {
                Some(index) => kept_beyond(&self.beyond, &self.listed_chats, index),
                None => Vec::new(),
            };
            kept.retain(|candidate| !service.is_gone(&candidate.summary));
            kept
        };
        if kept.is_empty() {
            self.candidates = self.listed_chats.clone();
            return;
        }
        let mut candidates = self.listed_chats.as_ref().clone();
        candidates.extend(kept);
        candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.summary.modified));
        self.candidates = Arc::new(candidates);
    }

    /// Searches for `query` from now on: as typed, in any case; one character or the
    /// setting off finds by titles only.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.query = query.to_string();
        self.start_over(cx);
    }

    /// Whether the list searches chats by their text for its query.
    pub fn is_active(&self) -> bool {
        self.searcher.is_some()
    }

    /// The chats found by their text, newest first.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    /// Whether the search by text has more to do: chats to list, read or search. Until it
    /// is done, a list that found nothing does not say so.
    pub fn is_searching(&self) -> bool {
        self.searcher.is_some()
            && (self.listing.is_some()
                || self.listed != self.scope
                || !self.settled_all
                || self.searching.is_some()
                || self.found_for != Some(self.generation))
    }

    /// While chats are still to be read for the search: how many of the chats whose text is
    /// read are read, and how many there are.
    pub fn reading(&self) -> Option<(usize, usize)> {
        self.searcher.as_ref()?;
        let (read, total) = self.read;
        (read < total).then_some((read, total))
    }

    /// The ACP agents of whose chats in the scope Glint has no text, with how many: they are
    /// searched by their titles only.
    pub fn by_title(&self) -> &[(Agent, usize)] {
        if self.searcher.is_none() {
            return &[];
        }
        &self.by_title
    }

    /// What a list says after its rows while it searches by text: how far reading has got
    /// ("Reading chats… 120 of 480"), then, per agent, the chats searched by their titles
    /// only, and those whose text could not be read.
    pub fn notes(&self, locale: glint_l10n::Locale) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some((read, total)) = self.reading() {
            notes.push(glint_l10n::tr!(
                locale,
                "Reading chats… {read} of {total}",
                read = read,
                total = total
            ));
        }
        for &(agent, count) in self.by_title() {
            notes.push(glint_l10n::trn!(
                locale,
                count,
                "{n} {agent} chat is searched by title: Glint has not opened it",
                "{n} {agent} chats are searched by title: Glint has not opened them",
                agent = agent.label()
            ));
        }
        for &(agent, count) in self.unread() {
            notes.push(glint_l10n::trn!(
                locale,
                count,
                "{n} {agent} chat could not be read: it is not searched",
                "{n} {agent} chats could not be read: they are not searched",
                agent = agent.label()
            ));
        }
        for agent in self.short() {
            notes.push(glint_l10n::tr!(
                locale,
                "{agent} could not list its older chats: they are not searched",
                agent = agent.label()
            ));
        }
        notes
    }

    /// The agents that stopped listing a project's chats partway (Codex, which is asked for
    /// every thread), when the list holds only their newest: the older ones are not
    /// searched.
    pub fn short(&self) -> &[Agent] {
        if self.searcher.is_none() {
            return &[];
        }
        &self.short
    }

    /// The agents of whose chats in the scope some could not be read, with how many: they
    /// are not searched.
    pub fn unread(&self) -> &[(Agent, usize)] {
        if self.searcher.is_none() {
            return &[];
        }
        &self.unread
    }

    /// The query, the chats or the setting changed: searched again from the newest chat.
    fn start_over(&mut self, cx: &mut Context<Self>) {
        let on = self.service.read(cx).is_on();
        let was_searching = self.searcher.is_some();
        self.searcher = Query::new(&self.query).filter(|query| on && !query.is_one_character());
        self.generation += 1;
        self.searched = 0;
        if self.searcher.is_none() {
            self.found.clear();
            self.found_for = None;
            // The next search asks the ACP agents for every chat again.
            self.every_asked = false;
        } else if !was_searching || self.listed != self.scope {
            // A search starts, or covers other chats: they are listed again, as they are now
            // (chats came, files changed); the chats listed before are searched meanwhile.
            self.list(cx);
        } else if !self.asked {
            // Read once the list searches by text, not before.
            self.asked = true;
            let candidates = self.candidates.clone();
            self.service
                .update(cx, |service, cx| service.want(&candidates, cx));
        }
        self.count(cx);
        self.search(cx);
        cx.notify();
    }

    /// The service read more chats, or its kept text changed.
    fn service_changed(&mut self, cx: &mut Context<Self>) {
        let service = self.service.read(cx);
        // A chat that went is not shown as found, also before the search runs again.
        self.found.retain(|found| !service.is_gone(&found.summary));
        let (changes, on) = (service.changes(), service.is_on());
        if changes != self.changes {
            self.changes = changes;
            // Kept text was let go of, or turned on again: read again what is not read.
            self.asked = self.asked && on && service.is_open();
            // The kept text was read in, or changed: so did the chats past a cut listing.
            let had = self.candidates.len();
            self.add_kept_beyond(cx);
            if self.candidates.len() != had {
                self.asked = false;
            }
            self.start_over(cx);
            return;
        }
        self.count(cx);
        self.search(cx);
        cx.notify();
    }

    /// Counts how many of the chats are read, the ACP chats that have no kept text, and the
    /// chats that could not be read, per agent.
    fn count(&mut self, cx: &App) {
        let service = self.service.read(cx);
        self.read = self
            .candidates
            .iter()
            .filter(|candidate| candidate.readable())
            .fold((0, 0), |(read, total), candidate| {
                (read + usize::from(service.is_settled(candidate)), total + 1)
            });
        self.settled_all = self
            .candidates
            .iter()
            .all(|candidate| service.is_settled(candidate));
        self.unread.clear();
        for candidate in self.candidates.iter() {
            let agent = candidate.summary.agent;
            if !service.is_unread(&candidate.summary) || service.is_gone(&candidate.summary) {
                continue;
            }
            match self.unread.iter_mut().find(|(known, _)| *known == agent) {
                Some((_, count)) => *count += 1,
                None => self.unread.push((agent, 1)),
            }
        }
        let index = service.lock();
        self.by_title = match (index.as_ref(), &self.searcher) {
            (Some(index), Some(_)) => {
                let acp: Vec<SessionSummary> = self
                    .candidates
                    .iter()
                    .filter(|candidate| !candidate.readable())
                    .map(|candidate| candidate.summary.clone())
                    .collect();
                index.by_title_only(&acp)
            }
            _ => Vec::new(),
        };
    }

    /// Searches the chats settled since the last search, from the newest down to the first
    /// one not read yet, in the background; what is found joins the end of what was.
    fn search(&mut self, cx: &mut Context<Self>) {
        if self.searching.is_some() {
            self.again = true;
            return;
        }
        let Some(query) = self.searcher.clone() else {
            return;
        };
        let service = self.service.read(cx);
        let settled = self
            .candidates
            .iter()
            .take_while(|candidate| service.is_settled(candidate))
            .count();
        let from = self.searched;
        if self.found_for == Some(self.generation) && settled <= from {
            return;
        }
        let chats: Vec<(usize, Arc<Indexed>)> = {
            let index = service.lock();
            match index.as_ref() {
                Some(index) => self.candidates[from..settled]
                    .iter()
                    .enumerate()
                    // A chat that went is not searched, also while its kept text waits to go.
                    .filter(|(_, candidate)| !service.is_gone(&candidate.summary))
                    .filter_map(|(at, candidate)| {
                        let summary = &candidate.summary;
                        let chat = index.get(summary.agent.as_str(), &summary.id)?;
                        Some((from + at, chat))
                    })
                    .collect(),
                None => Vec::new(),
            }
        };
        let generation = self.generation;
        let typed = self.query.clone();
        let found = cx.background_spawn(async move {
            let (places, chats): (Vec<usize>, Vec<Arc<Indexed>>) = chats.into_iter().unzip();
            let hits = search::search(&chats, &query);
            // The hits are in the chats' order: each one's place among the candidates.
            let mut placed = places.into_iter().zip(chats.iter());
            hits.into_iter()
                .filter_map(|hit| {
                    let (place, _) = placed.find(|(_, chat)| Arc::ptr_eq(chat, &hit.chat))?;
                    Some((place, hit))
                })
                .collect::<Vec<_>>()
        });
        self.searching = Some(cx.spawn(async move |this, cx| {
            let hits = found.await;
            this.update(cx, |this, cx| {
                this.searching = None;
                if this.generation == generation {
                    let found = hits.into_iter().map(|(place, hit)| {
                        // Titled as its list titles it; a transcript listed with its folder
                        // only is titled as Past Chats would title it, when it was read.
                        let candidate = &this.candidates[place];
                        let mut summary = candidate.summary.clone();
                        if summary.title.is_empty() {
                            summary.title = hit.chat.record.title.clone();
                        }
                        Found {
                            summary,
                            project: candidate.project.clone(),
                            snippet: hit.snippet,
                            query: typed.clone(),
                        }
                    });
                    if this.found_for == Some(generation) {
                        this.found.extend(found);
                    } else {
                        this.found = found.collect();
                        this.found_for = Some(generation);
                    }
                    this.searched = settled;
                    cx.notify();
                }
                if std::mem::take(&mut this.again) || this.generation != generation {
                    this.search(cx);
                }
            })
            .ok();
        }));
    }
}

/// What listing a scope gives: its chats, and the ACP chats past a cut listing.
struct Listed {
    /// Newest first, each once.
    candidates: Vec<Candidate>,
    beyond: Vec<Beyond>,
    /// The agents whose listing of a project was cut, and that could not list the rest.
    short: Vec<Agent>,
    /// The listings that named every chat their agent has of a project.
    complete: Vec<Complete>,
    /// The ACP agents whose listing of a project was cut: each is asked for every chat it has
    /// there, after the candidates.
    every: Vec<Every>,
}

/// An agent's listing of a project's chats that named every one it has there: the text Glint kept
/// of a chat of that agent in one of its folders that it does not name, last changed before it was
/// taken, is deleted. A listing that names no chat is none: an agent that is not installed, or
/// signed out, lists none.
#[derive(Clone, Debug)]
struct Complete {
    agent: Agent,
    /// The project's folder and its linked worktrees'.
    folders: Vec<PathBuf>,
    /// The chats it named.
    named: HashSet<String>,
    /// A chat that changed later may be missing from it: it was taken before that.
    before: SystemTime,
}

impl Complete {
    /// `agent`'s listing of `folders` that named `named`, taken at `before`, if it named any.
    fn of<'a>(
        agent: Agent,
        folders: Vec<PathBuf>,
        named: impl IntoIterator<Item = &'a SessionSummary>,
        before: SystemTime,
    ) -> Option<Self> {
        let named: HashSet<String> = named
            .into_iter()
            .filter(|summary| summary.agent == agent)
            .map(|summary| summary.id.clone())
            .collect();
        (!named.is_empty()).then_some(Self {
            agent,
            folders,
            named,
            before,
        })
    }
}

/// An ACP agent's chats of a project older than the oldest it listed (its listing was cut
/// at the list's limit): Glint's kept text of them is searched too.
#[derive(Clone, Debug)]
struct Beyond {
    agent: Agent,
    project: PathBuf,
    /// The project's folder and its linked worktrees'.
    folders: Vec<PathBuf>,
    /// When the oldest chat listed last changed.
    before: SystemTime,
}

/// An ACP agent's listing of a project that was cut at the list's limit: the agent is asked for
/// every chat it has there, page after page, in a task of its own once the candidates are listed,
/// so no agent's chats wait for it.
#[derive(Clone, Debug, PartialEq)]
struct Every {
    agent: Agent,
    /// How the agent starts.
    acp: acp::AcpAgent,
    project: PathBuf,
    /// The project's folder and its linked worktrees'.
    folders: Vec<history::ChatFolder>,
}

/// Asks each of `every`'s agents for every chat it has of its project. Each listing that went to
/// the end names every chat the agent has there ([`Complete`]); one that could not, or that names
/// none, names nothing, and leaves everything kept.
fn every_listed(every: Vec<Every>) -> Vec<Complete> {
    every
        .into_iter()
        .filter_map(|every| {
            let taken = SystemTime::now();
            let listed = acp::history::list_every_in(&every.acp, &every.folders);
            if !listed.complete {
                return None;
            }
            let folders = every.folders.iter().map(|folder| folder.path.clone());
            Complete::of(
                every.agent,
                folders.collect(),
                &listed.sessions,
                slack_before(taken),
            )
        })
        .collect()
}

/// The chats of `scope`, newest first, each once, with the source its text is read from.
/// Codex's threads are listed here, every one of each project it listed, through one
/// server; if Codex cannot list them, those it listed stand. With them, the listings that
/// named every chat an agent has of a project ([`Complete`]): a project's transcripts when
/// every folder's could be looked at, its threads when Codex answered for every folder to
/// the end, and an ACP agent's answer that says so. Where an ACP agent's answer was cut, its
/// listing of every chat it has there is named ([`Every`]), to be taken after these.
///
/// The projects' chats on other machines are read from `records`, where Glint keeps them.
fn candidates_of(scope: Scope, records: Option<&Path>) -> Listed {
    let folders_of = |project: &Path| super::worktree::chat_folders(project, &Default::default());
    let paths = |folders: &[history::ChatFolder]| -> Vec<PathBuf> {
        folders.iter().map(|folder| folder.path.clone()).collect()
    };
    let mut complete = Vec::new();
    let mut summaries: Vec<(Option<PathBuf>, SessionSummary)> = Vec::new();
    let elsewhere = match records {
        Some(records) => {
            let project_of: HashMap<PathBuf, PathBuf> = scope
                .projects()
                .into_iter()
                .flat_map(|project| {
                    let folders = paths(&folders_of(&project)).into_iter();
                    folders.map(move |folder| (folder, project.clone()))
                })
                .collect();
            let folders: Vec<PathBuf> = project_of.keys().cloned().collect();
            let chats = remote_chat::past(records, &folders).into_iter();
            chats
                .map(|summary| (project_of.get(&summary.folder).cloned(), summary))
                .collect()
        }
        None => Vec::new(),
    };
    match &scope.transcripts {
        // Every transcript of a project's folders: a complete listing of its Claude Code
        // chats, taken before the folders are looked at, when every folder could be.
        Some(Transcripts::Projects(projects)) => {
            for project in projects {
                let taken = SystemTime::now();
                let folders = folders_of(project);
                let found = history::transcripts(&folders);
                if found.whole {
                    complete.extend(Complete::of(
                        Agent::Claude,
                        paths(&folders),
                        &found.sessions,
                        slack_before(taken),
                    ));
                }
                summaries.extend(
                    found
                        .sessions
                        .into_iter()
                        .map(|summary| (Some(project.clone()), summary)),
                );
            }
        }
        Some(Transcripts::Folder(folder)) => summaries.extend(
            history::list_in(folder, usize::MAX)
                .into_iter()
                .map(|summary| (None, summary)),
        ),
        None => {}
    }
    let mut codex_folders = Vec::new();
    let mut project_of: HashMap<PathBuf, PathBuf> = HashMap::new();
    // Each project Codex listed, with its folders.
    let mut codex_projects: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for listing in &scope.listed {
        if listing.agent == Agent::Codex {
            let folders = folders_of(&listing.project);
            codex_projects.push((listing.project.clone(), paths(&folders)));
            for folder in folders {
                if project_of
                    .insert(folder.path.clone(), listing.project.clone())
                    .is_none()
                {
                    codex_folders.push(folder);
                }
            }
        }
    }
    // The projects whose threads Codex could not list to the end.
    let mut codex_short: HashSet<PathBuf> = HashSet::new();
    // The projects whose every thread Codex listed just now: their threads are those, not
    // the ones the list's own answer names. That answer may be older, and name a thread
    // archived since, which would be read and kept again after its text was deleted.
    let mut codex_whole: HashSet<PathBuf> = HashSet::new();
    if !codex_folders.is_empty() {
        let taken = SystemTime::now();
        match codex::history::list_every(&scope.codex, &codex_folders) {
            Ok(every) => {
                // A project none of whose folders Codex stopped answering for partway: every
                // thread of it was listed.
                for (project, folders) in codex_projects {
                    if folders.iter().any(|folder| every.short.contains(folder)) {
                        continue;
                    }
                    let named = every
                        .threads
                        .iter()
                        .filter(|thread| folders.contains(&thread.folder));
                    if let Some(listing) =
                        Complete::of(Agent::Codex, folders.clone(), named, slack_before(taken))
                    {
                        complete.push(listing);
                        codex_whole.insert(project);
                    }
                }
                codex_short.extend(
                    every
                        .short
                        .iter()
                        .filter_map(|folder| project_of.get(folder).cloned()),
                );
                summaries.extend(
                    every
                        .threads
                        .into_iter()
                        .map(|summary| (project_of.get(&summary.folder).cloned(), summary)),
                );
            }
            Err(error) => {
                log::debug!("chat search: Codex did not list every thread: {error}");
                codex_short.extend(project_of.values().cloned());
            }
        }
    }
    let mut short = Vec::new();
    let claude_listed = scope.transcripts.is_none();
    let mut beyond = Vec::new();
    let mut every = Vec::new();
    for listing in scope.listed {
        if listing.agent == Agent::Claude && !claude_listed {
            continue;
        }
        if listing.agent == Agent::Codex && codex_whole.contains(&listing.project) {
            continue;
        }
        // A list that holds every thread lost none.
        if listing.cut
            && listing.agent == Agent::Codex
            && codex_short.contains(&listing.project)
            && !short.contains(&listing.agent)
        {
            short.push(listing.agent);
        }
        // Its newest chat: one that changed later may be missing from it, since the agent may
        // have been asked before that. It names the chats of the folders it was asked about.
        let newest = listing.chats.iter().map(|summary| summary.modified).max();
        if let Some(newest) = newest.filter(|_| listing.complete && listing.agent.speaks_acp()) {
            complete.extend(Complete::of(
                listing.agent,
                listing.folders.clone(),
                &listing.chats,
                newest,
            ));
        }
        // A listing cut at the list's limit: the agent is asked for every chat it has of the
        // project, after the candidates, so the text Glint kept of an older chat deleted in the
        // agent's own app goes too.
        if let Some(acp) = listing.acp.clone().filter(|_| listing.cut) {
            every.push(Every {
                agent: listing.agent,
                acp,
                project: listing.project.clone(),
                folders: folders_of(&listing.project),
            });
        }
        let oldest = listing.chats.iter().map(|summary| summary.modified).min();
        if let Some(before) = oldest.filter(|_| listing.cut && listing.agent.speaks_acp()) {
            beyond.push(Beyond {
                agent: listing.agent,
                folders: folders_of(&listing.project)
                    .into_iter()
                    .map(|folder| folder.path)
                    .collect(),
                project: listing.project.clone(),
                before,
            });
        }
        let project = listing.project;
        summaries.extend(
            listing
                .chats
                .into_iter()
                .map(|summary| (Some(project.clone()), summary)),
        );
    }
    // No agent here names a chat on another machine: its text is not one that went.
    for (_, summary) in &elsewhere {
        for listing in &mut complete {
            if listing.agent == summary.agent {
                listing.named.insert(summary.id.clone());
            }
        }
    }
    summaries.extend(elsewhere);
    let mut seen = std::collections::HashSet::new();
    let mut candidates: Vec<Candidate> = summaries
        .into_iter()
        .filter(|(_, summary)| seen.insert(key_of(summary)))
        .map(|(project, summary)| {
            let source = match summary.agent {
                _ if summary.machine.is_some() => Source::of(&summary.path),
                Agent::Claude => Source::of(&summary.path),
                // A thread whose file Codex does not name changes when it is updated.
                Agent::Codex => Source::of(&summary.path).or(Some(Source {
                    size: 0,
                    modified: summary.modified,
                })),
                Agent::Cursor | Agent::Added(_) => None,
            };
            Candidate {
                summary,
                project,
                source,
                codex: scope.codex.clone(),
            }
        })
        .collect();
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.summary.modified));
    Listed {
        candidates,
        beyond,
        short,
        complete,
        every,
    }
}

/// `taken`, less the [`LISTING_SLACK`] a listing taken then may miss.
fn slack_before(taken: SystemTime) -> SystemTime {
    taken
        .checked_sub(LISTING_SLACK)
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The ACP chats past `beyond`'s cut listings whose text `index` keeps, that are not among
/// `listed` already: each a candidate of the listing's project.
fn kept_beyond(beyond: &[Beyond], listed: &[Candidate], index: &Index) -> Vec<Candidate> {
    if beyond.is_empty() {
        return Vec::new();
    }
    let known: HashSet<Key> = listed.iter().map(Candidate::key).collect();
    index
        .chats()
        .filter_map(|chat| {
            let record = &chat.record;
            let window = beyond.iter().find(|window| {
                record.agent == window.agent.as_str()
                    && record.modified <= window.before
                    && window.folders.contains(&record.folder)
            })?;
            let summary = SessionSummary {
                id: record.session.clone(),
                title: record.title.clone(),
                modified: record.modified,
                path: PathBuf::new(),
                agent: window.agent,
                folder: record.folder.clone(),
                branch: record.branch.clone(),
                profile: None,
                machine: None,
            };
            (!known.contains(&key_of(&summary))).then(|| Candidate {
                summary,
                project: Some(window.project.clone()),
                source: None,
                codex: String::new(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use std::time::Duration;

    /// A Claude Code transcript of the chat `id` in `dir` whose person says `said`, last
    /// changed `age` ago: the chat as a list that looks at it now sees it.
    fn transcript(dir: &Path, id: &str, said: &str, age: Duration) -> Candidate {
        std::fs::create_dir_all(dir).expect("the transcripts' folder");
        let path = dir.join(format!("{id}.jsonl"));
        let line = serde_json::json!({"type": "user", "sessionId": id, "uuid": format!("{id}-0"),
            "message": {"role": "user", "content": said}});
        std::fs::write(&path, format!("{line}\n")).expect("the transcript");
        let modified = SystemTime::now() - age;
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(modified))
            .expect("its time");
        Candidate {
            source: Source::of(&path),
            summary: SessionSummary {
                id: id.into(),
                title: said.into(),
                modified,
                path,
                agent: Agent::Claude,
                folder: dir.to_path_buf(),
                branch: None,
                profile: None,
                machine: None,
            },
            project: None,
            codex: String::new(),
        }
    }

    /// A listing taken at a time may miss a chat that changed in the [`LISTING_SLACK`] before it.
    /// Of the kept chats a complete listing does not name, only those that last changed before then
    /// go; a chat it names, a chat of another folder and another agent's chat stay. A listing that
    /// names no chat is none.
    #[test]
    fn a_listing_takes_only_what_changed_before_it_was_taken() {
        let folder = PathBuf::from("/project");
        let other = PathBuf::from("/other");
        let taken = SystemTime::now();
        let ago = |seconds: u64| taken - Duration::from_secs(seconds);
        let mut index = Index::in_memory();
        for (agent, session, folder, modified) in [
            (Agent::Claude, "old", &folder, ago(60)),
            (Agent::Claude, "in-the-slack", &folder, ago(1)),
            (
                Agent::Claude,
                "later",
                &folder,
                taken + Duration::from_secs(1),
            ),
            (Agent::Claude, "named", &folder, ago(60)),
            (Agent::Claude, "elsewhere", &other, ago(60)),
            (Agent::Codex, "codex-old", &folder, ago(60)),
        ] {
            index.hold(Indexed::of(Record {
                agent: agent.as_str().to_string(),
                session: session.into(),
                title: session.into(),
                folder: folder.clone(),
                branch: None,
                modified,
                source: None,
                parts: vec![Part::person("Fix the parser")],
            }));
        }
        let named = SessionSummary {
            id: "named".into(),
            title: "named".into(),
            modified: ago(60),
            path: PathBuf::new(),
            agent: Agent::Claude,
            folder: folder.clone(),
            branch: None,
            profile: None,
            machine: None,
        };
        let listing = Complete::of(
            Agent::Claude,
            vec![folder.clone()],
            [&named],
            slack_before(taken),
        )
        .expect("it names a chat");
        assert_eq!(
            unlisted(&[listing], &index),
            [(Agent::Claude, "old".to_string())],
            "only the chat that changed before the listing's slack"
        );
        assert!(
            Complete::of(Agent::Claude, vec![folder], [], slack_before(taken)).is_none(),
            "a listing that names none"
        );
    }

    /// The words before a found place give way a whole word at a time from their start, with "…" in
    /// their place: never a part of a word.
    #[test]
    fn the_words_before_the_place_give_way_a_word_at_a_time() {
        // Every character, "…" too, 6px wide.
        let width = |text: &str| px(6. * text.chars().count() as f32);
        let chars = |n: f32| px(6. * n);
        let before = "Renamed the config loader and the settings reader, then the ";
        assert_eq!(
            words_before_that_fit(before, chars(60.), width),
            before,
            "all of it fits"
        );
        assert_eq!(
            words_before_that_fit(before, chars(20.), width),
            "…reader, then the ",
            "the last whole words that fit"
        );
        // Words the snippet cut already keep one "…".
        let cut = "…the settings reader, then the ";
        assert_eq!(words_before_that_fit(cut, chars(31.), width), cut);
        assert_eq!(
            words_before_that_fit(cut, chars(20.), width),
            "…reader, then the "
        );
        // Not even the last word: "…" alone; not even "…": nothing.
        assert_eq!(
            words_before_that_fit("Instantiated ", chars(5.), width),
            "…"
        );
        assert_eq!(words_before_that_fit("Instantiated ", px(3.), width), "");
        assert_eq!(words_before_that_fit("", px(0.), width), "");
    }

    /// A Cursor chat of `folder` titled after `id`, last changed `age` ago.
    fn cursor_chat(id: &str, folder: &Path, age: Duration) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: format!("Chat {id}"),
            modified: SystemTime::now() - age,
            path: PathBuf::new(),
            agent: Agent::Cursor,
            folder: folder.to_path_buf(),
            branch: None,
            profile: None,
            machine: None,
        }
    }

    /// An ACP agent is not asked while a scope's chats are listed, so no agent's chats wait for it.
    /// Where its answer was cut, every chat it has is listed after them, in a task of its own. An
    /// answer that named every chat names those of the folders it was asked about, not of the
    /// project's folders as they are by now: a worktree linked since was not asked about, and the
    /// text Glint kept of its chats stays.
    #[cfg(unix)]
    #[test]
    fn listing_a_scope_asks_no_acp_agent() {
        use glint_agent::acp::AcpAgent;
        use glint_agent::fake::{self, acp::INITIALIZED, acp::responder};
        let dir = glint_platform::temp::run_dir("glint-chat-search-scope");
        let (cut, whole) = (dir.join("cut"), dir.join("whole"));
        // The project's worktree, as it was when the agent was asked.
        let asked = whole.join("asked");
        for folder in [&cut, &asked] {
            std::fs::create_dir_all(folder).expect("the folders");
        }
        let cursor = dir.join("cursor");
        let lists = [("session/list", &[][..], r#"{"sessions":[]}"#)];
        let script = responder(&cursor, INITIALIZED, &lists).expect("the stand-in Cursor");
        let listing = |project: &Path, folder: &Path, id: &str, minutes: u64| Listing {
            project: project.to_path_buf(),
            agent: Agent::Cursor,
            chats: vec![cursor_chat(id, folder, Duration::from_secs(60 * minutes))],
            cut: false,
            complete: false,
            acp: Some(AcpAgent::cursor(&script.display().to_string())),
            folders: vec![folder.to_path_buf()],
        };
        let of_the_cut = Listing {
            cut: true,
            ..listing(&cut, &cut, "cu-new", 1)
        };
        let of_the_whole = Listing {
            complete: true,
            ..listing(&whole, &asked, "cu-old", 2)
        };
        let listed = candidates_of(
            Scope {
                transcripts: None,
                listed: vec![of_the_cut, of_the_whole],
                codex: String::new(),
            },
            None,
        );
        let chats = listed.candidates.iter().map(|chat| &chat.summary.id);
        assert_eq!(chats.collect::<Vec<_>>(), ["cu-new", "cu-old"]);
        assert!(fake::received(&cursor).is_empty(), "Cursor was asked");
        let later = listed.every.iter().map(|every| &every.project);
        assert_eq!(later.collect::<Vec<_>>(), [&cut], "asked after them");
        let covered = listed.complete.iter().map(|complete| &complete.folders);
        assert_eq!(covered.collect::<Vec<_>>(), [&vec![asked]]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A chat that went (its agent no longer lists it, as another list found) is not searched, also
    /// while its kept text waits to be deleted: neither an older chat past a cut listing whose text
    /// is kept, nor a chat the list listed before it went.
    #[gpui_kit::test]
    fn a_chat_that_went_is_not_searched_while_its_text_waits_to_go(cx: &mut TestAppContext) {
        let dir = glint_platform::temp::run_dir("glint-chat-search-gone");
        let transcripts = dir.join("transcripts");
        let project = dir.join("project");
        std::fs::create_dir_all(&project).expect("the project");
        let service = cx.update(service);
        // Two transcripts and an older Cursor chat, all read and kept.
        let kept = transcript(
            &transcripts,
            "kept",
            "Explain the parser",
            Duration::from_secs(600),
        );
        let went = transcript(
            &transcripts,
            "went",
            "Explain the parser too",
            Duration::from_secs(300),
        );
        cx.update(|cx| {
            service.update(cx, |service, cx| {
                service.want(&[went.clone(), kept.clone()], cx)
            });
            keep_shown(
                &cursor_chat("cu-went", &project, Duration::from_secs(7200)),
                vec![
                    Part::person("A question"),
                    Part::agent("The parser reads it once."),
                ],
                cx,
            );
        });
        cx.run_until_parked();
        // A chat went, and its text waits to go: the step that deletes it has not run.
        let gone = |cx: &mut TestAppContext, agent: Agent, id: &str| {
            cx.update(|cx| {
                service.update(cx, |service, _| {
                    service
                        .gone
                        .entry(agent)
                        .or_default()
                        .insert(id.into(), Instant::now());
                })
            })
        };
        gone(cx, Agent::Cursor, "cu-went");
        let search = cx.update(|cx| cx.new(TextSearch::new));
        let found = |cx: &mut TestAppContext| -> Vec<String> {
            let started = Instant::now();
            loop {
                cx.run_until_parked();
                if !cx.update(|cx| search.read(cx).is_searching()) {
                    break;
                }
                // A guard against a hang, not a window.
                assert!(
                    started.elapsed() < glint_platform::timing::HANG_GUARD,
                    "the search"
                );
                std::thread::yield_now();
            }
            cx.update(|cx| {
                search
                    .read(cx)
                    .found()
                    .iter()
                    .map(|found| found.summary.id.clone())
                    .collect()
            })
        };
        cx.update(|cx| {
            search.update(cx, |search, cx| {
                search.set_scope(
                    Scope {
                        transcripts: Some(Transcripts::Folder(transcripts.clone())),
                        listed: vec![Listing {
                            project: project.clone(),
                            agent: Agent::Cursor,
                            chats: vec![cursor_chat("cu-new", &project, Duration::from_secs(60))],
                            cut: true,
                            complete: false,
                            acp: None,
                            folders: vec![project.clone()],
                        }],
                        codex: String::new(),
                    },
                    cx,
                );
                search.set_query("parser", cx);
            })
        });
        assert_eq!(
            found(cx),
            ["went", "kept"],
            "the older Cursor chat that went is not searched"
        );

        // A listed chat goes once the list listed it, and the list searches anew.
        gone(cx, Agent::Claude, "went");
        cx.update(|cx| search.update(cx, |search, cx| search.set_query("parse", cx)));
        assert_eq!(found(cx), ["kept"], "nor is the listed chat that went");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The lists search a reply's text as the chat shows it, so a chat found by its text opens with
    /// its find bar on the same words: raw HTML in a reply shows as its text, without its tags.
    #[gpui_kit::test]
    fn a_replys_html_is_searched_as_the_chat_shows_it(cx: &mut TestAppContext) {
        use gpui_kit::base::text::TextViewState;
        cx.update(gpui_kit::init);
        let samples = [
            "Press <kbd>Ctrl</kbd> to save.",
            "It returns a Vec<String> of names.",
            "Line one<br>line two",
            "<details>\n<summary>Why it failed</summary>\n\nThe parser &amp; the lexer.\n\n</details>",
            "<p>Fish &amp; chips</p>",
            "Seen <!-- unseen --> here",
            "A `Vec<String>` in code",
            "<div>\n<b>Bold</b> words\n</div>",
            "Use <code>cargo test</code> and <a href=\"https://example.com\">the docs</a>.",
            "<table><tr><td>one</td><td>two</td></tr></table>",
        ];
        // A space in a query matches any run of blanks and line breaks.
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut differ = Vec::new();
        for sample in samples {
            let view = cx.update(|cx| cx.new(|cx| TextViewState::markdown(sample, cx)));
            cx.run_until_parked();
            let shown = cx.update(|cx| view.read(cx).rendered_text().as_str().to_string());
            let kept = search::plain(sample);
            if words(&kept) != words(&shown) {
                differ.push(format!("{sample:?}: kept {kept:?}, shown {shown:?}"));
            }
        }
        assert!(differ.is_empty(), "{}", differ.join("\n"));
    }

    /// Two lists looked at a chat's file at different times, and the one that saw it later had it
    /// read; the other asks for it while that read runs. The earlier look neither reads the chat
    /// again nor takes the later read's place, so the list that saw the file later is not left
    /// "Reading chats… N-1 of N".
    #[gpui_kit::test]
    fn an_earlier_look_does_not_undo_a_later_read(cx: &mut TestAppContext) {
        let dir = glint_platform::temp::run_dir("glint-chat-search-earlier-look");
        let service = cx.update(service);
        // The kept text is read in first.
        let other = transcript(
            &dir,
            "other",
            "Rename the loader",
            Duration::from_secs(3600),
        );
        cx.update(|cx| service.update(cx, |service, cx| service.want(&[other], cx)));
        cx.run_until_parked();
        assert!(cx.update(|cx| service.read(cx).is_open()));

        let earlier = transcript(&dir, "chat", "Explain the parser", Duration::from_secs(600));
        let later = transcript(
            &dir,
            "chat",
            "Explain the parser again",
            Duration::from_secs(60),
        );
        assert_ne!(earlier.source, later.source);
        cx.update(|cx| {
            service.update(cx, |service, cx| {
                // One list has the file as it saw it last read...
                service.want(std::slice::from_ref(&later), cx);
                // ...and another, which looked before it changed, asks for it meanwhile.
                service.want(std::slice::from_ref(&earlier), cx);
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let service = service.read(cx);
            assert!(service.is_settled(&later), "the later read stands");
            assert!(service.is_settled(&earlier), "and covers the earlier look");
            let kept = service.lock().as_ref().and_then(|index| {
                let chat = index.get(Agent::Claude.as_str(), "chat")?;
                Some(chat.record.source)
            });
            assert_eq!(kept, Some(later.source), "kept as read last");
        });
    }
}
