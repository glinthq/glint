//! A chat in a git worktree of its own. A blank chat picks where it will work, Local or Worktree,
//! in the menu after the model's; a Worktree chat's worktree is made when its first message is
//! sent, and the agent starts in it. Then that menu names the branch, and the chat's row in Chats
//! opens, reveals, copies and removes the worktree; a bar above the field says what the chat
//! changed, with Review and Merge; and the merge, conflict and removal cards sit above the field,
//! as the sign-in card does.
//!
//! The git work is `glint_project::git::{worktree, merge}`, run in the background. Pull Request
//! stands beside Merge (`super::pull_request`).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use glint_agent::history::SessionSummary;
use glint_agent::remote_chat::Over;
use glint_agent::{ChatWorktree, EntryId, Level};
use glint_kit::button::Button;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::input::Input;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::shimmer::ShimmerText;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::tr;
use glint_project::git::merge::{self, AnywayOutcome, MergeBase, MergeOutcome, Obstacle, Preview};
use glint_project::git::worktree::{
    self as git_worktree, Created, Loss, StartPoint, WorktreeError, WorktreeSettings, short_id,
};
use glint_project::git::{GitOptions, Head, Repository};
use glint_settings::settings::MachineSettings;
use glint_tools::errors::in_git_words;
use glint_ui::Says as _;
use glint_ui::menu::described;
use glint_ui::{IconName, icon};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Task,
    WeakEntity, Window, div, px,
};

use super::branch::{At, ChatBranch, Unread};
use super::machine_chat::{WhereLine, use_here};
use super::machine_work::RemovalThere;
use super::paired::Origin;
use super::{AgentEvent, AgentView, rewind};

/// Why Merge and Remove wait while the worktree's setup runs.
const SETTING_UP: &str = "The worktree is being set up.";

/// How often the changes bar may be read again while the agent works.
const BAR_EVERY: Duration = Duration::from_secs(1);

/// The same for a worktree on another machine: each read goes over the network.
const BAR_EVERY_THERE: Duration = Duration::from_secs(5);

/// How long after a read that got no answer from the other machine it is asked again.
const BAR_AFTER_SILENCE: Duration = Duration::from_secs(30);

/// Where a chat works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// In the project folder.
    #[default]
    Local,
    /// In a git worktree of its own.
    Worktree,
    /// Several agents, each in a worktree of its own. Only asked for ([`AgentView::start_in`],
    /// "Agent: New Chat with Several Agents"): a chat's [`AgentView::place`] is Worktree then.
    Several,
    /// On a machine paired by code, in a worktree there.
    Machine,
}

/// How a chat's worktree is made: the `glint.agent.worktree*` settings and how git runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeOptions {
    /// Where worktrees go and what their branches are called.
    pub settings: WorktreeSettings,
    /// How git is started (the project's: its environment, whether it is trusted).
    pub git: GitOptions,
    /// `glint.agent.worktreeSetup`: `None` reads other tools' files.
    pub setup: Option<glint_settings::settings::worktree_setup::WorktreeCommands>,
    /// `glint.agent.worktreeCleanup`.
    pub cleanup: Option<glint_settings::settings::worktree_setup::WorktreeCommands>,
    /// `glint.agent.worktreeSharedFolders`, relative to the repository.
    pub shared_folders: Vec<String>,
    /// `glint.machines`: where else a chat can work.
    pub machines: Vec<MachineSettings>,
    /// `glint.agent.machine`: the id of the machine a new chat goes to; empty, and it works here.
    pub machine: String,
}

/// The worktree a chat works in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeInfo {
    /// The project the worktree is of.
    pub project: PathBuf,
    /// The worktree's own folder.
    pub path: PathBuf,
    /// The chat's folder in it.
    pub cwd: PathBuf,
    /// Its branch (or short commit, for a detached worktree Glint did not make).
    pub branch: String,
    /// Where its merge goes and where it started.
    pub base: MergeBase,
    /// Glint made it (it has Glint's record): only then can Glint remove it.
    pub made_by_glint: bool,
}

impl WorktreeInfo {
    /// The worktree's name: its folder's.
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The branch its merge goes into, as a person reads it.
    pub fn base_label(&self) -> String {
        match &self.base.branch {
            Some(branch) => branch.clone(),
            None => short_id(&self.base.commit).to_owned(),
        }
    }

    /// The worktree as the agent is told of it.
    pub fn chat_worktree(&self) -> ChatWorktree {
        ChatWorktree {
            path: self.cwd.clone(),
            branch: self.branch.clone(),
        }
    }
}

/// What a chat's worktree is like, read from disk: Glint's record, or the project's
/// checked-out branch for one Glint did not make. `None`: the folder is no worktree.
pub fn read_worktree(project: &Path, cwd: &Path, options: &GitOptions) -> Option<WorktreeInfo> {
    let repo = Repository::discover_with(cwd, options.clone()).ok()??;
    let path = repo.work_dir().to_path_buf();
    // The main checkout is no linked worktree.
    if repo.git_dir() == repo.common_dir() {
        return None;
    }
    let head = repo.head().ok()?;
    let branch = match &head {
        Head::Branch { name, .. } | Head::Unborn { name } => name.clone(),
        Head::Detached { oid } => short_id(oid).to_owned(),
    };
    let record = git_worktree::record_of(&path, options);
    let made_by_glint = record.is_some();
    let base = match record {
        Some(record) => MergeBase {
            branch: record.base_branch,
            commit: record.base_commit,
        },
        // Merge goes into the branch the project has checked out.
        None => {
            let project_repo = Repository::discover_with(project, options.clone()).ok()??;
            match project_repo.head().ok()? {
                Head::Branch { name, oid } => MergeBase {
                    branch: Some(name),
                    commit: oid,
                },
                Head::Detached { oid } => MergeBase {
                    branch: None,
                    commit: oid,
                },
                Head::Unborn { .. } => return None,
            }
        }
    };
    Some(WorktreeInfo {
        project: project.to_path_buf(),
        path,
        cwd: cwd.to_path_buf(),
        branch,
        base,
        made_by_glint,
    })
}

/// Whether a worktree could be made for the project now: where it would start, or why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartState {
    /// Not read yet.
    Unknown,
    /// It would start here.
    Ready(StartPoint),
    /// It cannot: why, in the words the menu shows.
    Unavailable(String),
}

/// How a chat's worktree ended: the field gives way to a note with New Chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Removed from this chat, or with a past chat of it.
    Removed,
    /// Its folder is not there any more.
    Gone(String),
    /// The chat went on in another agent, named here, which took its worktree.
    Continued(String),
    /// Removed here while the machine it is on did not answer: its folder is still there.
    LeftThere {
        /// The machine's name.
        machine: String,
        /// The folder there.
        folder: String,
    },
}

impl Ended {
    /// What the chat says in place of its field.
    pub fn text(&self) -> String {
        match self {
            Ended::Removed => "This chat's worktree was removed.".to_owned(),
            Ended::Gone(path) => format!("This chat's worktree is gone: {path}"),
            Ended::Continued(agent) => format!("This chat continues in {agent}."),
            Ended::LeftThere { machine, folder } => {
                format!("This chat's worktree was left on {machine}: {folder}")
            }
        }
    }
}

/// A card above the field about the chat's worktree.
pub(super) enum Card {
    /// Merge into the base: what goes, a commit message when something is uncommitted,
    /// and what stands in the way.
    Merge {
        preview: Option<Preview>,
        message: Entity<InputState>,
        merging: bool,
        /// Why the last Merge (or Switch) did not go, in git's words.
        error: Option<String>,
    },
    /// The base changed the same files: nothing was merged.
    Conflicts {
        files: Vec<PathBuf>,
        /// The merge card's message field, for the card that opens again after Resolve
        /// in Chat.
        message: Entity<InputState>,
    },
    /// Merge Anyway left git's conflicts in the project.
    Unresolved { files: Vec<PathBuf> },
    /// Open a pull request, or push to the open one.
    PullRequest(Box<super::pull_request::PullCard>),
    /// Merge the pull request on GitHub, now or when its checks pass.
    MergePullRequest(Box<super::checks::MergeCard>),
    /// Remove the worktree: what would be lost. `trash`: the past chat it is removed with (its
    /// conversation goes to the Trash or is archived too).
    Remove {
        worktree: Box<WorktreeInfo>,
        loss: Loss,
        trash: Option<Box<SessionSummary>>,
        error: Option<String>,
    },
    /// Remove the worktree on another machine.
    RemoveThere(Box<RemovalThere>),
}

/// What a note in the thread about the worktree is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Note {
    /// Being made (it shimmers).
    Creating,
    /// Made: a click reveals the folder.
    Created(PathBuf),
    /// Made on another machine: there is no folder here to reveal.
    CreatedThere,
    /// git refused, or the other machine did.
    Failed,
    /// Merged: a click shows the commit.
    Merged { commit: String },
    /// Opened a pull request, or pushed to one: a click opens it on GitHub.
    PullRequest { url: String },
    /// The worktree's setup: drawn as a step of its own.
    Setup,
}

/// A card's text, as tests read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeCardText {
    /// The title.
    pub title: String,
    /// The lines under it.
    pub lines: Vec<String>,
    /// The buttons, primary first; a dimmed one ends with " (dimmed)".
    pub buttons: Vec<String>,
}

/// A row of the Local / Worktree menu, or something that can be done with the worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    /// What it says.
    pub label: String,
    /// The line under it (the Local / Worktree menu's).
    pub description: String,
    /// Ticked at the right.
    pub ticked: bool,
    /// Why it cannot act now: it is dimmed, and this shows on hover.
    pub dimmed: Option<String>,
    /// It removes something (in the error color).
    pub destructive: bool,
}

/// A message shown in the thread that waits for the chat's worktree (or its setup).
pub(super) struct Waiting {
    pub(super) text: String,
    pub(super) attachments: Vec<glint_agent::Attachment>,
    pub(super) shown: EntryId,
}

/// The messages waiting while the chat's worktree is made: the first, which makes it,
/// and any sent before git answered. They go in order once the worktree is there.
pub(super) struct Pending {
    pub(super) messages: Vec<Waiting>,
    pub(super) note: EntryId,
    /// The name of the machine it is made on, when it is another one.
    pub(super) there: Option<String>,
}

/// Everything a chat knows about its worktree.
#[derive(Default)]
pub(super) struct WorktreeChat {
    /// `glint.agent.worktree`: what a new chat starts with.
    pub(super) kept: Place,
    /// What this blank chat picked (`None`: as kept).
    pub(super) picked: Option<Place>,
    /// How worktrees are made.
    pub(super) options: WorktreeOptions,
    pub(super) start: Option<StartState>,
    pub(super) worktree: Option<WorktreeInfo>,
    pub(super) pending: Option<Pending>,
    /// What differs from the base, for the bar (and the merge card's first line).
    pub(super) preview: Option<Preview>,
    pub(super) card: Option<Card>,
    /// The agent writing the card's commit message, while it does.
    pub(super) message_writer: glint_git_ui::git::write_message::Writer,
    pub(super) ended: Option<Ended>,
    /// The thread's notes about the worktree, by entry.
    pub(super) notes: std::collections::HashMap<EntryId, Note>,
    /// When the bar was last read, and whether another read is due.
    read_at: Option<Instant>,
    read_due: bool,
    /// The thread's revision the bar was read for.
    seen_revision: u64,
    /// After Resolve in Chat: the merge card opens again when the turn ends, with this
    /// message field.
    recheck_after_turn: Option<Entity<InputState>>,
    _start_task: Option<Task<()>>,
    /// Where a worktree would start is being read: a Several Agents request waits for it, so every
    /// run starts from the commit the note named.
    pub(super) start_reading: bool,
    _read_task: Option<Task<()>>,
    /// The next read of the bar, at most once a second while the agent works.
    _bar_timer: Option<Task<()>>,
    /// While its removal runs: nothing merges meanwhile.
    pub(super) removing: bool,
    /// While a merge (or Merge Anyway) runs, whatever its card shows or if it was closed:
    /// nothing removes the worktree or merges again meanwhile.
    merge_running: bool,
    /// The merge's jobs (Merge, Switch to the base, Merge Anyway) and the check after
    /// Merge Anyway, each in a slot of its own. Removals run detached: one never drops
    /// another's result, and a chat that closes meanwhile just misses it.
    _merge_task: Option<Task<()>>,
    _check_task: Option<Task<()>>,
    _create_task: Option<Task<()>>,
    /// The branch's pull request.
    pub(super) pull: super::pull_request::PullChat,
}

/// `files` named as a sentence does: "a.rs", "a.rs and b.rs", "a.rs, b.rs and c.rs".
pub fn and_list(files: &[PathBuf]) -> String {
    let names: Vec<String> = files.iter().map(|path| merge::path_text(path)).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `files` with commas, as the cards list them.
fn comma_list(files: &[PathBuf]) -> String {
    files
        .iter()
        .map(|path| merge::path_text(path))
        .collect::<Vec<_>>()
        .join(", ")
}

/// "3 files changed +42 −7", from a preview.
pub fn changes_text(preview: &Preview) -> String {
    let (added, removed) = preview.line_totals();
    let files = preview.files.len();
    format!(
        "{files} file{} changed +{added} −{removed}",
        if files == 1 { "" } else { "s" }
    )
}

/// What Resolve in Chat sends, as the person's message.
pub fn resolve_message(base: &str, files: &[PathBuf]) -> String {
    format!(
        "Merge {base} into this branch and resolve the conflicts in {}, then commit the result.",
        and_list(files)
    )
}

/// The removal question's text.
pub fn removal_text(worktree: &WorktreeInfo, loss: &Loss) -> String {
    let copied = ", with the files copied from .worktreeinclude";
    removal_words(&worktree.branch, loss, copied)
}

/// [`removal_text`] of the worktree of `branch`; `copied` says which other files are lost.
pub(super) fn removal_words(branch: &str, loss: &Loss, copied: &str) -> String {
    let mut text = format!("Remove the worktree {branch}?");
    let files = loss.uncommitted.len();
    if files > 0 {
        text.push_str(&format!(
            " {files} changed file{} that {} not committed will be lost{copied}.",
            if files == 1 { "" } else { "s" },
            if files == 1 { "is" } else { "are" }
        ));
    }
    if loss.unmerged_commits > 0 {
        let commits = loss.unmerged_commits;
        text.push_str(&format!(
            " {commits} commit{} not merged into {} stay{} on the branch {branch}.",
            if commits == 1 { "" } else { "s" },
            loss.base,
            if commits == 1 { "s" } else { "" },
        ));
    }
    text
}

impl AgentView {
    // ----- settings -----

    /// How worktrees are made, and `glint.agent.worktree`: what a new chat starts with.
    /// A blank chat that has not picked takes the kept choice.
    pub fn set_worktree_options(
        &mut self,
        options: WorktreeOptions,
        kept: Place,
        cx: &mut Context<Self>,
    ) {
        let changed = self.worktree.options != options;
        self.worktree.options = options;
        self.worktree.kept = kept;
        if changed || self.worktree.start.is_none() {
            self.read_start_point(cx);
        }
        if changed {
            self.read_known_setup(cx);
        }
        self.watch_machines(cx);
        cx.notify();
    }

    /// Starts this blank chat with `place` picked, leaving the kept choice as it is
    /// (New Chat from a Worktree chat, "Agent: New Chat in a Worktree").
    pub fn start_in(&mut self, place: Place, cx: &mut Context<Self>) {
        if place == Place::Several {
            self.pick_runs(cx);
            return;
        }
        match place {
            Place::Machine => self.pick_some_machine(cx),
            _ => self.worktree.picked = Some(place),
        }
        if self.worktree.start.is_none() {
            self.read_start_point(cx);
        }
        self.watch_machines(cx);
        cx.notify();
    }

    /// Where this chat works, or will: its worktree's, or the pick of a blank chat. A
    /// blank chat in a folder where no worktree can be made works locally.
    pub fn place(&self) -> Place {
        if self.works_there() || self.starts_there() || self.goes_there() {
            return Place::Machine;
        }
        if self.worktree.worktree.is_some() || self.worktree.pending.is_some() {
            return Place::Worktree;
        }
        // A project's main chat works in its folder, and hands out what needs a worktree.
        // A task's chat on another machine has its folder there.
        if !self.holds_nothing() || self.is_main_chat() || self.session.remote().is_some() {
            return Place::Local;
        }
        let wanted = self.worktree.picked.unwrap_or(self.worktree.kept);
        match &self.worktree.start {
            Some(StartState::Unavailable(_)) => Place::Local,
            // The machine that was picked is none of Glint's any more.
            _ if wanted == Place::Machine => self.worktree.kept,
            _ => wanted,
        }
    }

    /// A blank chat sent something about the project's own folder (Find Issues) starts there, not
    /// in a worktree its first message would make. The place kept for the next chat stays as the
    /// person chose it.
    pub(super) fn start_in_project(&mut self) {
        if self.holds_nothing() && !self.has_worktree() {
            self.worktree.picked = Some(Place::Local);
        }
    }

    /// Whether the chat works in a worktree, here or on another machine, or is making it.
    pub(super) fn has_worktree(&self) -> bool {
        self.worktree.worktree.is_some() || self.worktree.pending.is_some() || self.works_there()
    }

    /// The chat's worktree, once it has one.
    pub fn chat_worktree(&self) -> Option<&WorktreeInfo> {
        self.worktree.worktree.as_ref()
    }

    /// How the chat's worktree ended, if it did.
    pub fn worktree_ended(&self) -> Option<&Ended> {
        self.worktree.ended.as_ref()
    }

    /// The chat's first message waits for its worktree to be made.
    pub(super) fn worktree_pending(&self) -> bool {
        self.worktree.pending.is_some()
    }

    /// The project's folder (a worktree chat's project too).
    pub(super) fn project_root(&self) -> PathBuf {
        self.root
            .clone()
            .unwrap_or_else(|| self.session.cwd().to_path_buf())
    }

    /// Reads where a worktree would start, in the background.
    pub(super) fn read_start_point(&mut self, cx: &mut Context<Self>) {
        // A chat with no folder works in the home folder, which may be a repository of its
        // own (dotfiles), and no project of the chat's: it reads none there and stays Local,
        // so it makes no worktree of the home folder and runs none of its hooks.
        if self.root.is_none() {
            self.worktree._start_task = None;
            self.worktree.start = Some(StartState::Unavailable(
                WorktreeError::NotARepository.to_string(),
            ));
            return;
        }
        let project = self.project_root();
        let git = self.worktree.options.git.clone();
        let machines = !self.worktree.options.machines.is_empty();
        let read = cx.background_spawn(async move {
            let start = git_worktree::start_point(&project, &git);
            // What `origin` has matters only where a chat can go to another machine.
            (start, machines.then(|| Origin::read(&project, &git)))
        });
        self.worktree.start_reading = true;
        self.worktree._start_task = Some(cx.spawn(async move |this, cx| {
            let (read, origin) = read.await;
            this.update(cx, |this, cx| {
                this.worktree.start_reading = false;
                this.machine.origin = origin.unwrap_or_default();
                this.look_for_attached(cx);
                this.worktree.start = Some(match read {
                    Ok(point) => StartState::Ready(point),
                    // Only these keep a chat from a worktree; any other trouble reading
                    // git leaves Worktree as picked, and making one says what git says.
                    Err(err @ (WorktreeError::NotARepository | WorktreeError::NoCommitYet)) => {
                        StartState::Unavailable(err.to_string())
                    }
                    Err(err) => {
                        log::debug!("worktree: where it would start: {err}");
                        StartState::Unknown
                    }
                });
                this.release_held_runs(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The project's git changed (a commit, a switch, a change of status): the start
    /// note, the bar and the merge card are read again.
    pub fn git_changed(&mut self, cx: &mut Context<Self>) {
        if self.holds_nothing() && !self.has_worktree() {
            self.read_start_point(cx);
        }
        if self.worktree.worktree.is_some() {
            self.read_worktree_state(cx);
        }
        self.read_work_again(cx);
        if let Some(Card::Unresolved { .. }) = &self.worktree.card {
            self.check_unresolved(cx);
        }
    }

    // ----- the Local / Worktree menu -----

    /// The button's text: Local or Worktree for a blank chat; once it has a conversation,
    /// where it works ("Local", the branch, or the other machine its agent runs on).
    pub fn where_label(&self) -> String {
        let machine = (self.machine_name().or_else(|| self.wanted_name())).map(str::to_owned);
        if let Some(name) = machine.or_else(|| {
            self.worktree
                .worktree
                .as_ref()
                .map(|worktree| worktree.name())
        }) {
            // Cut, so Send stays in a narrow panel (the menu says it whole).
            const MAX: usize = 16;
            return if name.chars().count() > MAX {
                let cut: String = name.chars().take(MAX - 1).collect();
                format!("{}…", cut.trim_end_matches('-'))
            } else {
                name
            };
        }
        match self.place() {
            Place::Local => glint_l10n::en!("Local").to_owned(),
            Place::Worktree if self.several_picked() => {
                glint_l10n::en!("Several Agents").to_owned()
            }
            Place::Worktree | Place::Several => glint_l10n::en!("Worktree").to_owned(),
            Place::Machine => self.wanted_name().unwrap_or_default().to_owned(),
        }
    }

    /// The menu's rows. A blank chat picks; a started one only says where it works.
    pub fn where_rows(&self) -> Vec<MenuRow> {
        if let Some(machine) = self.machine_name() {
            return vec![MenuRow {
                label: machine.to_owned(),
                description: glint_l10n::en!("The agent works on this other machine.").to_owned(),
                ticked: true,
                dimmed: None,
                destructive: false,
            }];
        }
        let started = !self.holds_nothing() || self.worktree.worktree.is_some();
        if started {
            let (label, description) = match &self.worktree.worktree {
                Some(worktree) => (
                    worktree.branch.clone(),
                    format!("Works on its own branch in {}.", worktree.path.display()),
                ),
                None => (
                    glint_l10n::en!("Local").to_owned(),
                    glint_l10n::en!("Works in the project folder.").to_owned(),
                ),
            };
            return vec![MenuRow {
                label,
                description,
                ticked: true,
                dimmed: None,
                destructive: false,
            }];
        }
        let place = self.place();
        let unavailable = match &self.worktree.start {
            Some(StartState::Unavailable(reason)) => Some(reason.clone()),
            _ => None,
        };
        vec![
            MenuRow {
                label: glint_l10n::en!("Local").to_owned(),
                description: glint_l10n::en!("Works in the project folder.").to_owned(),
                ticked: place == Place::Local,
                dimmed: None,
                destructive: false,
            },
            MenuRow {
                label: glint_l10n::en!("Worktree").to_owned(),
                description: glint_l10n::en!(
                    "Works on its own branch in a copy of the project. You review and merge it."
                )
                .to_owned(),
                ticked: place == Place::Worktree && !self.several_picked(),
                dimmed: unavailable.clone(),
                destructive: false,
            },
            // The same first message to several agents, each in a worktree.
            MenuRow {
                label: glint_l10n::en!("Several Agents").to_owned(),
                description: glint_l10n::en!(
                    "Each agent works on its own branch. You compare and merge one."
                )
                .to_owned(),
                ticked: self.several_picked(),
                dimmed: unavailable,
                destructive: false,
            },
        ]
    }

    /// The person picked a row: the chat starts there, and the choice is kept for the
    /// next chat (`glint.agent.worktree`, written by the host).
    pub fn pick_place(&mut self, place: Place, cx: &mut Context<Self>) {
        if !self.holds_nothing() || self.has_worktree() {
            return;
        }
        if place == Place::Worktree
            && matches!(self.worktree.start, Some(StartState::Unavailable(_)))
        {
            return;
        }
        self.worktree.picked = Some(place);
        self.worktree.kept = place;
        // A pick here is the end of the machine kept.
        self.worktree.options.machine.clear();
        self.unpick_runs();
        self.look_for_attached(cx);
        cx.emit(AgentEvent::PlacePicked {
            worktree: place == Place::Worktree,
        });
        cx.notify();
    }

    /// Under the field of a blank Worktree chat, in faint text: where it will start.
    pub fn start_note(&self) -> Option<String> {
        if self.place() != Place::Worktree
            || self.worktree.worktree.is_some()
            || !self.holds_nothing()
        {
            return None;
        }
        let Some(StartState::Ready(point)) = &self.worktree.start else {
            return None;
        };
        let mut note = match &point.branch {
            Some(branch) => format!("Starts from {branch} at {}", short_id(&point.commit)),
            None => format!("Starts from {}", short_id(&point.commit)),
        };
        if point.uncommitted > 0 {
            note.push_str(&format!(
                " · {} uncommitted change{} stay{} in the project",
                point.uncommitted,
                if point.uncommitted == 1 { "" } else { "s" },
                if point.uncommitted == 1 { "s" } else { "" }
            ));
        }
        Some(note)
    }

    // ----- making the worktree -----

    /// Sends the first message of a Worktree chat: its worktree is made first, and the
    /// agent starts in it. A message sent while it is made waits for it too: no agent
    /// starts in the project meanwhile. `false`: nothing to make, the message goes as
    /// usual.
    pub(super) fn send_in_worktree(
        &mut self,
        text: &str,
        attachments: Vec<glint_agent::Attachment>,
        cx: &mut Context<Self>,
    ) -> bool {
        // The worktree is made but its setup runs (or waits for the person): the message waits for
        // it, as the first one does.
        if self.worktree.pending.is_none() && self.wait_for_setup(text, attachments.clone(), cx) {
            return true;
        }
        if self.worktree.pending.is_some() {
            let shown = self.session.show_message(text, &attachments);
            if let Some(pending) = &mut self.worktree.pending {
                pending.messages.push(Waiting {
                    text: text.to_owned(),
                    attachments,
                    shown,
                });
            }
            cx.notify();
            return true;
        }
        if self.goes_there() {
            self.start_there(text, attachments, cx);
            return true;
        }
        if self.place() != Place::Worktree || self.worktree.worktree.is_some() {
            return false;
        }
        // Several agents' request waits for where the runs start.
        if self.hold_runs(text, &attachments) {
            cx.notify();
            return true;
        }
        // One run of several: its name ends in the agent, from the group's commit.
        let run = self.begin_runs(text, &attachments, cx);
        let shown = self.session.show_message(text, &attachments);
        let note = self
            .session
            .push_note(Level::Info, "Creating the worktree…");
        self.worktree.notes.insert(note, Note::Creating);
        self.worktree.pending = Some(Pending {
            messages: vec![Waiting {
                text: text.to_owned(),
                attachments,
                shown,
            }],
            note,
            there: None,
        });
        let project = self.project_root();
        let options = self.worktree.options.clone();
        let message = text.to_owned();
        let locale = glint_ui::locale(cx);
        let made = cx.background_spawn(async move {
            use glint_settings::settings::worktree_setup as sources;
            let mut settings = options.settings.clone();
            // The shared folders: Orca's list, else the setting. A broken `orca.yaml` shares
            // nothing, and a note under the creation says why.
            let (folders, shared_error) =
                match sources::shared_folders(&options.shared_folders, &project, locale) {
                    Ok(folders) => (folders, None),
                    Err(error) => (Vec::new(), Some(error.message)),
                };
            settings.shared_folders = folders;
            let created = match &run {
                Some(run) => {
                    git_worktree::create_run(&project, &message, run, &settings, &options.git)?
                }
                None => git_worktree::create(&project, &message, &settings, &options.git)?,
            };
            let info = read_worktree(&project, &created.cwd, &options.git);
            // What to run in it before the agent starts, and whether the folder lets it run.
            let setup = sources::find_setup(
                options.setup.as_ref(),
                &created.cwd,
                &project,
                glint_platform::Platform::native(),
                locale,
            );
            let trusted = matches!(setup, Ok(None)) || glint_agent::acp::starts_in(&created.cwd);
            Ok::<_, WorktreeError>((created, info, setup, trusted, shared_error))
        });
        self.worktree._create_task = Some(cx.spawn(async move |this, cx| {
            let made = made.await;
            this.update(cx, |this, cx| this.worktree_made(made, cx))
                .ok();
        }));
        self.sync(cx);
        cx.notify();
        true
    }

    #[allow(clippy::type_complexity)]
    fn worktree_made(
        &mut self,
        made: Result<
            (
                Created,
                Option<WorktreeInfo>,
                Result<
                    Option<glint_settings::settings::worktree_setup::Setup>,
                    glint_settings::settings::worktree_setup::SetupError,
                >,
                bool,
                Option<String>,
            ),
            WorktreeError,
        >,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.worktree.pending.take() else {
            return;
        };
        match made {
            Ok((created, info, setup, trusted, shared_error)) => {
                let info = info.unwrap_or_else(|| WorktreeInfo {
                    project: self.project_root(),
                    path: created.path.clone(),
                    cwd: created.cwd.clone(),
                    branch: created.branch.clone(),
                    base: MergeBase {
                        branch: created.record.base_branch.clone(),
                        commit: created.record.base_commit.clone(),
                    },
                    made_by_glint: true,
                });
                let commit = short_id(&created.record.base_commit);
                // From a detached HEAD the base is the commit itself, named once.
                let from = match &created.record.base_branch {
                    Some(branch) => format!("{branch} at {commit}"),
                    None => commit.to_owned(),
                };
                self.session.set_note(
                    pending.note,
                    Level::Info,
                    format!("Created {} from {from}", created.branch),
                );
                self.worktree
                    .notes
                    .insert(pending.note, Note::Created(created.path.clone()));
                for failure in &created.copy_failures {
                    self.session.push_note(
                        Level::Error,
                        format!(
                            "Could not copy {} into the worktree: {}",
                            merge::path_text(&failure.path),
                            failure.error
                        ),
                    );
                }
                // The shared folders that could not be linked, or why none were. When `orca.yaml`
                // is the setup's source too, its red step says it once.
                let said_by_setup = |error: &String| {
                    setup
                        .as_ref()
                        .err()
                        .is_some_and(|failure| &failure.message == error)
                };
                if let Some(error) = shared_error.filter(|error| !said_by_setup(error)) {
                    self.session.push_note(Level::Error, error);
                }
                for not_shared in &created.not_shared {
                    self.session.push_note(Level::Info, not_shared.text());
                }
                // Nothing has run yet (every message waited), so the agent starts here.
                self.session
                    .set_folder(&info.cwd, Some(info.chat_worktree()));
                // `${workspaceFolder}` is the worktree now.
                self.refresh_mcp(cx);
                self.worktree.worktree = Some(info);
                // The setup runs first, and the messages wait for it. When they were taken back
                // meanwhile, nothing asks for it yet: it stands stopped, with its Retry, and the
                // next message waits for it.
                let wanted = !pending.messages.is_empty();
                if let Some(messages) = self.begin_setup(setup, trusted, pending.messages, cx) {
                    self.send_after_worktree(messages, cx);
                } else if !wanted && self.setup_running() {
                    self.stop_setup(cx);
                }
                self.read_worktree_state(cx);
                cx.emit(AgentEvent::TitleChanged);
            }
            Err(err) => {
                // Never Local by itself: the messages go back to the field, the chat
                // stays blank with Worktree picked: it must not quietly work in the
                // project's own folder when a worktree was asked for.
                self.waiting_to_field(pending.messages, cx);
                self.session.set_note(
                    pending.note,
                    Level::Error,
                    format!("Could not create the worktree: {err}"),
                );
                self.worktree.notes.insert(pending.note, Note::Failed);
            }
        }
        self.sync(cx);
        cx.notify();
    }

    /// Takes the messages that wait for the worktree to be made, or for its setup, back into
    /// the field: nothing goes to the agent then. `false`: none waits.
    pub(super) fn take_back_unsent(&mut self, cx: &mut Context<Self>) -> bool {
        let mut waiting = self.take_setup_messages();
        if let Some(pending) = &mut self.worktree.pending {
            waiting.append(&mut pending.messages);
        }
        if waiting.is_empty() {
            return false;
        }
        self.waiting_to_field(waiting, cx);
        self.sync(cx);
        cx.notify();
        true
    }

    /// Messages shown that never went: out of the thread, into the field.
    pub(super) fn waiting_to_field(&mut self, messages: Vec<Waiting>, cx: &mut Context<Self>) {
        for message in messages {
            self.session.remove_entry(message.shown);
            self.attachments.extend(message.attachments);
            self.back_to_field(&message.text, cx);
        }
    }

    /// Sends messages that waited for the worktree (or its setup), in order. As in a Local
    /// chat, an added agent not ready yet holds them (it shows its card, and downloads what
    /// it lacks).
    pub(super) fn send_after_worktree(&mut self, messages: Vec<Waiting>, cx: &mut Context<Self>) {
        let mut to_send = Vec::new();
        for message in messages {
            if self.hold_message(&message.text, message.attachments.clone(), cx) {
                self.session.remove_entry(message.shown);
            } else {
                to_send.push(rewind::Waiting {
                    shown: message.shown,
                    text: message.text,
                    attachments: message.attachments,
                });
            }
        }
        // They go once Glint took a snapshot of the worktree as its setup left it, which going back
        // to the first of them puts back.
        if !to_send.is_empty() {
            self.send_after_snapshot(to_send, false, cx);
        }
        self.sync(cx);
        cx.notify();
    }

    /// Moves this chat into the worktree at `folder` (a past chat of it, a chat coming back
    /// after a restart): the agent will work there, and the menu of its place, the bar and
    /// Merge are the worktree's. A folder that is gone keeps the conversation to read, and
    /// the field gives way to why.
    pub(super) fn enter_worktree(&mut self, folder: &Path, branch: &str, cx: &mut Context<Self>) {
        let project = self.project_root();
        let git = self.worktree.options.git.clone();
        match read_worktree(&project, folder, &git) {
            Some(info) => self.take_worktree(info, cx),
            None => {
                let shown = self.shown_path(folder);
                self.worktree.worktree = Some(WorktreeInfo {
                    project: project.clone(),
                    path: folder.to_path_buf(),
                    cwd: folder.to_path_buf(),
                    branch: branch.to_owned(),
                    base: MergeBase {
                        branch: None,
                        commit: String::new(),
                    },
                    made_by_glint: false,
                });
                self.worktree.ended = Some(Ended::Gone(shown));
            }
        }
        cx.notify();
    }

    /// Works in the worktree `info` from now on: another chat's that went on here, or this chat's
    /// own read back.
    pub(super) fn take_worktree(&mut self, info: WorktreeInfo, cx: &mut Context<Self>) {
        self.session
            .set_folder(&info.cwd, Some(info.chat_worktree()));
        // `${workspaceFolder}` is the worktree now.
        self.refresh_mcp(cx);
        self.worktree.worktree = Some(info);
        self.worktree.ended = None;
        self.read_worktree_state(cx);
        // Whether Run Worktree Setup has something to run.
        self.read_known_setup(cx);
        cx.notify();
    }

    /// Move to Trash (or Archive) of `summary`, a chat of a worktree: this one, or another of
    /// its project's. Glint's own worktree goes with it, asked first in this chat's card when
    /// something would be lost; one Glint did not make stays, and only the chat goes.
    pub fn trash_with_worktree(&mut self, summary: SessionSummary, cx: &mut Context<Self>) {
        if summary.machine.is_some() {
            return self.trash_there(summary, cx);
        }
        let project = self.project_root();
        let git = self.worktree.options.git.clone();
        let folder = summary.folder.clone();
        let read = cx.background_spawn(async move { read_worktree(&project, &folder, &git) });
        let task = cx.spawn(async move |this, cx| {
            let info = read.await;
            this.update(cx, |this, cx| match info {
                Some(info) if info.made_by_glint => this.ask_remove(info, Some(summary), cx),
                _ => this.trash_conversation(summary, cx),
            })
            .ok();
        });
        task.detach();
    }

    // ----- the bar, and what the chat changed -----

    /// The bar's text, while the worktree differs from its base.
    pub fn changes_bar(&self) -> Option<String> {
        if self.worktree.ended.is_some() {
            return None;
        }
        let preview = self.worktree.preview.as_ref()?;
        (!preview.files.is_empty()).then(|| changes_text(preview))
    }

    /// Reads what the worktree changed (the bar), and the merge card's state, in the
    /// background; a folder that is gone ends the chat's worktree.
    pub(super) fn read_worktree_state(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.chat_branch() else {
            return;
        };
        if !self.may_read_there(&branch) {
            return;
        }
        self.worktree.read_at = Some(Instant::now());
        self.worktree.read_due = false;
        // Auto-fix acts only on what git says for the thread as it is.
        let revision = self.session.thread().revision();
        self.worktree.pull.checks.state_read_starts();
        let git = self.worktree.options.git.clone();
        let read = cx.background_spawn({
            let branch = branch.clone();
            async move { branch.read(&git) }
        });
        self.worktree._read_task = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                match read {
                    Ok(state) => {
                        this.show_preview(state.preview);
                        this.machine.work = state.work;
                        this.look_for_attached(cx);
                        this.worktree.pull.checks.state_read_ends(Some(revision));
                        this.pull_publish_read(state.publish, cx);
                    }
                    Err(Unread::Gone) => {
                        this.worktree.pull.checks.state_read_ends(None);
                        this.worktree_gone(&branch);
                    }
                    // The bar stays as it was read last. A chat whose agent does not run hears
                    // nothing of the machine: it asks again itself.
                    Err(Unread::Away) => {
                        this.worktree.pull.checks.state_read_ends(None);
                        this.read_bar_after(BAR_AFTER_SILENCE, cx);
                    }
                    Err(Unread::Refused(error)) => {
                        this.worktree.pull.checks.state_read_ends(None);
                        log::debug!("worktree: {error}");
                    }
                }
                this.read_there_ends(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// What git says of the branch now, in the bar and in the merge card.
    pub(super) fn show_preview(&mut self, now: merge::Preview) {
        if let Some(Card::Merge { preview, .. }) = &mut self.worktree.card {
            *preview = Some(now.clone());
        }
        self.worktree.preview = Some(now);
    }

    /// Its folder is not there any more: the chat's worktree is over.
    fn worktree_gone(&mut self, branch: &ChatBranch) {
        if self.worktree.ended.is_some() {
            return;
        }
        let gone = match &branch.at {
            // Only git may have refused.
            At::Here(path) if path.exists() => return,
            At::Here(path) => self.shown_path(path),
            At::There(_) => return self.over_there(Over::Gone),
        };
        self.worktree.ended = Some(Ended::Gone(gone));
        self.worktree.card = None;
    }

    /// The thread changed: the bar is read again, at most once a second, and less often from
    /// another machine.
    pub(super) fn thread_changed(&mut self, cx: &mut Context<Self>) {
        if !self.has_branch() {
            return;
        }
        let revision = self.session.thread().revision();
        if revision == self.worktree.seen_revision {
            return;
        }
        self.worktree.seen_revision = revision;
        let every = match self.works_there() {
            true => BAR_EVERY_THERE,
            false => BAR_EVERY,
        };
        let recent = self.worktree.read_at.is_some_and(|at| at.elapsed() < every);
        if !recent {
            self.read_worktree_state(cx);
        } else if !self.worktree.read_due {
            self.read_bar_after(every, cx);
        }
    }

    /// Reads the bar after `wait`, unless it is read before.
    fn read_bar_after(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.worktree.read_due = true;
        self.worktree._bar_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                if this.worktree.read_due {
                    this.read_worktree_state(cx);
                }
            })
            .ok();
        }));
    }

    /// A turn ended: the bar is read again, and after Resolve in Chat the merge card
    /// opens again and checks again.
    pub(super) fn worktree_turn_ended(&mut self, cx: &mut Context<Self>) {
        if !self.has_branch() {
            return;
        }
        if let Some(message) = self.worktree.recheck_after_turn.take()
            && self.worktree.card.is_none()
        {
            self.worktree.card = Some(Card::Merge {
                preview: None,
                message,
                merging: self.worktree.merge_running,
                error: None,
            });
        }
        self.read_worktree_state(cx);
        self.pull_turn_ended(cx);
        cx.notify();
    }

    /// A path as the chat shows it: relative to the project when inside it.
    fn shown_path(&self, path: &Path) -> String {
        let root = self.project_root();
        match path.strip_prefix(&root) {
            Ok(rel) => merge::path_text(rel),
            Err(_) => path.display().to_string(),
        }
    }

    // ----- what can be done with the worktree -----

    /// Why Merge cannot act now, if it cannot.
    pub(super) fn merge_blocked(&self) -> Option<String> {
        if self.setup_running() || self.cleanup_pending() {
            return Some(SETTING_UP.to_owned());
        }
        if self.is_working() || self.worktree.pending.is_some() {
            return Some(format!(
                "Merge when {} is done.",
                self.session.agent().product()
            ));
        }
        if self.worktree.removing {
            return Some(glint_l10n::en!("The worktree is being removed.").to_owned());
        }
        if self.worktree.merge_running {
            return Some(glint_l10n::en!("A merge is running.").to_owned());
        }
        // Create or Push commits and pushes in the same worktree.
        if self.worktree.pull.running() {
            return Some("A push to GitHub is running.".to_owned());
        }
        self.machine_silent()
    }

    /// Why Remove Worktree… cannot act now, if it cannot: the menu of the chat's row in Chats
    /// and the merged pull request's bar say the same.
    pub(super) fn remove_blocked(&self) -> Option<String> {
        if !self.has_branch() {
            return None;
        }
        if self.worktree.ended.is_some() {
            return Some(glint_l10n::en!("The worktree is not there any more.").to_owned());
        }
        let worktree = self.worktree.worktree.as_ref();
        if worktree.is_some_and(|worktree| !worktree.made_by_glint) {
            Some(glint_l10n::en!("Made outside Glint. Remove it where it was made.").to_owned())
        } else if self.setup_running() || self.cleanup_pending() {
            Some(SETTING_UP.to_owned())
        } else if self.works_there() && self.session.remote().is_none() {
            Some(glint_l10n::en!("Its machine is no longer among Glint's machines.").to_owned())
        } else if self.session.thread().is_running() && self.session.machine_away().is_none() {
            // With its machine silent nobody knows when that is.
            Some(format!(
                "Remove when {} is done.",
                self.session.agent().product()
            ))
        } else if self.merging() {
            Some(glint_l10n::en!("Remove when the merge is done.").to_owned())
        } else if self.worktree.pull.running() {
            Some(glint_l10n::en!("Remove when the push to GitHub is done.").to_owned())
        } else {
            None
        }
    }

    /// Whether the merge card's Merge runs.
    pub(super) fn merging(&self) -> bool {
        self.worktree.merge_running
    }

    /// Whether the chat's first message waits for its worktree to be made.
    pub(super) fn has_pending_worktree(&self) -> bool {
        self.worktree.pending.is_some()
    }

    /// Why nothing else may act on the worktree now: it is being removed or merged, or its machine
    /// does not answer.
    pub(super) fn worktree_busy(&self) -> Option<String> {
        self.worktree_in_use().or_else(|| self.machine_silent())
    }

    /// Why the worktree cannot go now: it is being removed or merged.
    pub(super) fn worktree_in_use(&self) -> Option<String> {
        if self.worktree.removing {
            return Some(glint_l10n::en!("The worktree is being removed.").to_owned());
        }
        if self.worktree.merge_running {
            return Some(glint_l10n::en!("A merge is running.").to_owned());
        }
        None
    }

    /// What can be done with the worktree outside the chat, in the menu of the chat's row in
    /// Chats: Open in New Window, Reveal, Copy Path and Remove Worktree…. One that cannot act now
    /// is dimmed with its reason. `None` for a chat without a worktree.
    pub fn worktree_rows(&self, platform: glint_theme::Platform) -> Option<[MenuRow; 4]> {
        if !self.has_branch() {
            return None;
        }
        let ended = self
            .worktree
            .ended
            .as_ref()
            .map(|_| glint_l10n::en!("The worktree is not there any more.").to_owned());
        let row = |label: &str, dimmed: Option<String>, destructive: bool| MenuRow {
            label: label.to_owned(),
            description: String::new(),
            ticked: false,
            dimmed,
            destructive,
        };
        let remove_dimmed = ended.clone().or_else(|| self.remove_blocked());
        let not_here = match self.works_there() {
            true => Some(glint_l10n::en!("The folder is on another machine.").to_owned()),
            false => ended.clone(),
        };
        Some([
            row(
                glint_l10n::en!("Open in New Window"),
                not_here.clone(),
                false,
            ),
            row(platform.reveal_label(), not_here, false),
            row(glint_l10n::en!("Copy Path"), ended, false),
            row(glint_l10n::en!("Remove Worktree…"), remove_dimmed, true),
        ])
    }

    /// Opens a Changes tab bound to the worktree (the host makes it).
    pub fn review_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(worktree) = self.worktree.worktree.clone()
            && self.worktree.ended.is_none()
        {
            cx.emit(AgentEvent::ReviewWorktree { worktree });
        } else if self.worktree.ended.is_none()
            && let Some(work) = self.work_there()
        {
            cx.emit(AgentEvent::ReviewThere { work });
        }
    }

    /// Opens the worktree as a project of its own, in a new window (the host does).
    pub fn open_worktree_in_new_window(&mut self, cx: &mut Context<Self>) {
        if let Some(worktree) = &self.worktree.worktree
            && self.worktree.ended.is_none()
        {
            cx.emit(AgentEvent::OpenFolderInNewWindow {
                path: worktree.path.clone(),
            });
        }
    }

    /// Shows the worktree's folder in the system's file manager.
    pub fn reveal_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(worktree) = &self.worktree.worktree
            && self.worktree.ended.is_none()
        {
            cx.emit(AgentEvent::RevealPath {
                path: worktree.path.clone(),
            });
        }
    }

    /// Copies the worktree's folder.
    pub fn copy_worktree_path(&mut self, cx: &mut Context<Self>) {
        let path = match (&self.worktree.worktree, self.session.there()) {
            (Some(worktree), _) => worktree.path.display().to_string(),
            (None, Some(there)) => there.worktree.clone(),
            (None, None) => return,
        };
        cx.write_to_clipboard(ClipboardItem::new_string(path));
    }

    // ----- the commit message the agent writes -----

    /// The commit message field of the card in front: the Merge card's or the Pull Request
    /// card's.
    fn card_message_field(&self) -> Option<Entity<InputState>> {
        match &self.worktree.card {
            Some(Card::Merge { message, .. }) => Some(message.clone()),
            Some(Card::PullRequest(card)) => Some(card.message().clone()),
            _ => None,
        }
    }

    /// What the sparkle of the card's message field offers.
    pub fn card_message_offer(&self, cx: &App) -> glint_git_ui::git::write_message::Offer {
        let uncommitted = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.uncommitted);
        glint_git_ui::git::write_message::offer(
            &self.project_root(),
            uncommitted,
            !self.worktree.options.git.untrusted,
            cx,
        )
    }

    /// Whether the agent is writing the card's commit message.
    pub fn is_writing_card_message(&self) -> bool {
        self.worktree.message_writer.is_writing()
    }

    /// The sparkle of the Merge and Pull Request cards: has the agent write the commit
    /// message for the worktree's uncommitted changes; while it writes, stops it and leaves
    /// the field as it was.
    pub fn write_card_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use glint_git_ui::git::write_message::{self, Offer, Scope};
        if self.worktree.message_writer.stop() {
            cx.notify();
            return;
        }
        let Offer::Ready(author) = self.card_message_offer(cx) else {
            return;
        };
        let (Some(branch), Some(field)) = (self.chat_branch(), self.card_message_field()) else {
            return;
        };
        let git = self.worktree.options.git.clone();
        let (path, scope) = match (branch.at, &self.machine.work) {
            (At::Here(path), _) => (path, Scope::All),
            // What is not committed there is here as a commit.
            (At::There(_), Some(work)) => {
                let changes = Scope::Between(work.head.clone(), work.commit.clone());
                (branch.project, changes)
            }
            (At::There(_), None) => return,
        };
        let folder = path.clone();
        self.worktree.message_writer.start(
            author,
            folder,
            move || {
                Repository::discover_with(&path, git)
                    .map_err(in_git_words)?
                    .map(std::sync::Arc::new)
                    .context("The worktree is not there any more.")
            },
            scope,
            |this: &mut Self| &mut this.worktree.message_writer,
            |this, author, outcome, window, cx| match outcome {
                // Into the card in front now: it may have changed while the agent wrote.
                Ok(text) => {
                    if let Some(field) = this.card_message_field() {
                        write_message::fill_field!(field, text, true, window, cx);
                    }
                }
                Err(failure) => cx.emit(AgentEvent::MessageFailed {
                    author,
                    reason: failure.reason,
                    sign_in: failure.sign_in,
                }),
            },
            window,
            cx,
        );
        // The person's typing wins over the message being written.
        let watch = cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.worktree.message_writer.stop() {
                cx.notify();
            }
        });
        self.worktree.message_writer.watch(watch);
    }

    /// A card's commit message field, with the sparkle at its right end.
    pub(super) fn render_card_message(
        &self,
        field: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use glint_git_ui::git::write_message;
        let writing = self.worktree.message_writer.is_writing();
        let chat = cx.entity().downgrade();
        let sparkle = write_message::sparkle(
            "agent-worktree-write-message",
            &self.card_message_offer(cx),
            writing,
            move |window, cx| {
                chat.update(cx, |chat, cx| chat.write_card_message(window, cx))
                    .ok();
            },
            cx,
        );
        div()
            .id("agent-worktree-message")
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().flex_1().min_w_0().child(Input::new(field)))
            // Esc while it writes stops it; otherwise Esc is the field's.
            .capture_action(
                cx.listener(|this, _: &gpui_kit::base::input::Escape, _, cx| {
                    if this.worktree.message_writer.stop() {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .when(writing, |row| row.child(write_message::writing_label(cx)))
            .when_some(sparkle, |row, sparkle| row.child(sparkle))
            .into_any_element()
    }

    // ----- merging -----

    /// Opens the merge card (the bar's Merge, the command, the Changes tab's header). What
    /// stands in the way is read now and on each git change.
    pub fn open_merge_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_branch() || self.worktree.ended.is_some() {
            return;
        }
        let title = self.title().unwrap_or_default();
        let message = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Commit message"));
            state.set_value(title, window, cx);
            state
        });
        self.worktree.card = Some(Card::Merge {
            preview: self.worktree.preview.clone(),
            message,
            // Opened again while its merge runs: it shows that one.
            merging: self.worktree.merge_running,
            error: None,
        });
        self.read_worktree_state(cx);
        cx.notify();
    }

    /// The card's Merge: commits what is uncommitted, checks for conflicts, merges.
    pub fn merge_worktree(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.chat_branch() else {
            return;
        };
        if self.merge_blocked().is_some() {
            return;
        }
        let Some(Card::Merge {
            preview: Some(preview),
            message,
            merging,
            error,
        }) = &mut self.worktree.card
        else {
            return;
        };
        if !preview.obstacles.is_empty() || *merging {
            return;
        }
        let Some(base) = branch.base.branch.clone() else {
            return;
        };
        *merging = true;
        *error = None;
        self.worktree.merge_running = true;
        let text = message.read(cx).value().trim().to_string();
        let git = self.worktree.options.git.clone();
        let done = cx.background_spawn(async move { branch.merge(&git, &base, &text) });
        self.worktree._merge_task = Some(cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| this.merge_done(done, cx)).ok();
        }));
        cx.notify();
    }

    fn merge_done(&mut self, done: anyhow::Result<MergeOutcome>, cx: &mut Context<Self>) {
        self.worktree.merge_running = false;
        match done {
            Ok(MergeOutcome::Merged { commit }) => {
                if matches!(self.worktree.card, Some(Card::Merge { .. })) {
                    self.worktree.card = None;
                }
                self.note_merged(&commit);
                self.run_merged(cx);
            }
            Ok(MergeOutcome::Conflicts { files }) => match self.worktree.card.take() {
                Some(Card::Merge { message, .. }) => {
                    self.worktree.card = Some(Card::Conflicts { files, message });
                }
                // Its card was closed meanwhile: the outcome still says itself.
                other => {
                    self.worktree.card = other;
                    self.session.note_error(format!(
                        "Nothing was merged: conflicts in {}.",
                        and_list(&files)
                    ));
                }
            },
            Ok(MergeOutcome::NothingToMerge) => {
                if matches!(self.worktree.card, Some(Card::Merge { .. })) {
                    self.worktree.card = None;
                }
            }
            Err(failed) => {
                let message = failed.to_string();
                if let Some(Card::Merge { merging, error, .. }) = &mut self.worktree.card {
                    *merging = false;
                    *error = Some(message);
                } else {
                    self.session
                        .note_error(format!("The merge did not go: {message}"));
                }
            }
        }
        self.read_worktree_state(cx);
        self.sync(cx);
        cx.notify();
    }

    fn note_merged(&mut self, commit: &str) {
        let Some(branch) = self.chat_branch() else {
            return;
        };
        let text = format!(
            "Merged {} into {} · {}",
            branch.name,
            branch.base_label(),
            short_id(commit)
        );
        let note = self.session.push_note(Level::Info, text);
        self.worktree.notes.insert(
            note,
            Note::Merged {
                commit: commit.to_owned(),
            },
        );
    }

    /// The card's Switch to <base>: the project checks the base out (git's refusal, local
    /// changes in the way, shows its words).
    pub fn switch_to_base(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.chat_branch() else {
            return;
        };
        let Some(base) = branch.base.branch.clone() else {
            return;
        };
        let git = self.worktree.options.git.clone();
        let done = cx.background_spawn(async move {
            let project = Repository::discover_with(&branch.project, git)
                .map_err(in_git_words)?
                .context("The project is not a git repository.")?;
            project.switch_branch(&base).map_err(in_git_words)
        });
        self.worktree._merge_task = Some(cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                if let (Err(failed), Some(Card::Merge { error, .. })) =
                    (done, &mut this.worktree.card)
                {
                    *error = Some(failed.to_string());
                }
                this.read_worktree_state(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The conflict card's Resolve in Chat: the agent is asked, as the person, to merge
    /// the base into its branch and resolve the conflicts; the card checks again when the
    /// turn ends.
    pub fn resolve_in_chat(&mut self, cx: &mut Context<Self>) {
        let (Some(branch), Some(Card::Conflicts { files, message })) =
            (self.chat_branch(), &self.worktree.card)
        else {
            return;
        };
        if branch.far().is_some() {
            return self.resolve_there(branch, cx);
        }
        let text = resolve_message(&branch.base_label(), files);
        self.worktree.recheck_after_turn = Some(message.clone());
        self.worktree.card = None;
        self.send(&text, cx);
    }

    /// Asks the agent to resolve the conflicts of the card in front, whose base it knows as `base`.
    pub(super) fn ask_to_resolve(&mut self, base: &str, cx: &mut Context<Self>) {
        let Some(Card::Conflicts { files, message }) = &self.worktree.card else {
            return;
        };
        let text = resolve_message(base, files);
        self.worktree.recheck_after_turn = Some(message.clone());
        self.worktree.card = None;
        self.send(&text, cx);
    }

    /// The conflict card's Merge Anyway: git leaves its conflict markers in the project,
    /// and the card says to resolve them there.
    pub fn merge_anyway(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.chat_branch() else {
            return;
        };
        if !matches!(self.worktree.card, Some(Card::Conflicts { .. }))
            || self.worktree.removing
            || self.worktree.merge_running
        {
            return;
        }
        self.worktree.merge_running = true;
        let git = self.worktree.options.git.clone();
        let done = cx.background_spawn(async move { branch.merge_anyway(&git) });
        self.worktree._merge_task = Some(cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.worktree.merge_running = false;
                match done {
                    Ok(AnywayOutcome::Conflicted { files }) => {
                        this.worktree.card = Some(Card::Unresolved { files });
                    }
                    Ok(AnywayOutcome::Merged { commit }) => {
                        this.worktree.card = None;
                        this.note_merged(&commit);
                        this.run_merged(cx);
                    }
                    Ok(AnywayOutcome::NothingToMerge) => {
                        this.worktree.card = None;
                    }
                    Err(error) => {
                        this.session
                            .note_error(format!("Merge Anyway did not go: {error}"));
                    }
                }
                this.sync(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The card after Merge Anyway goes once the project's merge is committed or aborted.
    fn check_unresolved(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.chat_branch() else {
            return;
        };
        let git = self.worktree.options.git.clone();
        let read = cx.background_spawn(async move {
            Repository::discover_with(&branch.project, git)
                .ok()
                .flatten()
                .and_then(|project| merge::operation_in_progress(&project))
        });
        self.worktree._check_task = Some(cx.spawn(async move |this, cx| {
            let operation = read.await;
            this.update(cx, |this, cx| {
                if operation != Some(merge::Operation::Merge)
                    && matches!(this.worktree.card, Some(Card::Unresolved { .. }))
                {
                    this.worktree.card = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Closes the card (Cancel); nothing changes.
    pub fn cancel_worktree_card(&mut self, cx: &mut Context<Self>) {
        self.worktree.card = None;
        cx.notify();
    }

    /// The Open Git buttons: the host shows the Git tool.
    pub fn open_git(&mut self, cx: &mut Context<Self>) {
        cx.emit(AgentEvent::OpenGit);
    }

    // ----- removing -----

    /// Remove Worktree…: asks when something would be lost, removes at once otherwise.
    pub fn ask_remove_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(branch) = self.chat_branch().filter(|branch| branch.far().is_some()) {
            return self.ask_remove_there(RemovalThere::of(branch), cx);
        }
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        if self.worktree.ended.is_some() || self.session.thread().is_running() {
            return;
        }
        self.ask_remove(worktree, None, cx);
    }

    /// Asks before removing `worktree` (this chat's, or a past chat's); `trash`: the past chat
    /// goes too.
    fn ask_remove(
        &mut self,
        worktree: WorktreeInfo,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        if !worktree.made_by_glint {
            return;
        }
        // The chat's own worktree stays while its merge runs (Remove Worktree… says so).
        let ours = self
            .worktree
            .worktree
            .as_ref()
            .is_some_and(|own| own.path == worktree.path);
        if ours && (self.merging() || self.worktree.removing || self.worktree.pull.running()) {
            return;
        }
        // A fork shares its chat's worktree: the folder stays while it works.
        if let Some(why) = self.removal_blocked(&worktree.path, cx) {
            self.session.note_error(why);
            self.sync(cx);
            cx.notify();
            return;
        }
        let git = self.worktree.options.git.clone();
        let path = worktree.path.clone();
        let read = cx.background_spawn(async move { git_worktree::removal_loss(&path, &git) });
        let task = cx.spawn(async move |this, cx| {
            let loss = read.await;
            this.update(cx, |this, cx| match loss {
                Ok(loss) if loss.is_nothing() => this.remove_now(worktree, trash, cx),
                // The question would take the merge card's place while it merges.
                Ok(_) if this.merging() => {
                    this.session.note_error(format!(
                        "Remove {} when the merge is done.",
                        worktree.branch
                    ));
                    this.sync(cx);
                    cx.notify();
                }
                Ok(loss) => {
                    this.worktree.card = Some(Card::Remove {
                        worktree: Box::new(worktree),
                        loss,
                        trash: trash.map(Box::new),
                        error: None,
                    });
                    cx.notify();
                }
                Err(err) => {
                    this.session
                        .note_error(format!("Could not remove the worktree: {err}"));
                    this.sync(cx);
                    cx.notify();
                }
            })
            .ok();
        });
        task.detach();
    }

    /// The removal card's Remove.
    pub fn remove_worktree(&mut self, cx: &mut Context<Self>) {
        match self.worktree.card.take() {
            Some(Card::Remove {
                worktree, trash, ..
            }) => self.remove_now(*worktree, trash.map(|trash| *trash), cx),
            Some(Card::RemoveThere(removal)) => self.remove_there(*removal, cx),
            other => self.worktree.card = other,
        }
    }

    /// Removes the chat's own worktree without asking, its cleanup first: the other runs' worktrees
    /// after one was merged, whose card asked already.
    pub fn remove_own_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(worktree) = self.worktree.worktree.clone() {
            self.remove_now(worktree, None, cx);
        }
    }

    fn remove_now(
        &mut self,
        worktree: WorktreeInfo,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        let ours = self
            .worktree
            .worktree
            .as_ref()
            .is_some_and(|own| own.path == worktree.path);
        if ours && (self.merging() || self.worktree.pull.running() || self.setup_running()) {
            return;
        }
        if self.cleanup_pending() {
            return;
        }
        // The project's cleanup commands run in it first.
        self.begin_cleanup(worktree, trash, cx);
    }

    /// Removes `worktree` once its cleanup ran, or had nothing to run.
    pub(super) fn remove_after_cleanup(
        &mut self,
        worktree: WorktreeInfo,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        let ours = self
            .worktree
            .worktree
            .as_ref()
            .is_some_and(|own| own.path == worktree.path);
        if ours {
            if self.merging() || self.worktree.pull.running() {
                return;
            }
            // No program may hold the folder while it goes (Windows refuses).
            self.session.end_agent();
            self.worktree.removing = true;
        }
        if let Some(why) = self.removal_blocked(&worktree.path, cx) {
            self.session.note_error(why);
            self.sync(cx);
            cx.notify();
            return;
        }
        // The other chats in it (a fork) end with it.
        let beside = self.let_go_in(&worktree.path, cx);
        let git = self.worktree.options.git.clone();
        // The dev servers running in the worktree end first: a running program holds its folder on
        // Windows, and nothing may keep serving a folder that is gone.
        let stopped = super::preview::stop_in(&worktree.path, cx);
        let task = cx.spawn(async move |this, cx| {
            stopped.await;
            let done = cx
                .background_spawn(async move {
                    super::removal::remove_and_forget(&worktree.project, &worktree.path, &git)
                })
                .await;
            this.update(cx, |this, cx| {
                if ours {
                    this.worktree.removing = false;
                }
                match done {
                    Ok(_) => {
                        if ours {
                            this.worktree.ended = Some(Ended::Removed);
                            this.worktree.preview = None;
                        }
                        for chat in &beside {
                            chat.update(cx, |chat, cx| {
                                chat.worktree.ended = Some(Ended::Removed);
                                chat.worktree.preview = None;
                                cx.notify();
                            });
                        }
                        if let Some(summary) = trash {
                            this.trash_conversation(summary, cx);
                        }
                    }
                    Err(err) => {
                        this.session
                            .note_error(format!("Could not remove the worktree: {err}"));
                        this.sync(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        });
        task.detach();
    }

    // ----- what tests and the host read -----

    /// The trace's steps as the chat names them, against its worktree when it has one
    /// ("Edited src/lib.rs" is the worktree's lib.rs).
    pub fn step_views(&self) -> Vec<glint_agent::tools::ToolView> {
        self.session
            .thread()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                glint_agent::EntryKind::Tool(tool) => {
                    Some(glint_agent::tools::describe(tool, self.trace_root()))
                }
                _ => None,
            })
            .collect()
    }

    /// The thread's notes about the worktree, in order, with their text (tests).
    pub fn worktree_notes(&self) -> Vec<String> {
        self.session
            .thread()
            .entries()
            .iter()
            .filter(|entry| self.worktree.notes.contains_key(&entry.id))
            .filter_map(|entry| match &entry.kind {
                glint_agent::EntryKind::Notice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The card above the field, as text.
    pub fn worktree_card(&self, cx: &gpui_kit::App) -> Option<WorktreeCardText> {
        // Remove Worktree's cleanup has a card of its own.
        if let Some(card) = self.cleanup_card_text(glint_ui::locale(cx)) {
            return Some(card);
        }
        let branch = self.chat_branch();
        let card = self.worktree.card.as_ref()?;
        Some(match card {
            Card::PullRequest(card) => return self.pull_card_text(card, cx),
            Card::MergePullRequest(card) => return Some(self.merge_card_text(card)),
            Card::Merge {
                preview,
                message,
                merging,
                error,
            } => {
                let branch = branch?;
                let mut lines = Vec::new();
                let mut buttons = Vec::new();
                if let Some(preview) = preview {
                    let from = match branch.far() {
                        Some(far) => format!(" · from {}", far.name),
                        None => String::new(),
                    };
                    lines.push(format!(
                        "{} · {} commit{}{from}",
                        changes_text(preview),
                        preview.commits,
                        if preview.commits == 1 { "" } else { "s" }
                    ));
                    if preview.uncommitted {
                        lines.push(format!("Commit message: {}", message.read(cx).value()));
                    }
                    match self
                        .merge_blocked()
                        .or_else(|| preview.obstacles.first().map(Obstacle::message))
                    {
                        Some(reason) => {
                            lines.push(reason);
                            match preview.obstacles.first() {
                                Some(Obstacle::OtherBranch { base, .. })
                                    if self.merge_blocked().is_none() =>
                                {
                                    buttons.push(format!("Switch to {base}"));
                                }
                                Some(Obstacle::LocalChanges { .. })
                                    if self.merge_blocked().is_none() =>
                                {
                                    buttons.push("Open Git".to_owned());
                                }
                                _ => {}
                            }
                        }
                        None => buttons.push(if *merging {
                            "Merge (dimmed)".to_owned()
                        } else {
                            "Merge".to_owned()
                        }),
                    }
                }
                if let Some(error) = error {
                    lines.push(error.clone());
                }
                buttons.push("Cancel".to_owned());
                WorktreeCardText {
                    title: format!("Merge {} into {}", branch.name, branch.base_label()),
                    lines,
                    buttons,
                }
            }
            Card::Conflicts { files, .. } => {
                let branch = branch?;
                WorktreeCardText {
                    title: format!("Merge {} into {}", branch.name, branch.base_label()),
                    lines: vec![format!(
                        "{} changed these files too: {}. The chat's work is committed on {}.",
                        branch.base_label(),
                        comma_list(files),
                        branch.name
                    )],
                    buttons: vec![
                        "Resolve in Chat".to_owned(),
                        "Merge Anyway".to_owned(),
                        "Cancel".to_owned(),
                    ],
                }
            }
            Card::Unresolved { files } => {
                let branch = branch?;
                WorktreeCardText {
                    title: format!("Merge {} into {}", branch.name, branch.base_label()),
                    lines: vec![format!(
                        "Resolve the conflicts in {} in the project, then commit.",
                        and_list(files)
                    )],
                    buttons: vec!["Open Git".to_owned()],
                }
            }
            Card::Remove {
                worktree,
                loss,
                error,
                ..
            } => {
                let text = removal_text(worktree, loss);
                let (title, rest) = text.split_once('?').unwrap_or((&text, ""));
                let mut lines = vec![rest.trim().to_owned()];
                lines.extend(error.clone());
                WorktreeCardText {
                    title: format!("{title}?"),
                    lines,
                    buttons: vec!["Remove".to_owned(), "Cancel".to_owned()],
                }
            }
            Card::RemoveThere(removal) => removal.card(),
        })
    }

    // ----- drawing -----

    /// The Local / Worktree menu under the field, after the model's: its button, `height`
    /// high as the row's, its label, and its rows (for the row's "…" too).
    pub(super) fn render_where_menu(
        &self,
        height: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) -> (AnyElement, SharedString, super::MenuItems) {
        // The rows and the label are kept in English (tests read them); they are drawn in
        // the interface's language. A worktree's own name is the same in any.
        let locale = glint_ui::locale(cx);
        let label =
            SharedString::from(glint_l10n::translate(locale, &self.where_label()).to_owned());
        let place = self.place();
        let this = cx.entity().downgrade();
        // The icon is 14px, as every icon under the field (the kit's own icon in an
        // extra-small button is 12px), so it and the label are the button's children.
        let mut place_icon = glint_kit::Icon::new(match place {
            Place::Worktree => IconName::GitBranch,
            Place::Machine => IconName::Monitor,
            Place::Local | Place::Several => IconName::Folder,
        })
        .size(px(14.));
        let t = glint_theme::theme(cx);
        let refuses = self.machine_refuses(cx);
        if place == Place::Machine {
            place_icon = place_icon.color(match refuses {
                true => t.status.warning,
                false => t.status.success,
            });
        }
        let items: super::MenuItems = Rc::new(
            move |menu: glint_kit::menu::PopupMenu,
                  window: &mut Window,
                  cx: &mut Context<glint_kit::menu::PopupMenu>| {
                // The machines are asked as the menu opens, and their rows follow what they say.
                this.update(cx, |this, cx| this.ask_machines(cx)).ok();
                if let Some(watch) = super::paired::watch(cx) {
                    let this = this.clone();
                    cx.observe_in(&watch, window, move |menu, _, window, cx| {
                        menu.refill(window, cx, |menu, _, cx| where_items(menu, &this, cx));
                    })
                    .detach();
                }
                where_items(menu, &this, cx)
            },
        );
        let button = Button::new("agent-where")
            .min_w_0()
            .ghost()
            .xsmall()
            .h(height)
            .accessibility_label(label.clone())
            .child(
                div()
                    .debug_selector(|| "agent-where-icon".into())
                    .flex_none()
                    .child(place_icon),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(refuses, |label| label.text_color(t.status.warning))
                    .child(label.clone()),
            )
            .dropdown_caret(true)
            .says(glint_l10n::tr!(locale, "Where the agent works").to_string())
            .dropdown_menu_with_anchor(gpui_kit::Anchor::BottomLeft, {
                let items = items.clone();
                move |menu, window, cx| items(menu, window, cx)
            })
            .into_any_element();
        (button, label, items)
    }

    /// The faint line under a blank chat's field: where it starts and what stays behind, or why it
    /// cannot go to the machine it is for. Under any chat's: what is attached and is not there.
    pub fn where_line(&self, cx: &App) -> Option<WhereLine> {
        let here = |text| WhereLine {
            text,
            refused: false,
            goes_here: false,
        };
        self.runs_note(glint_ui::locale(cx))
            .or_else(|| self.start_note())
            .map(here)
            .or_else(|| self.machine_line(cx).filter(|line| line.refused))
            .or_else(|| self.lacks_line(cx))
            .or_else(|| self.machine_line(cx))
    }

    pub(super) fn render_start_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.where_line(cx)?;
        let locale = glint_ui::locale(cx);
        let t = glint_theme::theme(cx);
        let words = div()
            .min_w_0()
            .text_color(match line.refused {
                true => t.status.warning,
                false => t.text.faint,
            })
            .child(line.text);
        Some(
            div()
                .debug_selector(|| "agent-worktree-note".into())
                .px(px(4.))
                // It wraps in a narrow dock: its end says the changes stay where they are.
                .w_full()
                .min_w_0()
                .text_size(t.font.ui_size_sm)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(8.))
                .child(words)
                .when(line.goes_here, |row| {
                    row.child(
                        glint_kit::link::Link::new("agent-use-here")
                            .inline(true)
                            .debug_selector(|| "agent-use-here".into())
                            .child(use_here(locale, glint_theme::platform(cx)))
                            .on_click(cx.listener(|this, _, _, cx| this.use_this_computer(cx))),
                    )
                })
                .into_any_element(),
        )
    }

    /// The bar above the field: what the chat changed, Review, Merge and Pull Request; once
    /// the branch's pull request is merged, that, with Remove Worktree….
    pub(super) fn render_changes_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(merged) = self.render_merged_bar(cx) {
            return Some(merged);
        }
        let preview = self.worktree.preview.as_ref()?;
        if preview.files.is_empty() || self.worktree.ended.is_some() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let (added, removed) = preview.line_totals();
        let files = preview.files.len();
        let blocked = self.merge_blocked();
        let this = cx.entity().downgrade();
        let words = if files == 1 {
            "1 file changed".to_string()
        } else {
            format!("{files} files changed")
        };
        let counts = vec![
            (SharedString::from(format!("+{added}")), t.git.added),
            (SharedString::from(format!("−{removed}")), t.git.deleted),
        ];
        let mut lead = vec![(SharedString::from(words), t.text.secondary)];
        lead.extend(counts.iter().cloned());
        // One rule for every width: the words give way to "+8 −0", then the buttons to their icons,
        // then the last buttons to "…".
        let mut row = glint_ui::FitRow::new("agent-worktree-fit")
            .leading(IconName::GitBranch, t.text.muted)
            .lead(lead)
            .lead_short(counts)
            .more_tooltip(glint_l10n::tr!(glint_ui::locale(cx), "More Actions").to_string())
            .action(glint_ui::RowAction::new(
                "agent-worktree-review",
                IconName::FileDiff,
                "Review",
                {
                    let this = this.clone();
                    move |_, _, cx| {
                        this.update(cx, |this, cx| this.review_worktree(cx)).ok();
                    }
                },
            ))
            .action(
                glint_ui::RowAction::new("agent-worktree-merge", IconName::GitMerge, "Merge", {
                    move |_, window, cx| {
                        this.update(cx, |this, cx| this.open_merge_card(window, cx))
                            .ok();
                    }
                })
                .primary()
                .disabled_because(blocked),
            )
            .actions(self.pull_place_action(cx))
            // Fix CI, while the pull request's checks failed.
            .actions(self.fix_ci_action(cx));
        // The checks' icon and "Auto-merge" follow #42 (the owner's choice).
        for (element, width) in self.render_checks_state(cx) {
            row = row.extra(element, width);
        }
        Some(
            crate::agent::tab_bar("agent-worktree-bar", &t)
                .child(row)
                .into_any_element(),
        )
    }

    /// The card above the field, if one is open.
    pub(super) fn render_worktree_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.worktree.card.as_ref()?;
        if let Card::PullRequest(card) = card {
            return Some(self.render_pull_card(card, cx));
        }
        if let Card::MergePullRequest(card) = card {
            return Some(self.render_merge_card(card, cx));
        }
        let text = self.worktree_card(cx)?;
        let t = glint_theme::theme(cx).clone();
        let (glyph, tint) = match card {
            Card::PullRequest(_) | Card::MergePullRequest(_) => return None,
            Card::Merge { preview, .. }
                if preview
                    .as_ref()
                    .is_some_and(|preview| !preview.obstacles.is_empty())
                    || self.merge_blocked().is_some() =>
            {
                (IconName::GitMerge, t.status.warning)
            }
            Card::Merge { .. } => (IconName::GitMerge, t.accent.primary),
            Card::Conflicts { .. } | Card::Unresolved { .. } => {
                (IconName::TriangleAlert, t.status.warning)
            }
            Card::Remove { .. } | Card::RemoveThere(_) => (IconName::Trash, t.status.error),
        };
        let mut body = glint_ui::Card::new("agent-worktree-card")
            .debug_selector(|| "agent-worktree-card".into())
            .tinted(tint)
            .title(icon(glyph, px(14.), tint), text.title.clone());
        if let Card::Merge {
            preview: Some(preview),
            message,
            ..
        } = card
        {
            body = body.child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(text.lines.first().cloned().unwrap_or_default()),
            );
            if preview.uncommitted {
                body = body
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child("Commit message"),
                    )
                    .child(self.render_card_message(message, cx));
            }
            for line in text
                .lines
                .iter()
                .skip(if preview.uncommitted { 2 } else { 1 })
            {
                body = body.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(line.clone()),
                );
            }
        } else {
            for line in &text.lines {
                body = body.child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(line.clone()),
                );
            }
        }
        let mut buttons = Vec::new();
        for (index, label) in text.buttons.iter().enumerate() {
            let dimmed = label.ends_with(" (dimmed)");
            let label = label.trim_end_matches(" (dimmed)").to_owned();
            let id = SharedString::from(format!("agent-worktree-card-{index}"));
            let mut button = Button::new(id)
                .outline()
                .small()
                .label(label.clone())
                .disabled(dimmed);
            button = match (index, label.as_str(), card) {
                (_, "Cancel", _) => button.ghost(),
                (0, _, Card::Remove { .. } | Card::RemoveThere(_)) => button.danger(),
                (0, _, _) => button.primary(),
                _ => button.outline(),
            };
            let action = label;
            button = button.on_click(cx.listener(move |this, _, _, cx| match action.as_str() {
                "Merge" => this.merge_worktree(cx),
                "Cancel" => this.cancel_worktree_card(cx),
                "Open Git" => this.open_git(cx),
                "Resolve in Chat" => this.resolve_in_chat(cx),
                "Merge Anyway" => this.merge_anyway(cx),
                "Remove" => this.remove_worktree(cx),
                other if other.starts_with("Switch to ") => this.switch_to_base(cx),
                _ => {}
            }));
            buttons.push(button);
        }
        Some(body.actions(buttons).into_any_element())
    }

    /// In place of the field once the worktree is gone: why, and New Chat.
    pub(super) fn render_ended(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ended = self.worktree.ended.as_ref()?;
        // A chat that went on in another agent ends with a line that goes there.
        if matches!(ended, Ended::Continued(_)) {
            return self.render_continued_in(cx);
        }
        let t = glint_theme::theme(cx).clone();
        Some(
            glint_ui::Card::new("agent-worktree-ended")
                .debug_selector(|| "agent-worktree-ended".into())
                .items_start()
                .gap(px(10.))
                .border_dashed()
                .border_color(t.border.strong)
                .child(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.secondary)
                        .child(ended.text()),
                )
                .child(
                    div()
                        .debug_selector(|| "agent-worktree-new-chat".into())
                        .child(
                            Button::new("agent-worktree-new-chat")
                                .primary()
                                .small()
                                .label("New Chat")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.new_chat(window, cx)),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// A note in the thread about the worktree: a step, as the trace draws them.
    pub(super) fn render_worktree_note(
        &self,
        id: EntryId,
        note: &Note,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let glyph = match note {
            Note::Failed => {
                icon(IconName::TriangleAlert, px(14.), t.status.error).into_any_element()
            }
            // The worktree is being made: the glyph turns.
            Note::Creating => glint_ui::spinner(px(14.), t.text.muted, cx),
            Note::Created(_) | Note::CreatedThere | Note::Merged { .. } => {
                icon(IconName::GitBranch, px(14.), t.text.muted).into_any_element()
            }
            Note::PullRequest { .. } => {
                icon(IconName::GitPullRequest, px(14.), t.text.muted).into_any_element()
            }
            Note::Setup => icon(IconName::Terminal, px(14.), t.text.muted).into_any_element(),
        };
        let words: AnyElement = if *note == Note::Creating {
            ShimmerText::new(text.to_owned())
                .text_color(t.text.muted)
                .into_any_element()
        } else {
            div()
                .min_w_0()
                .text_color(if *note == Note::Failed {
                    t.status.error
                } else {
                    t.text.muted
                })
                .child(SharedString::from(text.to_owned()))
                .into_any_element()
        };
        let note = note.clone();
        let row = div()
            .id(("agent-worktree-note", id.0))
            .debug_selector(move || format!("agent-worktree-note-{}", id.0))
            // Its icon stands under the steps' icons, and what lights up around it goes past them.
            .mx(px(-6.))
            .flex()
            .items_start()
            .gap(px(8.))
            .min_h(px(26.))
            .px(px(6.))
            .py(px(4.))
            .rounded(t.radius.md)
            .when(
                matches!(
                    note,
                    Note::Created(_) | Note::Merged { .. } | Note::PullRequest { .. }
                ),
                |row| row.cursor_pointer().hover(|row| row.bg(t.surface.hover)),
            )
            .child(div().pt(px(2.)).child(glyph))
            .child(words)
            .when(self.can_retry_start(id), |row| {
                row.child(
                    Button::new("agent-start-again")
                        .outline()
                        .xsmall()
                        .label(tr!(glint_ui::locale(cx), "Retry"))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| match &note {
                Note::Created(path) => cx.emit(AgentEvent::RevealPath { path: path.clone() }),
                Note::Merged { commit } => {
                    if let Some(branch) = this.chat_branch() {
                        cx.emit(AgentEvent::ShowCommit {
                            repository: branch.project,
                            commit: commit.clone(),
                        });
                    }
                }
                Note::PullRequest { url } => cx.open_url(url),
                _ => {}
            }));
        div().w_full().child(row).into_any_element()
    }
}

/// Fills the menu that says where the chat works: Local, Worktree and Several Agents, then the
/// machines and their page. A chat that has started only says where it works.
fn where_items(
    mut menu: PopupMenu,
    chat: &WeakEntity<AgentView>,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(view) = chat.upgrade() else {
        return menu;
    };
    let locale = glint_ui::locale(cx);
    let view = view.read(cx);
    let started = !view.holds_nothing() || view.has_worktree();
    let machines = view.machine_rows(cx);
    let ids: Vec<String> = view
        .worktree
        .options
        .machines
        .iter()
        .map(|machine| machine.id.clone())
        .collect();
    let here = match started && !machines.is_empty() {
        true => Vec::new(),
        false => view.where_rows(),
    };
    let row = |index: usize, row: &MenuRow, icon: Option<IconName>| {
        let (label, description) = (
            SharedString::from(glint_l10n::translate(locale, &row.label).to_owned()),
            SharedString::from(glint_l10n::translate(locale, &row.description).to_owned()),
        );
        // A reason that is not the row's own text shows on hover.
        let dimmed = row.dimmed.clone().filter(|why| *why != row.description);
        let name = label.clone();
        let item = PopupMenuItem::element(move |_, cx| {
            described(label.clone(), description.clone(), cx)
                .id(("agent-where-row", index))
                .w(px(super::MENU_WIDTH))
                .when_some(dimmed.clone(), |row, reason| {
                    row.tip(move |_, _| glint_ui::tooltip(reason.clone()))
                })
        })
        .accessibility_label(name)
        .checked(row.ticked)
        .disabled(row.dimmed.is_some() || started);
        match icon {
            Some(icon) => item.icon(icon),
            None => item,
        }
    };
    // The rows' order: Local, Worktree, Several Agents. They have icons where the machines do.
    let icons = [IconName::Folder, IconName::GitBranch, IconName::Layers];
    for (index, here) in here.iter().enumerate() {
        let icon = (!machines.is_empty()).then(|| icons[index.min(2)]);
        let chat = chat.clone();
        menu = menu.item(row(index, here, icon).on_click(move |_, _, cx| {
            chat.update(cx, |chat, cx| match index {
                0 => chat.pick_place(Place::Local, cx),
                1 => chat.pick_place(Place::Worktree, cx),
                _ => chat.pick_runs(cx),
            })
            .ok();
        }));
    }
    if machines.is_empty() {
        return menu;
    }
    if started {
        for there in &machines {
            menu = menu.item(row(0, there, None));
        }
        return menu;
    }
    menu = menu.label(tr!(locale, "Other machines"));
    for (index, (there, id)) in machines.iter().zip(ids).enumerate() {
        let chat = chat.clone();
        let item = row(here.len() + index, there, Some(IconName::Monitor));
        menu = menu.item(item.on_click(move |_, _, cx| {
            chat.update(cx, |chat, cx| chat.pick_machine(&id, cx)).ok();
        }));
    }
    let chat = chat.clone();
    menu.separator().item(
        PopupMenuItem::new(tr!(locale, "Machines…"))
            .icon(IconName::SlidersHorizontal)
            .on_click(move |_, _, cx| {
                chat.update(cx, |_, cx| cx.emit(AgentEvent::ShowMachines))
                    .ok();
            }),
    )
}

/// The folders whose chats Past Chats lists: the project's, and each linked worktree of
/// its repository, whoever made it.
pub fn chat_folders(project: &Path, git: &GitOptions) -> Vec<glint_agent::history::ChatFolder> {
    let mut folders = vec![glint_agent::history::ChatFolder::project(project)];
    let Some(repo) = Repository::discover_with(project, git.clone())
        .ok()
        .flatten()
    else {
        return folders;
    };
    let prefix = repo.relative_path(project).unwrap_or_default();
    // git names folders by their real path; the agents recorded their chats under the
    // spelling they were started with, the project's (`/var` and `/private/var` on macOS).
    let canonical_project = std::fs::canonicalize(project).ok();
    let in_projects_spelling = |path: &Path| -> PathBuf {
        canonical_project
            .as_ref()
            .zip(std::fs::canonicalize(path).ok())
            .and_then(|(root, real)| real.strip_prefix(root).ok().map(|rel| project.join(rel)))
            .unwrap_or_else(|| path.to_path_buf())
    };
    if let Ok(linked) = repo.linked_worktrees() {
        for mut worktree in linked.into_iter().filter(|linked| !linked.prunable) {
            worktree.path = in_projects_spelling(&worktree.path);
            let label = worktree
                .branch
                .clone()
                .or_else(|| worktree.head.as_deref().map(|oid| short_id(oid).to_owned()))
                .unwrap_or_default();
            let folder = if prefix.as_os_str().is_empty() {
                worktree.path
            } else {
                worktree.path.join(&prefix)
            };
            folders.push(glint_agent::history::ChatFolder::worktree(&folder, &label));
        }
    }
    folders
}
