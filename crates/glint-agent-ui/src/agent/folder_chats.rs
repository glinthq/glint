//! A project's past chats, by when they were last touched, newest first: what Chats lists under
//! its open chats, and what the search by text covers of the agents that keep their chats
//! themselves.
//!
//! Every agent's chats are here: Claude Code's transcripts, read from disk at once, and what
//! Codex, Cursor and the added agents list a moment later through their own programs. An agent
//! that could not list them, or was not asked because the folder is not trusted, is named, so
//! no one takes it for having no chats. A chat made in a folder has Codex and Cursor asked for
//! their chats of it ahead, so that the folder's first list opens with them.
//!
//! The chats of the project that work on another machine are here too: Glint keeps those itself
//! ([`remote_chat`]), so that machine need not be there.

use std::path::{Path, PathBuf};

use glint_agent::history::{self, SessionSummary};
use glint_agent::{Agent, acp, codex, remote_chat};
use glint_tools::agents;
use gpui_kit::{App, AppContext as _, Context, SharedString, Task};

use super::paired::machines_of;
use super::{AgentView, chat_search};

/// How many chats of a folder are listed.
const LIMIT: usize = 200;

/// How many added agents are asked for their chats at a time.
const AT_A_TIME: usize = 3;

thread_local! {
    /// What each agent listed last for each folder, for the whole app: a window's list opens
    /// with it at once (a Codex or Cursor list takes its program a second to give), and reads
    /// it again behind.
    static LISTED: std::cell::RefCell<std::collections::HashMap<Listing, Answer>> =
        std::cell::RefCell::default();
}

/// Whose list, of which folder, asked of which program (or read from which
/// transcript directory).
type Listing = (Agent, PathBuf, String);

/// What an agent listed of a folder.
#[derive(Clone, Debug, Default)]
struct Answer {
    /// Its chats, newest first.
    chats: Vec<SessionSummary>,
    /// It named every chat the agent has of the folder (an ACP agent's that went to its last
    /// page in every folder): see [`chat_search::Listing::complete`].
    complete: bool,
    /// How the ACP agent that gave them starts: see [`chat_search::Listing::acp`].
    acp: Option<acp::AcpAgent>,
    /// The agent may have older chats than it gave: an ACP agent's pages were left unasked,
    /// or chats fell past the limit. See [`chat_search::Listing::cut`].
    cut: bool,
    /// The folders the agent was asked about: see [`chat_search::Listing::folders`].
    folders: Vec<PathBuf>,
    /// The agent gives its chats to no other app.
    keeps_to_itself: bool,
}

impl Answer {
    /// Claude Code's or Codex's chats of `folders`. They are listed again for the search, which
    /// tells whether they are complete: this answer does not say.
    fn listed(chats: Vec<SessionSummary>, folders: &[history::ChatFolder]) -> Self {
        Self {
            chats,
            complete: false,
            acp: None,
            cut: false,
            folders: folders.iter().map(|folder| folder.path.clone()).collect(),
            keeps_to_itself: false,
        }
    }

    /// An ACP agent's answer `listed`, given through `agent` for `folders`.
    fn acp(
        listed: acp::history::Listed,
        agent: acp::AcpAgent,
        folders: &[history::ChatFolder],
    ) -> Self {
        Self {
            chats: listed.sessions,
            complete: listed.complete,
            acp: Some(agent),
            cut: listed.cut,
            folders: folders.iter().map(|folder| folder.path.clone()).collect(),
            keeps_to_itself: listed.keeps_to_itself,
        }
    }
}

/// Each agent's chats of a folder as it last listed them, before the list keeps the
/// [`LIMIT`] newest of all agents together.
#[derive(Default)]
struct Answers(std::collections::HashMap<Agent, Answer>);

impl Answers {
    /// What the search by text covers of the agents other than Claude Code (whose
    /// transcripts it finds itself), each agent's chats of `project` as it listed them: an
    /// answer of [`LIMIT`] chats may have been cut.
    fn listings(&self, project: &Path) -> Vec<chat_search::Listing> {
        let mut listings: Vec<chat_search::Listing> = self
            .0
            .iter()
            .filter(|(agent, _)| **agent != Agent::Claude)
            .map(|(agent, answer)| chat_search::Listing {
                project: project.to_path_buf(),
                agent: *agent,
                chats: answer.chats.clone(),
                // An ACP agent says whether it left pages; any answer of as many chats as were
                // asked for may have been cut.
                cut: answer.cut || answer.chats.len() >= LIMIT,
                complete: answer.complete,
                acp: answer.acp.clone(),
                folders: answer.folders.clone(),
            })
            .collect();
        // In one order, so the same answers make the same scope.
        listings.sort_by_key(|listing| listing.agent.as_str());
        listings
    }

    /// Leaves out `agent`'s chat `id`: it went to the Trash, or was archived. The rest of the
    /// answer stays as whole as it was.
    fn forget(&mut self, agent: Agent, id: &str) {
        if let Some(answer) = self.0.get_mut(&agent) {
            answer.chats.retain(|summary| summary.id != id);
        }
    }
}

/// Whether the agents that keep their chats themselves may be asked for them
/// (see [`read_chats_ahead`]).
static READ_AHEAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets [`FolderChats`] ask Codex, Cursor and the added agents for their chats, and a new chat
/// ask Codex and Cursor before anyone looks at a list. The app turns this on; tests and
/// screenshots leave it off (it starts the machine's own programs).
pub fn read_chats_ahead(on: bool) {
    READ_AHEAD.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether [`read_chats_ahead`] let the agents be asked.
fn may_ask() -> bool {
    READ_AHEAD.load(std::sync::atomic::Ordering::Relaxed)
}

impl AgentView {
    /// Asks Codex or Cursor (`agent`) for its chats of the project in the background, unless they
    /// are known already: the first list of the project's chats has them at once.
    pub(super) fn list_ahead(&self, agent: Agent, cx: &mut App) {
        let Some(folder) = self.root.clone() else {
            return;
        };
        let listing = (agent, folder, self.program_for(agent).to_string());
        let known = LISTED.with(|listed| listed.borrow().contains_key(&listing));
        if known || !may_ask() {
            return;
        }
        let answer = ask(&listing, cx);
        cx.spawn(async move |_| {
            // One that failed, or was not asked, is asked again by the list, which says so.
            if let Ok(answer) = answer.await {
                LISTED.with(|listed| listed.borrow_mut().insert(listing, answer));
            }
        })
        .detach();
    }
}

/// Puts `agent` among `names`, in their order, or takes it out.
fn note(names: &mut Vec<SharedString>, agent: Agent, there: bool) {
    let name = agent.label();
    names.retain(|known| known.as_ref() != name);
    if there {
        names.push(SharedString::from(name));
        names.sort();
    }
}

/// Why a built-in agent did not say its chats of a folder.
enum Unlisted {
    /// It was not asked: it starts only in a trusted folder.
    Untrusted,
    /// It could not. Why, in its words.
    Failed(String),
}

/// Asks the built-in agent of `listing` for the chats of its folder, in the background.
fn ask(listing: &Listing, cx: &mut App) -> Task<Result<Answer, Unlisted>> {
    let (agent, folder, program) = listing.clone();
    // Each profile's chats too.
    let profiles = agents::profiles(cx);
    cx.background_spawn(async move {
        let folders = super::worktree::chat_folders(&folder, &Default::default());
        match agent {
            Agent::Claude => Ok(Answer::listed(
                history::list_folders_of(&profiles, &folders, LIMIT),
                &folders,
            )),
            Agent::Codex => codex::history::list_folders_of(&program, &profiles, &folders, LIMIT)
                .map(|chats| Answer::listed(chats, &folders))
                .map_err(|error| Unlisted::Failed(error.to_string())),
            Agent::Cursor | Agent::Added(_) => {
                let cursor = acp::AcpAgent::cursor(&program);
                let mut listed = acp::history::list_offered_in(&cursor, &folders, LIMIT);
                match listed.error.take() {
                    Some(error) => Err(Unlisted::Failed(error)),
                    None if listed.untrusted => Err(Unlisted::Untrusted),
                    None => Ok(Answer::acp(listed, cursor, &folders)),
                }
            }
        }
    })
}

/// A known project's past chats (Chats lists every known project's). Claude Code's are read from
/// the disk at once; Codex, Cursor and the added agents are asked in the background, when the app
/// lets them be ([`read_chats_ahead`]). What an agent listed last for the folder shows at once, and
/// comes in again behind.
pub struct FolderChats {
    /// The project's folder.
    folder: PathBuf,
    /// Its chats, newest first.
    sessions: Vec<SessionSummary>,
    /// Each agent's chats as it last listed them: the search by text covers all it gave, not only
    /// those among the newest the list shows.
    answers: Answers,
    /// The agents still being asked.
    reading: Vec<Agent>,
    /// The agents whose list for the folder came in once (or was known from before): asked
    /// again, they read behind what is shown, quietly.
    listed: std::collections::HashSet<Agent>,
    /// The agents that could not list their chats, each with why, in its words.
    failed: Vec<(Agent, String)>,
    /// The ACP agents not asked: they start only in a trusted folder, and this one is not.
    untrusted: Vec<SharedString>,
    /// The ACP agents that give their chats to no other app.
    unlisted: Vec<SharedString>,
    /// The reading of each built-in agent's list (the last one asked), and the added agents'.
    _reads: std::collections::HashMap<Agent, Task<()>>,
    _added: Option<Task<()>>,
    /// The reading of the chats on other machines.
    _elsewhere: Option<Task<()>>,
}

impl FolderChats {
    /// The chats of the project at `folder`: Claude Code's, read from the disk in the
    /// background now, and what Codex, Cursor and the added agents listed last for it. They
    /// are asked again with [`FolderChats::ask_agents`].
    pub fn new(
        folder: PathBuf,
        codex: Option<String>,
        cursor: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            folder,
            sessions: Vec::new(),
            answers: Answers::default(),
            reading: Vec::new(),
            listed: std::collections::HashSet::new(),
            failed: Vec::new(),
            untrusted: Vec::new(),
            unlisted: Vec::new(),
            _reads: std::collections::HashMap::new(),
            _added: None,
            _elsewhere: None,
        };
        this.seed(Agent::Claude, "");
        this.seed(Agent::Codex, codex.as_deref().unwrap_or_default());
        this.seed(Agent::Cursor, cursor.as_deref().unwrap_or_default());
        super::chats_list::listed(&this.sessions, cx);
        this.read(Agent::Claude, String::new(), cx);
        this.read_elsewhere(cx);
        this
    }

    /// Reads the folder's chats on other machines, as Glint keeps them, in the background.
    fn read_elsewhere(&mut self, cx: &mut Context<Self>) {
        let Some(records) = machines_of(cx).and_then(|machines| machines.records()) else {
            return;
        };
        let folder = self.folder.clone();
        let read = cx.background_spawn(async move {
            let folders = super::worktree::chat_folders(&folder, &Default::default());
            let folders: Vec<PathBuf> = folders.into_iter().map(|folder| folder.path).collect();
            remote_chat::past(&records, &folders)
        });
        self._elsewhere = Some(cx.spawn(async move |this, cx| {
            let chats = read.await;
            this.update(cx, |this, cx| {
                this.sessions.retain(|summary| summary.machine.is_none());
                this.add(chats);
                super::chats_list::listed(&this.sessions, cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reads Claude Code's chats of the folder again from the disk, and those on other machines (a
    /// chat ended, the window came back to the front).
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.read_elsewhere(cx);
        if !self.reading.contains(&Agent::Claude) {
            self.read(Agent::Claude, String::new(), cx);
        }
    }

    /// Asks Codex (`codex`: its binary), Cursor (`cursor`) and the added agents for the
    /// folder's chats, in the background, when the app lets chats read ahead (tests and
    /// screenshots start no CLI unasked). The list asks one folder at a time.
    pub fn ask_agents(
        &mut self,
        codex: Option<String>,
        cursor: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // A failure stays said until the agent answers again.
        if !may_ask() || self.asking() {
            return;
        }
        for (agent, program) in [(Agent::Codex, codex), (Agent::Cursor, cursor)] {
            if let Some(program) = program {
                self.read(agent, program, cx);
            }
        }
        let added: Vec<agents::Preparation> = agents::list(cx)
            .into_iter()
            .filter(|info| !info.agent.is_built_in())
            .filter_map(|info| agents::preparation(info.agent, cx))
            .collect();
        self.read_added(added, cx);
    }

    /// Whether an agent other than Claude Code is being asked for the folder's chats.
    pub fn asking(&self) -> bool {
        self.reading.iter().any(|agent| *agent != Agent::Claude)
    }

    /// The ACP agents left unasked because the folder is not trusted.
    pub fn untrusted(&self) -> &[SharedString] {
        &self.untrusted
    }

    /// The ACP agents that were asked and give their chats to no other app: the list has none
    /// of them, whatever they were used for.
    pub fn unlisted(&self) -> &[SharedString] {
        &self.unlisted
    }

    /// The project's folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// What the search by text covers of the agents other than Claude Code: each one's chats of the
    /// folder as it listed them, all it gave.
    pub fn listings(&self) -> Vec<chat_search::Listing> {
        self.answers.listings(&self.folder)
    }

    /// The chats listed so far, newest first.
    pub fn sessions(&self) -> &[SessionSummary] {
        &self.sessions
    }

    /// The agents still being asked for their chats.
    pub fn reading(&self) -> &[Agent] {
        &self.reading
    }

    /// The agents being asked whose list has not come in yet: what the list says it waits
    /// for. One asked again reads behind the chats it listed, and says nothing.
    pub fn reading_first(&self) -> Vec<Agent> {
        self.reading
            .iter()
            .filter(|agent| !self.listed.contains(agent))
            .copied()
            .collect()
    }

    /// The agents that could not list their chats, with why, in their words.
    pub fn failures(&self) -> &[(Agent, String)] {
        &self.failed
    }

    /// Shows `agent`'s chat `id` under `title` (it was renamed): at once, before its agent
    /// lists it again.
    pub fn show_renamed(&mut self, agent: Agent, id: &str, title: &str, cx: &mut Context<Self>) {
        for summary in &mut self.sessions {
            if summary.agent == agent && summary.id == id {
                summary.title = title.to_string();
            }
        }
        cx.notify();
    }

    /// Leaves out `agent`'s chat `id` (it went to the Trash, or was archived): at once,
    /// before its agent lists the folder again.
    pub fn forget(&mut self, agent: Agent, id: &str, cx: &mut Context<Self>) {
        self.sessions
            .retain(|summary| !(summary.agent == agent && summary.id == id));
        self.answers.forget(agent, id);
        cx.notify();
    }

    /// Lists `sessions` as the folder's chats, each agent's as its answer (screenshots and
    /// tests: no CLI is asked there).
    pub fn show_sessions(&mut self, sessions: Vec<SessionSummary>, cx: &mut Context<Self>) {
        self.answers = Answers::default();
        for summary in sessions.iter().filter(|summary| summary.machine.is_none()) {
            self.answers
                .0
                .entry(summary.agent)
                .or_default()
                .chats
                .push(summary.clone());
        }
        self.sessions = sessions;
        self.sessions
            .sort_by_key(|summary| std::cmp::Reverse(summary.modified));
        super::chats_list::listed(&self.sessions, cx);
        cx.notify();
    }

    /// Notes whether `agent` was left unasked because the folder is not trusted.
    fn note_untrusted(&mut self, agent: Agent, untrusted: bool) {
        note(&mut self.untrusted, agent, untrusted);
    }

    /// Shows what `agent` listed last for the folder, if anything.
    fn seed(&mut self, agent: Agent, program: &str) {
        let listing = (agent, self.folder.clone(), program.to_string());
        if let Some(known) = LISTED.with(|listed| listed.borrow().get(&listing).cloned()) {
            self.take(agent, known);
            self.listed.insert(agent);
        }
    }

    /// Puts `answer` in place of what `agent` listed before; newest first.
    fn take(&mut self, agent: Agent, answer: Answer) {
        note(&mut self.unlisted, agent, answer.keeps_to_itself);
        self.answers.0.insert(agent, answer.clone());
        // Its chats on other machines are not in its answer.
        self.sessions
            .retain(|summary| summary.agent != agent || summary.machine.is_some());
        self.add(answer.chats);
    }

    /// Puts `chats` among those listed; newest first.
    fn add(&mut self, chats: Vec<SessionSummary>) {
        self.sessions.extend(chats);
        self.sessions
            .sort_by_key(|summary| std::cmp::Reverse(summary.modified));
        self.sessions.truncate(LIMIT);
    }

    /// Asks a built-in agent for the folder's chats, in the background.
    fn read(&mut self, agent: Agent, program: String, cx: &mut Context<Self>) {
        self.reading.push(agent);
        let listing = (agent, self.folder.clone(), program);
        let listed = ask(&listing, cx);
        let task = cx.spawn(async move |this, cx| {
            let listed = listed.await;
            this.update(cx, |this, cx| {
                this.reading.retain(|reading| *reading != agent);
                this.note_untrusted(agent, false);
                this.listed.insert(agent);
                this.failed.retain(|(failed, _)| *failed != agent);
                match listed {
                    Ok(answer) => {
                        LISTED.with(|known| known.borrow_mut().insert(listing, answer.clone()));
                        this.take(agent, answer);
                    }
                    Err(Unlisted::Untrusted) => this.note_untrusted(agent, true),
                    Err(Unlisted::Failed(why)) => this.failed.push((agent, why)),
                }
                super::chats_list::listed(&this.sessions, cx);
                cx.notify();
            })
            .ok();
        });
        self._reads.insert(agent, task);
    }

    /// Asks the added agents that start without a download for the folder's chats,
    /// [`AT_A_TIME`] at a time, in the background.
    fn read_added(&mut self, added: Vec<agents::Preparation>, cx: &mut Context<Self>) {
        if added.is_empty() {
            return;
        }
        let folder = self.folder.clone();
        let asking: Vec<Agent> = added
            .iter()
            .map(|preparation| Agent::added(&preparation.id, &preparation.name))
            .collect();
        self.reading.extend(asking.iter().copied());
        let asked = cx.background_spawn(async move {
            let folders = super::worktree::chat_folders(&folder, &Default::default());
            let mut answers = Vec::new();
            for batch in added.chunks(AT_A_TIME) {
                std::thread::scope(|scope| {
                    let running: Vec<_> = batch
                        .iter()
                        .map(|preparation| {
                            let folders = &folders;
                            scope.spawn(move || {
                                let launch = preparation.launch_if_there()?;
                                let agent = preparation.acp_agent(launch);
                                let listed = acp::history::list_offered_in(&agent, folders, LIMIT);
                                Some((agent.agent(), listed, agent))
                            })
                        })
                        .collect();
                    for one in running {
                        if let Ok(Some(answer)) = one.join() {
                            answers.push(answer);
                        }
                    }
                });
            }
            (answers, folders)
        });
        self._added = Some(cx.spawn(async move |this, cx| {
            let (answers, folders) = asked.await;
            this.update(cx, |this, cx| {
                this.reading.retain(|reading| !asking.contains(reading));
                for (agent, mut listed, asked) in answers {
                    this.note_untrusted(agent, listed.untrusted);
                    this.listed.insert(agent);
                    this.failed.retain(|(failed, _)| *failed != agent);
                    match listed.error.take() {
                        Some(why) => this.failed.push((agent, why)),
                        None => this.take(agent, Answer::acp(listed, asked, &folders)),
                    }
                }
                super::chats_list::listed(&this.sessions, cx);
                cx.notify();
            })
            .ok();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use std::time::{Duration, SystemTime};

    /// `count` chats of `agent` in `folder`, the newest last changed at `newest`, a minute
    /// apart.
    fn chats(agent: Agent, count: usize, newest: SystemTime, folder: &Path) -> Vec<SessionSummary> {
        (0..count)
            .map(|n| SessionSummary {
                id: format!("{}-{n}", agent.as_str()),
                title: format!("Chat {n}"),
                modified: newest - Duration::from_secs(60 * n as u64),
                path: PathBuf::new(),
                agent,
                folder: folder.to_path_buf(),
                branch: None,
                profile: None,
                machine: None,
            })
            .collect()
    }

    /// An ACP agent's answer says whether it named every chat it has of the folder, and the
    /// search's listing of it says so: the text Glint kept of a chat only such a listing leaves out
    /// is deleted. A chat that went leaves the rest of the answer whole. An answer whose pages were
    /// left says it may have older chats, however few it gave: the search asks for every one. The
    /// listing names how the agent starts and the folders it was asked about.
    #[cfg(unix)]
    #[gpui_kit::test]
    fn an_acp_answer_says_whether_it_named_every_chat(cx: &mut TestAppContext) {
        use glint_agent::fake::acp::{INITIALIZED, responder};
        let folder = glint_platform::temp::run_dir("glint-folder-chats-complete");
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).expect("the folder");
        let session = |id: &str| {
            format!(
                r#"{{"sessionId":"{id}","cwd":"p","title":"Chat {id}","updatedAt":"2026-11-27T10:00:00Z"}}"#
            )
        };
        let every = format!(r#"{{"sessions":[{},{}]}}"#, session("c-1"), session("c-2"));
        let whole = responder(
            &folder.join("whole"),
            INITIALIZED,
            &[("session/list", &[], &every)],
        )
        .expect("the stand-in agent");
        let more = format!(r#"{{"sessions":[{}],"nextCursor":"more"}}"#, session("c-1"));
        let partial = responder(
            &folder.join("partial"),
            INITIALIZED,
            &[("session/list", &[], &more)],
        )
        .expect("the stand-in agent");
        let list = cx.update(|cx| cx.new(|cx| FolderChats::new(folder.clone(), None, None, cx)));
        cx.run_until_parked();
        let listing = |cx: &mut TestAppContext| {
            let listings = cx.update(|cx| list.read(cx).listings());
            listings
                .into_iter()
                .find(|listing| listing.agent == Agent::Cursor)
                .expect("Cursor's answer")
        };
        let cursor = |cx: &mut TestAppContext| {
            let listing = listing(cx);
            let ids: Vec<String> = listing.chats.iter().map(|chat| chat.id.clone()).collect();
            (ids, listing.complete, listing.cut)
        };
        let ask = |cx: &mut TestAppContext, script: &Path| {
            let program = script.display().to_string();
            cx.update(|cx| list.update(cx, |list, cx| list.read(Agent::Cursor, program, cx)));
            let started = std::time::Instant::now();
            while cx.update(|cx| list.read(cx).asking()) {
                cx.run_until_parked();
                // A guard against a hang, not a window.
                assert!(
                    started.elapsed() < glint_platform::timing::HANG_GUARD,
                    "the answer"
                );
                std::thread::yield_now();
            }
        };

        ask(cx, &whole);
        assert_eq!(
            cursor(cx),
            (vec!["c-1".to_string(), "c-2".to_string()], true, false)
        );
        let asked = listing(cx);
        assert_eq!(
            asked.acp,
            Some(acp::AcpAgent::cursor(&whole.display().to_string())),
            "how Cursor starts"
        );
        assert_eq!(
            asked.folders,
            std::slice::from_ref(&folder),
            "the folders it was asked about"
        );
        cx.update(|cx| list.update(cx, |list, cx| list.forget(Agent::Cursor, "c-2", cx)));
        assert_eq!(
            cursor(cx),
            (vec!["c-1".to_string()], true, false),
            "a chat that went leaves the rest whole"
        );

        ask(cx, &partial);
        assert_eq!(
            cursor(cx),
            (vec!["c-1".to_string()], false, true),
            "pages were left: it may have left chats out, older than those it gave"
        );

        // One that gives its chats to no other app is named, until it gives them.
        let keeps = responder(
            &folder.join("keeps"),
            r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}"#,
            &[],
        )
        .expect("the stand-in agent");
        let unlisted = |cx: &mut TestAppContext| cx.update(|cx| list.read(cx).unlisted().to_vec());
        assert!(unlisted(cx).is_empty());
        ask(cx, &keeps);
        assert_eq!(unlisted(cx), ["Cursor"]);
        ask(cx, &whole);
        assert!(unlisted(cx).is_empty());
        std::fs::remove_dir_all(&folder).ok();
    }

    /// The search covers each agent's chats as it listed them, not only those among the newest of
    /// all agents together that the list keeps; an answer of as many chats as were asked for may
    /// have been cut. A chat that went leaves the answer too.
    #[gpui_kit::test]
    fn the_search_covers_each_agents_answer_whole(cx: &mut TestAppContext) {
        let folder = glint_platform::temp::run_dir("glint-folder-chats-answers");
        let list = cx.update(|cx| cx.new(|cx| FolderChats::new(folder.clone(), None, None, cx)));
        cx.run_until_parked();
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 3600);
        // Codex's chats are all newer than Cursor's.
        let codex = chats(Agent::Codex, 150, now, &folder);
        let cursor = chats(Agent::Cursor, LIMIT, now - day, &folder);
        cx.update(|cx| {
            list.update(cx, |list, _| {
                let folders = [history::ChatFolder::project(&folder)];
                list.take(Agent::Codex, Answer::listed(codex.clone(), &folders));
                list.take(Agent::Cursor, Answer::listed(cursor.clone(), &folders));
            })
        });
        let (shown, listings) = cx.update(|cx| {
            let list = list.read(cx);
            (list.sessions().len(), list.listings())
        });
        assert_eq!(shown, LIMIT, "the list keeps the newest of all");
        let whole: Vec<(Agent, usize, bool)> = listings
            .iter()
            .map(|listing| (listing.agent, listing.chats.len(), listing.cut))
            .collect();
        assert_eq!(
            whole,
            [(Agent::Codex, 150, false), (Agent::Cursor, LIMIT, true)],
            "each agent's answer whole, Cursor's as many as asked for"
        );
        assert!(listings.iter().all(|listing| listing.project == folder));

        cx.update(|cx| list.update(cx, |list, cx| list.forget(Agent::Cursor, "cursor-199", cx)));
        let listings = cx.update(|cx| list.read(cx).listings());
        assert!(
            !listings[1]
                .chats
                .iter()
                .any(|summary| summary.id == "cursor-199"),
            "a chat that went is not searched"
        );
    }
}
