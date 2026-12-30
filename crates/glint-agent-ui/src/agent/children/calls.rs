//! What each tool of Glint's server does: `called` takes a call and answers it, at once or, for
//! `wait_for_chats`, when something came of a child.

use std::time::Duration;

use glint_agent::EntryId;
use glint_agent::children::access;
use glint_agent::children::family::{Child, Family, News, State, TooMany};
use glint_agent::children::letters::{self, Came, Told};
use glint_agent::children::server::{self, Request};
use glint_agent::children::tools::{self, Call, READ_AT_ONCE, Start};
use glint_project::git::worktree::{self as git_worktree, StartPoint, WorktreeError, short_id};
use gpui_kit::{App, AppContext as _, Context, Entity, Task};

use super::refused::{Refused, step_words};
use super::{
    AgentView, ChildKey, ChildOf, OpenChild, Taken, family, family_mut, may_do, may_do_at_most,
    may_write_to, memory_for, open_child, open_parent, own_mode, policy, registry, save, startable,
    tell_later,
};
use crate::agent::ChatPreferences;
use crate::agent::main_chat::runs_calls;
use crate::agent::worktree::Place;
use glint_tools::agents::{self, Pick};

/// A `wait_for_chats` not answered yet.
pub(super) struct Wait {
    /// Which it is, for its timer.
    number: u64,
    family: String,
    /// The children waited for.
    chats: Vec<String>,
    /// The agent named them: one whose end it knows already is answered with how it stands.
    named: bool,
    /// Until every one of them ended.
    all: bool,
    /// The last end of a turn in the chat that waits, as it asked: with a later one, the turn
    /// that asked is over.
    asked_after: Option<EntryId>,
    request: Request,
    /// Answers at the timeout.
    _timer: Task<()>,
}

impl Wait {
    /// Whether it waits for chats of `family`.
    pub(super) fn is_of(&self, family: &str) -> bool {
        self.family == family
    }

    /// Whether there is something to answer with: the first end or question, or with `all`
    /// the last. A chat that waits for the person, told of before, is waited on.
    fn is_over(&self, family: &Family) -> bool {
        let children = || self.chats.iter().filter_map(|id| family.child(id));
        let has_news = children().any(|child| !child.news.is_empty());
        let works = children().any(|child| child.state.is_working());
        if !self.all {
            return has_news || !works;
        }
        // One that waits for the person ends only once the person answered, which the agent
        // may have to ask for: it is told, not waited out.
        !works || (has_news && !children().any(|child| child.state == State::Works))
    }
}

/// Answers the call `request` of a chat's agent (Glint's server hands them over; tests make
/// them).
pub fn called(request: Request, cx: &mut App) {
    let parent = registry(cx)
        .chats
        .get(&request.token)
        .and_then(|chat| chat.upgrade());
    let Some(parent) = parent else {
        refuse(request, &Refused::Closed);
        return;
    };
    if let Call::Main(call) = &request.call {
        // Offered to no other chat, which may know of them all the same.
        match runs_calls(cx).filter(|_| parent.read(cx).is_main_chat()) {
            Some(run) => run(&parent, call.clone(), request, cx),
            None => refuse(request, &Refused::NotMain),
        }
        return;
    }
    let policy = policy(parent.read(cx), cx);
    if !policy.starts_chats() {
        refuse(request, &Refused::MayNot);
        return;
    }
    let id = parent.read(cx).children.family.clone();
    if let Some(family) = id.as_deref().and_then(|id| family_mut(id, cx)) {
        // The setting may have changed since the last chat was started.
        family.policy = policy;
    }
    match request.call.clone() {
        Call::Start(start) if start.worktree => start_in_worktree(request, &parent, start, cx),
        Call::Start(start) => reply(request, begin(&parent, &start, None, cx)),
        Call::List => {
            let text = list(&parent, cx);
            request.answer(&text);
        }
        call => {
            // A main chat has its family from the start.
            let id =
                id.filter(|id| family(id, cx).is_some_and(|family| !family.children().is_empty()));
            let Some(id) = id else {
                refuse(request, &Refused::NoChats);
                return;
            };
            match call {
                Call::Send { chat, message } => {
                    let answer = send(&parent, &id, &chat, &message, cx);
                    reply(request, answer);
                }
                Call::Wait {
                    chats,
                    all,
                    timeout,
                } => wait(request, &id, chats, all, timeout, cx),
                Call::Read { chat, from } => reply(request, read(&id, &chat, from, cx)),
                Call::Stop { chat } => reply(request, stop(&id, &chat, cx)),
                Call::Start(_) | Call::List | Call::Main(_) => {}
            }
        }
    }
}

fn reply(request: Request, answer: Result<String, Refused>) {
    match answer {
        Ok(text) => request.answer(&text),
        Err(why) => refuse(request, &why),
    }
}

fn refuse(request: Request, why: &Refused) {
    request.refuse(&why.to_string());
}

/// The child `id` of `family`, or why there is none, naming those there are.
fn find<'a>(family: &'a Family, id: &str) -> Result<&'a Child, Refused> {
    family.child(id).ok_or_else(|| Refused::NoSuchChat {
        id: id.to_owned(),
        yours: family
            .children()
            .iter()
            .map(|child| child.id.clone())
            .collect(),
    })
}

/// "chat-1 "Review the diff"".
fn named(child: &Child) -> String {
    format!("{} \"{}\"", child.id, one_line(&child.title))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A child's state in words, with why it failed or what it waits for.
fn state_words(child: &Child) -> String {
    let words = match child.state {
        State::Works => "works",
        State::Waits => Came::Waits.as_str(),
        State::Ended(came) => came.as_str(),
    };
    match child.about.trim() {
        "" => words.to_owned(),
        about => format!("{words}: {}", one_line(about)),
    }
}

// ----- start_chat -----

/// A chat in a worktree of its own: whether one can be made, and from where, is read first, so
/// it never quietly works in the parent's folder instead.
fn start_in_worktree(request: Request, parent: &Entity<AgentView>, start: Start, cx: &mut App) {
    let chat = parent.read(cx);
    if chat.root.is_none() {
        refuse(request, &Refused::NoWorktree(WorktreeError::NotARepository));
        return;
    }
    let project = chat.project_root();
    let git = chat.worktree.options.git.clone();
    let parent = parent.downgrade();
    let point = cx.background_spawn(async move { git_worktree::start_point(&project, &git) });
    cx.spawn(async move |cx| {
        let point = point.await;
        cx.update(|cx| {
            let answer = match (point, parent.upgrade()) {
                (Ok(point), Some(parent)) => begin(&parent, &start, Some(&point), cx),
                (Err(why), _) => Err(Refused::NoWorktree(why)),
                (_, None) => Err(Refused::Closed),
            };
            reply(request, answer);
        });
    })
    .detach();
}

/// The pick `name` stands for: a profile's or an agent's id, or the name it is shown by.
fn pick_named(name: &str, cx: &App) -> Result<Pick, Refused> {
    let name = name.trim();
    if let Some(pick) = agents::find_pick(name, cx) {
        return Ok(pick);
    }
    let picks = agents::picks(cx);
    let called = picks.iter().find(|pick| {
        pick.id().eq_ignore_ascii_case(name) || pick.title(cx).eq_ignore_ascii_case(name)
    });
    called.cloned().ok_or_else(|| Refused::NoAgent {
        name: name.to_owned(),
        known: picks.iter().map(|pick| pick.id().to_owned()).collect(),
    })
}

/// Starts the chat `start` asks for; `point`: in a worktree of its own, which starts there.
fn begin(
    parent: &Entity<AgentView>,
    start: &Start,
    point: Option<&StartPoint>,
    cx: &mut App,
) -> Result<String, Refused> {
    let policy = policy(parent.read(cx), cx);
    let family_id = parent.read(cx).children.family.clone();
    let working = family_id
        .as_deref()
        .and_then(|id| family(id, cx))
        .map_or(0, Family::working);
    if working >= policy.running {
        return Err(Refused::NoRoom(TooMany { working }));
    }
    let pick = match &start.agent {
        Some(name) => pick_named(name, cx)?,
        None => parent.read(cx).pick(),
    };
    let model = start.model.as_deref();
    let model = model
        .map(|name| glint_agent::choose_model(pick.agent, name))
        .transpose()
        .map_err(Refused::NoModel)?;
    let parents_step = may_do(parent.read(cx));
    let agent_name = pick.title(cx);
    let parents_own = own_mode(parent.read(cx)).map(str::to_owned);
    let same_agent = parent.read(cx).agent() == pick.agent;
    // The very mode of the parent's agent's own; else one on the scale.
    let (mode, own) = match parents_own {
        Some(own) if same_agent && start.access.is_none() => (parent.read(cx).session.mode(), own),
        own => {
            let Some(mode) = access::child_mode(pick.agent, parents_step, start.access) else {
                return Err(match own {
                    Some(mode) => Refused::OwnMode {
                        agent: agent_name,
                        mode,
                    },
                    None => Refused::NoMode {
                        agent: agent_name,
                        at_most: start
                            .access
                            .map_or(parents_step, |access| access.min(parents_step)),
                    },
                });
            };
            (mode, String::new())
        }
    };
    let title = match start.title.as_deref().map(one_line) {
        Some(title) if !title.is_empty() => title,
        _ => title_of(&start.prompt),
    };
    let opener = registry(cx).open.clone();
    let Some(child) = opener.and_then(|open| open(parent, cx)) else {
        return Err(Refused::NoWindow);
    };
    // Its place in the record, before anything of it runs.
    let family_id = match family_id {
        Some(id) => id,
        None => {
            let id = server::token();
            let name = parent.read(cx).title().unwrap_or_default();
            let mut family = Family::new(id.clone(), name, policy);
            // Under a main chat, its chats read the memory too.
            family.project = parent
                .read(cx)
                .children
                .told
                .as_ref()
                .map(|told| told.project.clone());
            registry(cx).families.push(family);
            parent.update(cx, |parent, cx| parent.take_family(id.clone(), cx));
            id
        }
    };
    let id = family_mut(&family_id, cx)
        .ok_or(Refused::NoChats)?
        .start(&title, pick.id(), &agent_name)
        .map_err(Refused::NoRoom)?;
    let key = ChildKey {
        family: family_id.clone(),
        child: id.clone(),
    };
    registry(cx).children.insert(
        key.clone(),
        OpenChild {
            chat: child.downgrade(),
            hold: Some(child.clone()),
        },
    );
    let parents = Parents::of(parent.read(cx), &pick);
    let told = memory_for(&family_id, cx);
    child.update(cx, |child, cx| {
        child.children.of = Some(ChildOf {
            key: key.clone(),
            own_worktree: point.is_some(),
        });
        child.set_told(told, cx);
        let start = Start {
            model,
            ..start.clone()
        };
        child.set_up_as_child(pick, &parents, &start, point.is_some(), cx);
        child
            .session
            .set_agent_mode(Some(own.as_str()).filter(|own| !own.is_empty()));
        child.run_in_mode(mode);
        child.custom_title = Some(title.clone());
        child.start_as_child(&start.prompt, cx);
    });
    // What it keeps of its parent, and what the lists show of both.
    parent.update(cx, |parent, cx| parent.family_synced(cx));
    forget_ended(&family_id, cx);
    save(cx);
    let child = child.read(cx);
    let mut about = format!(
        "\"{title}\", {agent_name}, {}; works in ",
        rights_words(child),
    );
    match point {
        None => about.push_str(&format!(
            "this chat's folder, {}.",
            child.session.cwd().display()
        )),
        Some(point) => {
            let from = match &point.branch {
                Some(branch) => format!("{branch} at {}", short_id(&point.commit)),
                None => short_id(&point.commit).to_owned(),
            };
            about.push_str(&format!("a git worktree of its own, made from {from}."));
            about.push_str(&not_in_it(parent.read(cx), point));
        }
    }
    about.push_str(" Glint writes to you when its turn ends.");
    Ok(tools::started(&id, &about))
}

/// A main chat lets go of the oldest chats it started that ended and are closed.
fn forget_ended(id: &str, cx: &mut App) {
    let open: Vec<String> = registry(cx)
        .children
        .iter()
        .filter(|(key, child)| key.family == id && child.chat.upgrade().is_some())
        .map(|(key, _)| key.child.clone())
        .collect();
    if let Some(family) = family_mut(id, cx).filter(|family| family.is_main) {
        family.forget_ended(super::KEPT_OF_MAIN, |child| {
            open.iter().any(|open| open == child)
        });
    }
}

/// What `chat` does without asking, in words.
fn rights_words(chat: &AgentView) -> String {
    match own_mode(chat) {
        Some(mode) => format!("in its agent's own mode \"{mode}\""),
        None => step_words(may_do_at_most(chat)).to_owned(),
    }
}

/// What a worktree made at `point` does not have, for an agent whose work it should build on.
fn not_in_it(parent: &AgentView, point: &StartPoint) -> String {
    if let Some(worktree) = parent.chat_worktree() {
        // What this chat did is on its own branch, committed or not.
        return match parent.changes_bar() {
            Some(changes) => format!(
                " It does not have what this chat's own worktree has on {} ({changes}).",
                worktree.branch
            ),
            None => String::new(),
        };
    }
    match point.uncommitted {
        0 => String::new(),
        1 => " It does not have the 1 file not committed here.".to_owned(),
        files => format!(" It does not have the {files} files not committed here."),
    }
}

/// The title of a chat started without one: the prompt's first line, cut.
fn title_of(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(one_line)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if line.chars().count() <= super::TITLE_AT_MOST {
        return line;
    }
    let cut: String = line.chars().take(super::TITLE_AT_MOST - 1).collect();
    format!("{}…", cut.trim_end())
}

/// What a child takes from its parent where the call says nothing.
struct Parents {
    /// How the parent runs, when both have the same agent. Its mode is not handed on.
    runs: Option<ChatPreferences>,
    worktree: Option<crate::agent::worktree::WorktreeInfo>,
    cwd: std::path::PathBuf,
}

impl Parents {
    fn of(parent: &AgentView, pick: &Pick) -> Self {
        let session = &parent.session;
        Parents {
            runs: (session.agent() == pick.agent).then(|| parent.preferences()),
            worktree: parent.chat_worktree().cloned(),
            cwd: session.cwd().to_path_buf(),
        }
    }
}

impl AgentView {
    /// Makes this blank chat what `start` asks for: its agent and profile, its model, its
    /// folder.
    fn set_up_as_child(
        &mut self,
        pick: Pick,
        parents: &Parents,
        start: &Start,
        own_worktree: bool,
        cx: &mut Context<Self>,
    ) {
        // A profile the call names starts with the model it names, as in any chat; left out,
        // the model is the one the parent has now.
        let profiles_model = start.agent.is_some()
            && pick
                .profile
                .as_ref()
                .is_some_and(|profile| profile.model.is_some());
        self.set_default_pick(pick, cx);
        if let Some(runs) = &parents.runs {
            if !profiles_model {
                self.session.set_model(&runs.model);
                self.session.set_effort(runs.effort.as_deref());
            }
            self.session.set_fast_choice(runs.fast);
            self.session.set_ultracode_choice(runs.ultracode);
        }
        if let Some(model) = &start.model {
            self.session.set_named_model(model);
            // The effort was for another model.
            self.session.set_effort(None);
        }
        if let Some(effort) = &start.effort {
            self.session.set_effort(Some(effort));
        }
        // Nobody looks at it: it opens no files in front of the person.
        self.set_following(false, cx);
        if own_worktree {
            self.start_in(Place::Worktree, cx);
        } else {
            self.start_in_project();
            if let Some(worktree) = &parents.worktree {
                self.take_worktree(worktree.clone(), cx);
            } else if self.session.cwd() != parents.cwd {
                self.session.set_folder(&parents.cwd, None);
            }
        }
        // It may start fewer chats than an ordinary one, or none.
        self.refresh_mcp(cx);
    }

    /// Sends the first message, and tells the record how that went.
    fn start_as_child(&mut self, prompt: &str, cx: &mut Context<Self>) {
        self.children.begins = true;
        self.send_letter(prompt, cx);
        self.family_synced(cx);
        // The lists show it from now on.
        self.check_tab(cx);
    }

    /// What its parent wrote and this chat's agent has not got yet is back in the field.
    fn take_letters_back(&mut self, cx: &mut Context<Self>) {
        let letters: Vec<u64> = self
            .session
            .queued()
            .iter()
            .filter(|queued| letters::read_from_parent(&queued.text).is_some())
            .map(|queued| queued.id)
            .collect();
        for id in letters {
            if let Some(queued) = self.session.take_queued(id) {
                self.back_to_field(&queued.text, cx);
            }
        }
        cx.notify();
    }

    /// Stops what this chat does, as its parent asked: its end is no news then.
    fn stop_for_parent(&mut self, cx: &mut Context<Self>) {
        self.children.stopped_by_parent = true;
        self.take_letters_back(cx);
        if !self.ready.waiting.is_empty() {
            // Its agent has not started: what waits for it goes back to the field.
            self.take_waiting_back(cx);
            self.family_synced(cx);
            return;
        }
        if self.switching() {
            // Nothing runs until it is on the other account, and nothing starts there.
            self.take_moving_back(cx);
            return;
        }
        // Its worktree is being made or set up: no agent gets what waits for that.
        if self.take_back_unsent(cx) && !self.setup_running() {
            self.family_synced(cx);
            return;
        }
        // With only a workflow at work, its last turn ended before this stop, and well.
        self.children.stopped_after = self
            .last_end()
            .filter(|_| !self.session.thread().is_running());
        self.stop_work(cx);
    }
}

// ----- send_to_chat -----

fn send(
    parent: &Entity<AgentView>,
    family_id: &str,
    id: &str,
    message: &str,
    cx: &mut App,
) -> Result<String, Refused> {
    let record = family(family_id, cx).ok_or(Refused::NoChats)?;
    let child = find(record, id)?;
    let (name, works) = (named(child), child.state.is_working());
    let room = record.has_room();
    let key = ChildKey {
        family: family_id.to_owned(),
        child: id.to_owned(),
    };
    let Some(chat) = open_child(&key, cx) else {
        return Err(Refused::ChatClosed(name));
    };
    if !may_write_to(parent.read(cx), chat.read(cx)) {
        return Err(Refused::MayDoMore(name));
    }
    if !works && let Err(too_many) = room {
        return Err(Refused::NoRoom(too_many));
    }
    let title = parent.read(cx).title().unwrap_or_default();
    let letter = letters::from_parent(&title, message);
    let taken = chat.update(cx, |chat, cx| chat.take_letter(&letter, cx))?;
    Ok(match taken {
        Taken::Steered => format!("{name} has it, in the turn that runs."),
        Taken::Queued => format!("{name} gets it when its turn has ended."),
        Taken::Sent => format!("{name} works on it. Glint writes to you when its turn ends."),
    })
}

// ----- wait_for_chats -----

fn wait(
    request: Request,
    family_id: &str,
    chats: Option<Vec<String>>,
    all: bool,
    timeout: Duration,
    cx: &mut App,
) {
    let Some(record) = family(family_id, cx) else {
        refuse(request, &Refused::NoChats);
        return;
    };
    let named = chats.is_some();
    let chats = match chats {
        Some(chats) => {
            if let Some(why) = chats.iter().find_map(|id| find(record, id).err()) {
                refuse(request, &why);
                return;
            }
            chats
        }
        None => record
            .children()
            .iter()
            .filter(|child| child.state.is_working() || !child.news.is_empty())
            .map(|child| child.id.clone())
            .collect(),
    };
    if chats.is_empty() {
        request.answer("None of the chats you started works, and you know how each ended.");
        return;
    }
    let number = {
        let registry = registry(cx);
        registry.waited += 1;
        registry.waited
    };
    let timer = cx.background_executor().timer(timeout);
    let task = cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| timed_out(number, cx));
    });
    let asked_after = open_parent(family_id, cx).and_then(|parent| parent.read(cx).last_end());
    registry(cx).waits.push(Wait {
        number,
        family: family_id.to_owned(),
        chats,
        named,
        all,
        asked_after,
        request,
        _timer: task,
    });
    answer_waits(family_id, cx);
}

/// Answers the calls that wait for chats of `family_id` and have something to hear now.
pub(super) fn answer_waits(family_id: &str, cx: &mut App) {
    // Taken one at a time: what one is told is told.
    let mut at = 0;
    while at < registry(cx).waits.len() {
        let wait = &registry(cx).waits[at];
        if !wait.is_of(family_id) {
            at += 1;
            continue;
        }
        if wait.request.is_gone() {
            registry(cx).waits.remove(at);
            continue;
        }
        let asks = asks_still(registry_wait(at, cx), cx);
        let over = !asks
            || family(family_id, cx).is_none_or(|family| registry_wait(at, cx).is_over(family));
        if !over {
            at += 1;
            continue;
        }
        let wait = registry(cx).waits.remove(at);
        if asks {
            answer(wait, cx);
        } else {
            refuse(wait.request, &Refused::TurnEnded);
        }
    }
}

/// Whether the turn that asked `wait` still runs. Once it is over (the person stopped it),
/// nobody reads the answer, and what it held would be lost.
fn asks_still(wait: &Wait, cx: &App) -> bool {
    open_parent(&wait.family, cx).is_some_and(|parent| {
        let parent = parent.read(cx);
        parent.session.thread().is_running() && parent.last_end() == wait.asked_after
    })
}

fn registry_wait(at: usize, cx: &App) -> &Wait {
    &cx.global::<super::Registry>().waits[at]
}

/// The time of the wait `number` is up: it is answered with what there is.
fn timed_out(number: u64, cx: &mut App) {
    let registry = registry(cx);
    let Some(at) = registry.waits.iter().position(|wait| wait.number == number) else {
        return;
    };
    let wait = registry.waits.remove(at);
    if wait.request.is_gone() {
        return;
    }
    if asks_still(&wait, cx) {
        answer(wait, cx);
    } else {
        refuse(wait.request, &Refused::TurnEnded);
    }
}

/// Answers `wait` with the news of its chats, told by that, and who still works.
fn answer(wait: Wait, cx: &mut App) {
    let Some(family) = family_mut(&wait.family, cx) else {
        refuse(wait.request, &Refused::NoChats);
        return;
    };
    let mut told: Vec<Told> = Vec::new();
    let mut working = Vec::new();
    for id in &wait.chats {
        let news = family.take_news_of(id);
        let Some(child) = family.child(id) else {
            continue;
        };
        if news.is_empty() && wait.named && !child.state.is_working() {
            told.extend(child.stands());
        }
        told.extend(news);
        if child.state.is_working() {
            working.push(format!("{} ({})", named(child), state_words(child)));
        }
    }
    let mut text: String = told.iter().map(letters::part).collect();
    if !working.is_empty() {
        text.push_str(&format!("Not ended yet: {}.", working.join(", ")));
        if told.is_empty() {
            text.push_str(
                " Call again to wait on, or end your turn: Glint writes to you when one ends.",
            );
        }
    }
    let id = wait.family.clone();
    wait.request.answer(text.trim_end());
    super::redraw_parent(&id, cx);
    save(cx);
}

// ----- read_chat -----

fn read(family_id: &str, id: &str, from: usize, cx: &mut App) -> Result<String, Refused> {
    let record = family_mut(family_id, cx).ok_or(Refused::NoChats)?;
    let child = find(record, id)?.clone();
    let mut text = String::new();
    if from == 0 {
        // What it was not told yet is told by this: earlier ends first, the last one below.
        let now = News {
            came: match child.state {
                State::Ended(came) => came,
                State::Works | State::Waits => Came::Waits,
            },
            about: child.about.clone(),
            reply: match child.state {
                State::Ended(_) => child.reply.clone(),
                State::Works | State::Waits => String::new(),
            },
            whole: None,
        };
        let mut news = record.take_news_of(id);
        if child.news.last() == Some(&now) {
            news.pop();
        }
        for earlier in &news {
            text.push_str(&letters::part(earlier));
        }
        super::redraw_parent(family_id, cx);
        save(cx);
    }
    text.push_str(&format!(
        "{}, {}: {}.",
        named(&child),
        child.agent_name,
        state_words(&child)
    ));
    if !child.place.is_empty() {
        text.push_str(&format!(" It works in {}.", child.place));
    }
    let key = ChildKey {
        family: family_id.to_owned(),
        child: id.to_owned(),
    };
    // While it works its words are those of the turn so far.
    let reply = match open_child(&key, cx).filter(|_| child.state.is_working()) {
        Some(chat) => chat.read(cx).last_reply(),
        None => child.reply,
    };
    let whole = reply.chars().count();
    if whole == 0 {
        text.push_str(" It has said nothing yet.");
        return Ok(text);
    }
    if from >= whole {
        return Err(Refused::NothingFrom {
            id: id.to_owned(),
            from,
            whole,
        });
    }
    let slice: String = reply.chars().skip(from).take(READ_AT_ONCE).collect();
    let to = (from + READ_AT_ONCE).min(whole);
    if from > 0 || to < whole {
        text.push_str(&format!(
            " Characters {from} to {to} of {whole} of its last message follow."
        ));
        if to < whole {
            text.push_str(&format!(
                " read_chat with \"from\": {to} gives those after them."
            ));
        }
    } else {
        text.push_str(" Its last message:");
    }
    text.push_str("\n\n");
    text.push_str(&slice);
    Ok(text)
}

// ----- stop_chat -----

fn stop(family_id: &str, id: &str, cx: &mut App) -> Result<String, Refused> {
    let record = family(family_id, cx).ok_or(Refused::NoChats)?;
    let child = find(record, id)?;
    let name = named(child);
    if !child.state.is_working() {
        return Ok(format!(
            "{name} does nothing now: its last turn {}.",
            state_words(child)
        ));
    }
    let key = ChildKey {
        family: family_id.to_owned(),
        child: id.to_owned(),
    };
    let chat = open_child(&key, cx).ok_or_else(|| Refused::ChatClosed(name.clone()))?;
    chat.update(cx, |chat, cx| chat.stop_for_parent(cx));
    tell_later(family_id, cx);
    Ok(format!("{name} is told to stop. What it did so far stays."))
}

// ----- list_chats -----

fn list(parent: &Entity<AgentView>, cx: &App) -> String {
    let chat = parent.read(cx);
    let running = policy(chat, cx).running;
    let record = chat
        .children
        .family
        .as_deref()
        .and_then(|id| family(id, cx));
    let mut text = String::new();
    for child in record.map(Family::children).unwrap_or_default() {
        let key = ChildKey {
            family: record.map(|family| family.id.clone()).unwrap_or_default(),
            child: child.id.clone(),
        };
        let mut line = format!(
            "{}, {}: {}",
            named(child),
            child.agent_name,
            state_words(child)
        );
        match open_child(&key, cx) {
            Some(open) => {
                let open = open.read(cx);
                line.push_str(&format!(
                    "; {}; works in {}",
                    rights_words(open),
                    match child.place.is_empty() {
                        true => open.session.cwd().display().to_string(),
                        false => child.place.clone(),
                    }
                ));
            }
            None => line.push_str("; closed"),
        }
        text.push_str(&line);
        text.push('\n');
    }
    if text.is_empty() {
        text.push_str("You have started no chats.\n");
    }
    let working = record.map_or(0, Family::working);
    text.push_str(&format!(
        "{working} of at most {running} work now.\nAgents you can start: "
    ));
    let agents: Vec<String> = startable(cx)
        .iter()
        .map(|agent| format!("\"{}\" ({})", agent.id, agent.name))
        .collect();
    text.push_str(&agents.join(", "));
    text.push('.');
    text
}
