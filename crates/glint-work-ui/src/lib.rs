//! The project's tasks in the window: the **Work** tool on the left lists them with their documents
//! and chats, and the **Task** tool on the right shows the task of the tab in front.
//!
//! The tasks come from `glint-tasks`, read by the host off the main thread into a [`Snapshot`]; the
//! chats are the app's chats as `chats_list` describes them, and the machine's links say which chat
//! belongs to which task. This crate only shows them and says what the person asked for
//! ([`WorkEvent`]); the host writes through `glint_tasks::Index`, so every change lands in the
//! task's live copy.
//!
//! - [`list`]: the Work tool: the order of its rows ([`list::lines`]) and the view.
//! - [`issue`]: the YouTrack issue a task was taken from.
//! - [`panel`]: the task panel: the Overview ([`panel::Overview`]), its tabs and the view.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`IntoElement`, `Action`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use glint_agent::Agent;
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_project::git::CommitFileKind;
use glint_tasks::{Place, SectionKind, Stage, Task};
use glint_theme::Theme;
use glint_ui::IconName;
use gpui_kit::{App, Div, Hsla, ParentElement as _, Styled as _, div, px};

pub mod activity;
mod age;
pub mod assemble;
pub mod board;
pub mod disk;
pub mod gates;
pub mod issue;
pub mod list;
pub mod new_task;
pub mod next_step;
pub mod panel;
pub mod picks;
pub mod places;
pub mod rounds;
pub mod schedule;
pub mod turn;
pub mod worktree_note;

pub use board::{BoardFilter, BoardView, BoardViewMode};
pub use disk::{NewTask, SavedAttachment, make_task, make_task_with, new_task_text, read_snapshot};
pub use gates::{FixNote, GateField, MergeProgress, ReviewData, RunNote, fix_summary, fix_where};
pub use issue::{IssueMark, IssueNote};
pub use list::{Group, Line, WorkList};
pub use new_task::{NewTaskDialog, NewTaskEvent};
pub use panel::{Overview, PanelTab, TaskPanel};
pub use rounds::{LoopNote, LoopPart, LoopSetup, Looping, RoundRow};
pub use schedule::{Check, ScheduleNote, ScheduleState};
pub use turn::{Doing, Turn, TurnGroup, Waits, You};
pub use worktree_note::{Loses, WorktreeAction, WorktreeNote, WorktreePart};

/// Binds the default keys of Work in its key contexts, as the application's platform has them.
/// Call after `glint_agent_ui::init`.
pub fn init(cx: &mut App) {
    let platform = glint_theme::platform(cx);
    cx.bind_keys(list::key_bindings(platform));
    cx.bind_keys(board::key_bindings(platform));
    cx.bind_keys(new_task::key_bindings(platform));
}

/// A file a task's branch changes against its base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// The path in the repository, with the platform's separators.
    pub path: PathBuf,
    /// Added, modified, deleted, renamed.
    pub kind: CommitFileKind,
    /// Lines added and removed; `None` for a binary file.
    pub lines: Option<(u32, u32)>,
}

/// What git says of a task's branch, worked out by the host off the main thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchInfo {
    /// The branch (`glint/066-work-tool`).
    pub name: String,
    /// The branch it is compared with (`main`); `None` when the repository has none.
    pub base: Option<String>,
    /// The worktree that has it checked out, if one does.
    pub worktree: Option<PathBuf>,
    /// The project in that worktree: the worktree itself, or a folder inside it when the
    /// project is a folder of its repository.
    pub project: Option<PathBuf>,
    /// The worktree made for the task, when it has another branch or none checked out: the agent
    /// switched it.
    pub switched: Option<PathBuf>,
    /// The files it changes against its base, by path.
    pub files: Vec<ChangedFile>,
    /// How many commits the base has that the branch has not; `None` when unknown.
    pub behind: Option<u32>,
    /// The checks of its pull request on GitHub; `None` while unknown (not signed in, not on
    /// GitHub, not read yet).
    pub checks: Option<TaskChecks>,
    /// The lines the branch adds to the project's lessons file, committed or not; read for a task
    /// in review.
    pub lessons: Vec<String>,
}

/// What the checks of a task branch's pull request sum to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskChecks {
    /// No open pull request, or one whose head has no checks.
    None,
    /// Some still run.
    Running,
    /// This many failed.
    Failing(usize),
    /// All ended: `passed` of `total` passed (cancelled ones are not passed).
    Done {
        /// Passed or skipped.
        passed: usize,
        /// Every check.
        total: usize,
    },
}

impl TaskChecks {
    /// What GitHub's checks of a commit sum to.
    pub fn of(checks: &glint_github::checks::Checks) -> Self {
        use glint_github::checks::CheckState;
        if checks.checks.is_empty() {
            return TaskChecks::None;
        }
        let failed = checks.count(CheckState::Failed);
        if failed > 0 {
            return TaskChecks::Failing(failed);
        }
        if checks.count(CheckState::Running) > 0 {
            return TaskChecks::Running;
        }
        TaskChecks::Done {
            passed: checks.count(CheckState::Passed) + checks.count(CheckState::Skipped),
            total: checks.checks.len(),
        }
    }
}

impl BranchInfo {
    /// Lines added and removed over every text file.
    pub fn totals(&self) -> (u32, u32) {
        self.files
            .iter()
            .filter_map(|file| file.lines)
            .fold((0, 0), |(a, r), (fa, fr)| (a + fa, r + fr))
    }

    /// Whether it changes anything.
    pub fn has_changes(&self) -> bool {
        !self.files.is_empty()
    }
}

/// `+N −M`, lines added and removed in the git colours: one look on the board's cards and rows, on the
/// branch's line of an open task and beside its changed files.
fn line_counts(added: u32, removed: u32, t: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(4.))
        .child(div().text_color(t.git.added).child(format!("+{added}")))
        .child(div().text_color(t.git.deleted).child(format!("−{removed}")))
}

/// One task as the Work tool and the panel show it.
#[derive(Clone, Debug)]
pub struct TaskEntry {
    /// The task, as the index read it.
    pub task: Task,
    /// The folder of its live copy on disk; `None` when it is only on a branch.
    pub folder: Option<PathBuf>,
    /// The checkout its live copy is in (the main checkout or a worktree), where its `spec`
    /// path is read from.
    pub checkout: Option<PathBuf>,
    /// Its branch, once it has one (`branch:` in `task.md`, or the worktree's).
    pub branch: Option<BranchInfo>,
    /// When its `task.md` on disk last changed (the board's List view); `None` when it is
    /// only on a branch.
    pub updated: Option<SystemTime>,
}

impl TaskEntry {
    /// The task's number.
    pub fn number(&self) -> u32 {
        self.task.number
    }

    /// Its stage; a template's own stage is ignored and it sits in Inbox.
    pub fn stage(&self) -> Stage {
        self.task.file.fields.shown_stage()
    }

    /// The day Glint moved it to Done (`done:`), as that day's start in UTC; `None` when it has no
    /// such day (moved by an agent's own edit, or before Glint wrote it).
    pub fn done_on(&self) -> Option<SystemTime> {
        day_start(self.task.file.fields.done.as_deref()?)
    }

    /// Whether it is a template: it has `every:`.
    pub fn is_template(&self) -> bool {
        self.task.file.fields.is_template()
    }

    /// Its `task.md` on disk.
    pub fn task_file(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| {
            f.join(if self.is_json() {
                glint_tasks::json::FILE
            } else {
                glint_tasks::TASK_FILE
            })
        })
    }

    /// Whether this task uses the versioned document.
    pub fn is_json(&self) -> bool {
        self.task.file.document.is_some()
    }

    /// The issue it was taken from.
    pub fn issue(&self) -> Option<glint_tasks::issue::Link> {
        glint_tasks::issue::Link::of(self.task.file.document.as_ref()?)
    }

    /// The last role chat that stopped in this stage, excluding unrelated manual chats.
    pub fn stopped_chat(&self) -> Option<&serde_json::Value> {
        let stage = self.stage().as_str();
        self.task.file.document.as_ref()?["chats"]
            .as_array()?
            .iter()
            .rev()
            .find(|chat| chat["stopped_at"] == stage)
    }

    /// Its `research.md` on disk, when it has one.
    pub fn research(&self) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?;
        if let Some(path) = self
            .task
            .file
            .document
            .as_ref()
            .and_then(|v| v["docs"]["research"].as_str())
        {
            let path = folder.join(path).canonicalize().ok()?;
            return (path.starts_with(self.checkout.as_ref()?.canonicalize().ok()?)
                && path.is_file())
            .then_some(path);
        }
        self.task
            .artifacts
            .iter()
            .any(|a| a.path == "research.md")
            .then(|| folder.join("research.md"))
    }

    /// Its spec on disk: `spec:` in `task.md` (a path from the project), else a `spec.md` in
    /// its folder.
    pub fn spec(&self) -> Option<PathBuf> {
        if let Some(spec) = &self.task.file.fields.spec {
            let spec = Path::new(spec.trim());
            if self.is_json() && spec.is_relative() {
                let dir = self.folder.as_ref()?;
                let project = self.checkout.as_ref()?;
                if let Some(relative) = glint_tasks::json::project_spec(dir, project, spec)
                    && let Some(tree) = self
                        .branch
                        .as_ref()
                        .and_then(|branch| branch.project.as_ref())
                    && let Ok(path) = tree.join(relative).canonicalize()
                {
                    return (path.starts_with(tree.canonicalize().ok()?) && path.is_file())
                        .then_some(path);
                }
                let path = dir.join(spec).canonicalize().ok()?;
                return (path.starts_with(self.checkout.as_ref()?.canonicalize().ok()?)
                    && path.is_file())
                .then_some(path);
            }
            if spec.is_relative()
                && !spec
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                let path = self.checkout.as_ref()?.join(spec);
                return path.is_file().then_some(path);
            }
            return None;
        }
        let folder = self.folder.as_ref()?;
        self.task
            .artifacts
            .iter()
            .any(|a| a.path == "spec.md")
            .then(|| folder.join("spec.md"))
    }

    /// The other machine its worktree is on, by id: all its roles run there.
    pub fn machine(&self) -> Option<&str> {
        match &self.task.live {
            Place::Machine { machine, .. } => Some(machine),
            _ => None,
        }
    }

    /// Whether a change can be written: its live copy is on disk (a task only on a branch has no
    /// copy to write).
    pub fn writable(&self) -> bool {
        self.folder.is_some()
    }

    /// Why a change cannot be written, for the person: the branch it is on has no worktree.
    pub fn read_only_reason(&self) -> Option<String> {
        self.read_only_reason_in(glint_l10n::Locale::En)
    }

    /// [`read_only_reason`](Self::read_only_reason) in `locale`, as a tooltip says it.
    pub fn read_only_reason_in(&self, locale: glint_l10n::Locale) -> Option<String> {
        match &self.task.live {
            Place::Branch { name, .. } => Some(glint_l10n::tr!(
                locale,
                "On {name}, which has no worktree. Open its worktree to change it.",
                name = name
            )),
            _ => None,
        }
    }

    /// Whether the file `path` belongs to this task: inside its folder (in the main checkout
    /// at `project` or a worktree), or anywhere in the worktree of its branch.
    pub fn owns_path(&self, path: &Path, folder_name: &Path, project: Option<&Path>) -> bool {
        if let Some(folder) = &self.folder
            && path.starts_with(folder)
        {
            return true;
        }
        // The task's folder in any checkout: `…/<tasks>/<NNN-slug>/…`.
        let marker = folder_name.join(&self.task.name);
        let mut components: Vec<&std::ffi::OsStr> = Vec::new();
        for part in path.components() {
            components.push(part.as_os_str());
        }
        let wanted: Vec<&std::ffi::OsStr> = marker.components().map(|c| c.as_os_str()).collect();
        if !wanted.is_empty()
            && components
                .windows(wanted.len())
                .any(|window| window == wanted.as_slice())
            && self.places_contain(path, project)
        {
            return true;
        }
        if let Some(branch) = &self.branch
            && let Some(worktree) = &branch.worktree
            && path.starts_with(worktree)
        {
            return true;
        }
        false
    }

    /// Whether `path` is under one of the checkouts the task has a copy in.
    fn places_contain(&self, path: &Path, project: Option<&Path>) -> bool {
        self.task.places.iter().any(|place| match place {
            Place::Worktree { path: worktree, .. } => path.starts_with(worktree),
            Place::Main => project.is_some_and(|project| path.starts_with(project)),
            Place::Branch { .. } | Place::Machine { .. } => false,
        })
    }
}

/// Everything the Work tool and the panel show of a project's tasks.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// The project's folder.
    pub project: Option<PathBuf>,
    /// The task folder, relative to the project (`tasks`).
    pub folder: PathBuf,
    /// Every task, by number.
    pub tasks: Vec<TaskEntry>,
    /// Why the tasks could not be read, when they could not.
    pub problem: Option<String>,
    /// What the runner says of the tasks that wait, stopped or failed, by number.
    pub runs: HashMap<u32, RunNote>,
    /// Where each failed step's fixer stands, by number.
    pub fixes: HashMap<u32, FixNote>,
    /// What is known of the tasks in review beyond git: the pull request, the findings, the merge,
    /// by number.
    pub reviews: HashMap<u32, ReviewData>,
    /// Which chat is each role's latest, and the review rounds, by number.
    pub roles: HashMap<u32, RoleChats>,
    /// The project's agents and its choice for each role.
    pub roles_config: RolesConfig,
    /// Where each template's schedule stands, by number.
    pub schedules: HashMap<u32, ScheduleNote>,
    /// How many agents may work on tasks at once (`glint.work.maxAgents`, every machine's summed,
    /// as the runner counts them); `0` while the runner has not said. The board's "Agents N / M".
    pub agent_limit: usize,
    /// How many slots tasks hold now, as the runner and the status bar count them: a task whose
    /// chat works or waits for the person holds one, a reviewer too. The board's "N" in "Agents N /
    /// M", so the three never disagree.
    pub agents_working: usize,
    /// The tasks whose turn ended on another machine while this one was away, until their chat is
    /// opened, by number.
    pub away: HashMap<u32, Away>,
    /// Each machine's slots, with any machine set up: the board's header and the status bar show
    /// one count each. Empty with no other machine.
    pub machines: Vec<MachineCount>,
    /// A move to another machine that failed, by number.
    pub moves: HashMap<u32, MoveFailed>,
    /// Why a started task cannot move to another machine now: its agent is in a turn, or its pull
    /// request is open. Move to… is disabled with this as its tooltip.
    pub stay: HashMap<u32, String>,
    /// Where the worktrees of done tasks stand, by number.
    pub worktrees: HashMap<u32, WorktreeNote>,
    /// What each task's loop does now, by number; a loop that waits its turn has none.
    pub loops: HashMap<u32, LoopNote>,
}

/// A turn that ended on another machine while this one was away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Away {
    /// The machine's name ("Home PC").
    pub machine: String,
    /// When the link to it was lost.
    pub since: std::time::SystemTime,
}

/// One machine's slots, as the board's header and the status bar count them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineCount {
    /// Its id, `local` for this one.
    pub id: String,
    /// Its name ("This Mac", "Home PC").
    pub name: String,
    /// The tasks' agents running there.
    pub running: usize,
    /// Its limit.
    pub limit: usize,
    /// Its host says someone uses it.
    pub in_use: bool,
    /// Glint is there: this machine, or one paired by code. One reached over SSH has none.
    pub has_glint: bool,
}

impl MachineCount {
    /// "2/3", and "2/3 · in use" while someone uses it.
    pub fn state(&self, locale: glint_l10n::Locale) -> String {
        let text = format!("{}/{}", self.running, self.limit);
        if self.in_use {
            format!("{text} · {}", glint_l10n::tr!(locale, "in use"))
        } else {
            text
        }
    }
}

/// The counts as one line: "This Mac 2/3 · Home PC 3/4 · in use".
pub fn machine_counts(counts: &[MachineCount], locale: glint_l10n::Locale) -> String {
    counts
        .iter()
        .map(|count| format!("{} {}", count.name, count.state(locale)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A move of a task to another machine that stopped: the step and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveFailed {
    /// The machine it was going to.
    pub to: String,
    /// The step that failed, in words ("Push the branch").
    pub step: String,
    /// Why.
    pub why: String,
}

/// What the runner knows of a task's roles: each role's latest chat, and how many review rounds
/// sent it back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleChats {
    /// The latest chat of the planner, the builder and the reviewer.
    pub chats: [Option<ChatKey>; 3],
    /// Review rounds that sent the task back to its builder.
    pub sent_back: u32,
}

impl RoleChats {
    /// The latest chat of `role`.
    pub fn chat(&self, role: glint_tasks::Role) -> Option<&ChatKey> {
        self.chats[role_index(role)].as_ref()
    }

    /// Records `chat` as `role`'s latest.
    pub fn set(&mut self, role: glint_tasks::Role, chat: ChatKey) {
        self.chats[role_index(role)] = Some(chat);
    }
}

/// The setting that holds the project's agent for `role`: what a column's agent mark on the board
/// writes.
pub fn role_setting_key(role: glint_tasks::Role) -> &'static str {
    match role {
        glint_tasks::Role::Plan => "glint.work.planAgent",
        glint_tasks::Role::Build => "glint.work.buildAgent",
        glint_tasks::Role::Review => "glint.work.reviewAgent",
    }
}

/// The role whose agent a board column's header shows: Plan's planner, In Progress's builder,
/// Review's reviewer; Inbox and Done have none.
pub fn column_role(stage: Stage) -> Option<glint_tasks::Role> {
    match stage {
        Stage::Plan => Some(glint_tasks::Role::Plan),
        Stage::InProgress => Some(glint_tasks::Role::Build),
        Stage::Review => Some(glint_tasks::Role::Review),
        Stage::Inbox | Stage::Done => None,
    }
}

/// The index of a role in `[plan, build, review]`.
pub fn role_index(role: glint_tasks::Role) -> usize {
    match role {
        glint_tasks::Role::Plan => 0,
        glint_tasks::Role::Build => 1,
        glint_tasks::Role::Review => 2,
    }
}

/// The project's agents and its choice of agent for each role.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RolesConfig {
    /// The project's agents, (id, name), the default one first.
    pub agents: Vec<(String, String)>,
    /// `glint.work.planAgent`, `buildAgent`, `reviewAgent` and the default agent.
    pub defaults: glint_tasks::roles::RoleDefaults,
    /// `glint.work.reviewer`.
    pub reviewer: bool,
    /// The other machines tasks run on, (id, name).
    pub machines: Vec<(String, String)>,
    /// The ids of the agents that Glint starts only on this machine: those that
    /// speak the Agent Client Protocol.
    pub only_here: Vec<String>,
}

impl RolesConfig {
    /// How the machine `id` is named ("Home PC"); the id when it is not listed.
    pub fn machine_name(&self, id: &str) -> String {
        self.machines
            .iter()
            .find(|(m, _)| m == id)
            .map_or_else(|| id.to_owned(), |(_, name)| name.clone())
    }

    /// How the agent `id` is named ("Claude Code"); the id when it is not listed.
    pub fn name(&self, id: &str) -> String {
        self.agents
            .iter()
            .find(|(a, _)| a == id)
            .map_or_else(|| id.to_owned(), |(_, name)| name.clone())
    }

    /// Whether this machine has the agent or the profile `id` (a task or a project file written on
    /// another machine may name a profile this one lacks).
    pub fn knows(&self, id: &str) -> bool {
        self.agents.iter().any(|(a, _)| a == id)
    }

    /// What a role runs with when its id is one this machine lacks: the default agent
    /// (`glint.agent.defaultAgent`), as the runner falls back to it.
    pub fn fallback(&self) -> &str {
        if self.knows(&self.defaults.default) {
            &self.defaults.default
        } else {
            "claude"
        }
    }
}

impl Snapshot {
    /// The task with `number` (the first, when a number is used twice).
    pub fn task(&self, number: u32) -> Option<&TaskEntry> {
        self.tasks.iter().find(|t| t.number() == number)
    }

    /// The project's name, as the header shows it.
    pub fn project_name(&self) -> String {
        self.project
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The task the file `path` belongs to: one in its folder, or one whose branch's worktree
    /// holds it.
    pub fn task_of_path(&self, path: &Path) -> Option<u32> {
        let find = |path: &Path| {
            self.tasks
                .iter()
                .find(|t| t.owns_path(path, &self.folder, self.project.as_deref()))
                .map(TaskEntry::number)
        };
        // Git names a worktree by its real path, while a tab keeps the path it was opened by,
        // which can go through a link (macOS's `/var` is `/private/var`). The real path is
        // asked only when the path as given belongs to no task, once per tab change.
        find(path).or_else(|| {
            let real = std::fs::canonicalize(path).ok()?;
            (real != path).then(|| find(&real)).flatten()
        })
    }
}

/// A chat, as the Work tool keys it: its agent's id (`claude`) and its session.
pub type ChatKey = (String, String);

/// The key of a chat's row: `None` while the chat has no session (nothing can be linked).
pub fn chat_key(row: &Row) -> Option<ChatKey> {
    Some((row.agent.as_str().to_owned(), row.session.clone()?))
}

/// Which chat belongs to which task, on this machine (`glint_tasks::Links`, as a map).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatLinks {
    links: HashMap<ChatKey, u32>,
    /// Each task's chats, in the order they were linked.
    order: Vec<(ChatKey, u32)>,
}

impl ChatLinks {
    /// The links as `glint_tasks::Links` holds them: (agent, session, task), oldest first.
    pub fn new(links: impl IntoIterator<Item = (String, String, u32)>) -> Self {
        let mut this = ChatLinks::default();
        for (agent, session, task) in links {
            let key = (agent, session);
            this.order.retain(|(k, _)| *k != key);
            this.order.push((key.clone(), task));
            this.links.insert(key, task);
        }
        this
    }

    /// The task of a chat.
    pub fn task_of(&self, key: &ChatKey) -> Option<u32> {
        self.links.get(key).copied()
    }

    /// The task of the chat of `row`.
    pub fn task_of_row(&self, row: &Row) -> Option<u32> {
        chat_key(row).and_then(|key| self.task_of(&key))
    }

    /// The chats of `task`, oldest link first.
    pub fn chats(&self, task: u32) -> Vec<&ChatKey> {
        self.order
            .iter()
            .filter(|(_, t)| *t == task)
            .map(|(k, _)| k)
            .collect()
    }
}

/// What a task needs from the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// A chat of the task waits for an answer or a permission.
    NeedsYou,
    /// The plan waits for approval (`ready: true`).
    Approve,
    /// The builder ended its turn and the task is still In Progress: the person moves it on.
    Finished,
    /// The task is in review.
    Review,
}

/// What a task needs from the person, if anything: a waiting chat first, then a ready plan, then a
/// finished builder, then review. A done task needs nothing. `known` is what the runner knows of
/// the task's roles, which says which chat is the builder's.
pub fn need_of(entry: &TaskEntry, chats: &[&Row], known: Option<&RoleChats>) -> Option<Need> {
    if entry.stage() == Stage::Done {
        return None;
    }
    if chats.iter().any(|row| row.state == Some(State::NeedsYou)) {
        return Some(Need::NeedsYou);
    }
    if entry.stage() == Stage::Plan && entry.task.file.fields.ready {
        return Some(Need::Approve);
    }
    if agent_finished(entry, chats, known) {
        return Some(Need::Finished);
    }
    (entry.stage() == Stage::Review).then_some(Need::Review)
}

/// Whether one of `chats` started `row`: it does a part of that one's work.
pub fn started_by_one_of(row: &Row, chats: &[&Row]) -> bool {
    row.child.as_ref().is_some_and(|(family, _)| {
        chats
            .iter()
            .any(|chat| chat.family.as_ref() == Some(family))
    })
}

/// The task's latest chat, leaving out those its chats started.
pub fn latest_chat<'a>(chats: &[&'a Row]) -> Option<&'a Row> {
    chats
        .iter()
        .rev()
        .find(|row| !started_by_one_of(row, chats))
        .copied()
}

/// The chat that builds the task: the builder's latest chat when the runner knows the
/// task's roles, else (chats it did not open) the task's latest chat, as Roles shows it.
pub fn build_chat<'a>(chats: &[&'a Row], known: Option<&RoleChats>) -> Option<&'a Row> {
    match known.filter(|k| k.chats.iter().any(Option::is_some)) {
        Some(known) => {
            let key = known.chat(glint_tasks::Role::Build)?;
            chats
                .iter()
                .find(|row| chat_key(row).as_ref() == Some(key))
                .copied()
        }
        None => latest_chat(chats),
    }
}

/// Whether the task's builder is done and the task waits for the person to move it on: it is In
/// Progress and can be written, its build chat is open here and ended its turn, and no chat of the
/// task works or waits. A chat read back from history (no state) does not count: whether its turn
/// ended is not known.
pub fn agent_finished(entry: &TaskEntry, chats: &[&Row], known: Option<&RoleChats>) -> bool {
    entry.stage() == Stage::InProgress
        && entry.writable()
        // A loop's check says when it is done, not a turn that ended.
        && !rounds::decides(entry)
        && !entry.task.file.fields.ready
        && !chats
            .iter()
            .any(|row| matches!(row.state, Some(State::Working | State::NeedsYou)))
        && build_chat(chats, known)
            .is_some_and(|row| matches!(row.state, Some(State::Unseen | State::Idle)))
}

/// The chat of the task that runs a turn now, if one does.
pub fn running_chat<'a>(entry: &TaskEntry, chats: &[&'a Row]) -> Option<&'a Row> {
    if entry.stage() == Stage::Done {
        return None;
    }
    chats
        .iter()
        .find(|row| row.state == Some(State::Working))
        .copied()
}

/// A stage's glyph and its colour: inbox dashed circle, plan circle, in progress half circle in
/// emerald, review pull request, done check in emerald (colour only on status glyphs).
pub fn stage_glyph(stage: Stage, t: &Theme) -> (IconName, Hsla) {
    match stage {
        Stage::Inbox => (IconName::CircleDashed, t.text.faint),
        Stage::Plan => (IconName::Circle, t.text.muted),
        Stage::InProgress => (IconName::Contrast, t.accent.primary),
        Stage::Review => (IconName::GitPullRequest, t.text.muted),
        Stage::Done => (IconName::CircleCheck, t.accent.primary),
    }
}

/// A stage's name in `locale`.
pub fn stage_name(stage: Stage, locale: glint_l10n::Locale) -> &'static str {
    use glint_l10n::tr;
    match stage {
        Stage::Inbox => tr!(locale, "Inbox", in "stage"),
        Stage::Plan => tr!(locale, "Plan", in "stage"),
        Stage::InProgress => tr!(locale, "In Progress", in "stage"),
        Stage::Review => tr!(locale, "Review", in "stage"),
        Stage::Done => tr!(locale, "Done", in "stage"),
    }
}

/// The five stages, in their order.
pub const STAGES: [Stage; 5] = [
    Stage::Inbox,
    Stage::Plan,
    Stage::InProgress,
    Stage::Review,
    Stage::Done,
];

/// What the person asked for in the Work tool or the panel; the host does it.
#[derive(Clone)]
pub enum WorkEvent {
    /// Open a chat: a live one comes to the front, a past one opens as a tab.
    OpenChat(Row),
    /// Open a file in the editor.
    OpenFile(PathBuf),
    /// Open a task's `task.md`.
    OpenTaskFile(u32),
    /// Move a task to a stage.
    Move(u32, Stage),
    /// Turn a task's autostart on or off.
    SetAutostart(u32, bool),
    /// Add an item to one of a task's sections.
    Add(u32, SectionKind, String),
    /// Link a chat to a task.
    Link {
        /// The chat.
        chat: ChatKey,
        /// The task.
        task: u32,
    },
    /// Unlink a chat from its task.
    Unlink(ChatKey),
    /// Make a task of a chat that belongs to none.
    MakeTask(Row),
    /// Pick a chat to link to `task` (the row menu's Link Chat…).
    PickChat(u32),
    /// Pick a task to link the chat to (a chat row's Link to Task…).
    PickTask(Row),
    /// A new task: the "+" in the header.
    NewTask,
    /// Show the file or folder in the Files tool.
    Reveal(PathBuf),
    /// Copy a path.
    CopyPath(PathBuf),
    /// A file's diff of the task's branch against its base.
    OpenDiff {
        /// The task.
        task: u32,
        /// The file, relative to the repository.
        path: PathBuf,
    },
    /// The Changes tool for the task's worktree.
    OpenAllChanges(PathBuf),
    /// Find Issues on the task's worktree.
    FindIssues(PathBuf),
    /// Bring the Work tool to the front (the panel's empty state).
    OpenWork,
    /// The groups opened or closed: the host remembers them per project.
    GroupsChanged,
    /// The task shown or selected changed (the panel follows a click in the list).
    Selected(u32),
    /// The panel's Research or Spec tab shows this file: the host gives it the preview.
    ShowDocument(PathBuf),
    /// Open a task: its latest chat, else its `task.md` (a card's double click or Enter).
    OpenTask(u32),
    /// Show a task in the panel (a click on a card or a task row); `true` gives the panel the
    /// keyboard.
    ShowTask(u32, bool),
    /// Set a role's agent in `task.md`; `None` takes the key out (the project's choice).
    SetRole(u32, glint_tasks::Role, Option<String>),
    /// A card moved: write its new stage when it changed, and keep the machine's new order of the
    /// cards.
    Arrange {
        /// The task.
        task: u32,
        /// Its new stage, when it changed.
        stage: Option<Stage>,
        /// The cards of the column it stands in now, first card first.
        column: Vec<u32>,
        /// Every card, column by column, in the new order.
        places: Vec<u32>,
    },
    /// A card that cannot be written was asked to move: why.
    CannotMove(String),
    /// New Task, in this stage when it came from a column's "+".
    NewTaskIn(Option<Stage>),
    /// Make Task from Chat from the board's empty state: pick one of the chats of no task.
    PickLooseChat,
    /// The Work tool's board button: Work: Open Board.
    OpenBoard,
    /// The board's view or filter changed: the host remembers them per project.
    BoardChanged,
    /// Approve a task's plan (gate 1).
    ApprovePlan(u32),
    /// Send a ready plan back: the text goes into the plan chat.
    BackToResearch(u32, String),
    /// Merge a task in review (gate 2).
    MergeTask(u32),
    /// Send a task in review back to its build agent with the text.
    SendBack(u32, String),
    /// Write a template's `every:`; `None` takes it out.
    SetEvery(u32, Option<String>),
    /// Write a template's `gate:`; `None` takes it out.
    SetGate(u32, Option<String>),
    /// Run Now: make a run of the template at once.
    RunNow(u32),
    /// Pause (`true`) or resume a template's schedule.
    PauseSchedule(u32, bool),
    /// Open the user settings at this key (a template's "schedules are off").
    OpenSetting(&'static str),
    /// Write the project's agent for a role (a board column's agent mark): the setting
    /// ([`role_setting_key`]) and the agent's id.
    SetRoleSetting(&'static str, String),
    /// Start a loop on a task, or go on with a stopped one: its check, and the most rounds (0 is no
    /// limit).
    StartLoop(u32, String, u32),
    /// Change the most rounds of a task's loop (0 is no limit).
    SetLoopRounds(u32, u32),
    /// Turn a task's loop off: its rounds stay, and the task goes on as an ordinary one.
    TurnLoopOff(u32),
    /// Run the check of a task's loop now; it starts no round.
    CheckNow(u32),
    /// Start a task now (the Next step card's Start Now and Retry).
    StartTask(u32),
    /// Stop a task's agent (the Next step card's Stop).
    StopTask(u32),
    /// Where a task runs, before its first chat: `auto`, `local` or a machine's id, written to its
    /// `machine` field.
    SetMachine(u32, String),
    /// Move a task to another machine between turns: the machine's id, `local` for this one.
    MoveTask(u32, String),
    /// Try a failed move again.
    RetryMove(u32),
    /// Open a fixer chat for a task's failed step.
    FixTask(u32),
    /// Bring a task's fixer chat to the front.
    OpenFixer(u32),
    /// Retry on a failed step's card: run that step again.
    RetryStep(u32),
    /// Leave a task where it is after its move failed.
    KeepHere(u32),
    /// Keep a lesson a task's branch adds: commit it on the branch.
    KeepLesson(u32, String),
    /// Skip a lesson a task's branch adds: take it out of the lessons file on the branch.
    SkipLesson(u32, String),
    /// Make an Inbox task of an open finding only the owner can close, and mark it moved; the task
    /// stays in review.
    FindingToTask(u32, String),
    /// Pick issues to take from YouTrack.
    TakeFromYouTrack,
    /// Replace the copy of a task's issue with what YouTrack has now.
    UpdateIssue(u32),
    /// A button of the line or the card about a done task's worktree.
    Worktree(u32, WorktreeAction),
}

impl std::fmt::Debug for WorkEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A chat's row holds its view, which has no `Debug`: its title stands for it.
        match self {
            WorkEvent::OpenChat(row) => write!(f, "OpenChat({:?})", row.title),
            WorkEvent::MakeTask(row) => write!(f, "MakeTask({:?})", row.title),
            WorkEvent::PickTask(row) => write!(f, "PickTask({:?})", row.title),
            WorkEvent::OpenFile(path) => write!(f, "OpenFile({path:?})"),
            WorkEvent::OpenTaskFile(n) => write!(f, "OpenTaskFile({n})"),
            WorkEvent::Move(n, stage) => write!(f, "Move({n}, {stage:?})"),
            WorkEvent::SetAutostart(n, on) => write!(f, "SetAutostart({n}, {on})"),
            WorkEvent::Add(n, kind, text) => write!(f, "Add({n}, {kind:?}, {text:?})"),
            WorkEvent::Link { chat, task } => write!(f, "Link({chat:?}, {task})"),
            WorkEvent::Unlink(chat) => write!(f, "Unlink({chat:?})"),
            WorkEvent::PickChat(n) => write!(f, "PickChat({n})"),
            WorkEvent::NewTask => f.write_str("NewTask"),
            WorkEvent::Reveal(path) => write!(f, "Reveal({path:?})"),
            WorkEvent::CopyPath(path) => write!(f, "CopyPath({path:?})"),
            WorkEvent::OpenDiff { task, path } => write!(f, "OpenDiff({task}, {path:?})"),
            WorkEvent::OpenAllChanges(path) => write!(f, "OpenAllChanges({path:?})"),
            WorkEvent::FindIssues(path) => write!(f, "FindIssues({path:?})"),
            WorkEvent::OpenWork => f.write_str("OpenWork"),
            WorkEvent::GroupsChanged => f.write_str("GroupsChanged"),
            WorkEvent::Selected(n) => write!(f, "Selected({n})"),
            WorkEvent::ShowDocument(path) => write!(f, "ShowDocument({path:?})"),
            WorkEvent::OpenTask(n) => write!(f, "OpenTask({n})"),
            WorkEvent::ShowTask(n, focus) => write!(f, "ShowTask({n}, {focus})"),
            WorkEvent::SetRole(n, role, agent) => write!(f, "SetRole({n}, {role:?}, {agent:?})"),
            WorkEvent::Arrange {
                task,
                stage,
                column,
                places,
            } => write!(f, "Arrange({task}, {stage:?}, {column:?} of {places:?})"),
            WorkEvent::CannotMove(why) => write!(f, "CannotMove({why:?})"),
            WorkEvent::NewTaskIn(stage) => write!(f, "NewTaskIn({stage:?})"),
            WorkEvent::PickLooseChat => f.write_str("PickLooseChat"),
            WorkEvent::OpenBoard => f.write_str("OpenBoard"),
            WorkEvent::BoardChanged => f.write_str("BoardChanged"),
            WorkEvent::ApprovePlan(n) => write!(f, "ApprovePlan({n})"),
            WorkEvent::SetMachine(n, machine) => write!(f, "SetMachine({n}, {machine:?})"),
            WorkEvent::MoveTask(n, machine) => write!(f, "MoveTask({n}, {machine:?})"),
            WorkEvent::RetryMove(n) => write!(f, "RetryMove({n})"),
            WorkEvent::FixTask(n) => write!(f, "FixTask({n})"),
            WorkEvent::OpenFixer(n) => write!(f, "OpenFixer({n})"),
            WorkEvent::RetryStep(n) => write!(f, "RetryStep({n})"),
            WorkEvent::KeepHere(n) => write!(f, "KeepHere({n})"),
            WorkEvent::BackToResearch(n, text) => write!(f, "BackToResearch({n}, {text:?})"),
            WorkEvent::MergeTask(n) => write!(f, "MergeTask({n})"),
            WorkEvent::SendBack(n, text) => write!(f, "SendBack({n}, {text:?})"),
            WorkEvent::SetEvery(n, every) => write!(f, "SetEvery({n}, {every:?})"),
            WorkEvent::SetGate(n, gate) => write!(f, "SetGate({n}, {gate:?})"),
            WorkEvent::RunNow(n) => write!(f, "RunNow({n})"),
            WorkEvent::PauseSchedule(n, on) => write!(f, "PauseSchedule({n}, {on})"),
            WorkEvent::OpenSetting(key) => write!(f, "OpenSetting({key})"),
            WorkEvent::SetRoleSetting(key, agent) => {
                write!(f, "SetRoleSetting({key}, {agent:?})")
            }
            WorkEvent::StartLoop(n, check, rounds) => {
                write!(f, "StartLoop({n}, {check:?}, {rounds})")
            }
            WorkEvent::SetLoopRounds(n, rounds) => write!(f, "SetLoopRounds({n}, {rounds})"),
            WorkEvent::TurnLoopOff(n) => write!(f, "TurnLoopOff({n})"),
            WorkEvent::CheckNow(n) => write!(f, "CheckNow({n})"),
            WorkEvent::StartTask(n) => write!(f, "StartTask({n})"),
            WorkEvent::StopTask(n) => write!(f, "StopTask({n})"),
            WorkEvent::KeepLesson(n, line) => write!(f, "KeepLesson({n}, {line:?})"),
            WorkEvent::SkipLesson(n, line) => write!(f, "SkipLesson({n}, {line:?})"),
            WorkEvent::FindingToTask(n, text) => write!(f, "FindingToTask({n}, {text:?})"),
            WorkEvent::TakeFromYouTrack => write!(f, "TakeFromYouTrack"),
            WorkEvent::UpdateIssue(n) => write!(f, "UpdateIssue({n})"),
            WorkEvent::Worktree(n, action) => write!(f, "Worktree({n}, {action:?})"),
        }
    }
}

/// How long the first load shows nothing before a spinner says "Reading tasks…".
pub const SPINNER_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

/// Where the list stands while the tasks are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Loading {
    /// Read: the snapshot is the project's.
    #[default]
    Ready,
    /// The first read is on, for less than [`SPINNER_DELAY`]: nothing shows yet.
    Quiet,
    /// The first read takes longer: a spinner says so.
    Spinner,
}

/// What a running chat's row end says: the time since its turn started.
pub fn since(started: Option<SystemTime>, now: SystemTime) -> Option<std::time::Duration> {
    started.and_then(|s| now.duration_since(s).ok())
}

/// A chat's agent, for the panel's Agent property and a running row.
pub fn agent_of(rows: &[&Row]) -> Option<Agent> {
    // Not that of a chat one of them started.
    let own = || rows.iter().filter(|row| !started_by_one_of(row, rows));
    own()
        .find(|row| row.state == Some(State::Working) || row.state == Some(State::NeedsYou))
        .or_else(|| own().next())
        .map(|row| row.agent)
}

/// The start, in UTC, of the day `YYYY-MM-DD` (Howard Hinnant's `days_from_civil`); `None`
/// for anything else.
pub fn day_start(text: &str) -> Option<SystemTime> {
    let mut parts = text.trim().splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = u64::try_from(days.checked_mul(86_400)?).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(seconds))
}

/// A file's age, in a few characters, as the list says a past chat's.
pub(crate) fn list_age(
    modified: SystemTime,
    now: SystemTime,
    locale: glint_l10n::Locale,
) -> String {
    age::age(modified, now, locale)
}
