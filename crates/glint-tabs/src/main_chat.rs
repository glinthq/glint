//! A main chat for every project, the app's part: which chat is a project's main one, across
//! windows and restarts, and what its own tools do. The chat's part is
//! `glint_agent_ui::agent::main_chat`; its row is in `crate::chats`, its tab and commands in
//! `glint_app::workspace::main_chat`.
//!
//! - **One a project.** A project is known by its main checkout ([`project_of`]): a window of
//!   a worktree has the repository's main chat. The chat is kept here, so closing its tab ends
//!   nothing.
//! - **Its record** is `<data dir>/main-chats/<project>.json`, read as Glint starts and written
//!   off the UI thread whenever its session or the way it runs changed, from its first message
//!   on. One that does not read is set aside, which a window of its project says.
//! - **Nothing starts by itself.** Until its row or its tab opens it, a main chat is a record:
//!   no view is made, and no agent runs until the person writes.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_agent::Agent;
use glint_agent::children::family::TaskStands;
use glint_agent::children::letters::Came;
use glint_agent::children::main_tools::MainCall;
use glint_agent::children::server::{self, Request};
use glint_agent::main_chat::{self as record, Record};
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::{MainMark, Row};
use glint_agent_ui::agent::main_chat::{self, MainChat, TaskWaits};
use glint_project::git::Repository;
use glint_tasks::{Stage, format_number, place};
use glint_tools::agents;
use glint_work_ui::turn::{Turn, You};
use glint_work_ui::{NewTask, Snapshot, disk};
use gpui_kit::{App, AppContext as _, Entity, Subscription, Task};
use serde_json::{Value, json};

use glint_base::windows::{OpenWindow, ProjectWindow, open_windows};

/// The records' folder, in Glint's data folder.
const FOLDER: &str = "main-chats";

/// How many of the tasks done last `list_tasks` names after those that are not.
const DONE_LISTED: usize = 10;

/// Every project's main chat.
#[derive(Default)]
struct MainChats {
    /// The records' folder; in memory only without one (tests).
    folder: Option<PathBuf>,
    /// By the main checkout, as the system resolves it.
    projects: HashMap<PathBuf, Kept>,
    /// The main checkout of each folder asked about.
    checkouts: HashMap<PathBuf, PathBuf>,
    /// The records set aside, not said yet: where each is now, by its file's name before.
    unread: HashMap<String, PathBuf>,
}

impl gpui_kit::Global for MainChats {}

impl MainChats {
    /// What `project` is kept by. The spelling its record has is known without asking the disk:
    /// a chat that streams its reply asks on every change.
    fn key_of(&self, project: &Path) -> PathBuf {
        let known = |(_, kept): &(&PathBuf, &Kept)| kept.record.project == project;
        match self.projects.iter().find(known) {
            Some((key, _)) => key.clone(),
            None => key(project),
        }
    }

    fn kept_mut(&mut self, project: &Path) -> Option<&mut Kept> {
        let key = self.key_of(project);
        self.projects.get_mut(&key)
    }
}

/// A project's main chat.
struct Kept {
    record: Record,
    /// The person wrote to it: it has, or is about to have, a file.
    begun: bool,
    /// Opened in this run.
    chat: Option<Open>,
    /// The last write of its file: each waits for the one before.
    writing: Option<Task<()>>,
}

/// The chat itself, kept at work with no tab.
struct Open {
    chat: Entity<AgentView>,
    /// What of it the record holds.
    written: Option<Value>,
    _changes: Subscription,
}

fn chats(cx: &mut App) -> &mut MainChats {
    cx.default_global::<MainChats>()
}

fn kept<'a>(project: &Path, cx: &'a App) -> Option<&'a Kept> {
    let chats = cx.try_global::<MainChats>()?;
    chats.projects.get(&chats.key_of(project))
}

/// How a project is known: two spellings of a folder are one project.
// One resolved path, of a project not kept under this spelling.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn key(project: &Path) -> PathBuf {
    std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf())
}

/// Reads the records, and does what main chats' tools ask from now on. Tests, whose settings
/// are in memory, keep the records there too.
pub fn init(cx: &mut App) {
    main_chat::run_calls_with(Rc::new(run), cx);
    let in_memory = cx
        .global::<glint_base::config::AppConfig>()
        .paths()
        .is_none();
    let folder = glint_base::persistence::data_dir()
        .filter(|_| !in_memory)
        .map(|dir| dir.join(FOLDER));
    keep_main_chats_in(folder, cx);
}

/// Keeps the records in `folder` from now on, reading those there; the chats open now are let
/// go of (tests: a restart).
// A small file a project, read once as Glint starts, as the record of started chats is.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub fn keep_main_chats_in(folder: Option<PathBuf>, cx: &mut App) {
    let files = match folder.as_deref().map(std::fs::read_dir) {
        Some(Ok(files)) => files.flatten().map(|file| file.path()).collect(),
        // No project has a main chat yet.
        Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Some(Err(error)) => {
            log::warn!("main chat: the records are not read: {error}");
            Vec::new()
        }
        None => Vec::new(),
    };
    let mut kept = MainChats {
        folder,
        ..MainChats::default()
    };
    for file in files {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if !name.ends_with(".json") || name.contains(".unreadable") {
            continue;
        }
        match Record::read(&file) {
            Ok(Some(record)) => {
                kept.projects.insert(
                    key(&record.project),
                    Kept {
                        record,
                        begun: true,
                        chat: None,
                        writing: None,
                    },
                );
            }
            Ok(None) => {}
            Err(error) => {
                log::warn!("main chat: {error}");
                match Record::set_aside(&file) {
                    Ok(aside) => {
                        kept.unread.insert(name.into_owned(), aside);
                    }
                    Err(error) => log::warn!("main chat: not set aside: {error}"),
                }
            }
        }
    }
    let before = std::mem::replace(chats(cx), kept);
    // The chats end after the record is let go of: their end changes other records.
    drop(before);
}

/// Whether projects have main chats (`glint.agents.mainChat`).
pub fn is_on(cx: &App) -> bool {
    glint_base::config::settings(cx).glint.agents_main_chat
}

/// The project whose main chat a window of `folder` has: the same place in the repository's
/// main checkout when `folder` is in a linked worktree, else `folder` itself.
// A few small files of `.git`, read once a folder.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub fn project_of(folder: &Path, cx: &mut App) -> PathBuf {
    if let Some(known) = chats(cx).checkouts.get(folder) {
        let known = known.clone();
        // The record may be newer, and have another spelling.
        return kept(&known, cx).map_or(known, |kept| kept.record.project.clone());
    }
    let main = main_checkout(folder).unwrap_or_else(|| folder.to_path_buf());
    // One spelling a project: the one its record has.
    let main = kept(&main, cx).map_or(main, |kept| kept.record.project.clone());
    chats(cx)
        .checkouts
        .insert(folder.to_path_buf(), main.clone());
    main
}

fn main_checkout(folder: &Path) -> Option<PathBuf> {
    let repo = Repository::discover(folder)
        .inspect_err(|error| log::warn!("main chat: {}: {error}", folder.display()))
        .ok()??;
    let common = repo.common_dir();
    if repo.git_dir() == common || common.file_name()? != ".git" {
        return None;
    }
    let inside = folder.strip_prefix(repo.work_dir()).ok()?;
    let main = common.parent()?;
    if inside.as_os_str().is_empty() {
        return Some(main.to_path_buf());
    }
    Some(main.join(inside)).filter(|folder| folder.is_dir())
}

/// Windows opened or closed, or the setting changed: only the main chats of the projects with a
/// window are woken, the Chats tools show the row of theirs, and a record that did not read is
/// said where its project is. Later, once what runs now is done: a window may be what runs.
pub fn windows_changed(cx: &mut App) {
    cx.defer(|cx| {
        let on = is_on(cx);
        let mut open = BTreeSet::new();
        for OpenWindow {
            project: window, ..
        } in open_windows(cx)
        {
            window.sync_chats_lists(cx);
            let Some(project) = window.main_project(cx) else {
                continue;
            };
            let name = file_name(&project);
            if on && let Some(aside) = chats(cx).unread.remove(&name) {
                window.say_main_chat_unread(&aside, cx);
            }
            open.insert(project);
        }
        main_chat::set_open_projects(open, cx);
    });
}

fn file_name(project: &Path) -> String {
    format!("{}.json", glint_base::persistence::workspace_id(project))
}

/// The main chat of `project`, when it was opened in this run.
pub fn open_chat(project: &Path, cx: &App) -> Option<Entity<AgentView>> {
    Some(kept(project, cx)?.chat.as_ref()?.chat.clone())
}

/// The project whose main chat goes on in the session `session` of `agent` now.
pub fn project_of_session(agent: Agent, session: &str, cx: &App) -> Option<PathBuf> {
    cx.try_global::<MainChats>()?
        .projects
        .values()
        .find(|kept| {
            kept.record.chat["session"] == session && kept.record.chat["agent"] == agent.as_str()
        })
        .map(|kept| kept.record.project.clone())
}

/// The row of the main chat of `project`, which was not opened in this run.
pub fn row(project: &Path, cx: &App) -> Row {
    let kept = kept(project, cx);
    let agent = kept
        .and_then(|kept| kept.record.chat["agent"].as_str())
        .and_then(Agent::from_name)
        .unwrap_or_else(|| first_agent(cx).agent);
    let id = kept.map(|kept| kept.record.id.clone());
    let mark = MainMark {
        project: project.to_path_buf(),
        is_new: kept.is_none_or(|kept| !kept.record.chat["session"].is_string()),
        waiting: id.as_deref().map_or(0, |id| main_chat::waiting(id, cx)),
    };
    Row::main(mark, agent, id)
}

/// The agent a main chat starts with: the one picked last, when it can be a main chat's.
fn first_agent(cx: &App) -> agents::Pick {
    let settings = glint_base::config::settings(cx);
    agents::find_pick(settings.glint.default_agent().as_str(), cx)
        .filter(|pick| main_chat::can_be_main(pick.agent))
        .unwrap_or_else(|| agents::Pick::agent(Agent::Claude))
}

/// Makes the new chat `chat` the main one of `project`: it takes back the conversation the
/// record names, or is as new as the project's.
pub fn begin(project: &Path, chat: &Entity<AgentView>, cx: &mut App) {
    if kept(project, cx).is_none() {
        let id = main_chat::known(project, cx).unwrap_or_else(server::token);
        chats(cx).projects.insert(
            key(project),
            Kept {
                record: Record {
                    id,
                    project: project.to_path_buf(),
                    chat: json!({}),
                },
                begun: false,
                chat: None,
                writing: None,
            },
        );
        // A window may know the project by another spelling than the record's.
        windows_changed(cx);
    }
    let Some(Kept { record, begun, .. }) = kept(project, cx) else {
        return;
    };
    let (record, begun) = (record.clone(), *begun);
    let first = first_agent(cx);
    let looks = !main_chat::can_be_main(chat.read(cx).agent());
    chat.update(cx, |chat, cx| {
        chat.set_default_pick(first, cx);
        chat.be_main_chat(
            MainChat {
                id: record.id.clone(),
                project: record.project.clone(),
            },
            cx,
        );
        if begun {
            chat.restore_state(&record.chat, cx);
        }
    });
    if looks && !begun {
        start_with_the_one_installed(chat, cx);
    }
    keep(project, chat, cx);
}

/// Whether the person wrote to the main chat of `project`: it has a record.
pub fn has_begun(project: &Path, cx: &App) -> bool {
    kept(project, cx).is_some_and(|kept| kept.begun)
}

/// The agent picked last is neither of the two: a main chat not begun starts with Claude Code,
/// or with Codex when only that is on this machine.
fn start_with_the_one_installed(chat: &Entity<AgentView>, cx: &mut App) {
    let glint = &glint_base::config::settings(cx).glint;
    let claude = glint.agent_claude_path.clone().unwrap_or_default();
    let codex = glint.agent_codex_path.clone().unwrap_or_default();
    // The search may ask the login shell.
    let only_codex = cx.background_spawn(async move {
        let has = |agent, program: &str| glint_agent::process::find_agent(agent, program).is_some();
        !has(Agent::Claude, &claude) && has(Agent::Codex, &codex)
    });
    let chat = chat.downgrade();
    cx.spawn(async move |cx| {
        if only_codex.await {
            chat.update(cx, |chat, cx| {
                chat.set_default_pick(agents::Pick::agent(Agent::Codex), cx)
            })
            .ok();
        }
    })
    .detach();
}

/// `chat` is the main chat of `project` from now on: as it is opened, and as the one before
/// goes on in it (Continue in the other agent).
pub fn keep(project: &Path, chat: &Entity<AgentView>, cx: &mut App) {
    let changes = cx.observe(chat, |chat, cx| synced(&chat, cx));
    let open = Open {
        chat: chat.clone(),
        written: None,
        _changes: changes,
    };
    let before = chats(cx)
        .kept_mut(project)
        .and_then(|kept| kept.chat.replace(open));
    // Later: the one before may be what runs now.
    cx.defer(move |_| drop(before));
    synced(chat, cx);
    cx.refresh_windows();
}

/// The chat changed: its record follows, once the person has written to it.
fn synced(chat: &Entity<AgentView>, cx: &mut App) {
    let view = chat.read(cx);
    let Some(main) = view.main_chat().cloned() else {
        return;
    };
    let runs = view.is_working();
    let is_blank = view.is_blank();
    // The record goes on naming the conversation that did not come back, for the next start.
    if view.is_unread() {
        return;
    }
    let preferences = view.preferences();
    // A reply streams in: what the record holds is compared before it is worked out.
    let now = json!({
        "session": view.known_session(),
        "agent": preferences.agent.as_str(),
        "profile": view.profile().map(|profile| profile.id.as_str()),
        "model": preferences.model,
        "effort": preferences.effort,
        "mode": preferences.mode.as_str(),
        "fast": preferences.fast,
        "ultracode": preferences.ultracode,
        "runs": runs,
    });
    let state_of = chat.clone();
    let folder = chats(cx).folder.clone();
    let Some(kept) = chats(cx).kept_mut(&main.project) else {
        return;
    };
    let Some(open) = kept.chat.as_mut().filter(|open| open.chat == *chat) else {
        return;
    };
    if (is_blank && !kept.begun) || open.written.as_ref() == Some(&now) {
        return;
    }
    let started = runs && open.written.as_ref().is_none_or(|was| was["runs"] == false);
    open.written = Some(now);
    kept.begun = true;
    let state = state_of.read(cx).saved_state();
    if let Some(kept) = chats(cx).kept_mut(&main.project) {
        kept.record.chat = state;
        let (record, before) = (kept.record.clone(), kept.writing.take());
        if let Some(folder) = folder {
            let file = folder.join(file_name(&main.project));
            let writing = cx.background_spawn(async move {
                if let Some(before) = before {
                    before.await;
                }
                if let Err(error) = record.write(&file) {
                    log::warn!("main chat: the record is not kept: {error}");
                }
            });
            if let Some(kept) = chats(cx).kept_mut(&main.project) {
                kept.writing = Some(writing);
            }
        }
    }
    // What becomes of its tasks is known where Work is read.
    if started && !main_chat::tasks(&main.id, cx).is_empty() {
        cx.defer(move |cx| {
            if let Some(window) = window_of(&main.project, cx) {
                window.follow_own_work(cx);
            }
        });
    }
}

/// A window of `project` itself, not of one of its worktrees.
fn window_of(project: &Path, cx: &App) -> Option<Rc<dyn ProjectWindow>> {
    let project = key(project);
    open_windows(cx)
        .into_iter()
        .map(|window| window.project)
        .find(|window| {
            let root = window.root(cx);
            root.is_some_and(|root| root == project || key(&root) == project)
        })
}

// ----- its tools -----

/// Why a main chat's own tool did nothing, in words its agent can act on.
#[derive(Debug)]
pub enum Refused {
    /// Its folder is not trusted.
    NotTrusted,
    /// The memory was not changed.
    Memory(record::MemoryError),
    /// Work could not read the tasks: what it says of that.
    TasksUnread(String),
    /// No task has this number.
    NoTask(u32),
    /// The task did not move.
    Task(glint_tasks::Error),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NotTrusted => f.write_str(
                "The person does not trust this folder, so its memory is not read or written.",
            ),
            Refused::Memory(error) => error.fmt(f),
            Refused::TasksUnread(why) => write!(f, "The tasks could not be read: {why}"),
            Refused::NoTask(number) => {
                write!(f, "There is no task {} here.", format_number(*number))
            }
            Refused::Task(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Refused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Refused::Memory(error) => Some(error),
            Refused::Task(error) => Some(error),
            Refused::NotTrusted | Refused::TasksUnread(_) | Refused::NoTask(_) => None,
        }
    }
}

/// Does what a main chat's own tool asks, and answers.
fn run(chat: &Entity<AgentView>, call: MainCall, request: Request, cx: &mut App) {
    let Some(main) = chat.read(cx).main_chat().cloned() else {
        request.refuse("This is not the project's main chat any more.");
        return;
    };
    match call {
        MainCall::Remember { fact, replaces } => change_memory(main.project, request, cx, {
            move |project| {
                record::remember(project, &fact, replaces.as_deref())
                    .map(|line| format!("The memory has the line now:\n{line}"))
            }
        }),
        MainCall::Forget { fact } => change_memory(main.project, request, cx, move |project| {
            record::forget(project, &fact).map(|line| format!("Taken out of the memory:\n{line}"))
        }),
        MainCall::ListTasks => list_tasks(main.project, request, cx),
        MainCall::CreateTask { title, text } => create_task(main, title, text, request, cx),
        MainCall::SetTaskStage { task, stage } => {
            let actor = format!("{} main chat", chat.read(cx).agent().as_str());
            set_stage(main, task, stage, actor, request, cx)
        }
    }
}

/// Changes the memory of `project` off the UI thread, in a folder the person trusts, and keeps
/// its file out of git.
fn change_memory(
    project: PathBuf,
    request: Request,
    cx: &mut App,
    change: impl FnOnce(&Path) -> Result<String, record::MemoryError> + Send + 'static,
) {
    let changed = cx.background_spawn(async move {
        if !glint_agent::program_path::trusted(&project) {
            return Err(Refused::NotTrusted);
        }
        let file = record::memory_file(&project);
        // Before the file is there, so git never sees it.
        let excluded = glint_project::git::worktree::exclude_file(&file);
        let changed = change(&project).map_err(Refused::Memory)?;
        Ok(match excluded {
            Ok(()) => changed,
            Err(error) => {
                log::warn!(
                    "main chat: {} is not kept out of git: {error}",
                    file.display()
                );
                format!(
                    "{changed}\nGit was not told to leave the memory's file out ({error}): tell \
                     the person that .glint/memory.md may show among the changes."
                )
            }
        })
    });
    answer_with(changed, request, cx);
}

/// Answers `request` with what `work` comes to.
fn answer_with(work: Task<Result<String, Refused>>, request: Request, cx: &mut App) {
    cx.spawn(async move |_| match work.await {
        Ok(text) => request.answer(&text),
        Err(why) => request.refuse(&why.to_string()),
    })
    .detach();
}

/// The task folder and the numbering of `project`, as its window has them. Before they are used,
/// [`place::resolve`] says off the main thread whether the tasks are still in `tasks/`.
fn tasks_config(project: &Path, cx: &App) -> glint_tasks::Config {
    if let Some(config) = window_of(project, cx).and_then(|window| window.own_work_config(cx)) {
        return config;
    }
    let glint = &glint_base::config::settings_for_project(project, cx).glint;
    glint_tasks::Config::new(&glint.work_folder, &glint.work_also_numbered)
        .with_lessons(&glint.work_lessons)
}

fn list_tasks(project: PathBuf, request: Request, cx: &mut App) {
    if let Some(window) = window_of(&project, cx) {
        // Its Work knows the chats and the queue: whose turn each task is.
        window.list_tasks_for(request, cx);
        return;
    }
    let config = tasks_config(&project, cx);
    let listed = cx.background_spawn(async move {
        let (config, _) = place::resolve(&project, config);
        let snapshot = disk::read_snapshot(&project, config);
        let turns: Vec<Turn> = snapshot
            .tasks
            .iter()
            .map(|entry| Turn::of(entry, &[], &snapshot))
            .collect();
        tasks_text(&snapshot, &turns)
    });
    answer_with(listed, request, cx);
}

/// The answer of `list_tasks`: the tasks not done, then the last ones done.
pub fn tasks_text(snapshot: &Snapshot, turns: &[Turn]) -> Result<String, Refused> {
    if let Some(why) = &snapshot.problem {
        return Err(Refused::TasksUnread(why.clone()));
    }
    let line = |(entry, turn): (&glint_work_ui::TaskEntry, &Turn)| {
        format!(
            "{} \"{}\", {}: {}",
            glint_agent::children::letters::task_id(entry.number()),
            entry.task.title,
            entry.stage().as_str(),
            // English, as every text for agents is.
            turn.text(std::time::SystemTime::now(), glint_l10n::Locale::En)
        )
    };
    let (mut done, mut open): (Vec<_>, Vec<_>) = snapshot
        .tasks
        .iter()
        .zip(turns)
        .partition(|(entry, _)| entry.stage() == Stage::Done);
    open.sort_by_key(|(entry, _)| std::cmp::Reverse(entry.number()));
    done.sort_by_key(|(entry, _)| {
        std::cmp::Reverse((entry.done_on().or(entry.updated), entry.number()))
    });
    let mut lines: Vec<String> = open.into_iter().map(line).collect();
    if lines.is_empty() {
        lines.push("No task is open.".to_owned());
    }
    if !done.is_empty() {
        lines.push("Done last:".to_owned());
        lines.extend(done.into_iter().take(DONE_LISTED).map(line));
    }
    Ok(lines.join("\n"))
}

fn create_task(main: MainChat, title: String, text: String, request: Request, cx: &mut App) {
    let config = tasks_config(&main.project, cx);
    let new = NewTask {
        // The person's setting, as New Task has it.
        autostart: glint_base::config::settings_for_project(&main.project, cx)
            .glint
            .work_autostart,
        ..NewTask::inbox(&title, &text)
    };
    let root = main.project.clone();
    let made = cx.background_spawn(async move {
        let (config, _) = place::resolve(&root, config);
        disk::make_task_of(&root, &config, &new, None)
    });
    cx.spawn(async move |cx| match made.await {
        Ok((number, _)) => {
            cx.update(|cx| {
                main_chat::add_task(&main.id, number, &title, cx);
                if let Some(window) = window_of(&main.project, cx) {
                    window.follow_own_work(cx);
                }
            });
            request.answer(&format!(
                "Made {} \"{title}\", in Inbox. You hear when it needs the person, is done or \
                 has failed.",
                glint_agent::children::letters::task_id(number)
            ));
        }
        Err(why) => request.refuse(&format!("The task was not made: {why}")),
    })
    .detach();
}

fn set_stage(
    main: MainChat,
    task: u32,
    stage: String,
    actor: String,
    request: Request,
    cx: &mut App,
) {
    let MainChat { id, project } = main;
    if let Some(stage) = Stage::parse(&stage) {
        main_chat::moves_task(&id, task, stage.as_str(), cx);
    }
    let config = tasks_config(&project, cx);
    let root = project.clone();
    let moved = cx.background_spawn(async move {
        let (config, _) = place::resolve(&root, config);
        let folders = glint_tasks::json::directories(&root.join(config.folder));
        let folder = folders.get(&task).ok_or(Refused::NoTask(task))?;
        glint_tasks::json::command(folder, &["status".to_owned(), stage.clone()], &actor)
            .map(|_| format!("Task {} is in {stage} now.", format_number(task)))
            .map_err(Refused::Task)
    });
    cx.spawn(async move |cx| {
        let moved = moved.await;
        cx.update(|cx| {
            if moved.is_err() {
                main_chat::task_stayed(&id, task, cx);
            }
            if let Some(window) = window_of(&project, cx) {
                window.follow_own_work(cx);
            }
        });
        match moved {
            Ok(text) => request.answer(&text),
            Err(why) => request.refuse(&why.to_string()),
        }
    })
    .detach();
}

/// Work was read, or the chats of its tasks changed: the main chat of `project` hears of the
/// tasks it made. `stands` says whose turn a task is; `None`: Work, as read last, has none of it.
/// That read may be older than the task, so only one with no folder in `folder` is gone.
pub fn report_tasks(
    project: &Path,
    folder: PathBuf,
    stands: impl Fn(u32) -> Option<(String, Stage, Turn)>,
    cx: &mut App,
) {
    let Some(id) = kept(project, cx).map(|kept| kept.record.id.clone()) else {
        return;
    };
    let (mut now, mut missing) = (Vec::new(), Vec::new());
    for number in main_chat::tasks(&id, cx) {
        match stands(number) {
            None => missing.push(number),
            Some((title, stage, turn)) => {
                if let Some((came, about)) = came_of(&turn) {
                    now.push(TaskStands {
                        number,
                        title,
                        stage: stage.as_str().to_owned(),
                        works: matches!(turn, Turn::Agent { .. }),
                        came,
                        about,
                    });
                }
            }
        }
    }
    if !missing.is_empty() {
        let id = id.clone();
        let looked = cx.background_spawn(async move {
            let there = glint_tasks::json::directories(&folder);
            missing.retain(|number| !there.contains_key(number));
            // A folder that is away says nothing of its tasks.
            (folder.is_dir()).then_some(missing)
        });
        cx.spawn(async move |cx| {
            if let Some(gone) = looked.await.filter(|gone| !gone.is_empty()) {
                cx.update(|cx| main_chat::tasks_stand(&id, &[], &gone, cx));
            }
        })
        .detach();
    }
    if !now.is_empty() {
        // Later: a window is what runs now, and the chat may ask it something.
        cx.defer(move |cx| main_chat::tasks_stand(&id, &now, &[], cx));
    }
}

/// What the main chat is told of a task whose turn is `turn`. `None`: nothing new: a question
/// of one of its chats is answered there, often at once.
fn came_of(turn: &Turn) -> Option<(Option<Came>, String)> {
    let waits = |waits: TaskWaits| Some((Some(Came::Waits), waits.to_string()));
    match turn {
        Turn::You(You::Answer(_)) => None,
        Turn::You(You::ApprovePlan) => waits(TaskWaits::ApprovePlan),
        Turn::You(You::Stopped(agent)) => waits(TaskWaits::Stopped(agent.clone())),
        Turn::You(You::Review) => waits(TaskWaits::Review),
        Turn::You(You::Merge) => waits(TaskWaits::Merge),
        Turn::You(You::Decide(rounds)) => waits(TaskWaits::Decide(*rounds)),
        Turn::You(You::Loop(why)) => waits(TaskWaits::Loop(glint_work_ui::rounds::why_text(
            why,
            glint_l10n::Locale::En,
        ))),
        Turn::You(You::LoopUnreadable(why)) => waits(TaskWaits::Loop(why.clone())),
        Turn::Failed(why) => Some((Some(Came::Failed), why.clone())),
        // A failed step is told once, whether its fixer works on it or not: the same words
        // while it lasts, so its fixer's progress tells nothing new.
        Turn::FixFailed(failure, _) | Turn::Fixing(failure) => {
            Some((Some(Came::Failed), failure.summary()))
        }
        Turn::Done { .. } => Some((Some(Came::Finished), String::new())),
        Turn::Agent { .. }
        | Turn::Loop(_)
        | Turn::Queued(_)
        | Turn::Template { .. }
        | Turn::NotStarted
        | Turn::Idle => Some((None, String::new())),
    }
}
