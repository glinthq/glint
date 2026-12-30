//! Which agent chats belong to which task, on this machine.
//!
//! An agent's session exists only where it ran, so the links are not in `task.md`: they are
//! in `<data dir>/work/<key>.json`, where the key comes from the repository's common git
//! directory. The main checkout and its worktrees share that directory, and so one file.
//!
//! The same file keeps the order of the board's cards: the queue runs on this machine, so the order
//! is the machine's too, and a drag writes no `task.md`.

use std::path::{Path, PathBuf};

use glint_platform::num::saturate;
use serde::{Deserialize, Serialize};

/// One chat linked to one task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The agent's id in Glint (`claude`).
    pub agent: String,
    /// The agent's session id.
    pub session: String,
    /// The task's number.
    pub task: u32,
    /// The role the chat was started for by the runner: `planner`, `builder` or `reviewer`; none
    /// for a chat the person linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// A task's review rounds that sent it back to its builder, kept so a restart neither forgets the
/// limit nor who fixed what.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRounds {
    /// The task's number.
    pub task: u32,
    /// How many rounds sent it back.
    pub sent_back: u32,
    /// The `open:` lines of `## Review` when it was sent back.
    #[serde(default)]
    pub sent_open: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    links: Vec<Link>,
    /// The review rounds of tasks the reviewer sent back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rounds: Vec<ReviewRounds>,
    /// The board's order: task numbers, first card first. A file written before the board has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    places: Vec<u32>,
}

/// Held while the file is read again, changed and written: Glint writes it from its windows
/// and from the background, and a write between another's read and write would be lost.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn writing() -> std::sync::MutexGuard<'static, ()> {
    // It guards no data of its own, so a panic elsewhere leaves nothing to distrust.
    WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The links of one repository.
///
/// Each change reads the file again first and is made on what it holds: two windows of one
/// repository each have their own `Links`, and a window that wrote what it read when it
/// opened would take away the other's links (a task's plan chat went missing that way).
#[derive(Debug)]
pub struct Links {
    root: Option<PathBuf>,
    documents: std::collections::BTreeMap<u32, serde_json::Value>,
    path: PathBuf,
    links: Vec<Link>,
    places: Vec<u32>,
    rounds: Vec<ReviewRounds>,
    problem: Option<String>,
}

impl Links {
    /// The links of the repository that holds `checkout` (its main checkout or any worktree),
    /// kept under `data_dir` (`glint_settings::paths::data_dir`). A folder outside git is
    /// keyed by its own path. A file that cannot be read gives no links and a
    /// [`problem`](Links::problem).
    pub fn open(data_dir: &Path, checkout: &Path) -> Links {
        let mut links = Self::legacy(data_dir, checkout);
        let tasks = checkout.join(".glint/tasks");
        links.use_folder(if tasks.is_dir() {
            tasks
        } else {
            checkout.join("tasks")
        });
        links
    }
    /// Open only the legacy links while a background read prepares the task documents.
    pub fn legacy(data_dir: &Path, checkout: &Path) -> Links {
        let common = glint_project::git::Repository::discover(checkout)
            .ok()
            .flatten()
            .map(|repo| repo.common_dir().to_path_buf())
            .unwrap_or_else(|| checkout.to_path_buf());
        let common = std::fs::canonicalize(&common).unwrap_or(common);
        let path = data_dir
            .join("work")
            .join(format!("{}.json", key(&common.to_string_lossy())));
        Links::at(path)
    }

    /// The links kept in the file `path`.
    pub fn at(path: PathBuf) -> Links {
        let (stored, problem) = read(&path);
        Links {
            root: None,
            documents: Default::default(),
            path,
            links: stored.links,
            places: stored.places,
            rounds: stored.rounds,
            problem,
        }
    }

    /// Reads the file again, for what another window (or another Glint) wrote to it since.
    /// A file that cannot be read keeps what was known, with a [`problem`](Links::problem).
    pub fn reload(&mut self) {
        let (stored, problem) = read(&self.path);
        if problem.is_none() {
            self.links = stored.links;
            self.places = stored.places;
            self.rounds = stored.rounds;
        }
        self.problem = problem;
        if let Some(root) = self.root.clone() {
            let docs = crate::json::directories(&root)
                .into_iter()
                .filter_map(|(n, d)| Some((n, crate::json::read(&d).ok()?)));
            self.use_documents(root, docs);
        }
    }

    /// Use the documents already parsed by the index in this read.
    pub fn use_documents(
        &mut self,
        root: PathBuf,
        docs: impl IntoIterator<Item = (u32, serde_json::Value)>,
    ) {
        self.root = Some(root);
        self.documents.clear();
        for (n, v) in docs {
            self.links.retain(|l| l.task != n);
            self.rounds.retain(|r| r.task != n);
            for c in v["chats"].as_array().into_iter().flatten() {
                if let (Some(agent), Some(session)) = (c["agent"].as_str(), c["session"].as_str()) {
                    self.links.push(Link {
                        agent: agent.into(),
                        session: session.into(),
                        task: n,
                        role: c["role"].as_str().map(String::from),
                    });
                }
            }
            if let Some(count) = v["rounds_sent_back"].as_u64() {
                self.rounds.push(ReviewRounds {
                    task: n,
                    sent_back: saturate(count),
                    sent_open: serde_json::from_value(v["sent_open"].clone()).unwrap_or_default(),
                });
            }
            self.documents.insert(n, v);
        }
        if !self.documents.is_empty() {
            // Tasks still in task.md keep their order from this file, ahead of the ones
            // in task.json: a project part way through conversion loses no card's place,
            // and converting takes each old card's place from here.
            let documents = &self.documents;
            let mut places: Vec<u32> = self
                .places
                .iter()
                .copied()
                .filter(|n| !documents.contains_key(n))
                .collect();
            let mut order = documents
                .iter()
                .map(|(&n, v)| {
                    (
                        n,
                        v["position"]
                            .as_f64()
                            .unwrap_or(1_000_000_000.0 + f64::from(n)),
                    )
                })
                .collect::<Vec<_>>();
            order.sort_by(|a, b| a.1.total_cmp(&b.1));
            places.extend(order.into_iter().map(|(n, _)| n));
            self.places = places;
        }
    }

    /// Follow the current project's configured folder.
    pub fn use_folder(&mut self, root: PathBuf) {
        self.root = Some(root);
        self.reload();
    }
    /// Task documents as of the latest read, for the chat list.
    pub fn documents(&self) -> &std::collections::BTreeMap<u32, serde_json::Value> {
        &self.documents
    }
    fn dir(&self, n: u32) -> Option<PathBuf> {
        crate::json::directories(self.root.as_ref()?).remove(&n)
    }
    /// Persist a drag without rewriting neighbouring cards: `column` is the card's column now,
    /// `order` every card.
    pub fn place(&mut self, n: u32, column: &[u32], order: Vec<u32>) -> std::io::Result<()> {
        if let Some(root) = &self.root
            && self.dir(n).is_some()
        {
            crate::json::place(root, n, column).map_err(std::io::Error::other)?;
            self.places = order;
            return Ok(());
        }
        self.set_places(order)
    }
    /// The file the links are kept in.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Why the file could not be read, when it could not.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Links the chat to `task`, in place of any task it was linked to, and saves.
    pub fn link(&mut self, agent: &str, session: &str, task: u32) -> std::io::Result<()> {
        self.link_as(agent, session, task, None)
    }

    /// Links the chat to `task` as the chat of `role`, and saves.
    pub fn link_as(
        &mut self,
        agent: &str,
        session: &str,
        task: u32,
        role: Option<crate::Role>,
    ) -> std::io::Result<()> {
        if self
            .task_of(agent, session)
            .is_some_and(|previous| previous != task)
        {
            self.unlink(agent, session)?;
        }
        if let Some(dir) = self.dir(task) {
            if !crate::json::read(&dir).map_err(std::io::Error::other)?["chats"]
                .as_array()
                .is_some_and(|cs| {
                    cs.iter()
                        .any(|c| c["agent"] == agent && c["session"] == session)
                })
            {
                crate::json::start_chat(&dir,serde_json::json!({"agent":agent,"session":session,"role":role.map(|r|r.key())})).map_err(std::io::Error::other)?;
            }
            self.reload();
            return Ok(());
        }
        let _writing = writing();
        self.reload();
        self.links
            .retain(|l| !(l.agent == agent && l.session == session));
        self.links.push(Link {
            agent: agent.to_owned(),
            session: session.to_owned(),
            task,
            role: role.map(|r| r.key().to_owned()),
        });
        self.save()
    }

    /// The role the runner started the chat for, when it did.
    pub fn role_of(&self, agent: &str, session: &str) -> Option<crate::Role> {
        let key = self
            .links
            .iter()
            .find(|l| l.agent == agent && l.session == session)?
            .role
            .as_deref()?;
        crate::Role::ALL.into_iter().find(|r| r.key() == key)
    }

    /// The review rounds of `task` that sent it back, when there were any.
    pub fn rounds(&self, task: u32) -> Option<&ReviewRounds> {
        self.rounds.iter().find(|r| r.task == task)
    }

    /// Keeps `rounds` as the task's (`None` forgets them), and saves.
    pub fn set_rounds(&mut self, task: u32, rounds: Option<ReviewRounds>) -> std::io::Result<()> {
        if self.rounds(task) == rounds.as_ref() {
            return Ok(());
        }
        if let Some(dir) = self.dir(task) {
            crate::json::update(&dir, |v| {
                v["rounds_sent_back"] = serde_json::json!(rounds.as_ref().map(|r| r.sent_back));
                v["sent_open"] = serde_json::json!(rounds.as_ref().map(|r| &r.sent_open));
                Ok(())
            })
            .map_err(std::io::Error::other)?;
            self.reload();
            return Ok(());
        }
        let _writing = writing();
        self.reload();
        let had = self.rounds.iter().any(|r| r.task == task);
        if !had && rounds.is_none() {
            return Ok(());
        }
        self.rounds.retain(|r| r.task != task);
        self.rounds.extend(rounds);
        self.save()
    }

    /// Unlinks the chat from its task, and saves.
    pub fn unlink(&mut self, agent: &str, session: &str) -> std::io::Result<()> {
        self.reload();
        if let Some(dir) = self.task_of(agent, session).and_then(|n| self.dir(n)) {
            crate::json::update(&dir, |v| {
                if let Some(cs) = v["chats"].as_array_mut() {
                    let mut ids = std::collections::HashSet::new();
                    for c in cs
                        .iter()
                        .filter(|c| c["agent"] == agent && c["session"] == session)
                    {
                        if let Some(id) = c["id"].as_str() {
                            ids.insert(id.to_owned());
                        }
                    }
                    loop {
                        let before = ids.len();
                        for c in cs.iter() {
                            if let (Some(id), Some(parent)) =
                                (c["id"].as_str(), c["continues"].as_str())
                                && (ids.contains(id) || ids.contains(parent))
                            {
                                ids.insert(id.into());
                                ids.insert(parent.into());
                            }
                        }
                        if ids.len() == before {
                            break;
                        }
                    }
                    let mut removed = Vec::new();
                    cs.retain(|c| {
                        let remove = c["id"].as_str().is_some_and(|id| ids.contains(id))
                            || (c["agent"] == agent && c["session"] == session);
                        if remove && c["session"].is_string() {
                            removed.push(serde_json::json!([c["agent"], c["session"]]));
                        }
                        !remove
                    });
                    if !v["unlinked"].is_array() {
                        v["unlinked"] = serde_json::json!([]);
                    }
                    if let Some(list) = v["unlinked"].as_array_mut() {
                        list.extend(removed);
                    }
                }
                Ok(())
            })
            .map_err(std::io::Error::other)?;
            self.reload();
            return Ok(());
        }
        let _writing = writing();
        self.reload();
        self.links
            .retain(|l| !(l.agent == agent && l.session == session));
        self.save()
    }

    /// Moves what the file keeps for task `from` to `to`: its chats, its review rounds and
    /// its place on the board; saves when anything moved. Rounds and a place `to` already has
    /// are kept.
    pub fn renumber(&mut self, from: u32, to: u32) -> std::io::Result<bool> {
        let _writing = writing();
        self.reload();
        let mut moved = false;
        for link in self.links.iter_mut().filter(|l| l.task == from) {
            link.task = to;
            moved = true;
        }
        if !self.rounds.iter().any(|r| r.task == to)
            && let Some(rounds) = self.rounds.iter_mut().find(|r| r.task == from)
        {
            rounds.task = to;
            moved = true;
        }
        if !self.places.contains(&to)
            && let Some(place) = self.places.iter_mut().find(|n| **n == from)
        {
            *place = to;
            moved = true;
        }
        if moved {
            self.save()?;
        }
        Ok(moved)
    }

    /// Follows the tasks that got a new number since their chats were linked (`renumbered`),
    /// and saves. Returns the numbers that moved, as (from, to).
    pub fn follow_renumbered(
        &mut self,
        tasks: &[TaskName<'_>],
    ) -> std::io::Result<Vec<(u32, u32)>> {
        let mut out = Vec::new();
        for (from, to) in renumbered(tasks) {
            if self.renumber(from, to)? {
                out.push((from, to));
            }
        }
        Ok(out)
    }

    /// Every link, oldest first.
    pub fn all(&self) -> &[Link] {
        &self.links
    }

    /// The chats of `task`, as (agent, session), oldest link first.
    pub fn chats(&self, task: u32) -> Vec<(&str, &str)> {
        self.links
            .iter()
            .filter(|l| l.task == task)
            .map(|l| (l.agent.as_str(), l.session.as_str()))
            .collect()
    }

    /// The task the chat belongs to.
    pub fn task_of(&self, agent: &str, session: &str) -> Option<u32> {
        self.links
            .iter()
            .find(|l| l.agent == agent && l.session == session)
            .map(|l| l.task)
    }

    /// The board's order of the tasks, first card first. A task not named here has no place: it
    /// follows the placed ones, by number.
    pub fn places(&self) -> &[u32] {
        &self.places
    }

    /// Keeps `places` as the board's order, each number once, and saves.
    pub fn set_places(&mut self, places: Vec<u32>) -> std::io::Result<()> {
        let _writing = writing();
        self.reload();
        let mut seen = std::collections::HashSet::new();
        self.places = places.into_iter().filter(|n| seen.insert(*n)).collect();
        self.save()
    }

    /// Writes the file: to a temporary file beside it, then renamed over it, so a reader
    /// never sees half a file.
    fn save(&mut self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&Stored {
            links: self
                .links
                .iter()
                .filter(|l| !self.documents.contains_key(&l.task))
                .cloned()
                .collect(),
            rounds: self
                .rounds
                .iter()
                .filter(|r| !self.documents.contains_key(&r.task))
                .cloned()
                .collect(),
            places: self
                .places
                .iter()
                .filter(|n| !self.documents.contains_key(n))
                .copied()
                .collect(),
        })
        .map_err(std::io::Error::other)?;
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &self.path)?;
        self.problem = None;
        Ok(())
    }
}

/// A task as [`renumbered`] needs it: its number, its folder's name and its `branch:` field.
pub type TaskName<'a> = (u32, &'a str, Option<&'a str>);

/// The tasks that were given a new number after their branch was named: a person or an agent
/// may rename a folder by hand. The links of their chats still name the old number, so the
/// chats showed as chats of no task. A task is followed when its branch's last part is
/// `NNN-<its slug>`, NNN is not its number now, and no task has NNN now. Returns (old, new).
pub fn renumbered(tasks: &[TaskName<'_>]) -> Vec<(u32, u32)> {
    let numbers: std::collections::HashSet<u32> = tasks.iter().map(|(n, _, _)| *n).collect();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (number, folder, branch) in tasks {
        let Some(branch) = branch else { continue };
        let last = branch.rsplit('/').next().unwrap_or(branch);
        let Some(old) = crate::number_of(last) else {
            continue;
        };
        if old == *number
            || numbers.contains(&old)
            || crate::slug_of(last) != crate::slug_of(folder)
            // Two tasks that claim one old number are both left alone: neither is surely it.
            || tasks.iter().any(|(n, f, b)| {
                n != number
                    && b.and_then(|b| crate::number_of(b.rsplit('/').next().unwrap_or(b)))
                        == Some(old)
                    && crate::slug_of(f) == crate::slug_of(folder)
            })
        {
            continue;
        }
        out.push((old, *number));
    }
    out
}

/// What the file at `path` holds; a missing file holds nothing.
fn read(path: &Path) -> (Stored, Option<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Stored>(&text) {
            Ok(stored) => (stored, None),
            Err(err) => (
                Stored::default(),
                Some(format!("{} could not be read: {err}", path.display())),
            ),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Stored::default(), None),
        Err(err) => (
            Stored::default(),
            Some(format!("{} could not be read: {err}", path.display())),
        ),
    }
}

/// A stable name for `text`: 64-bit FNV-1a in hex. Stable across Rust versions, unlike the
/// standard library's hasher.
pub(crate) fn key(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_platform::process::{Spawn as _, command};

    fn temp(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-tasks-links-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = command("git")
            .current_dir(dir)
            .args(args)
            .output_alone()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    /// The chats' links and the board's order come back when the file is read again. The file is
    /// replaced, not written over: a reader never sees half of it.
    #[test]
    fn links_and_places_survive_a_reload() {
        let dir = temp("reload");
        let data = dir.join("data");
        let project = dir.join("p");
        std::fs::create_dir_all(&project).expect("project");
        let mut links = Links::open(&data, &project);
        assert!(links.problem().is_none());
        links.link("claude", "s1", 65).expect("link");
        links.link("codex", "s2", 65).expect("link");
        links.link("claude", "s3", 66).expect("link");
        links.unlink("claude", "s3").expect("unlink");
        links.set_places(vec![3, 1, 3, 2]).expect("places");
        // A second name of the file as it is now.
        let path = links.path().to_path_buf();
        assert!(path.starts_with(data.join("work")), "{path:?}");
        let old = dir.join("old.json");
        std::fs::hard_link(&path, &old).expect("hard link");
        links.link("codex", "s2", 67).expect("relink");

        let links = Links::open(&data, &project);
        assert!(links.problem().is_none());
        assert_eq!(links.chats(65), [("claude", "s1")]);
        assert_eq!(links.chats(67), [("codex", "s2")]);
        assert_eq!(links.task_of("claude", "s1"), Some(65));
        assert_eq!(links.task_of("claude", "s3"), None);
        assert_eq!(links.places(), &[3, 1, 2], "each number once");
        assert_eq!(Links::at(old).chats(67), [], "the old file is as it was");
        let beside = std::fs::read_dir(data.join("work")).expect("the folder");
        assert_eq!(beside.count(), 1, "nothing is left beside the file");

        // A file from before the board has no places.
        std::fs::write(&path, r#"{ "links": [] }"#).expect("an old file");
        let links = Links::at(path);
        assert!(links.places().is_empty());
        assert!(links.problem().is_none());
    }

    #[test]
    fn worktrees_share_the_file() {
        let dir = temp("worktrees");
        let project = dir.join("p");
        std::fs::create_dir_all(&project).expect("project");
        git(&project, &["init", "-q", "-b", "main"]);
        git(
            &project,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "x",
            ],
        );
        git(&project, &["worktree", "add", "-q", "-b", "w", "../wt"]);
        let data = dir.join("data");
        let mut main = Links::open(&data, &project);
        main.link("claude", "s1", 1).expect("link");
        let worktree = Links::open(&data, &dir.join("wt"));
        assert_eq!(worktree.path(), main.path());
        assert_eq!(worktree.task_of("claude", "s1"), Some(1));
        // Another project has its own file.
        let other = dir.join("other");
        std::fs::create_dir_all(&other).expect("other");
        assert_ne!(Links::open(&data, &other).path(), main.path());
    }

    #[test]
    fn an_unreadable_file_is_a_problem_and_loses_nothing() {
        let dir = temp("unreadable");
        let path = dir.join("links.json");
        let mut links = Links::at(path.clone());
        links.link("claude", "s1", 1).expect("link");
        std::fs::write(&path, "{ not json").expect("break");
        // A folder where the file should be cannot be read either.
        let folder = dir.join("folder.json");
        std::fs::create_dir_all(&folder).expect("folder");
        for path in [path, folder] {
            let read = Links::at(path.clone());
            let name = path.file_name().expect("a name").to_string_lossy();
            assert!(
                read.problem().is_some_and(|p| p.contains(&*name)),
                "{name}: {:?}",
                read.problem()
            );
            assert!(read.chats(1).is_empty(), "{name}");
        }
        // A window that had read the file before keeps what it knows.
        links.reload();
        assert_eq!(links.chats(1), [("claude", "s1")]);
        assert!(links.problem().is_some());
    }

    /// Two windows of one repository each hold their own `Links`, opened before either wrote. The
    /// planner's chat linked in one window stays when the other links the builder's chat, sets the
    /// board's order or a task's rounds.
    #[test]
    fn two_windows_keep_each_others_links() {
        let dir = temp("two-windows");
        let path = dir.join("links.json");
        let mut first = Links::at(path.clone());
        let mut second = Links::at(path.clone());
        let mut reader = Links::at(path.clone());
        first
            .link_as("claude", "plan", 1, Some(crate::Role::Plan))
            .expect("link");
        second
            .link_as("codex", "build", 1, Some(crate::Role::Build))
            .expect("link");
        second.set_places(vec![1]).expect("places");
        first
            .set_rounds(
                1,
                Some(ReviewRounds {
                    task: 1,
                    sent_back: 1,
                    sent_open: Vec::new(),
                }),
            )
            .expect("rounds");

        let read = Links::at(path);
        assert_eq!(read.chats(1), [("claude", "plan"), ("codex", "build")]);
        assert_eq!(read.role_of("claude", "plan"), Some(crate::Role::Plan));
        assert_eq!(read.role_of("codex", "build"), Some(crate::Role::Build));
        assert_eq!(read.places(), &[1]);
        assert_eq!(read.rounds(1).map(|r| r.sent_back), Some(1));

        // A window that only reads sees the other's links after reading again.
        assert!(reader.chats(1).is_empty());
        reader.reload();
        assert_eq!(reader.chats(1), [("claude", "plan"), ("codex", "build")]);
        // Unlinking in one window leaves the other's link.
        second.unlink("codex", "build").expect("unlink");
        first.link("claude", "other", 2).expect("link");
        let read = Links::at(dir.join("links.json"));
        assert_eq!(read.chats(1), [("claude", "plan")]);
        assert_eq!(read.chats(2), [("claude", "other")]);
    }

    #[test]
    fn a_renumbered_task_keeps_its_chats() {
        let dir = temp("renumbered");
        let mut links = Links::at(dir.join("links.json"));
        links
            .link_as("claude", "plan", 1, Some(crate::Role::Plan))
            .expect("link");
        links
            .link_as("codex", "review", 1, Some(crate::Role::Review))
            .expect("link");
        links.link("claude", "other", 2).expect("link");
        links.set_places(vec![2, 1]).expect("places");
        links
            .set_rounds(
                1,
                Some(ReviewRounds {
                    task: 1,
                    sent_back: 1,
                    sent_open: Vec::new(),
                }),
            )
            .expect("rounds");
        // Task 001 became 087 by hand: its folder moved, its branch kept the old name.
        let tasks = [
            (87, "087-testovaya-taska", Some("glint/001-testovaya-taska")),
            (2, "002-other", Some("glint/002-other")),
        ];
        let moved = links.follow_renumbered(&tasks).expect("follow");
        assert_eq!(moved, vec![(1, 87)]);
        let again = Links::at(dir.join("links.json"));
        assert_eq!(
            again.chats(87),
            vec![("claude", "plan"), ("codex", "review")]
        );
        assert_eq!(again.role_of("codex", "review"), Some(crate::Role::Review));
        assert!(again.chats(1).is_empty());
        assert_eq!(again.chats(2), vec![("claude", "other")]);
        assert_eq!(again.places(), &[2, 87]);
        assert_eq!(again.rounds(87).map(|r| r.sent_back), Some(1));
        // Nothing left to follow.
        let mut links = again;
        assert!(links.follow_renumbered(&tasks).expect("follow").is_empty());

        // Only a sure renumbering is followed: the branch's slug is the folder's, nobody has
        // the old number now, and one task claims it.
        for (tasks, moved) in [
            (&[(80, "080-a", Some("glint/001-a"))][..], &[(1, 80)][..]),
            (&[(1, "001-a", Some("glint/001-a"))], &[]),
            (&[(5, "005-a", None)], &[]),
            (
                &[(5, "005-a", Some("glint/001-a")), (1, "001-b", None)],
                &[],
            ),
            (&[(5, "005-a", Some("glint/001-b"))], &[]),
            (&[(5, "005-a", Some("feature/login"))], &[]),
            (
                &[
                    (5, "005-a", Some("glint/001-a")),
                    (6, "006-a", Some("glint/001-a")),
                ],
                &[],
            ),
        ] {
            assert_eq!(renumbered(tasks), moved, "{tasks:?}");
        }
    }
}
