//! The window's side of GitHub (`glint_base::github`): the sign-in dialog, the Run workflow form, the
//! workflow picker, the title bar's status dot and the commands.

use std::path::Path;

use glint_github::{Error as ApiError, Job, Repo, Run, TOKEN_SETTINGS_URL};
use glint_kit::tooltip::TooltipTrigger as _;
use glint_tools::actions::Access;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};

use super::Workspace;
use super::github_run::{RunFormEvent, RunWorkflowDialog};
use super::github_sign_in::{SignInDialog, SignInEvent};
use glint_base::github::{
    ActionsStatus, GitHubActions, GitHubEvent, OPEN_STARTED_RUN_COMMAND, RowCommand, RunRequest,
    SignIn, TOKEN_SETTINGS_COMMAND, account, dispatch_refusal,
};
use glint_base::item::ItemHandle;
use glint_base::notifications::Notification;
use glint_base::project::ProjectState;
use glint_base::tools::ToolId;
use glint_pickers::workflow_picker::WorkflowPicker;
use glint_tabs::items::log::LogItem;
use glint_ui::picker::Picker;
use gpui_kit::DismissEvent;

// ----- the workspace's side -----

/// A window's GitHub: its runs, and the sign-in dialog, the Run workflow form and the
/// workflow picker while they show.
pub(super) struct WorkspaceGitHub {
    pub(super) actions: Entity<GitHubActions>,
    dialog: Option<(Entity<SignInDialog>, Option<FocusHandle>, Subscription)>,
    form: Option<RunForm>,
    picker: Option<(
        Entity<Picker<WorkflowPicker>>,
        Option<FocusHandle>,
        Subscription,
    )>,
    /// The page of the run GitHub started last (Open on GitHub of "Requested a run").
    started_run: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// The Run workflow form while it shows.
struct RunForm {
    dialog: Entity<RunWorkflowDialog>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
    /// The listing of the environments for an `environment` input.
    _environments: Option<Task<()>>,
}

impl WorkspaceGitHub {
    /// The window's GitHub, following `project`.
    pub(super) fn new(
        project: Option<Entity<ProjectState>>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let actions = cx.new(|cx| GitHubActions::new(project, cx));
        let active = window.is_window_active();
        actions.update(cx, |actions, cx| actions.set_active(active, cx));
        let subscriptions = vec![
            cx.subscribe_in(
                &actions,
                window,
                |this, _, event: &GitHubEvent, window, cx| match event.clone() {
                    GitHubEvent::Notify(notification) => this.notify(notification, cx),
                    GitHubEvent::OpenLog { run, job, step } => {
                        this.open_job_log(&run, &job, step, window, cx)
                    }
                    GitHubEvent::RunWorkflow(request) => this.open_run_form(*request, window, cx),
                },
            ),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                this.git
                    .github
                    .actions
                    .update(cx, |actions, cx| actions.set_active(active, cx));
            }),
            // The title bar's dot follows the runs.
            cx.observe(&actions, |_, _, cx| cx.notify()),
        ];
        Self {
            actions,
            dialog: None,
            form: None,
            picker: None,
            started_run: None,
            _subscriptions: subscriptions,
        }
    }
}

impl Workspace {
    /// The window's GitHub Actions: the repository, its runs, the refresh.
    pub fn github_actions(&self) -> &Entity<GitHubActions> {
        &self.git.github.actions
    }

    /// The title bar's dot after the branch, when it is drawn.
    pub fn actions_status(&self, cx: &App) -> Option<ActionsStatus> {
        self.git.github.actions.read(cx).status(cx)
    }

    /// Esc: cancels the GitHub dialog on top (the Run Workflow form, else the sign-in
    /// dialog). Returns whether one was open.
    pub(super) fn cancel_github_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(form) = &self.git.github.form {
            let dialog = form.dialog.clone();
            dialog.update(cx, |dialog, cx| dialog.cancel(cx));
            return true;
        }
        if let Some(dialog) = self.github_sign_in() {
            dialog.update(cx, |dialog, cx| dialog.cancel(cx));
            return true;
        }
        false
    }

    /// The sign-in dialog, while it shows.
    pub fn github_sign_in(&self) -> Option<Entity<SignInDialog>> {
        self.git
            .github
            .dialog
            .as_ref()
            .map(|(dialog, _, _)| dialog.clone())
    }

    /// The project changed: GitHub follows it.
    pub(super) fn github_project_changed(&mut self, cx: &mut Context<Self>) {
        let project = self.project.clone();
        self.git
            .github
            .actions
            .update(cx, |actions, cx| actions.set_project(project, cx));
    }

    /// The 6px dot after the branch in the title bar, with its tooltip; a click opens
    /// GitHub Actions.
    pub(super) fn render_actions_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.actions_status(cx)?;
        let t = glint_theme::theme(cx).clone();
        let color = glint_tools::actions::outcome_style(status.outcome, &t).1;
        let tooltip = status.tooltip;
        Some(
            div()
                .id("workspace-actions-status")
                .debug_selector(|| "workspace-actions-status".into())
                .flex()
                .items_center()
                .justify_center()
                .size(px(14.))
                .rounded_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    // The branch item under the dot opens the branch picker on a click.
                    cx.stop_propagation();
                })
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_tool(ToolId::Actions, window, cx);
                }))
                .tip(move |_, _| glint_ui::tooltip(tooltip.clone()))
                .child(div().size(px(6.)).rounded_full().bg(color))
                .into_any_element(),
        )
    }

    /// `glint.github.signIn`: the sign-in dialog.
    pub fn open_github_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.github.dialog.is_some() {
            return;
        }
        let before = window.focused(cx);
        let account = account(cx);
        let dialog = cx.new(|cx| SignInDialog::new(account, window, cx));
        let done = cx.subscribe_in(
            &dialog,
            window,
            |this, _, event: &SignInEvent, window, cx| {
                if let Some((_, before, _)) = this.git.github.dialog.take()
                    && let Some(before) = before
                {
                    window.focus(&before, cx);
                }
                if let SignInEvent::SignedIn { login, not_kept } = event {
                    this.notify(
                        Notification::success(format!("Signed in to GitHub as {login}")),
                        cx,
                    );
                    if let Some(why) = not_kept {
                        this.notify(
                            Notification::warning("The token could not be kept in the keychain")
                                .message(format!(
                                    "{why}. Glint will ask you to sign in again after a restart."
                                )),
                            cx,
                        );
                    }
                }
                cx.notify();
            },
        );
        dialog.update(cx, |dialog, cx| dialog.take_focus(window, cx));
        self.git.github.dialog = Some((dialog, before, done));
        cx.notify();
    }

    // ----- what changes runs -----

    /// Why GitHub's writes cannot be offered here, if they cannot: signed out, no GitHub
    /// remote, or a sign-in that can only read. `starting`: the words of Run Workflow….
    fn writes_unavailable(&self, starting: bool, cx: &App) -> Option<Notification> {
        let actions = self.git.github.actions.read(cx);
        match actions.access(cx) {
            Access::SignedIn => {}
            Access::SignedOut => {
                let text = if starting {
                    "Sign in to GitHub to start workflows"
                } else {
                    "Sign in to GitHub to re-run and cancel workflow runs"
                };
                return Some(Notification::info(text).action("Sign In…", "glint.github.signIn"));
            }
            Access::NoRemote => {
                return Some(Notification::info("This project has no GitHub remote"));
            }
            Access::Unknown => {
                return Some(Notification::info(
                    "Glint is still reading this project's remotes",
                ));
            }
        }
        let reason = actions.read_only()?;
        let repo = actions.repo()?;
        let cli = matches!(actions.account.read(cx).sign_in(), SignIn::Cli { .. });
        let notification = Notification::info(reason.sentence(repo, cli));
        Some(match reason.remedy() {
            glint_github::Remedy::None => notification,
            glint_github::Remedy::SignIn => notification.action("Sign In…", "glint.github.signIn"),
            glint_github::Remedy::TokenSettings => {
                notification.action("Token Settings", TOKEN_SETTINGS_COMMAND)
            }
        })
    }

    /// A command of the selected run or workflow (`glint.github.rerunSelectedRun`, …) that
    /// reached the workspace: GitHub Actions passed it on because it cannot act (signed
    /// out, no GitHub remote, a sign-in that can only read), and the workspace says why;
    /// or the tool did not have the keyboard, and it gets the command.
    pub fn github_row_command(&mut self, command: RowCommand, cx: &mut Context<Self>) {
        let starting = command == RowCommand::RunWorkflow;
        if let Some(notification) = self.writes_unavailable(starting, cx) {
            self.notify(notification, cx);
            return;
        }
        let tools = self
            .git
            .github
            .actions
            .update(cx, |actions, _| actions.open_tools());
        for tool in tools {
            tool.update(cx, |tool, cx| match command {
                RowCommand::Rerun => tool.rerun_selected(cx),
                RowCommand::RerunFailedJobs => tool.rerun_selected_failed_jobs(cx),
                RowCommand::Cancel => tool.cancel_selected(cx),
                RowCommand::RunWorkflow => tool.run_selected_workflow(cx),
            });
        }
    }

    /// `glint.github.runWorkflow`: the workflows that can be started by hand, the open
    /// file's first; with exactly one, its form at once.
    pub fn run_github_workflow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(notification) = self.writes_unavailable(true, cx) {
            self.notify(notification, cx);
            return;
        }
        let active = self.active_editor(cx).and_then(|editor| {
            editor
                .read(cx)
                .document(cx)
                .read(cx)
                .path()
                .map(Path::to_path_buf)
        });
        let (access, read) = self.git.github.actions.update(cx, |actions, cx| {
            (actions.ensure_access(cx), actions.read_workflows_now(cx))
        });
        cx.spawn_in(window, async move |this, cx| {
            access.await;
            let found = read.await;
            this.update_in(cx, |this, window, cx| {
                // What the sign-in may write is known now.
                if let Some(notification) = this.writes_unavailable(true, cx) {
                    this.notify(notification, cx);
                    return;
                }
                let actions = this.git.github.actions.clone();
                let mut requests: Vec<RunRequest> = found
                    .into_iter()
                    .map(|local| actions.read(cx).run_request(local))
                    .collect();
                if let Some(active) = &active
                    && let Some(at) = requests.iter().position(|r| &r.workflow.file == active)
                {
                    let first = requests.remove(at);
                    requests.insert(0, first);
                }
                match requests.len() {
                    0 => this.notify(
                        Notification::info(
                            "No workflow in this project can be started by hand: none has workflow_dispatch",
                        ),
                        cx,
                    ),
                    1 => {
                        let request = requests.remove(0);
                        this.open_run_form(request, window, cx)
                    }
                    _ => this.open_workflow_picker(requests, window, cx),
                }
            }).ok();
        })
        .detach();
    }

    fn open_workflow_picker(
        &mut self,
        requests: Vec<RunRequest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popup(window, cx);
        let return_focus = window.focused(cx);
        let open = Self::taking(
            |workspace, request, window, cx| {
                workspace.close_workflow_picker(window, cx);
                workspace.open_run_form(request, window, cx)
            },
            cx,
        );
        let delegate = WorkflowPicker::new(open, requests);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_workflow_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.git.github.picker = Some((picker, return_focus, subscription));
        cx.notify();
    }

    /// Closes "GitHub: Run Workflow…".
    pub fn close_workflow_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, return_focus, _)) = self.git.github.picker.take() {
            if let Some(handle) = return_focus {
                window.focus(&handle, cx);
            }
            cx.notify();
        }
    }

    /// The open "GitHub: Run Workflow…" (tests).
    pub fn workflow_picker(&self) -> Option<&Entity<Picker<WorkflowPicker>>> {
        self.git.github.picker.as_ref().map(|(picker, _, _)| picker)
    }

    /// The Run workflow form, while it shows.
    pub fn github_run_form(&self) -> Option<Entity<RunWorkflowDialog>> {
        self.git
            .github
            .form
            .as_ref()
            .map(|form| form.dialog.clone())
    }

    /// Opens the Run workflow form for `request`, on the current branch as GitHub has it.
    pub fn open_run_form(
        &mut self,
        request: RunRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(notification) = self.writes_unavailable(true, cx) {
            self.notify(notification, cx);
            return;
        }
        if self.git.github.form.is_some() {
            return;
        }
        let return_focus = window.focused(cx);
        let git_ref = self.git.github.actions.read(cx).initial_ref();
        let dialog = cx.new(|cx| RunWorkflowDialog::new(request, git_ref, window, cx));
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            |this, dialog, event: &RunFormEvent, window, cx| match event.clone() {
                RunFormEvent::Cancelled => this.close_run_form(window, cx),
                RunFormEvent::Run { git_ref, inputs } => {
                    this.send_run_form(dialog.clone(), git_ref, inputs, window, cx)
                }
            },
        );
        let environments = dialog.read(cx).wants_environments().then(|| {
            let listed = self
                .git
                .github
                .actions
                .update(cx, |actions, cx| actions.environments(cx));
            let weak = dialog.downgrade();
            cx.spawn_in(window, async move |_, cx| {
                let listed = listed.await;
                let names = listed.map(|list| list.into_iter().map(|e| e.name).collect());
                weak.update_in(cx, |dialog, window, cx| {
                    dialog.set_environments(names, window, cx)
                })
                .ok();
            })
        });
        dialog.update(cx, |dialog, cx| dialog.take_focus(window, cx));
        self.git.github.form = Some(RunForm {
            dialog,
            return_focus,
            _subscription: subscription,
            _environments: environments,
        });
        cx.notify();
    }

    fn close_run_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.git.github.form.take() {
            if let Some(handle) = form.return_focus {
                window.focus(&handle, cx);
            }
            cx.notify();
        }
    }

    /// Run in the form: asks GitHub to start the workflow. Accepted, the form closes with
    /// a notification; refused, it stays with GitHub's words at its foot.
    fn send_run_form(
        &mut self,
        dialog: Entity<RunWorkflowDialog>,
        git_ref: String,
        inputs: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = dialog.read(cx).request().clone();
        let repo = self
            .git
            .github
            .actions
            .read(cx)
            .repo()
            .map_or_else(|| "this repository".to_string(), ToString::to_string);
        let sent = self.git.github.actions.update(cx, |actions, cx| {
            actions.dispatch(&request, git_ref.clone(), inputs, cx)
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = sent.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(dispatched) => {
                    this.close_run_form(window, cx);
                    let notification = Notification::success(format!(
                        "Requested a run of {} on {git_ref}",
                        request.name
                    ));
                    let page = dispatched.html_url.is_some();
                    this.git.github.started_run = dispatched.html_url;
                    this.notify(
                        if page {
                            notification.action("Open on GitHub", OPEN_STARTED_RUN_COMMAND)
                        } else {
                            notification
                        },
                        cx,
                    );
                }
                Err(ApiError::SignedOut) => this.close_run_form(window, cx),
                Err(error) => {
                    let refusal = dispatch_refusal(&error, &request, &git_ref, &repo);
                    dialog.update(cx, |dialog, cx| dialog.set_refused(refusal, cx));
                }
            })
            .ok();
        });
        // Runs to its end: the form cannot be cancelled while GitHub is asked, and it closes
        // itself once GitHub accepts.
        task.detach();
    }

    /// `glint.github.retryLastAction`: the run's action GitHub did not answer, again.
    pub fn retry_github_action(&mut self, cx: &mut Context<Self>) {
        self.git
            .github
            .actions
            .update(cx, |actions, cx| actions.retry_last_action(cx));
    }

    /// `glint.github.openTokenSettings`: where a fine-grained token's permissions change.
    pub fn open_github_token_settings(&mut self, cx: &mut Context<Self>) {
        cx.open_url(TOKEN_SETTINGS_URL);
    }

    /// `glint.github.openStartedRun`: the page of the run GitHub started last.
    pub fn open_started_github_run(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = self.git.github.started_run.clone() {
            cx.open_url(&url);
        }
    }

    /// The Run workflow form and the workflow picker over the workspace, while they show.
    pub(super) fn render_github_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some((picker, _, _)) = &self.git.github.picker {
            let workspace = cx.entity().downgrade();
            overlays.push(
                glint_ui::picker::PickerOverlay::new(picker.clone())
                    .on_dismiss(move |window, cx| {
                        workspace
                            .update(cx, |this, cx| this.close_workflow_picker(window, cx))
                            .ok();
                    })
                    .into_any_element(),
            );
        }
        if let Some(form) = &self.git.github.form {
            overlays.push(form.dialog.clone().into_any_element());
        }
        overlays
    }

    /// `glint.github.signOut`.
    pub fn sign_out_of_github(&mut self, cx: &mut Context<Self>) {
        let account = account(cx);
        if !account.read(cx).signed_in() {
            self.notify(Notification::info("You are not signed in to GitHub"), cx);
            return;
        }
        account.update(cx, |account, cx| account.sign_out(false, cx));
        cx.notify();
    }

    /// `glint.github.refreshActions`; signed out or without a GitHub remote, it says why
    /// there is nothing to refresh.
    pub fn refresh_github_actions(&mut self, cx: &mut Context<Self>) {
        match self.git.github.actions.read(cx).access(cx) {
            Access::SignedIn => self
                .git
                .github
                .actions
                .update(cx, |actions, cx| actions.refresh_by_hand(cx)),
            Access::SignedOut => self.notify(
                Notification::info("Sign in to GitHub to see this repository's workflow runs")
                    .action("Sign In…", "glint.github.signIn"),
                cx,
            ),
            Access::NoRemote => {
                self.notify(Notification::info("This project has no GitHub remote"), cx)
            }
            Access::Unknown => {}
        }
    }

    /// `glint.github.openInBrowser`: the repository's Actions page.
    pub fn open_github_actions_in_browser(&mut self, cx: &mut Context<Self>) {
        let url = self
            .git
            .github
            .actions
            .read(cx)
            .repo()
            .map(Repo::actions_url);
        match url {
            Some(url) => cx.open_url(&url),
            None => self.notify(Notification::info("This project has no GitHub remote"), cx),
        }
    }

    /// Opens a job's log in the editor area (one tab per job), at `step` or at its first
    /// failed step.
    pub fn open_job_log(
        &mut self,
        run: &Run,
        job: &Job,
        step: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self
            .items_of::<LogItem>(cx)
            .into_iter()
            .find(|item| item.read(cx).job_id() == job.id)
        {
            existing.update(cx, |item, cx| item.show_step(step, window, cx));
            // A tab that has no log yet (the job ran, or GitHub could not give it) asks
            // again: the job may have finished since, or GitHub may answer now.
            if !existing.read(cx).has_log() {
                self.read_job_log(&existing, job, window, cx);
            }
            self.focus_item(existing.entity_id(), window, cx);
            return;
        }
        let title = format!("{} · #{}", job.name, run.run_number);
        let item = cx.new(|cx| LogItem::new(job.id, title, job.html_url.clone(), step, window, cx));
        self.read_job_log(&item, job, window, cx);
        let handle: Box<dyn ItemHandle> = Box::new(item);
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            let index = Some(pane.active_index() + 1);
            pane.add_item(handle, false, index, true, window, cx);
        });
        super::pane::focus(&pane, window, cx);
        cx.notify();
    }

    /// Fills a log tab: "not ready" for a job that has not finished, else the log read
    /// from GitHub (a 401 signs out, as anywhere else).
    fn read_job_log(
        &mut self,
        item: &Entity<LogItem>,
        job: &Job,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !job.finished() {
            item.update(cx, |item, cx| item.set_pending(cx));
            return;
        }
        let fetch = self
            .git
            .github
            .actions
            .update(cx, |actions, cx| actions.fetch_log(job, cx));
        let Some((fetch, repo)) = fetch else {
            item.update(cx, |item, cx| {
                item.set_failed("Sign in to GitHub to read this log".into(), cx)
            });
            return;
        };
        item.update(cx, |item, cx| item.set_loading(cx));
        let weak = item.downgrade();
        let actions = self.git.github.actions.downgrade();
        let generation = self.git.github.actions.read(cx).generation;
        cx.spawn_in(window, async move |_, cx| {
            let log = fetch.await;
            if matches!(log, Err(ApiError::SignedOut)) {
                // Only the sign-in that read it is refused: a newer one stays.
                actions
                    .update(cx, |actions, cx| {
                        if actions.generation == generation {
                            actions
                                .account
                                .update(cx, |account, cx| account.sign_out(true, cx));
                        }
                    })
                    .ok();
            }
            weak.update_in(cx, |item, window, cx| match log {
                Ok(log) => item.set_log(log, window, cx),
                Err(error) => item.set_failed(error.describe(&repo), cx),
            })
            .ok();
        })
        .detach();
    }
}
