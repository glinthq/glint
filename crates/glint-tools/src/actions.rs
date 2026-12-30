//! GitHub Actions: the workflow runs of the project's repository on github.com.
//!
//! Two sections, as VS Code's GitHub Actions extension has them: **Current branch** (the
//! branch's latest runs, or a detached HEAD's commit's) and **Workflows** (every workflow,
//! each opening to its latest runs). A run opens to its jobs, a job to its steps; ↵ or a
//! click on a job opens its log, on a step the log at that step. The tool asks nothing of
//! GitHub itself: the app fetches and hands it an [`ActionsModel`], and the tool says what
//! the person wants through [`ActionsEvent`]s.
//!
//! What changes runs: a run's context menu has Re-run, Re-run Failed Jobs and Cancel Run (which
//! asks first while `glint.github.confirmCancelRun` is on), a workflow whose file has
//! `workflow_dispatch` has ▶ and Run Workflow…. A sign-in that cannot write gets none of them, and
//! one line under the header says why.
//!
//! ```ignore
//! use glint_tools::actions::{ActionsEvent, ActionsModel, ActionsTool};
//! let tool = cx.new(|cx| ActionsTool::new(cx));
//! tool.update(cx, |tool, cx| tool.set_model(model, cx));
//! cx.subscribe(&tool, |_, _, event: &ActionsEvent, cx| match event {
//!     ActionsEvent::LoadJobs(run) => { /* fetch, then set_model */ }
//!     _ => {}
//! }).detach();
//! ```

use std::collections::{HashMap, HashSet};

use glint_github::{
    Job, Outcome, Remedy, Repo, Run, TOKEN_SETTINGS_URL, Timestamp, Workflow, ago, duration,
};
use glint_kit::button::Button;
use glint_kit::context_menu::ContextMenuExt as _;
use glint_l10n::en;
use glint_platform::num::saturate;
use glint_theme::{Platform, Theme};
use glint_ui::menu::action_row;
use glint_ui::{IconButton, IconName, ToolHeader, icon};
use gpui_kit::{
    Action, AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, KeyBinding, MouseButton, MouseDownEvent, ParentElement,
    Render, ScrollHandle, StatefulInteractiveElement, Styled, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::dialog::ConfirmDialog;
use crate::list::{self, PAGE};
use crate::ui::{EmptyActions, SectionHeader, tool_root, wide_button};

/// Key context of GitHub Actions.
pub const KEY_CONTEXT: &str = "GitHubActions";
/// GPUI key-context predicate the default bindings use (not inside a text field).
pub const BINDING_CONTEXT: &str = "GitHubActions && !Input";

/// The tool's name, in its tab and its header.
pub const TITLE: &str = "GitHub Actions";

/// The hover group of a row, for what shows only while it is hovered (▶ on a workflow).
const ROW_GROUP: &str = "glint-actions-row";

gpui_kit::actions!(
    glint_actions,
    [
        /// Open the selected run's, job's or workflow's page on github.com (the row's
        /// context menu).
        OpenOnGitHub,
        /// Re-run the selected run, every job of it.
        RerunRun,
        /// Re-run the selected run's failed jobs.
        RerunFailedJobs,
        /// Cancel the selected run, after the question while it is asked.
        CancelRun,
        /// Run the selected workflow: the Run workflow form.
        RunWorkflow,
    ]
);

/// Command ids handled by GitHub Actions: Open on GitHub and the actions of the selected
/// row, and the shared `list.*` ids (↵ opens a job's log).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    let mut out: Vec<(&'static str, Box<dyn Action>)> = vec![
        ("glint.github.openSelectedOnGitHub", Box::new(OpenOnGitHub)),
        ("glint.github.rerunSelectedRun", Box::new(RerunRun)),
        (
            "glint.github.rerunSelectedFailedJobs",
            Box::new(RerunFailedJobs),
        ),
        ("glint.github.cancelSelectedRun", Box::new(CancelRun)),
        ("glint.github.runSelectedWorkflow", Box::new(RunWorkflow)),
    ];
    out.extend(list::command_actions());
    out
}

/// Default key bindings, on `platform`, of GitHub Actions.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    list::key_bindings(BINDING_CONTEXT, platform)
}

/// What the current-branch section lists the runs of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// A branch, by name.
    Branch(String),
    /// A detached HEAD's commit (its full id).
    Commit(String),
}

/// Whether the tool can show runs, and if not, why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    /// Still finding out (the remotes are being read).
    #[default]
    Unknown,
    /// The project has no remote on github.com.
    NoRemote,
    /// The project is on GitHub, and nobody is signed in.
    SignedOut,
    /// Signed in: the runs can be asked for.
    SignedIn,
}

/// Something asked for, by its state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded<T> {
    /// Asked for, no answer yet.
    Loading,
    /// The answer.
    Ready(T),
    /// What went wrong, in words.
    Failed(String),
}

/// An error that stands in place of the whole list, with Retry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The error in words: GitHub's message, "This sign-in cannot see owner/repo", the
    /// rate limit's end.
    pub title: String,
    /// A line of help under it.
    pub help: Option<String>,
}

/// Why the sign-in cannot write, as the line under the header says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadOnlyLine {
    /// The sentence: why, and what to do.
    pub text: String,
    /// The button beside it, if one helps.
    pub remedy: Remedy,
}

/// One entry of a row's context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuEntry {
    /// Re-run a finished run.
    Rerun,
    /// Re-run a failed run's failed jobs.
    RerunFailedJobs,
    /// Cancel a run that has not finished.
    CancelRun,
    /// Start a workflow by hand.
    RunWorkflow,
    /// The row's page on github.com.
    OpenOnGitHub,
    /// A job's log.
    OpenLog,
}

impl MenuEntry {
    /// The entry's words, in English (marked for translation; the menu draws them in the
    /// interface's language).
    pub fn label(self) -> &'static str {
        match self {
            MenuEntry::Rerun => en!("Re-run"),
            MenuEntry::RerunFailedJobs => en!("Re-run Failed Jobs"),
            MenuEntry::CancelRun => en!("Cancel Run"),
            MenuEntry::RunWorkflow => en!("Run Workflow…"),
            MenuEntry::OpenOnGitHub => en!("Open on GitHub"),
            MenuEntry::OpenLog => en!("Open Log"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            MenuEntry::Rerun => IconName::RotateCcw,
            MenuEntry::RerunFailedJobs => IconName::ListRestart,
            MenuEntry::CancelRun => IconName::CircleStop,
            MenuEntry::RunWorkflow => IconName::Play,
            MenuEntry::OpenOnGitHub => IconName::ExternalLink,
            MenuEntry::OpenLog => IconName::ScrollText,
        }
    }

    fn action(self) -> Box<dyn Action> {
        match self {
            MenuEntry::Rerun => Box::new(RerunRun),
            MenuEntry::RerunFailedJobs => Box::new(RerunFailedJobs),
            MenuEntry::CancelRun => Box::new(CancelRun),
            MenuEntry::RunWorkflow => Box::new(RunWorkflow),
            MenuEntry::OpenOnGitHub => Box::new(OpenOnGitHub),
            // ↵'s own action, so the menu shows its key.
            MenuEntry::OpenLog => Box::new(list::OpenSelected),
        }
    }

    /// Whether it changes something on GitHub (the menu sets these apart from the rest).
    fn writes(self) -> bool {
        matches!(
            self,
            MenuEntry::Rerun
                | MenuEntry::RerunFailedJobs
                | MenuEntry::CancelRun
                | MenuEntry::RunWorkflow
        )
    }
}

/// What the tool shows, as the app gives it.
#[derive(Clone, Debug, Default)]
pub struct ActionsModel {
    /// Whether runs can be shown.
    pub access: Access,
    /// The repository on github.com.
    pub repo: Option<Repo>,
    /// The branch (or commit) the first section is about.
    pub head: Option<Head>,
    /// A refresh is under way: the header shows progress.
    pub loading: bool,
    /// An error in place of the list.
    pub problem: Option<Problem>,
    /// The current branch's runs, newest first (`None` before the first answer).
    pub branch_runs: Option<Vec<Run>>,
    /// The workflows (`None` before the first answer).
    pub workflows: Option<Vec<Workflow>>,
    /// The runs of the workflows opened so far.
    pub workflow_runs: HashMap<u64, Loaded<Vec<Run>>>,
    /// The jobs of the runs opened so far.
    pub jobs: HashMap<u64, Loaded<Vec<Job>>>,
    /// Why the sign-in cannot write, when it cannot: no run or workflow actions, and this
    /// line under the header.
    pub read_only: Option<ReadOnlyLine>,
    /// The workflows (by GitHub's id) whose file on disk has `workflow_dispatch`.
    pub dispatchable: HashSet<u64>,
    /// Runs whose action was sent and not answered yet: their actions wait.
    pub busy: HashSet<u64>,
    /// Runs whose cancel GitHub accepted, until GitHub shows them finished.
    pub cancelling: HashSet<u64>,
    /// Ask before cancelling a run (`glint.github.confirmCancelRun`).
    pub confirm_cancel: bool,
}

/// What the person wants of GitHub Actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionsEvent {
    /// Sign In… was clicked.
    SignIn,
    /// Refresh or Retry was clicked.
    Refresh,
    /// Open a page in the browser (Open on GitHub).
    OpenUrl(String),
    /// A run was opened: its jobs are wanted.
    LoadJobs(u64),
    /// A workflow was opened: its runs are wanted.
    LoadWorkflowRuns(u64),
    /// Re-run a run.
    Rerun(u64),
    /// Re-run a run's failed jobs.
    RerunFailedJobs(u64),
    /// Cancel a run: the question, if one is asked, was answered.
    Cancel(u64),
    /// Start a workflow by hand: the Run workflow form for it.
    RunWorkflow(u64),
    /// "Don't ask again" was ticked when a cancel was confirmed: stop asking (the app writes
    /// `"glint.github.confirmCancelRun": false` to the user's settings).
    StopAskingBeforeCancel,
    /// Open a job's log, at one of its steps (GitHub's `number`) or at its first failed one.
    OpenLog {
        /// The run.
        run: Box<Run>,
        /// The job.
        job: Box<Job>,
        /// The step to show, when a step was picked.
        step: Option<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Parent {
    Branch,
    Workflow(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Node {
    BranchSection,
    WorkflowsSection,
    Workflow(u64),
    Run(Parent, u64),
    Job(Parent, u64, u64),
    Step(Parent, u64, u64, u32),
    /// A line of words (loading, nothing there, an error), by its place in the list.
    Note(usize),
}

#[derive(Clone, Debug)]
enum Item {
    Section(String, bool),
    Workflow(Box<Workflow>, bool),
    Run(Box<Run>, bool),
    Job(Box<Run>, Box<Job>, bool),
    Step(Box<Run>, Box<Job>, u32),
    Note(String),
}

#[derive(Clone, Debug)]
struct Row {
    node: Node,
    depth: usize,
    item: Item,
}

impl Row {
    /// The row's own name: what [`ActionsTool::select_row`] matches first.
    fn label(&self) -> String {
        match &self.item {
            Item::Section(label, _) => label.clone(),
            Item::Workflow(workflow, _) => workflow.name.clone(),
            Item::Run(run, _) => run.display_title.clone(),
            Item::Job(_, job, _) => job.name.clone(),
            Item::Step(_, job, number) => step_of(job, *number)
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            Item::Note(text) => text.clone(),
        }
    }

    fn open(&self) -> Option<bool> {
        match &self.item {
            Item::Section(_, open)
            | Item::Workflow(_, open)
            | Item::Run(_, open)
            | Item::Job(_, _, open) => Some(*open),
            Item::Step(..) | Item::Note(_) => None,
        }
    }

    /// Its page on github.com.
    fn html_url(&self) -> Option<String> {
        let url = match &self.item {
            Item::Workflow(workflow, _) => workflow.html_url.clone(),
            Item::Run(run, _) => run.html_url.clone(),
            Item::Job(_, job, _) | Item::Step(_, job, _) => job.html_url.clone(),
            Item::Section(..) | Item::Note(_) => return None,
        };
        (!url.is_empty()).then_some(url)
    }
}

fn step_of(job: &Job, number: u32) -> Option<&glint_github::Step> {
    job.steps
        .iter()
        .enumerate()
        .find(|(i, s)| step_number(*i, s) == number)
        .map(|(_, s)| s)
}

fn step_number(index: usize, step: &glint_github::Step) -> u32 {
    if step.number == 0 {
        saturate::<u32>(index).saturating_add(1)
    } else {
        step.number
    }
}

/// The GitHub Actions view. See the [module docs](self).
pub struct ActionsTool {
    focus_handle: FocusHandle,
    model: ActionsModel,
    rows: Vec<Row>,
    /// Open runs, jobs and workflows.
    expanded: HashSet<Node>,
    /// Closed sections (both are open at first).
    collapsed: HashSet<Node>,
    selected: Option<Node>,
    scroll: ScrollHandle,
    /// The run a cancel asks about, while the question shows.
    asking_cancel: Option<Box<Run>>,
    /// The question's "Don't ask again" box.
    dont_ask_again: bool,
}

impl EventEmitter<ActionsEvent> for ActionsTool {}

impl Focusable for ActionsTool {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ActionsTool {
    /// An empty tool, finding out whether the project is on GitHub.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            model: ActionsModel::default(),
            rows: Vec::new(),
            expanded: HashSet::new(),
            collapsed: HashSet::new(),
            selected: None,
            scroll: ScrollHandle::new(),
            asking_cancel: None,
            dont_ask_again: false,
        }
    }

    /// Replaces what the tool shows. Open rows stay open and the selected row stays
    /// selected while they are still there.
    pub fn set_model(&mut self, model: ActionsModel, cx: &mut Context<Self>) {
        if model.head != self.model.head || model.repo != self.model.repo {
            // Another branch or repository: its runs are other runs.
            self.expanded.clear();
            self.selected = None;
        }
        self.model = model;
        self.rebuild();
        cx.notify();
    }

    /// What the tool shows.
    pub fn model(&self) -> &ActionsModel {
        &self.model
    }

    /// The header: the title and the repository, muted.
    pub fn header(&self) -> (String, Option<String>) {
        (
            TITLE.to_string(),
            self.model.repo.as_ref().map(ToString::to_string),
        )
    }

    /// The empty state shown in place of the rows, as (title, help), if one is.
    pub fn empty_state(&self) -> Option<(String, Option<String>)> {
        match self.model.access {
            Access::Unknown => None,
            Access::NoRemote => Some((
                "This project has no GitHub remote".into(),
                Some(
                    "GitHub Actions shows the workflow runs of a repository on github.com.".into(),
                ),
            )),
            Access::SignedOut => Some((
                "Sign in to GitHub to see this repository's workflow runs".into(),
                Some("Nothing is sent to GitHub before you sign in.".into()),
            )),
            Access::SignedIn => self
                .model
                .problem
                .as_ref()
                .map(|p| (p.title.clone(), p.help.clone())),
        }
    }

    /// Retry: asks for everything again.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        cx.emit(ActionsEvent::Refresh);
    }

    /// The rows as text, one per row, indented two spaces a level, with ▾ / ▸ for open
    /// and closed rows and the status marks of a job's log (tests, debugging).
    pub fn visible_rows(&self) -> Vec<String> {
        self.rows.iter().map(|row| self.row_text(row)).collect()
    }

    fn row_text(&self, row: &Row) -> String {
        let mut text = "  ".repeat(row.depth);
        match row.open() {
            Some(true) => text.push_str("▾ "),
            Some(false) => text.push_str("▸ "),
            None if matches!(row.item, Item::Note(_)) => text.push_str("  "),
            None => {}
        }
        match &row.item {
            Item::Section(label, _) => text.push_str(label),
            Item::Workflow(workflow, _) => text.push_str(&workflow.name),
            Item::Run(run, _) => {
                text.push_str(&format!(
                    "{} {} · {} · #{}",
                    run.outcome().mark(),
                    run.display_title,
                    run.name.as_deref().unwrap_or("Workflow"),
                    run.run_number
                ));
            }
            Item::Job(_, job, _) => {
                text.push_str(&format!("{} {}", job.outcome().mark(), job.name));
            }
            Item::Step(_, job, number) => {
                if let Some(step) = step_of(job, *number) {
                    text.push_str(&format!("{} {}", step.outcome().mark(), step.name));
                }
            }
            Item::Note(note) => text.push_str(note),
        }
        text
    }

    /// The muted line of the run row at `ix`, seen at `now`:
    /// `CI · #412 · 3 min ago · 1m 42s`.
    pub fn row_meta(&self, ix: usize, now: Timestamp) -> Option<String> {
        match &self.rows.get(ix)?.item {
            Item::Run(run, _) => Some(run_meta(run, now, self.model.cancelling.contains(&run.id))),
            _ => None,
        }
    }

    /// Selects the first row named `label`, else the first whose text holds it.
    pub fn select_row(&mut self, label: &str, cx: &mut Context<Self>) -> bool {
        let found = self
            .rows
            .iter()
            .position(|row| row.label() == label)
            .or_else(|| {
                self.rows
                    .iter()
                    .position(|row| self.row_text(row).contains(label))
            });
        if let Some(ix) = found {
            self.select_index(ix, cx);
        }
        found.is_some()
    }

    fn selected_index(&self) -> Option<usize> {
        let node = self.selected.as_ref()?;
        self.rows.iter().position(|row| &row.node == node)
    }

    fn select_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(ix) {
            self.selected = Some(row.node.clone());
            self.scroll.scroll_to_item(ix);
            cx.notify();
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(ix) = list::step(self.selected_index(), delta, self.rows.len()) {
            self.select_index(ix, cx);
        }
    }

    /// Opens the selected row, or steps into it when it is open (→).
    pub fn expand_selected(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_index() else {
            return;
        };
        let has_child = self
            .rows
            .get(ix + 1)
            .is_some_and(|r| r.depth > self.rows[ix].depth);
        match self.rows[ix].open() {
            Some(false) => self.set_open(ix, true, cx),
            Some(true) if has_child => self.select_index(ix + 1, cx),
            _ => {}
        }
    }

    /// Closes the selected row, or steps to its parent (←).
    pub fn collapse_selected(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_index() else {
            return;
        };
        if self.rows[ix].open() == Some(true) {
            self.set_open(ix, false, cx);
            return;
        }
        let depth = self.rows[ix].depth;
        if depth > 0
            && let Some(parent) = (0..ix).rev().find(|&i| self.rows[i].depth < depth)
        {
            self.select_index(parent, cx);
        }
    }

    /// What ↵ does on the selected row: a job opens its log, a step the log at that step,
    /// anything else opens or closes.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected_index() {
            self.activate(ix, cx);
        }
    }

    fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        match row.item {
            Item::Job(run, job, _) => cx.emit(ActionsEvent::OpenLog {
                run,
                job,
                step: None,
            }),
            Item::Step(run, job, number) => cx.emit(ActionsEvent::OpenLog {
                run,
                job,
                step: Some(number),
            }),
            _ => {
                if let Some(open) = row.open() {
                    self.set_open(ix, !open, cx);
                }
            }
        }
    }

    fn set_open(&mut self, ix: usize, open: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        match &row.node {
            Node::BranchSection | Node::WorkflowsSection => {
                if open {
                    self.collapsed.remove(&row.node);
                } else {
                    self.collapsed.insert(row.node.clone());
                }
            }
            node => {
                if open {
                    self.expanded.insert(node.clone());
                } else {
                    self.expanded.remove(node);
                }
            }
        }
        if open {
            match &row.item {
                Item::Run(run, _)
                    if !matches!(self.model.jobs.get(&run.id), Some(Loaded::Ready(_))) =>
                {
                    self.model.jobs.insert(run.id, Loaded::Loading);
                    cx.emit(ActionsEvent::LoadJobs(run.id));
                }
                Item::Workflow(workflow, _)
                    if !matches!(
                        self.model.workflow_runs.get(&workflow.id),
                        Some(Loaded::Ready(_))
                    ) =>
                {
                    self.model
                        .workflow_runs
                        .insert(workflow.id, Loaded::Loading);
                    cx.emit(ActionsEvent::LoadWorkflowRuns(workflow.id));
                }
                _ => {}
            }
        }
        self.selected = Some(row.node.clone());
        self.rebuild();
        cx.notify();
    }

    /// The runs, jobs and workflows open now: what a refresh asks for again.
    pub fn open_runs_and_workflows(&self) -> (Vec<u64>, Vec<u64>) {
        let mut runs = Vec::new();
        let mut workflows = Vec::new();
        for node in &self.expanded {
            match node {
                Node::Run(_, run) => runs.push(*run),
                Node::Workflow(workflow) => workflows.push(*workflow),
                _ => {}
            }
        }
        runs.sort_unstable();
        runs.dedup();
        workflows.sort_unstable();
        (runs, workflows)
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        if self.model.access == Access::SignedIn && self.model.problem.is_none() {
            self.push_branch(&mut rows);
            self.push_workflows(&mut rows);
        }
        self.rows = rows;
    }

    fn note(rows: &mut Vec<Row>, depth: usize, text: impl Into<String>) {
        let ix = rows.len();
        rows.push(Row {
            node: Node::Note(ix),
            depth,
            item: Item::Note(text.into()),
        });
    }

    fn push_branch(&self, rows: &mut Vec<Row>) {
        let (label, name) = match &self.model.head {
            Some(Head::Branch(branch)) => (format!("Current branch · {branch}"), branch.clone()),
            Some(Head::Commit(sha)) => {
                let short: String = sha.chars().take(7).collect();
                (format!("Current commit · {short}"), short)
            }
            None => ("Current branch".to_string(), "this branch".to_string()),
        };
        let open = !self.collapsed.contains(&Node::BranchSection);
        rows.push(Row {
            node: Node::BranchSection,
            depth: 0,
            item: Item::Section(label, open),
        });
        if !open {
            return;
        }
        match &self.model.branch_runs {
            None => Self::note(rows, 1, "Loading…"),
            Some(runs) if runs.is_empty() => {
                Self::note(rows, 1, format!("No workflow runs on {name} yet"))
            }
            Some(runs) => {
                for run in runs {
                    self.push_run(rows, Parent::Branch, run, 1);
                }
            }
        }
    }

    fn push_workflows(&self, rows: &mut Vec<Row>) {
        let open = !self.collapsed.contains(&Node::WorkflowsSection);
        rows.push(Row {
            node: Node::WorkflowsSection,
            depth: 0,
            item: Item::Section("Workflows".into(), open),
        });
        if !open {
            return;
        }
        let workflows = match &self.model.workflows {
            None => return Self::note(rows, 1, "Loading…"),
            Some(workflows) if workflows.is_empty() => {
                return Self::note(rows, 1, "No workflows in this repository");
            }
            Some(workflows) => workflows,
        };
        for workflow in workflows {
            let node = Node::Workflow(workflow.id);
            let open = self.expanded.contains(&node);
            rows.push(Row {
                node,
                depth: 1,
                item: Item::Workflow(Box::new(workflow.clone()), open),
            });
            if !open {
                continue;
            }
            match self.model.workflow_runs.get(&workflow.id) {
                None | Some(Loaded::Loading) => Self::note(rows, 2, "Loading…"),
                Some(Loaded::Failed(error)) => Self::note(rows, 2, error.clone()),
                Some(Loaded::Ready(runs)) if runs.is_empty() => Self::note(rows, 2, "No runs yet"),
                Some(Loaded::Ready(runs)) => {
                    for run in runs {
                        self.push_run(rows, Parent::Workflow(workflow.id), run, 2);
                    }
                }
            }
        }
    }

    fn push_run(&self, rows: &mut Vec<Row>, parent: Parent, run: &Run, depth: usize) {
        let node = Node::Run(parent.clone(), run.id);
        let open = self.expanded.contains(&node);
        let boxed = Box::new(run.clone());
        rows.push(Row {
            node,
            depth,
            item: Item::Run(boxed.clone(), open),
        });
        if !open {
            return;
        }
        let jobs = match self.model.jobs.get(&run.id) {
            None | Some(Loaded::Loading) => return Self::note(rows, depth + 1, "Loading…"),
            Some(Loaded::Failed(error)) => return Self::note(rows, depth + 1, error.clone()),
            Some(Loaded::Ready(jobs)) if jobs.is_empty() => {
                return Self::note(rows, depth + 1, "No jobs");
            }
            Some(Loaded::Ready(jobs)) => jobs,
        };
        for job in jobs {
            let node = Node::Job(parent.clone(), run.id, job.id);
            let open = self.expanded.contains(&node);
            let job_box = Box::new(job.clone());
            rows.push(Row {
                node,
                depth: depth + 1,
                item: Item::Job(boxed.clone(), job_box.clone(), open),
            });
            if !open {
                continue;
            }
            for (i, step) in job.steps.iter().enumerate() {
                let number = step_number(i, step);
                rows.push(Row {
                    node: Node::Step(parent.clone(), run.id, job.id, number),
                    depth: depth + 2,
                    item: Item::Step(boxed.clone(), job_box.clone(), number),
                });
            }
        }
    }

    fn open_selected_on_github(&mut self, cx: &mut Context<Self>) {
        let url = self
            .selected_index()
            .and_then(|ix| self.rows[ix].html_url())
            .or_else(|| self.model.repo.as_ref().map(Repo::actions_url));
        if let Some(url) = url {
            cx.emit(ActionsEvent::OpenUrl(url));
        }
    }

    // ----- what changes runs -----

    /// Whether the sign-in may re-run, cancel and start runs: signed in, and nothing says
    /// otherwise.
    pub fn can_write(&self) -> bool {
        self.model.access == Access::SignedIn && self.model.read_only.is_none()
    }

    /// The selected row's context menu at `now`, each entry with whether it can be chosen:
    /// a run's actions as its state allows, Run Workflow… on a workflow whose file has
    /// `workflow_dispatch`, then Open on GitHub and a job's Open Log.
    pub fn menu_entries(&self, now: Timestamp) -> Vec<(MenuEntry, bool)> {
        let Some(row) = self.selected_index().and_then(|ix| self.rows.get(ix)) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        let write = self.can_write();
        match &row.item {
            Item::Run(run, _) if write => {
                let waiting = self.model.busy.contains(&run.id);
                if run.can_rerun(now) {
                    entries.push((MenuEntry::Rerun, !waiting));
                }
                if run.can_rerun_failed_jobs(now) {
                    entries.push((MenuEntry::RerunFailedJobs, !waiting));
                }
                if run.can_cancel() {
                    let cancelling = self.model.cancelling.contains(&run.id);
                    entries.push((MenuEntry::CancelRun, !waiting && !cancelling));
                }
            }
            Item::Workflow(workflow, _)
                if write && self.model.dispatchable.contains(&workflow.id) =>
            {
                entries.push((MenuEntry::RunWorkflow, true));
            }
            _ => {}
        }
        match &row.item {
            Item::Section(..) | Item::Note(_) => {}
            _ => entries.push((MenuEntry::OpenOnGitHub, row.html_url().is_some())),
        }
        if matches!(row.item, Item::Job(..) | Item::Step(..)) {
            entries.push((MenuEntry::OpenLog, true));
        }
        entries
    }

    /// Whether `entry` can be chosen on the selected row now.
    fn offers(&self, entry: MenuEntry) -> bool {
        self.menu_entries(Timestamp::now())
            .into_iter()
            .any(|(e, enabled)| e == entry && enabled)
    }

    fn selected_run(&self) -> Option<Box<Run>> {
        match &self.rows.get(self.selected_index()?)?.item {
            Item::Run(run, _) => Some(run.clone()),
            _ => None,
        }
    }

    /// Re-run on the selected run: sent at once, as VS Code's extension does. Nothing on a
    /// row it does not fit.
    pub fn rerun_selected(&mut self, cx: &mut Context<Self>) {
        if self.offers(MenuEntry::Rerun)
            && let Some(run) = self.selected_run()
        {
            cx.emit(ActionsEvent::Rerun(run.id));
        }
    }

    /// Re-run Failed Jobs on the selected run.
    pub fn rerun_selected_failed_jobs(&mut self, cx: &mut Context<Self>) {
        if self.offers(MenuEntry::RerunFailedJobs)
            && let Some(run) = self.selected_run()
        {
            cx.emit(ActionsEvent::RerunFailedJobs(run.id));
        }
    }

    /// Cancel Run on the selected run: the question first while
    /// `glint.github.confirmCancelRun` is on, else at once.
    pub fn cancel_selected(&mut self, cx: &mut Context<Self>) {
        if !self.offers(MenuEntry::CancelRun) {
            return;
        }
        let Some(run) = self.selected_run() else {
            return;
        };
        if self.model.confirm_cancel {
            self.asking_cancel = Some(run);
            self.dont_ask_again = false;
            cx.notify();
        } else {
            cx.emit(ActionsEvent::Cancel(run.id));
        }
    }

    /// Run Workflow… on the selected workflow.
    pub fn run_selected_workflow(&mut self, cx: &mut Context<Self>) {
        if !self.offers(MenuEntry::RunWorkflow) {
            return;
        }
        if let Some(Item::Workflow(workflow, _)) = self
            .selected_index()
            .and_then(|ix| self.rows.get(ix))
            .map(|r| &r.item)
        {
            cx.emit(ActionsEvent::RunWorkflow(workflow.id));
        }
    }

    /// Opens the workflow `id` to its runs and selects it (after Run Workflow…, where the new
    /// run will show).
    pub fn reveal_workflow(&mut self, id: u64, cx: &mut Context<Self>) {
        self.collapsed.remove(&Node::WorkflowsSection);
        self.rebuild();
        let Some(ix) = self
            .rows
            .iter()
            .position(|row| row.node == Node::Workflow(id))
        else {
            return;
        };
        if self.rows[ix].open() == Some(false) {
            self.set_open(ix, true, cx);
        } else {
            self.select_index(ix, cx);
        }
    }

    /// The run the question before a cancel asks about, while it shows.
    pub fn asking_cancel(&self) -> Option<&Run> {
        self.asking_cancel.as_deref()
    }

    /// The question's words: its title and its detail.
    pub fn cancel_question(&self) -> Option<(String, String)> {
        let run = self.asking_cancel.as_deref()?;
        let title = format!(
            "Cancel {} #{}?",
            run.name.as_deref().unwrap_or("Workflow"),
            run.run_number
        );
        let mut detail = run.display_title.clone();
        if let Some(branch) = run.head_branch.as_deref().filter(|b| !b.is_empty()) {
            detail.push_str(&format!(" on {branch}"));
        }
        if let Some(login) = run.started_by() {
            detail.push_str(&format!(", started by {login}"));
        }
        detail.push_str(". A cancelled run cannot be resumed, only re-run from the start.");
        Some((title, detail))
    }

    /// Ticks or clears the question's "Don't ask again" box.
    pub fn set_dont_ask_again(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.dont_ask_again = checked;
        cx.notify();
    }

    /// Cancel Run (or ↵) in the question: the run is cancelled, and with "Don't ask again"
    /// ticked the question stops.
    pub fn confirm_cancel(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.asking_cancel.take() else {
            return;
        };
        if self.dont_ask_again {
            self.model.confirm_cancel = false;
            cx.emit(ActionsEvent::StopAskingBeforeCancel);
        }
        cx.emit(ActionsEvent::Cancel(run.id));
        cx.notify();
    }

    /// Keep Running (or esc) in the question: nothing is sent.
    pub fn keep_running(&mut self, cx: &mut Context<Self>) {
        if self.asking_cancel.take().is_some() {
            cx.notify();
        }
    }

    // ----- drawing -----

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let repo = self.model.repo.clone();
        // The tab says the tool's name. Without a repository there is nothing else to say.
        let header = ToolHeader::top("actions-header");
        let mut header = match &repo {
            Some(repo) => header
                .child(icon(IconName::GitBranch, px(14.), t.text.muted))
                .title(repo.to_string()),
            None => header.title(TITLE),
        };
        // Refresh asks GitHub: only signed in is there anything to ask.
        if self.model.access == Access::SignedIn {
            header = header.action(
                IconButton::new("actions-refresh", IconName::RefreshCw)
                    .tooltip("Refresh")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ActionsEvent::Refresh))),
            );
        }
        if repo.is_some() {
            header = header.action(
                IconButton::new("actions-open", IconName::ExternalLink)
                    .tooltip("Open on GitHub")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(repo) = &this.model.repo {
                            cx.emit(ActionsEvent::OpenUrl(repo.actions_url()));
                        }
                    })),
            );
        }
        header.into_any_element()
    }

    /// The line under the header that says why there are no run or workflow actions, and what to do
    /// about it.
    fn render_read_only(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.model.access != Access::SignedIn {
            return None;
        }
        let line = self.model.read_only.clone()?;
        let t = glint_theme::theme(cx).clone();
        let button = match line.remedy {
            Remedy::None => None,
            Remedy::SignIn => Some(("Sign In…", ActionsEvent::SignIn)),
            Remedy::TokenSettings => Some((
                "Token Settings",
                ActionsEvent::OpenUrl(TOKEN_SETTINGS_URL.to_string()),
            )),
        };
        Some(
            glint_ui::Card::new("actions-read-only")
                .debug_selector(|| "actions-read-only".into())
                .flex_none()
                .w_auto()
                .mx(px(12.))
                .mb(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(div().flex_none().pt(px(2.)).child(icon(
                            IconName::Lock,
                            px(12.),
                            t.text.faint,
                        )))
                        .child(div().flex_1().min_w_0().child(line.text)),
                )
                .children(button.map(|(label, event)| {
                    // A row of its own, so the button keeps its width rather than the line's.
                    div().pl(px(20.)).flex().child(
                        Button::new("actions-read-only-remedy")
                            .outline()
                            .xsmall()
                            .label(label)
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone()))),
                    )
                }))
                .into_any_element(),
        )
    }

    /// A group's heading, the same as in every other tool: the chevron, the name, and how many
    /// rows it holds at the right end once they are known.
    fn render_section(
        &self,
        ix: usize,
        row: &Row,
        label: &str,
        open: bool,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = match row.node {
            Node::BranchSection => self.model.branch_runs.as_ref().map(Vec::len),
            _ => self.model.workflows.as_ref().map(Vec::len),
        };
        let mut header = SectionHeader::new(("actions-row", ix), label.to_string())
            .collapsed(!open)
            .on_toggle(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.select_index(ix, cx);
                this.activate(ix, cx);
            }));
        if let Some(count) = count {
            header = header.count(count);
        }
        let t = glint_theme::theme(cx);
        div()
            .mx(px(6.))
            .rounded(t.radius.sm)
            .when(selected, |this| crate::ui::selected_row(this, t))
            .child(header)
            .into_any_element()
    }

    fn render_row(
        &self,
        ix: usize,
        row: &Row,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let selected = self.selected.as_ref() == Some(&row.node);
        if let Item::Section(label, open) = &row.item {
            return self.render_section(ix, row, label, *open, selected, cx);
        }
        let indent = glint_ui::style::sizes::TREE_BASE_PADDING
            + glint_ui::style::sizes::TREE_INDENT * row.depth as f32;
        let hover = t.surface.hover;
        let two_lines = matches!(row.item, Item::Run(..));
        let base = div()
            .id(("actions-row", ix))
            .test_support()
            .group(ROW_GROUP)
            .flex()
            .gap(px(6.))
            .mx(px(6.))
            .pl(indent)
            .pr(px(10.))
            .rounded(t.radius.sm)
            .whitespace_nowrap()
            .text_size(t.font.ui_size)
            .cursor_pointer()
            .map(|this| {
                if two_lines {
                    this.items_start().py(px(4.))
                } else {
                    this.items_center().h(t.metrics.row_height)
                }
            })
            .map(|this| {
                if selected {
                    crate::ui::selected_row(this, &t)
                } else {
                    this.hover(move |s| s.bg(hover))
                }
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| this.select_index(ix, cx)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.select_index(ix, cx);
                this.activate(ix, cx);
            }));
        // The chevron is a target of its own, as Structure's: it opens and closes the
        // row, while a click on the row does the row's own thing (a job opens its log).
        let toggle = cx.listener(move |this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            window.focus(&this.focus_handle, cx);
            let open = this.rows.get(ix).and_then(Row::open);
            if let Some(open) = open {
                this.set_open(ix, !open, cx);
            }
        });
        let chevron = |open: Option<bool>| {
            div()
                .id(("actions-chevron", ix))
                .test_support()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(glint_ui::style::sizes::TREE_CHEVRON)
                .when_some(open, |this, open| {
                    this.on_click(toggle).child(icon(
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        px(12.),
                        t.text.faint,
                    ))
                })
        };
        let label_color = if selected {
            t.text.primary
        } else {
            t.text.secondary
        };
        let trailing = |text: Option<String>| {
            text.map(|text| {
                div()
                    .ml_auto()
                    .pl(px(8.))
                    .flex_none()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(text)
            })
        };
        match &row.item {
            // Drawn above, as every group's heading.
            Item::Section(..) => base.into_any_element(),
            Item::Workflow(workflow, open) => {
                // ▶ on a workflow that can be started by hand, while the row is hovered or
                // selected.
                let play = (self.can_write() && self.model.dispatchable.contains(&workflow.id))
                    .then(|| {
                        let id = workflow.id;
                        div()
                            .ml_auto()
                            .flex_none()
                            .when(!selected, |this| {
                                this.invisible().group_hover(ROW_GROUP, |s| s.visible())
                            })
                            .child(
                                IconButton::new(("actions-run-workflow", ix), IconName::Play)
                                    .tooltip("Run Workflow…")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        window.focus(&this.focus_handle, cx);
                                        this.select_index(ix, cx);
                                        cx.emit(ActionsEvent::RunWorkflow(id));
                                    })),
                            )
                    });
                base.child(chevron(Some(*open)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(label_color)
                            .child(workflow.name.clone()),
                    )
                    .children(play)
                    .into_any_element()
            }
            Item::Run(run, open) => base
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(6.))
                        .items_center()
                        .h(px(16.))
                        .child(chevron(Some(*open)))
                        .child(status_icon(run.outcome(), &t)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(label_color)
                                .child(run.display_title.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.faint)
                                .child(run_meta(run, now, self.model.cancelling.contains(&run.id))),
                        ),
                )
                .into_any_element(),
            Item::Job(_, job, open) => base
                .child(chevron(Some(*open)))
                .child(status_icon(job.outcome(), &t))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(label_color)
                        .child(job.name.clone()),
                )
                .children(trailing(job.seconds().map(duration)))
                .into_any_element(),
            Item::Step(_, job, number) => {
                let Some(step) = step_of(job, *number) else {
                    return base.into_any_element();
                };
                let seconds = (step.outcome() != Outcome::Skipped)
                    .then(|| step.seconds())
                    .flatten();
                base.child(chevron(None))
                    .child(status_icon(step.outcome(), &t))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(label_color)
                            .child(step.name.clone()),
                    )
                    .children(trailing(seconds.map(duration)))
                    .into_any_element()
            }
            Item::Note(note) => base
                .cursor_default()
                .child(chevron(None))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text.faint)
                        .child(note.clone()),
                )
                .into_any_element(),
        }
    }

    fn render_empty(
        &self,
        title: String,
        help: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (icon_name, button) = match self.model.access {
            Access::NoRemote => (IconName::Unplug, None),
            Access::SignedOut => (
                IconName::Workflow,
                Some(
                    wide_button("actions-sign-in", "Sign In…", None, true, {
                        let this = cx.weak_entity();
                        move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(ActionsEvent::SignIn)).ok();
                        }
                    })
                    .into_any_element(),
                ),
            ),
            _ => (
                IconName::CircleAlert,
                Some(
                    wide_button("actions-retry", "Retry", None, false, {
                        let this = cx.weak_entity();
                        move |_, _, cx| {
                            this.update(cx, |this, cx| this.retry(cx)).ok();
                        }
                    })
                    .into_any_element(),
                ),
            ),
        };
        // `owner/repo` at the end of a title goes on a line of its own rather than breaking
        // at its slash ("This sign-in cannot see" / "glinthq/glint").
        let title = match &self.model.repo {
            Some(repo) => {
                let slug = repo.to_string();
                match title.strip_suffix(&format!(" {slug}")) {
                    Some(head) => format!("{head}\n{slug}"),
                    None => title,
                }
            }
            None => title,
        };
        let mut empty = EmptyActions::new(title).icon(icon_name);
        if let Some(help) = help {
            empty = empty.description(help);
        }
        if let Some(button) = button {
            empty = empty.button(button);
        }
        empty.into_any_element()
    }
}

/// The muted line of a run: `CI · #412 · 3 min ago · 1m 42s`. The age is from the run's
/// end once it has ended, from its start while it runs. A re-run has its attempt
/// (`attempt 2`), as github.com shows it; a run whose cancel GitHub accepted says
/// `cancelling…` until it has finished.
fn run_meta(run: &Run, now: Timestamp, cancelling: bool) -> String {
    let mut parts = vec![
        run.name.clone().unwrap_or_else(|| "Workflow".into()),
        format!("#{}", run.run_number),
    ];
    if run.run_attempt > 1 {
        parts.push(format!("attempt {}", run.run_attempt));
    }
    if cancelling && !run.finished() {
        parts.push("cancelling…".into());
        return parts.join(" · ");
    }
    let when = if run.status == "completed" {
        run.updated_at.as_deref().and_then(Timestamp::parse)
    } else {
        run.started()
    };
    if let Some(when) = when {
        parts.push(ago(when, now));
    }
    if let Some(seconds) = run.seconds(now) {
        parts.push(duration(seconds));
    }
    parts.join(" · ")
}

/// The icon and colour of an outcome.
pub fn outcome_style(outcome: Outcome, t: &Theme) -> (IconName, Hsla) {
    match outcome {
        Outcome::Passed => (IconName::Check, t.accent.primary),
        Outcome::Failed => (IconName::X, t.status.error),
        Outcome::Running => (IconName::Circle, t.status.warning),
        Outcome::Skipped => (IconName::CircleSlash, t.text.muted),
    }
}

fn status_icon(outcome: Outcome, t: &Theme) -> AnyElement {
    let (name, color) = outcome_style(outcome, t);
    icon(name, px(14.), color).into_any_element()
}

impl Render for ActionsTool {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let header = self.render_header(cx);
        let root = tool_root(&t)
            .id("actions-tool")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .child(header)
            .child(
                // The header's progress while GitHub is asked.
                div()
                    .h(px(2.))
                    .mx(px(12.))
                    .flex_none()
                    .rounded_full()
                    .when(self.model.loading, |this| this.bg(t.accent.soft)),
            );
        if let Some((title, help)) = self.empty_state() {
            let empty = self.render_empty(title, help, cx);
            return root.child(empty).into_any_element();
        }
        let read_only = self.render_read_only(cx);
        let question = self.cancel_question();
        let keyboard = crate::dialog::keyboard_while_asking(
            question.is_some(),
            &self.focus_handle,
            window,
            cx,
        );
        let question = question.map(|(title, detail)| {
            ConfirmDialog::new(&keyboard, title, MenuEntry::CancelRun.label())
                .detail(detail)
                .cancel_label("Keep Running")
                .dont_ask_again(
                    self.dont_ask_again,
                    cx.listener(|this, checked: &bool, _, cx| {
                        this.set_dont_ask_again(*checked, cx)
                    }),
                )
                .on_confirm(cx.listener(|this, _, _, cx| this.confirm_cancel(cx)))
                .on_cancel(cx.listener(|this, _, _, cx| this.keep_running(cx)))
        });
        let now = Timestamp::now();
        let rows: Vec<AnyElement> = self
            .rows
            .clone()
            .iter()
            .enumerate()
            .map(|(ix, row)| self.render_row(ix, row, now, cx))
            .collect();
        let menu_focus = self.focus_handle.clone();
        let this = cx.weak_entity();
        root.on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageDown, _, cx| this.move_selection(PAGE, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageUp, _, cx| this.move_selection(-PAGE, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectFirst, _, cx| {
                this.selected = None;
                this.move_selection(1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectLast, _, cx| {
                this.selected = None;
                this.move_selection(-1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| this.open_selected(cx)))
            .on_action(cx.listener(|this, _: &list::PreviewSelected, _, cx| this.open_selected(cx)))
            .on_action(
                cx.listener(|this, _: &list::ExpandSelected, _, cx| this.expand_selected(cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::CollapseSelected, _, cx| this.collapse_selected(cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_selected_on_github(cx)),
            )
            // Signed out, without a GitHub remote or with a sign-in that can only read, the
            // commands go on to the app, which says why they do nothing.
            .on_action(cx.listener(|this, _: &RerunRun, _, cx| {
                if this.can_write() {
                    this.rerun_selected(cx)
                } else {
                    cx.propagate()
                }
            }))
            .on_action(cx.listener(|this, _: &RerunFailedJobs, _, cx| {
                if this.can_write() {
                    this.rerun_selected_failed_jobs(cx)
                } else {
                    cx.propagate()
                }
            }))
            .on_action(cx.listener(|this, _: &CancelRun, _, cx| {
                if this.can_write() {
                    this.cancel_selected(cx)
                } else {
                    cx.propagate()
                }
            }))
            .on_action(cx.listener(|this, _: &RunWorkflow, _, cx| {
                if this.can_write() {
                    this.run_selected_workflow(cx)
                } else {
                    cx.propagate()
                }
            }))
            // ↵ / esc answer the question before a cancel while it shows.
            .when(self.asking_cancel.is_some(), |this| {
                this.capture_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                    this.confirm_cancel(cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &list::Cancel, _, cx| {
                    this.keep_running(cx);
                    cx.stop_propagation();
                }))
            })
            .children(read_only)
            .child(
                div()
                    .id("actions-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pb(px(8.))
                    .children(rows)
                    .context_menu(move |menu, window, cx| {
                        let entries = this
                            .upgrade()
                            .map(|tool| tool.read(cx).menu_entries(Timestamp::now()))
                            .unwrap_or_default();
                        let locale = glint_ui::locale(cx);
                        let mut menu = menu.returns_focus_to(menu_focus.clone());
                        let mut wrote = false;
                        for (entry, enabled) in entries {
                            // The actions that change something stand apart from the rest.
                            if wrote && !entry.writes() {
                                menu = menu.separator();
                            }
                            wrote = entry.writes();
                            menu = menu.item(
                                action_row(
                                    glint_l10n::translate(locale, entry.label()),
                                    entry.action(),
                                    &menu_focus,
                                    window,
                                    cx,
                                )
                                .icon(entry.icon())
                                .disabled(!enabled),
                            );
                        }
                        menu
                    }),
            )
            .children(question)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_github::fake::answers;
    use gpui_kit::AppContext as _;

    fn model() -> ActionsModel {
        let runs: serde_json::Value = serde_json::from_str(answers::BRANCH_RUNS).expect("runs");
        let runs: Vec<Run> =
            serde_json::from_value(runs["workflow_runs"].clone()).expect("runs parse");
        let workflows: serde_json::Value =
            serde_json::from_str(answers::WORKFLOWS).expect("workflows");
        let workflows: Vec<Workflow> =
            serde_json::from_value(workflows["workflows"].clone()).expect("workflows parse");
        ActionsModel {
            access: Access::SignedIn,
            repo: Some(Repo {
                owner: "glinthq".into(),
                name: "glint".into(),
            }),
            head: Some(Head::Branch("main".into())),
            branch_runs: Some(runs),
            workflows: Some(workflows),
            ..ActionsModel::default()
        }
    }

    /// The recorded runs, the newest of them created a few minutes ago.
    fn recent_model() -> ActionsModel {
        let runs: serde_json::Value =
            serde_json::from_str(&answers::recent(answers::BRANCH_RUNS, 3)).expect("runs");
        let mut runs: Vec<Run> =
            serde_json::from_value(runs["workflow_runs"].clone()).expect("runs parse");
        // #411 still runs.
        runs[2].status = "in_progress".into();
        runs[2].conclusion = None;
        ActionsModel {
            branch_runs: Some(runs),
            dispatchable: HashSet::from([answers::CI]),
            confirm_cancel: true,
            ..model()
        }
    }

    fn menu_of(
        tool: &gpui_kit::Entity<ActionsTool>,
        row: &str,
        now: Timestamp,
        cx: &mut gpui_kit::TestAppContext,
    ) -> Vec<(MenuEntry, bool)> {
        tool.update(cx, |tool, cx| {
            assert!(tool.select_row(row, cx), "{row}");
            tool.menu_entries(now)
        })
    }

    /// A run's menu follows its state and GitHub's 30 days.
    #[gpui_kit::test]
    fn a_runs_menu_follows_its_state(cx: &mut gpui_kit::TestAppContext) {
        use MenuEntry::*;
        cx.update(glint_theme::init);
        let tool = cx.new(ActionsTool::new);
        tool.update(cx, |tool, cx| tool.set_model(recent_model(), cx));
        let now = Timestamp::now();

        // #412 failed: Re-run and Re-run Failed Jobs, no Cancel Run.
        assert_eq!(
            menu_of(&tool, "#412", now, cx),
            [(Rerun, true), (RerunFailedJobs, true), (OpenOnGitHub, true)]
        );
        // #87 passed: Re-run only.
        assert_eq!(
            menu_of(&tool, "#87", now, cx),
            [(Rerun, true), (OpenOnGitHub, true)]
        );
        // #410 was cancelled: Re-run (GitHub's docs do not say it takes its cancelled jobs
        // for failed ones).
        assert_eq!(
            menu_of(&tool, "#410", now, cx),
            [(Rerun, true), (OpenOnGitHub, true)]
        );
        // #411 runs: Cancel Run only.
        assert_eq!(
            menu_of(&tool, "#411", now, cx),
            [(CancelRun, true), (OpenOnGitHub, true)]
        );
        // Past GitHub's 30 days: no re-run.
        let late = Timestamp(now.0 + 31 * 86_400);
        assert_eq!(menu_of(&tool, "#412", late, cx), [(OpenOnGitHub, true)]);

        // While an action is on its way, the run's actions wait; a cancel GitHub accepted
        // is not offered again.
        tool.update(cx, |tool, cx| {
            let mut model = tool.model().clone();
            model.busy.insert(answers::RUN);
            model.cancelling.insert(9003);
            tool.set_model(model, cx);
        });
        assert_eq!(
            menu_of(&tool, "#412", now, cx),
            [
                (Rerun, false),
                (RerunFailedJobs, false),
                (OpenOnGitHub, true)
            ]
        );
        assert_eq!(
            menu_of(&tool, "#411", now, cx),
            [(CancelRun, false), (OpenOnGitHub, true)]
        );
        let meta = tool.read_with(cx, |tool, _| {
            let ix = tool.selected_index().expect("selected");
            tool.row_meta(ix, now)
        });
        assert_eq!(meta.as_deref(), Some("CI · #411 · cancelling…"));

        // Run Workflow… on a workflow whose file has workflow_dispatch, and on no other.
        assert_eq!(
            menu_of(&tool, "CI", now, cx),
            [(RunWorkflow, true), (OpenOnGitHub, true)]
        );
        assert_eq!(menu_of(&tool, "Release", now, cx), [(OpenOnGitHub, true)]);

        // A sign-in that cannot write: no actions anywhere, and the line says why.
        tool.update(cx, |tool, cx| {
            let mut model = recent_model();
            model.read_only = Some(ReadOnlyLine {
                text: "This token can only read Actions.".into(),
                remedy: Remedy::TokenSettings,
            });
            tool.set_model(model, cx);
        });
        assert_eq!(menu_of(&tool, "#412", now, cx), [(OpenOnGitHub, true)]);
        assert_eq!(menu_of(&tool, "#411", now, cx), [(OpenOnGitHub, true)]);
        assert_eq!(menu_of(&tool, "CI", now, cx), [(OpenOnGitHub, true)]);
        assert!(!tool.read_with(cx, |tool, _| tool.can_write()));
    }

    /// Cancel Run asks first; Keep Running sends nothing; "Don't ask again" stops asking.
    #[gpui_kit::test]
    fn cancel_asks_first(cx: &mut gpui_kit::TestAppContext) {
        cx.update(glint_theme::init);
        let tool = cx.new(ActionsTool::new);
        tool.update(cx, |tool, cx| tool.set_model(recent_model(), cx));
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|cx| {
            cx.subscribe(&tool, move |_, event: &ActionsEvent, _| {
                seen.borrow_mut().push(event.clone())
            })
            .detach()
        });
        tool.update(cx, |tool, cx| {
            tool.select_row("#411", cx);
            tool.cancel_selected(cx);
        });
        assert!(
            events.borrow().is_empty(),
            "nothing is sent before the answer"
        );
        let question = tool.read_with(cx, |tool, _| tool.cancel_question());
        let (title, detail) = question.expect("the question");
        assert_eq!(title, "Cancel CI #411?");
        assert_eq!(
            detail,
            "Merge research on eight VS Code extensions, and specs 010-012 on main, started by \
             octocat. A cancelled run cannot be resumed, only re-run from the start."
        );
        tool.update(cx, |tool, cx| tool.keep_running(cx));
        assert!(events.borrow().is_empty());
        assert!(tool.read_with(cx, |tool, _| tool.asking_cancel().is_none()));

        // Cancel Run with "Don't ask again".
        tool.update(cx, |tool, cx| {
            tool.cancel_selected(cx);
            tool.set_dont_ask_again(true, cx);
            tool.confirm_cancel(cx);
        });
        assert_eq!(
            events.borrow().as_slice(),
            [
                ActionsEvent::StopAskingBeforeCancel,
                ActionsEvent::Cancel(9003)
            ]
        );
        // From now on it acts at once.
        events.borrow_mut().clear();
        tool.update(cx, |tool, cx| tool.cancel_selected(cx));
        assert_eq!(events.borrow().as_slice(), [ActionsEvent::Cancel(9003)]);
        assert!(tool.read_with(cx, |tool, _| tool.asking_cancel().is_none()));
    }

    #[gpui_kit::test]
    fn rows_open_and_close(cx: &mut gpui_kit::TestAppContext) {
        cx.update(glint_theme::init);
        let tool = cx.new(ActionsTool::new);
        tool.update(cx, |tool, cx| tool.set_model(model(), cx));
        let rows = tool.read_with(cx, |tool, _| tool.visible_rows());
        assert_eq!(rows[0], "▾ Current branch · main");
        assert_eq!(rows[5], "▾ Workflows");
        // Opening a run asks for its jobs once.
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = asked.clone();
        cx.update(|cx| {
            cx.subscribe(&tool, move |_, event: &ActionsEvent, _| {
                seen.borrow_mut().push(event.clone())
            })
            .detach()
        });
        tool.update(cx, |tool, cx| {
            assert!(tool.select_row("#412", cx));
            tool.expand_selected(cx);
        });
        assert_eq!(asked.borrow().as_slice(), &[ActionsEvent::LoadJobs(9001)]);
        let rows = tool.read_with(cx, |tool, _| tool.visible_rows());
        assert_eq!(rows[2], "      Loading…");
        // ← closes it, ← again goes to the section.
        tool.update(cx, |tool, cx| {
            tool.collapse_selected(cx);
            tool.collapse_selected(cx);
        });
        let selected = tool.read_with(cx, |tool, _| tool.selected_index());
        assert_eq!(selected, Some(0));
        // Signed out: an empty state and no rows.
        tool.update(cx, |tool, cx| {
            let mut signed_out = model();
            signed_out.access = Access::SignedOut;
            tool.set_model(signed_out, cx)
        });
        assert!(tool.read_with(cx, |tool, _| tool.visible_rows().is_empty()));
        assert_eq!(
            tool.read_with(cx, |tool, _| tool.empty_state().map(|(t, _)| t)),
            Some("Sign in to GitHub to see this repository's workflow runs".to_string())
        );
    }
    /// A click on a job's chevron opens its steps, and one on its row its log.
    #[gpui_kit::test]
    fn a_click_on_a_jobs_chevron_opens_its_steps(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        crate::test_support::views::setup(cx);
        let (tool, cx) = cx.add_window_view(|_, cx| ActionsTool::new(cx));
        tool.update(cx, |tool, cx| {
            let jobs: serde_json::Value = serde_json::from_str(answers::JOBS).expect("jobs");
            let jobs: Vec<Job> = serde_json::from_value(jobs["jobs"].clone()).expect("jobs parse");
            let mut model = model();
            model.jobs.insert(answers::RUN, Loaded::Ready(jobs));
            tool.set_model(model, cx);
            assert!(tool.select_row("#412", cx));
            tool.expand_selected(cx);
        });
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|_, cx| {
            cx.subscribe(&tool, move |_, event: &ActionsEvent, _| {
                seen.borrow_mut().push(event.clone())
            })
            .detach()
        });
        let rows = tool.read_with(cx, |tool, _| tool.visible_rows());
        let job = rows
            .iter()
            .position(|row| row.contains("test (macos-latest)"));
        let job = job.expect("the job's row");
        let mut click = |part: &'static str| {
            cx.update(|window, cx| {
                window.render_frame(cx);
                window.click((part, job), cx);
            });
            let rows = tool.read_with(cx, |tool, _| tool.visible_rows());
            rows[job + 1].contains("Set up job")
        };
        assert!(click("actions-chevron"), "its steps show");
        assert!(!click("actions-chevron"), "and are hidden again");
        assert_eq!(events.borrow().as_slice(), [], "without a log");
        assert!(!click("actions-row"));
        let events = events.borrow();
        assert!(
            matches!(
                events.as_slice(),
                [ActionsEvent::OpenLog { step: None, .. }]
            ),
            "{events:?}"
        );
    }
}
