//! Who started whom, and what is still to be told: the record of one chat (the parent) and
//! the chats it started (its children), without the chats themselves.
//!
//! Every end of a child's turn is news for the parent, told once: in a message Glint writes
//! to it, or in the answer of a tool that asked. The record keeps the news until it is told,
//! on disk too ([`Family::to_json`]), so a closed parent and a restart lose none.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::Policy;
use super::letters::{self, Came, Told};

/// How many characters of a reply are kept for `read_chat` and for a closed parent.
const KEEP_AT_MOST: usize = 400_000;

/// How many ends of one child are kept for a parent that has not heard of them: the person
/// may go on in a child for long after its parent was closed. The oldest go first.
const NEWS_AT_MOST: usize = 8;

/// What a child does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// Its turn runs.
    Works,
    /// Its turn waits for the person.
    Waits,
    /// Its turn is over.
    Ended(Came),
}

impl State {
    /// Whether its turn is not over: it counts against the limit.
    pub fn is_working(self) -> bool {
        matches!(self, State::Works | State::Waits)
    }
}

/// Something of a child its parent has not heard yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    /// What became of the turn.
    pub came: Came,
    /// The error it failed with, or what it waits for.
    pub about: String,
    /// The turn's last words; empty for one that waits.
    pub reply: String,
    /// How many characters they had, when only their beginning is left: a message carried it
    /// and came back.
    pub whole: Option<usize>,
}

/// A chat another started.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    /// Its id for the parent's tools: "chat-1".
    pub id: String,
    /// Its title, as its row shows it.
    pub title: String,
    /// The id of its agent or profile.
    pub agent: String,
    /// The name its agent is shown by.
    pub agent_name: String,
    /// Where it works, when it has a worktree of its own; empty otherwise.
    pub place: String,
    /// The saved session it goes on in, as the app keeps one; `Null` before it has one.
    pub session: Value,
    /// What it does now.
    pub state: State,
    /// The error its last turn failed with, or what it waits for.
    pub about: String,
    /// The last words of the last turn that ended.
    pub reply: String,
    /// What the parent has not been told, in the order it came.
    pub news: Vec<News>,
    /// Of a task: the stage it stood in last; empty for a chat.
    stage: String,
    /// Of a task: what was news of it since it came to its stage or an agent worked on it last.
    /// Work goes back and forth between "it waits" and "its agent could not start" as it tries
    /// again, and each is news once.
    said: Vec<(Came, String)>,
}

/// Where a task the main chat made stands in Work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskStands {
    /// Its number.
    pub number: u32,
    /// Its title now.
    pub title: String,
    /// Its stage, as `Glint task status` names it.
    pub stage: String,
    /// An agent works on it now.
    pub works: bool,
    /// What the main chat is told of it; `None`: it goes on, and needs nobody.
    pub came: Option<Came>,
    /// Why, in English, as every text for agents is.
    pub about: String,
}

impl Child {
    /// `news` as its part of a message to the parent.
    fn told(&self, news: &News) -> Told {
        let mut told = Told {
            chat: self.id.clone(),
            title: self.title.clone(),
            agent: self.agent_name.clone(),
            came: news.came,
            about: news.about.clone(),
            place: self.place.clone(),
            reply: String::new(),
            whole: None,
            newest: !self.state.is_working() && self.reply.starts_with(&news.reply),
        }
        .with_reply(&news.reply);
        told.whole = told.whole.or(news.whole);
        told
    }

    /// Its state as a part of a message, told before or not: how it stands now with its last
    /// words. `None` while it works.
    pub fn stands(&self) -> Option<Told> {
        let came = match self.state {
            State::Works => return None,
            State::Waits => Came::Waits,
            State::Ended(came) => came,
        };
        Some(self.told(&News {
            came,
            about: self.about.clone(),
            reply: if came == Came::Waits {
                String::new()
            } else {
                self.reply.clone()
            },
            whole: None,
        }))
    }

    /// That it waits is over, or told in other words.
    fn waits_no_more(&mut self) {
        self.news.retain(|news| news.came != Came::Waits);
    }

    fn tell(&mut self, came: Came, reply: String) {
        self.news.push(News {
            came,
            about: self.about.clone(),
            reply,
            whole: None,
        });
        self.forget_the_oldest();
    }

    fn forget_the_oldest(&mut self) {
        let over = self.news.len().saturating_sub(NEWS_AT_MOST);
        self.news.drain(..over);
    }
}

/// No more children may work now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooMany {
    /// How many work.
    pub working: usize,
}

impl std::fmt::Display for TooMany {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} chats this one started still work", self.working)
    }
}

impl std::error::Error for TooMany {}

/// A record of [`Family::to_json`] that does not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable {
    /// The family's id; empty when that is what does not read.
    pub family: String,
    /// The part of it that is missing or is no such thing.
    pub part: &'static str,
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the record \"{}\" of started chats has no \"{}\" that reads",
            self.family, self.part
        )
    }
}

impl std::error::Error for Unreadable {}

/// One parent and its children.
#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    /// The id Glint gave the parent. Its agent's session changes (a switched profile,
    /// Continue in…, a rewind); this does not.
    pub id: String,
    /// The parent's title.
    pub title: String,
    /// The saved session the parent goes on in, as the app keeps one; `Null` before it has
    /// one.
    pub session: Value,
    /// What the parent may do with chats.
    pub policy: Policy,
    /// The parent is a project's main chat, which hears again what a turn that failed was told
    /// ([`Family::turn_failed`]).
    pub is_main: bool,
    /// The project whose memory its chats are given: its main chat's family has one, and so has a
    /// family a chat of that one started.
    pub project: Option<PathBuf>,
    /// The number of the child started last; a number is never used twice.
    last: u64,
    children: Vec<Child>,
    /// The tasks the main chat made, told of as its chats are, under ids of their own
    /// ([`letters::task_id`]). They count against no limit.
    tasks: Vec<Child>,
    /// What the main chat was told in the turn that runs.
    given: Vec<Told>,
    /// The tasks the main chat itself is moving, and the stage each goes to: how one stands there
    /// is no news to it. Not kept on disk: Work reads the task within a moment.
    moving: Vec<(String, String)>,
}

impl Family {
    /// A parent with no children yet.
    pub fn new(id: String, title: String, policy: Policy) -> Self {
        Family {
            id,
            title,
            session: Value::Null,
            policy,
            is_main: false,
            project: None,
            last: 0,
            children: Vec::new(),
            tasks: Vec::new(),
            given: Vec::new(),
            moving: Vec::new(),
        }
    }

    /// The children, in the order they were started.
    pub fn children(&self) -> &[Child] {
        &self.children
    }

    /// The child `id`.
    pub fn child(&self, id: &str) -> Option<&Child> {
        self.children.iter().find(|child| child.id == id)
    }

    /// The child `id`, to rename it or to say where it goes on.
    pub fn child_mut(&mut self, id: &str) -> Option<&mut Child> {
        self.children.iter_mut().find(|child| child.id == id)
    }

    /// How many children work now, those waiting for the person included.
    pub fn working(&self) -> usize {
        self.children
            .iter()
            .filter(|child| child.state.is_working())
            .count()
    }

    /// Whether one more child may work now.
    pub fn has_room(&self) -> Result<(), TooMany> {
        let working = self.working();
        if working >= self.policy.running {
            return Err(TooMany { working });
        }
        Ok(())
    }

    /// Takes in a new child, which works from now on, and gives its id; none over the
    /// limit.
    pub fn start(&mut self, title: &str, agent: &str, agent_name: &str) -> Result<String, TooMany> {
        self.has_room()?;
        self.last += 1;
        let id = format!("chat-{}", self.last);
        self.children.push(Child {
            id: id.clone(),
            title: title.to_owned(),
            agent: agent.to_owned(),
            agent_name: agent_name.to_owned(),
            place: String::new(),
            session: Value::Null,
            state: State::Works,
            about: String::new(),
            reply: String::new(),
            news: Vec::new(),
            stage: String::new(),
            said: Vec::new(),
        });
        Ok(id)
    }

    /// The child's turn runs (again): the person answered it, or someone wrote to it. That
    /// it waited is no news any more; how its earlier turns ended still is, until told.
    pub fn works(&mut self, id: &str) {
        if let Some(child) = self.child_mut(id)
            && child.state != State::Works
        {
            child.state = State::Works;
            child.about.clear();
            child.waits_no_more();
        }
    }

    /// The child's turn waits for the person: `about` says for what. News for the parent.
    pub fn waits(&mut self, id: &str, about: &str) {
        let Some(child) = self.child_mut(id) else {
            return;
        };
        if child.state == State::Waits && child.about == about {
            return;
        }
        child.waits_no_more();
        child.state = State::Waits;
        child.about = about.to_owned();
        child.tell(Came::Waits, String::new());
    }

    /// The child's turn is over with `reply` as its last words. News for the parent, unless
    /// the parent stopped it itself (`by_parent`).
    pub fn ended(&mut self, id: &str, came: Came, about: &str, reply: &str, by_parent: bool) {
        let Some(child) = self.child_mut(id) else {
            return;
        };
        child.waits_no_more();
        child.state = State::Ended(match by_parent {
            true => Came::StoppedByParent,
            false => came,
        });
        child.about = about.to_owned();
        child.reply = reply.chars().take(KEEP_AT_MOST).collect();
        if !by_parent {
            child.tell(came, child.reply.clone());
        }
    }

    /// What was written to the child never went to its agent: it was taken back, or what it
    /// waited for was closed. The child rests as it did, `came` and `about` being what its last
    /// turn came to, and its last words stay. When the parent wrote it (`by_parent`), that
    /// nothing came of it is news.
    pub fn taken_back(&mut self, id: &str, came: Came, about: &str, by_parent: bool) {
        let Some(child) = self.child_mut(id) else {
            return;
        };
        child.waits_no_more();
        if by_parent {
            child.about.clear();
            child.state = State::Ended(Came::Stopped);
            child.tell(Came::Stopped, String::new());
        } else {
            child.about = about.to_owned();
            child.state = State::Ended(came);
        }
    }

    /// Whether there is news to tell.
    pub fn has_news(&self) -> bool {
        self.with_news().next().is_some()
    }

    /// The children with news, in the order they were started, then the tasks.
    pub fn with_news(&self) -> impl Iterator<Item = &Child> {
        self.children
            .iter()
            .chain(&self.tasks)
            .filter(|child| !child.news.is_empty())
    }

    /// The child or the task `id`.
    fn any_mut(&mut self, id: &str) -> Option<&mut Child> {
        self.children
            .iter_mut()
            .chain(&mut self.tasks)
            .find(|child| child.id == id)
    }

    /// The news of every child, told from now on.
    pub fn take_news(&mut self) -> Vec<Told> {
        let ids: Vec<String> = self.with_news().map(|child| child.id.clone()).collect();
        ids.iter().flat_map(|id| self.take_news_of(id)).collect()
    }

    /// The news of the child `id`, told from now on.
    pub fn take_news_of(&mut self, id: &str) -> Vec<Told> {
        let told = self.drop_news_of(id);
        if self.is_main {
            self.given.extend(told.iter().cloned());
        }
        told
    }

    /// The news of the child `id`, which nobody is told: the person took it away.
    pub fn drop_news_of(&mut self, id: &str) -> Vec<Told> {
        let Some(child) = self.any_mut(id) else {
            return Vec::new();
        };
        let news = std::mem::take(&mut child.news);
        news.iter().map(|news| child.told(news)).collect()
    }

    /// The main chat's turn ended, and it knows what it was told in it.
    pub fn turn_went(&mut self) {
        self.given.clear();
    }

    /// The main chat's turn failed: what it was told in it is news again, for its next one.
    /// Returns whether anything is.
    pub fn turn_failed(&mut self) -> bool {
        let given = std::mem::take(&mut self.given);
        self.put_back(&given);
        !given.is_empty()
    }

    /// The message that told the main chat `told` went again as it was: what of it became news
    /// when its turn failed is told in the turn that runs now.
    pub fn given_again(&mut self, told: &[Told]) {
        for told in told {
            let Some(child) = self.any_mut(&told.chat) else {
                continue;
            };
            let is_it = |news: &News| {
                let news = child.told(news);
                (news.came, news.about.trim(), news.reply.trim())
                    == (told.came, told.about.trim(), told.reply.trim())
            };
            let Some(at) = child.news.iter().position(is_it) else {
                continue;
            };
            let news = child.news.remove(at);
            let told = child.told(&news);
            self.given.push(told);
        }
    }

    /// Whether the main chat was told something in a turn whose end is not known yet.
    pub fn has_given(&self) -> bool {
        !self.given.is_empty()
    }

    // ----- the main chat's tasks -----

    /// The tasks the main chat made.
    pub fn tasks(&self) -> &[Child] {
        &self.tasks
    }

    /// The main chat made the task `number`: what comes of it is news from now on.
    pub fn add_task(&mut self, number: u32, title: &str) {
        self.tasks.push(Child {
            id: letters::task_id(number),
            title: title.to_owned(),
            agent: String::new(),
            agent_name: "Work".to_owned(),
            place: String::new(),
            session: Value::Null,
            state: State::Works,
            about: String::new(),
            reply: String::new(),
            news: Vec::new(),
            stage: String::new(),
            said: Vec::new(),
        });
    }

    /// The main chat moves the task `number` to `stage` itself, so it is not told that the task is
    /// there. Said before the task is written, since Work may read it at once.
    pub fn moves_task(&mut self, number: u32, stage: &str) {
        let id = letters::task_id(number);
        self.moving.retain(|(moving, _)| *moving != id);
        let there = |task: &Child| task.id == id && task.stage == stage;
        if !self.tasks.iter().any(there) {
            self.moving.push((id, stage.to_owned()));
        }
    }

    /// The task `number` did not move after all.
    pub fn task_stayed(&mut self, number: u32) {
        let id = letters::task_id(number);
        self.moving.retain(|(moving, _)| *moving != id);
    }

    /// A task stands as `now` says: news for the main chat when it stood elsewhere, unless the
    /// same was news since it came to its stage or an agent worked on it last. Returns whether
    /// anything changed.
    pub fn task_stands(&mut self, now: &TaskStands) -> bool {
        let id = letters::task_id(now.number);
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else {
            return false;
        };
        let state = match now.came {
            None => State::Works,
            Some(Came::Waits) => State::Waits,
            Some(came) => State::Ended(came),
        };
        let count = self.moving.len();
        self.moving
            .retain(|(moving, stage)| *moving != id || *stage != now.stage);
        // A failure there is news all the same.
        let by_itself = self.moving.len() < count && now.came != Some(Came::Failed);
        let renamed = task.title != now.title;
        now.title.clone_into(&mut task.title);
        let moved = task.stage != now.stage;
        now.stage.clone_into(&mut task.stage);
        if moved || now.works {
            task.said.clear();
        }
        if task.state == state && (now.came.is_none() || (!moved && task.about == now.about)) {
            return renamed;
        }
        if task.news.iter().any(|news| news.came == Came::Waits) {
            // Not heard before it was over: it is news when it is so again.
            task.said.retain(|(came, _)| *came != Came::Waits);
        }
        task.waits_no_more();
        task.state = state;
        now.about.clone_into(&mut task.about);
        if let Some(came) = now.came {
            let said = (came, now.about.clone());
            if !task.said.contains(&said) {
                task.said.push(said);
                if !by_itself {
                    task.tell(came, String::new());
                }
            }
        }
        true
    }

    /// The task `number` is gone from Work: nothing more comes of it.
    pub fn drop_task(&mut self, number: u32) {
        let id = letters::task_id(number);
        self.tasks.retain(|task| task.id != id);
    }

    /// Lets go of the oldest children beyond the newest `keep` whose turns are over, that have
    /// no news and are not `open`: a main chat starts chats for as long as its project lives.
    pub fn forget_ended(&mut self, keep: usize, open: impl Fn(&str) -> bool) {
        let mut over = self.children.len().saturating_sub(keep);
        self.children.retain(|child| {
            let goes =
                over > 0 && !child.state.is_working() && child.news.is_empty() && !open(&child.id);
            over -= usize::from(goes);
            !goes
        });
    }

    /// `told`, taken for a message that did not go after all, is news again, before what
    /// came since. That a child waited is news only while it still waits for the same.
    pub fn put_back(&mut self, told: &[Told]) {
        self.given.retain(|given| !told.contains(given));
        for told in told.iter().rev() {
            let Some(child) = self.any_mut(&told.chat) else {
                continue;
            };
            if told.came == Came::Waits
                && (child.state != State::Waits || child.about != told.about)
            {
                continue;
            }
            // The message carried the beginning; the child's last reply is still kept whole.
            let is_kept = told.whole == Some(child.reply.chars().count())
                && child.reply.starts_with(&told.reply);
            let (reply, whole) = match is_kept {
                true => (child.reply.clone(), None),
                false => (told.reply.clone(), told.whole),
            };
            child.news.insert(
                0,
                News {
                    came: told.came,
                    about: told.about.clone(),
                    reply,
                    whole,
                },
            );
            child.forget_the_oldest();
        }
    }

    /// Glint started anew: what worked when it quit was cut short, and that is news.
    pub fn after_a_restart(&mut self) {
        // The turn it was told in was cut short too.
        self.turn_failed();
        for child in &mut self.children {
            if child.state.is_working() {
                child.waits_no_more();
                child.state = State::Ended(Came::CutShort);
                child.about.clear();
                child.tell(Came::CutShort, String::new());
            }
        }
    }

    /// The record as it is kept on disk.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "session": self.session,
            "running": self.policy.running,
            "levels": self.policy.levels,
            "last": self.last,
            "main": self.is_main,
            "project": self.project,
            "given": self.given.iter().map(told_to_json).collect::<Vec<_>>(),
            "tasks": children_to_json(&self.tasks),
            "children": children_to_json(&self.children),
        })
    }

    /// Reads a record back.
    pub fn from_json(value: &Value) -> Result<Self, Unreadable> {
        let no = |part: &'static str| Unreadable {
            family: value["id"].as_str().unwrap_or_default().to_owned(),
            part,
        };
        let text = |name: &'static str| {
            value[name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| no(name))
        };
        let number = |name: &'static str| value[name].as_u64().ok_or_else(|| no(name));
        let size = |name: &'static str| Ok(usize::try_from(number(name)?).unwrap_or(usize::MAX));
        // A record that an earlier version wrote has none.
        let later = |name: &str| {
            value[name]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        let children = value["children"]
            .as_array()
            .ok_or_else(|| no("children"))?
            .iter()
            .map(|child| child_from_json(child).map_err(no))
            .collect::<Result<_, _>>()?;
        Ok(Family {
            id: text("id")?,
            title: text("title")?,
            session: value["session"].clone(),
            is_main: value["main"] == true,
            project: value["project"].as_str().map(PathBuf::from),
            policy: Policy {
                running: size("running")?,
                levels: size("levels")?,
            },
            last: number("last")?,
            children,
            tasks: later("tasks")
                .iter()
                .map(|task| child_from_json(task).map_err(no))
                .collect::<Result<_, _>>()?,
            given: later("given")
                .iter()
                .map(|told| told_from_json(told).map_err(no))
                .collect::<Result<_, _>>()?,
            moving: Vec::new(),
        })
    }
}

fn children_to_json(children: &[Child]) -> Vec<Value> {
    children
        .iter()
        .map(|child| {
            json!({
                "id": child.id,
                "title": child.title,
                "agent": child.agent,
                "agentName": child.agent_name,
                "place": child.place,
                "session": child.session,
                "state": match child.state {
                    State::Works => "works",
                    State::Waits => Came::Waits.as_str(),
                    State::Ended(came) => came.as_str(),
                },
                "about": child.about,
                "reply": child.reply,
                "news": child.news.iter().map(|news| json!({
                    "state": news.came.as_str(),
                    "about": news.about,
                    "reply": news.reply,
                    "characters": news.whole,
                })).collect::<Vec<_>>(),
                "stage": child.stage,
                "said": child.said.iter().map(|(came, about)| json!({
                    "state": came.as_str(),
                    "about": about,
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

fn told_to_json(told: &Told) -> Value {
    json!({
        "chat": told.chat,
        "title": told.title,
        "agent": told.agent,
        "state": told.came.as_str(),
        "about": told.about,
        "place": told.place,
        "reply": told.reply,
        "characters": told.whole,
        "newest": told.newest,
    })
}

fn text_of(value: &Value, name: &'static str) -> Result<String, &'static str> {
    value[name].as_str().map(str::to_owned).ok_or(name)
}

fn came_of(value: &Value) -> Result<Came, &'static str> {
    Came::from_name(&text_of(value, "state")?).ok_or("state")
}

fn characters_of(value: &Value) -> Option<usize> {
    value["characters"]
        .as_u64()
        .and_then(|whole| usize::try_from(whole).ok())
}

/// Reads a child back; the error is the part of it that does not read.
fn child_from_json(child: &Value) -> Result<Child, &'static str> {
    let news = child["news"].as_array().ok_or("news")?;
    Ok(Child {
        id: text_of(child, "id")?,
        title: text_of(child, "title")?,
        agent: text_of(child, "agent")?,
        agent_name: text_of(child, "agentName")?,
        place: text_of(child, "place")?,
        session: child["session"].clone(),
        state: match child["state"].as_str() {
            Some("works") => State::Works,
            _ => match came_of(child)? {
                Came::Waits => State::Waits,
                came => State::Ended(came),
            },
        },
        about: text_of(child, "about")?,
        reply: text_of(child, "reply")?,
        news: news
            .iter()
            .map(|item| {
                Ok(News {
                    came: came_of(item)?,
                    about: text_of(item, "about")?,
                    reply: text_of(item, "reply")?,
                    whole: characters_of(item),
                })
            })
            .collect::<Result<_, &'static str>>()?,
        // Only a task has them.
        stage: child["stage"].as_str().unwrap_or_default().to_owned(),
        said: child["said"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|said| Ok((came_of(said)?, text_of(said, "about")?)))
            .collect::<Result<_, &'static str>>()?,
    })
}

fn told_from_json(told: &Value) -> Result<Told, &'static str> {
    Ok(Told {
        chat: text_of(told, "chat")?,
        title: text_of(told, "title")?,
        agent: text_of(told, "agent")?,
        came: came_of(told)?,
        about: text_of(told, "about")?,
        place: text_of(told, "place")?,
        reply: text_of(told, "reply")?,
        whole: characters_of(told),
        newest: told["newest"] == true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::seeds;

    fn family(running: usize) -> Family {
        Family::new("f".into(), "Plan".into(), Policy::of_a_chat(running))
    }

    /// What a turn that failed was told is told again, once, and what the person took away is not;
    /// a turn Glint's end cut short failed too.
    #[test]
    fn a_failed_turn_gives_the_news_back() {
        let mut main = Family::new("m".into(), "Main Chat".into(), Policy::of_a_main_chat(4));
        main.is_main = true;
        let chat = main.start("Fix it", "claude", "Claude").expect("room");
        main.ended(&chat, Came::Finished, "", "Fixed.", false);
        let told = main.take_news();
        assert_eq!(told.len(), 1);
        assert!(!main.has_news() && main.has_given());
        assert!(main.turn_failed());
        assert_eq!(main.take_news(), told);
        // Kept over a restart, which cuts the turn short.
        let mut kept = Family::from_json(&main.to_json()).expect("read");
        assert_eq!(kept, main);
        kept.after_a_restart();
        assert_eq!(kept.take_news(), told);
        kept.turn_went();
        assert!(!kept.turn_failed() && !kept.has_news());

        main.turn_went();
        main.ended(&chat, Came::Failed, "no network", "", false);
        assert_eq!(main.drop_news_of(&chat).len(), 1);
        assert!(!main.turn_failed() && !main.has_news());
        // An ordinary chat is not told twice.
        let mut other = family(1);
        let chat = other.start("Fix it", "claude", "Claude").expect("room");
        other.ended(&chat, Came::Finished, "", "Fixed.", false);
        other.take_news();
        assert!(!other.turn_failed() && !other.has_news());
    }

    /// A task is told of when it needs the person, is done or failed, each once, and takes no
    /// chat's place.
    #[test]
    fn a_task_is_told_of() {
        let mut main = Family::new("m".into(), "Main Chat".into(), Policy::of_a_main_chat(1));
        main.is_main = true;
        main.add_task(12, "Move the settings");
        assert!(!main.task_stands(&stands(12, "Move the settings", None, "")));
        assert!(!main.has_news());
        let about = "its plan waits for approval";
        assert!(main.task_stands(&stands(12, "Move the settings", Some(Came::Waits), about)));
        assert!(!main.task_stands(&stands(12, "Move the settings", Some(Came::Waits), about)));
        assert_eq!(main.working(), 0);
        let told = main.take_news();
        assert_eq!(told.len(), 1);
        assert_eq!(
            (told[0].chat.as_str(), told[0].came),
            ("task-12", Came::Waits)
        );
        assert!(told[0].is_task());
        let read = letters::read_results(&letters::results(&told)).expect("results");
        assert_eq!(
            (read[0].chat.as_str(), read[0].about.as_str()),
            ("task-12", about)
        );
        main.turn_went();
        // Asked and answered before anyone was told: no news.
        assert!(main.task_stands(&stands(12, "Move the settings", None, "")));
        assert!(main.task_stands(&stands(
            12,
            "Move the settings",
            Some(Came::Waits),
            "review"
        )));
        assert!(main.task_stands(&stands(12, "Move the settings", None, "")));
        assert!(!main.has_news());
        assert!(main.task_stands(&stands(12, "Move them", Some(Came::Finished), "")));
        let kept = Family::from_json(&main.to_json()).expect("read");
        assert_eq!(kept, main);
        assert_eq!(main.take_news()[0].title, "Move them");
        assert!(!main.task_stands(&stands(13, "The person's", Some(Came::Finished), "")));
        assert!(!main.has_news());
    }

    /// The main chat moved the task itself, as the person asked: that it is there is no news. What
    /// comes of it there is.
    #[test]
    fn a_task_it_moved_itself_is_no_news() {
        let mut main = Family::new("m".into(), "Main Chat".into(), Policy::of_a_main_chat(1));
        main.is_main = true;
        main.add_task(3, "Fix it");
        let at = |stage: &str, came, about: &str| TaskStands {
            stage: stage.into(),
            ..stands(3, "Fix it", came, about)
        };
        main.task_stands(&at("inbox", None, ""));
        main.moves_task(3, "review");
        // Read once more before it was written.
        main.task_stands(&at("inbox", None, ""));
        main.task_stands(&at("review", Some(Came::Waits), "to review it"));
        assert!(!main.has_news());
        main.task_stands(&at("review", Some(Came::Waits), "to merge it"));
        assert_eq!(main.take_news().len(), 1);
        main.turn_went();
        // The person moves it back and there again.
        main.task_stands(&at("inbox", None, ""));
        main.task_stands(&at("review", Some(Came::Waits), "to review it"));
        assert_eq!(main.take_news().len(), 1);
        main.turn_went();
        // A move that failed, or to where it is, hides nothing later.
        main.moves_task(3, "done");
        main.task_stayed(3);
        main.moves_task(3, "review");
        main.task_stands(&at("done", Some(Came::Finished), ""));
        assert_eq!(main.take_news().len(), 1);
    }

    /// Work tries again and again to start an agent that cannot start. That is news once, and so is
    /// what stands behind it, until an agent worked or the stage changed.
    #[test]
    fn a_task_that_goes_back_and_forth_is_told_of_once() {
        let mut main = Family::new("m".into(), "Main Chat".into(), Policy::of_a_main_chat(1));
        main.is_main = true;
        main.add_task(3, "Fix it");
        let review = stands(3, "Fix it", Some(Came::Waits), "to review it");
        let failed = stands(3, "Fix it", Some(Came::Failed), "no agent");
        let mut heard = Vec::new();
        for _ in 0..3 {
            for now in [&review, &failed] {
                main.task_stands(now);
                heard.extend(main.take_news().into_iter().map(|told| told.came));
                main.turn_went();
            }
        }
        assert_eq!(heard, [Came::Waits, Came::Failed]);
        // After a restart too.
        let mut main = Family::from_json(&main.to_json()).expect("read");
        assert!(main.task_stands(&review) && !main.has_news());

        // Its agent worked: the same again is news.
        main.task_stands(&TaskStands {
            works: true,
            ..stands(3, "Fix it", None, "")
        });
        assert!(main.task_stands(&review) && main.has_news());
        main.take_news();
        // So it is in another stage.
        main.task_stands(&TaskStands {
            stage: "done".into(),
            ..failed.clone()
        });
        assert!(main.has_news());
        main.take_news();
        // What was over before it was heard is news when it is so again.
        main.task_stands(&review);
        main.task_stands(&failed);
        main.task_stands(&review);
        let told = main.take_news();
        assert!(told.iter().any(|told| told.came == Came::Waits), "{told:?}");
    }

    fn stands(number: u32, title: &str, came: Option<Came>, about: &str) -> TaskStands {
        TaskStands {
            number,
            title: title.into(),
            stage: "review".into(),
            works: false,
            came,
            about: about.into(),
        }
    }

    #[test]
    fn a_main_chat_does_not_keep_every_chat() {
        let mut main = Family::new("m".into(), "Main Chat".into(), Policy::of_a_main_chat(9));
        for _ in 0..5 {
            main.start("Fix it", "claude", "Claude").expect("room");
        }
        for id in ["chat-1", "chat-2", "chat-3", "chat-5"] {
            main.ended(id, Came::Finished, "", "Fixed.", id != "chat-2");
        }
        // 2 has news, 3 is open, 4 works.
        main.forget_ended(1, |id| id == "chat-3");
        let left: Vec<&str> = main
            .children()
            .iter()
            .map(|child| child.id.as_str())
            .collect();
        assert_eq!(left, ["chat-2", "chat-3", "chat-4"]);
    }

    /// Against a plain model: a list of what each child does and of the ends still to be told.
    #[test]
    fn random_families() {
        #[derive(Clone, Debug, PartialEq)]
        struct Plain {
            id: String,
            working: bool,
            /// What it waits for now.
            waits: Option<String>,
            /// What its last turn came to.
            came: Came,
            /// What the parent has yet to hear: what became of a turn, what it waits for, and
            /// its reply.
            untold: Vec<Untold>,
        }
        impl Plain {
            fn waits_no_more(&mut self) {
                self.waits = None;
                self.untold.retain(|(came, _, _)| *came != Came::Waits);
            }
        }
        /// What a message carries of one of a child's news.
        fn carried(id: &str, (came, about, reply): &Untold) -> Heard {
            let whole = reply.chars().count();
            let cut = whole > super::super::letters::REPLY_AT_MOST;
            let carried = reply.chars().take(super::super::letters::REPLY_AT_MOST);
            let id = id.to_owned();
            (
                id,
                *came,
                about.clone(),
                carried.collect(),
                cut.then_some(whole),
            )
        }
        fn heard(told: &[Told]) -> Vec<Heard> {
            told.iter()
                .map(|told| {
                    let told = told.clone();
                    (told.chat, told.came, told.about, told.reply, told.whole)
                })
                .collect()
        }
        type Heard = (String, Came, String, String, Option<usize>);
        type Untold = (Came, String, String);
        /// With the child's place in the model.
        type OfChild = (usize, Untold);
        seeds::run(
            env!("CARGO_PKG_NAME"),
            "random_families",
            seeds::DEFAULT_ITERATIONS,
            |rng| {
                let limit = 1 + rng.below(4);
                let mut family = family(limit);
                let mut model: Vec<Plain> = Vec::new();
                let mut log: Vec<String> = Vec::new();
                // The news of a message that has not gone yet: what it carries, and the
                // model's.
                let mut unsent: Option<(Vec<Told>, Vec<OfChild>)> = None;
                for step in 0..200 {
                    let at = (!model.is_empty()).then(|| rng.below(model.len()));
                    let mut reply = format!("reply {step}");
                    if rng.chance(5) {
                        reply.push_str(&"x".repeat(super::super::letters::REPLY_AT_MOST));
                    }
                    match (rng.below(11), at) {
                        (0 | 1, _) | (_, None) => {
                            let working = model.iter().filter(|child| child.working).count();
                            let started = family.start("t", "codex", "Codex");
                            log.push(format!("start: {started:?}"));
                            if working < limit {
                                let id = started.unwrap_or_else(|_| panic!("refused: {log:#?}"));
                                assert!(
                                    model.iter().all(|child| child.id != id),
                                    "an id twice: {log:#?}"
                                );
                                model.push(Plain {
                                    id,
                                    working: true,
                                    waits: None,
                                    came: Came::Stopped,
                                    untold: Vec::new(),
                                });
                            } else {
                                assert_eq!(started, Err(TooMany { working }), "{log:#?}");
                            }
                        }
                        (2, Some(at)) => {
                            // The person answers it or writes to it, whatever else works; the
                            // parent writes to it where it may start one.
                            let by_parent = rng.chance(50);
                            log.push(format!("works {at}, by the parent {by_parent}"));
                            if by_parent && !model[at].working {
                                let working = model.iter().filter(|child| child.working).count();
                                assert_eq!(family.has_room().is_ok(), working < limit, "{log:#?}");
                                if working >= limit {
                                    continue;
                                }
                            }
                            family.works(&model[at].id);
                            model[at].waits_no_more();
                            model[at].working = true;
                        }
                        (3, Some(at)) if model[at].working => {
                            log.push(format!("waits {at}"));
                            family.waits(&model[at].id, &reply);
                            model[at].waits_no_more();
                            model[at].waits = Some(reply.clone());
                            model[at].untold.push((Came::Waits, reply, String::new()));
                        }
                        (4 | 5, Some(at)) if model[at].working => {
                            let came = *rng
                                .pick(&[Came::Finished, Came::Failed, Came::Stopped])
                                .unwrap();
                            let by_parent = came == Came::Stopped && rng.chance(50);
                            log.push(format!("ends {at}: {came:?}, by the parent {by_parent}"));
                            family.ended(&model[at].id, came, "", &reply, by_parent);
                            model[at].working = false;
                            model[at].came = came;
                            model[at].waits_no_more();
                            if !by_parent {
                                model[at].untold.push((came, String::new(), reply));
                            }
                        }
                        (6, Some(at)) => {
                            log.push(format!("read {at}"));
                            let told = heard(&family.take_news_of(&model[at].id));
                            let untold = std::mem::take(&mut model[at].untold);
                            let expected: Vec<_> = untold
                                .iter()
                                .map(|news| carried(&model[at].id, news))
                                .collect();
                            assert_eq!(told, expected, "{log:#?}");
                        }
                        (7, _) => {
                            let told = family.take_news();
                            log.push(format!("told: {}", told.len()));
                            let mut news = Vec::new();
                            for (at, child) in model.iter_mut().enumerate() {
                                let untold = std::mem::take(&mut child.untold);
                                news.extend(untold.into_iter().map(|untold| (at, untold)));
                            }
                            let expected: Vec<_> = news
                                .iter()
                                .map(|(at, news)| carried(&model[*at].id, news))
                                .collect();
                            assert_eq!(heard(&told), expected, "{log:#?}");
                            // It goes, or waits to and may come back.
                            unsent = rng.chance(60).then_some((told, news));
                        }
                        (9, _) => {
                            let Some((told, news)) = unsent.take() else {
                                continue;
                            };
                            log.push(format!("taken back: {}", told.len()));
                            // As the parent's message kept it.
                            let message = super::super::letters::results(&told);
                            let read = super::super::letters::read_results(&message);
                            family.put_back(&read.unwrap_or_default());
                            for (at, news) in news.into_iter().rev() {
                                let waits = news.0 == Came::Waits;
                                if !waits || model[at].waits.as_ref() == Some(&news.1) {
                                    model[at].untold.insert(0, news);
                                }
                            }
                        }
                        (10, Some(at)) if model[at].working => {
                            let by_parent = rng.chance(50);
                            log.push(format!("not sent {at}, by the parent {by_parent}"));
                            let came = model[at].came;
                            family.taken_back(&model[at].id, came, "", by_parent);
                            model[at].working = false;
                            model[at].waits_no_more();
                            if by_parent {
                                let news = (Came::Stopped, String::new(), String::new());
                                model[at].untold.push(news);
                            }
                        }
                        (8, _) => {
                            log.push("restart".into());
                            let kept = family.to_json().to_string();
                            family =
                                Family::from_json(&serde_json::from_str(&kept).unwrap()).unwrap();
                            family.after_a_restart();
                            for child in model.iter_mut().filter(|child| child.working) {
                                child.working = false;
                                child.waits_no_more();
                                let news = (Came::CutShort, String::new(), String::new());
                                child.untold.push(news);
                            }
                        }
                        _ => {}
                    }
                    for child in &mut model {
                        let over = child.untold.len().saturating_sub(NEWS_AT_MOST);
                        child.untold.drain(..over);
                    }
                    let working = model.iter().filter(|child| child.working).count();
                    assert_eq!(family.working(), working, "{log:#?}");
                    assert_eq!(
                        family.has_news(),
                        model.iter().any(|child| !child.untold.is_empty()),
                        "{log:#?}"
                    );
                }
            },
        );
    }

    #[test]
    fn a_broken_record_says_where() {
        let mut value = family(4).to_json();
        assert_eq!(Family::from_json(&value).unwrap(), family(4));
        value["children"] = json!([{ "id": "chat-1", "title": "T", "agent": "codex",
            "agentName": "Codex", "place": "", "state": "asleep", "about": "", "reply": "",
            "news": [] }]);
        let no = |family: &str, part| {
            Err(Unreadable {
                family: family.to_owned(),
                part,
            })
        };
        let id = value["id"].as_str().unwrap().to_owned();
        assert_eq!(Family::from_json(&value), no(&id, "state"));
        assert_eq!(Family::from_json(&json!({})), no("", "children"));
    }

    /// News is told once: the same wait is not told again, another is. News taken for a
    /// message that did not go is news again, over a new start of Glint too: whole when
    /// nothing came since, or cut, and no longer what `read_chat` reads, when something did.
    /// News of a chat the record does not have is none.
    #[test]
    fn news_is_told_once_and_comes_back_when_its_message_did_not_go() {
        let mut family = family(4);
        let id = family.start("Look", "claude", "Claude").unwrap();
        family.waits(&id, "Run git push");
        assert_eq!(family.take_news().len(), 1);
        family.waits(&id, "Run git push");
        assert!(!family.has_news());
        family.waits(&id, "Run git push --tags");
        assert_eq!(family.take_news()[0].about, "Run git push --tags");

        let long = "x".repeat(super::super::letters::REPLY_AT_MOST + 5);
        family.works(&id);
        family.ended(&id, Came::Finished, "", &long, false);
        let told = family.take_news();
        assert_eq!(told[0].whole, Some(long.len()));
        family.put_back(&told);
        assert_eq!(family.child(&id).unwrap().news[0].reply, long);
        let told = family.take_news();
        family.works(&id);
        family.ended(&id, Came::Failed, "No network", "", false);
        family.put_back(&told);
        let again = family.take_news();
        let came: Vec<Came> = again.iter().map(|news| news.came).collect();
        assert_eq!(came, [Came::Finished, Came::Failed]);
        assert_eq!((again[0].whole, again[0].newest), (Some(long.len()), false));
        family.put_back(&again);
        let mut kept = Family::from_json(&family.to_json()).unwrap();
        assert_eq!(kept.take_news(), again);

        family.take_news();
        family.put_back(&[Told {
            chat: "chat-9".into(),
            ..told[0].clone()
        }]);
        assert!(!family.has_news());
    }
}
