//! GitHub: signing in, the keychain, refreshing GitHub Actions and the title bar's status dot.
//!
//! Two parts:
//!
//! - **The account** ([`Account`], one for the application): who is signed in and the
//!   client that asks GitHub. A pasted token is kept in the system keychain under
//!   `https://api.github.com`, with the login; the GitHub CLI's choice is a flag in
//!   Glint's own state file, and the token is read from `gh` again at each start (the CLI
//!   renews it). The kept sign-in is read only when a window first needs it: a project
//!   that is not on GitHub never touches the keychain or `gh`.
//! - **A window's runs** ([`GitHubActions`], one per workspace): the repository of the
//!   project's remote, its branch, what GitHub said about them, and the refresh — every
//!   `glint.github.refreshSeconds` while the window is active, at once when it becomes
//!   active, never while it is not.
//!
//! What changes runs: re-run, re-run failed jobs and cancel from a run's row, Run Workflow… from a
//! workflow's row or ⇧⌘P (the form is `github_run.rs`, the picker `workflow_picker.rs`). Glint
//! learns what the sign-in may write from the repository's answer (the person's role, the default
//! branch) and the token's scopes, asked when the repository is found while signed in and on
//! Refresh, and from a write GitHub refused. After an action it follows the run every
//! `glint.github.followSeconds` for a minute at most, rather than waiting for the next refresh.
//!
//! Nothing goes to GitHub before a sign-in. Where GitHub is, where `gh` is looked for, the
//! keychain and the state file come from a [`GitHubEnv`]; tests install their own with
//! [`install`].

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use glint_github::{
    BRANCH_RUNS, Client, Dispatch, Dispatched, Environment, Error as ApiError, Job, JobLog,
    Outcome, ReadOnly, Repo, Repository, Run, Scopes, Summary, Timestamp, Token, WORKFLOW_RUNS,
    Workflow, WorkflowId, choose_remote, dispatch_of, read_only,
};
use glint_platform::num::saturate;
use glint_project::git::Head as GitHead;
use glint_tools::actions::{
    Access, ActionsModel, ActionsTool, Head, Loaded, Problem, ReadOnlyLine,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, Task, WeakEntity,
};
use serde::{Deserialize, Serialize};

use crate::config;
use crate::notifications::Notification;
use crate::project::{ProjectState, ProjectUpdate};

/// The keychain item a pasted token is kept under.
pub const KEYCHAIN_URL: &str = glint_github::API;

/// The shortest period between two refreshes, whatever the settings say.
const MIN_REFRESH: u64 = 15;

/// How long Glint follows a run after an action, in seconds.
const FOLLOW_FOR: u64 = 60;

/// Command id of the Retry button of a run's action that GitHub did not answer.
pub const RETRY_COMMAND: &str = "glint.github.retryLastAction";

/// Command id of the Token Settings button: where a fine-grained token's permissions are
/// changed.
pub const TOKEN_SETTINGS_COMMAND: &str = "glint.github.openTokenSettings";

/// Where GitHub is, where `gh` is looked for, the keychain and the state file.
#[derive(Clone)]
pub struct GitHubEnv {
    /// The API's address: `https://api.github.com`, a stand-in's in tests.
    pub api: String,
    /// The `PATH` `gh` is looked for in; `None`: the login shell's.
    pub path: Option<OsString>,
    /// Where a pasted token is kept.
    pub keychain: Keychain,
    /// Glint's GitHub state (the sign-in's kind and login, never a token); `None`:
    /// `github.json` in Glint's data folder.
    pub state_file: Option<PathBuf>,
}

impl Default for GitHubEnv {
    fn default() -> Self {
        Self {
            api: glint_github::API.to_string(),
            path: None,
            keychain: Keychain::System,
            state_file: None,
        }
    }
}

impl GitHubEnv {
    fn state_path(&self) -> Option<PathBuf> {
        self.state_file
            .clone()
            .or_else(|| glint_settings::paths::data_dir().map(|dir| dir.join("github.json")))
    }

    /// The `PATH` to find `gh` in (asks the login shell the first time: not on the UI
    /// thread).
    pub fn gh_path(&self) -> OsString {
        self.path.clone().unwrap_or_else(glint_lint::login_path)
    }
}

/// A keychain in memory, for tests: GPUI's test platform keeps nothing.
#[derive(Clone, Default)]
pub struct MemoryKeychain(Arc<Mutex<HashMap<String, KeychainItem>>>);

/// A keychain item: the user name and the secret.
type KeychainItem = (String, Vec<u8>);

impl MemoryKeychain {
    /// The item under `url`: its user name and secret.
    pub fn get(&self, url: &str) -> Option<(String, Vec<u8>)> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(url)
            .cloned()
    }

    /// Keeps `secret` for `user` under `url` (as signing in would).
    pub fn insert(&self, url: &str, user: &str, secret: &[u8]) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(url.to_string(), (user.to_string(), secret.to_vec()));
    }

    /// Whether it holds no item.
    pub fn is_empty(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }
}

/// Where secrets are kept: the system's keychain (Keychain on macOS, Credential Manager
/// on Windows, the Secret Service on Linux, through GPUI) or, in tests, memory.
#[derive(Clone)]
pub enum Keychain {
    /// The system's.
    System,
    /// One in memory.
    Memory(MemoryKeychain),
}

type Credentials = Option<(String, Vec<u8>)>;

impl Keychain {
    /// The user name and the secret under `url`.
    pub fn read(&self, url: &str, cx: &App) -> Task<anyhow::Result<Credentials>> {
        match self {
            Keychain::System => cx.read_credentials(url),
            Keychain::Memory(memory) => Task::ready(Ok(memory.get(url))),
        }
    }

    /// Keeps `secret` for `user` under `url`.
    pub fn write(
        &self,
        url: &str,
        user: &str,
        secret: &[u8],
        cx: &App,
    ) -> Task<anyhow::Result<()>> {
        match self {
            Keychain::System => cx.write_credentials(url, user, secret),
            Keychain::Memory(memory) => {
                memory
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(url.to_string(), (user.to_string(), secret.to_vec()));
                Task::ready(Ok(()))
            }
        }
    }

    /// Forgets what is under `url`.
    pub fn delete(&self, url: &str, cx: &App) -> Task<anyhow::Result<()>> {
        match self {
            Keychain::System => cx.delete_credentials(url),
            Keychain::Memory(memory) => {
                memory
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(url);
                Task::ready(Ok(()))
            }
        }
    }
}

// ----- the account -----

/// Who is signed in to GitHub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignIn {
    /// Nobody: nothing is sent to GitHub.
    Out,
    /// The GitHub CLI's account.
    Cli {
        /// The account's login.
        login: String,
    },
    /// A pasted token, kept in the keychain.
    Token {
        /// The account's login.
        login: String,
    },
}

/// What Glint's state file keeps of the sign-in: its kind and login, never a token.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KeptSignIn {
    #[serde(rename = "signIn", default)]
    kind: String,
    #[serde(default)]
    login: String,
}

/// The sign-in changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountEvent {
    /// Someone is signed in now.
    SignedIn,
    /// Signed out; `refused`: GitHub refused the kept sign-in (a 401).
    SignedOut {
        /// GitHub refused the sign-in, rather than the person signing out.
        refused: bool,
    },
    /// GitHub started over ([`install`]): the kept sign-in is to be read again.
    Restarted,
    /// The kept sign-in could not be used at the start: `title`, and why.
    NotRestored {
        /// What could not be used.
        title: String,
        /// Why, in words.
        why: String,
    },
}

/// The application's GitHub account. See the [module docs](self).
pub struct Account {
    env: GitHubEnv,
    sign_in: SignIn,
    client: Option<Arc<Client>>,
    /// The kept sign-in has been (or is being) read.
    restored: bool,
    restoring: Option<Task<()>>,
}

impl EventEmitter<AccountEvent> for Account {}

struct AccountGlobal(Entity<Account>);

impl Global for AccountGlobal {}

/// The keychain the app keeps secrets in: the GitHub account's (a test's in memory), or the
/// system's before the account is made. MCP servers' secrets live there too.
pub fn keychain(cx: &App) -> Keychain {
    cx.try_global::<AccountGlobal>()
        .map(|global| global.0.read(cx).env.keychain.clone())
        .unwrap_or(Keychain::System)
}

/// The application's account (made with the default environment the first time).
pub fn account(cx: &mut App) -> Entity<Account> {
    if let Some(global) = cx.try_global::<AccountGlobal>() {
        return global.0.clone();
    }
    let account = cx.new(|_| Account::new(GitHubEnv::default()));
    cx.set_global(AccountGlobal(account.clone()));
    account
}

/// Starts GitHub over in `env`, as a new run of the application would: nobody is signed
/// in until the kept sign-in is read again. Windows keep following the account.
pub fn install(env: GitHubEnv, cx: &mut App) {
    let account = account(cx);
    account.update(cx, |account, cx| {
        account.env = env;
        account.client = None;
        account.restored = false;
        account.restoring = None;
        account.sign_in = SignIn::Out;
        cx.emit(AccountEvent::Restarted);
        cx.notify();
    });
}

impl Account {
    fn new(env: GitHubEnv) -> Self {
        Self {
            env,
            sign_in: SignIn::Out,
            client: None,
            restored: false,
            restoring: None,
        }
    }

    /// Who is signed in.
    pub fn sign_in(&self) -> &SignIn {
        &self.sign_in
    }

    /// Whether someone is signed in.
    pub fn signed_in(&self) -> bool {
        self.sign_in != SignIn::Out
    }

    /// The client of the signed-in account.
    pub fn client(&self) -> Option<Arc<Client>> {
        self.client.clone()
    }

    /// The environment GitHub is reached in.
    pub fn env(&self) -> &GitHubEnv {
        &self.env
    }

    /// Reads the kept sign-in once: `gh`'s token for the CLI's choice, the keychain's item
    /// for a pasted token. Nothing goes to GitHub.
    // The kept sign-in is one small file in Glint's config folder, read or removed once per sign-in
    // or sign-out.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn restore(&mut self, cx: &mut Context<Self>) {
        if self.restored {
            return;
        }
        self.restored = true;
        let Some(path) = self.env.state_path() else {
            return;
        };
        let kept: KeptSignIn = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        match kept.kind.as_str() {
            "cli" => {
                let env = self.env.clone();
                let token = cx.background_spawn(async move {
                    glint_github::cli_token(&env.gh_path(), glint_platform::Platform::native())
                });
                self.restoring = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    let token = token.await;
                    this.update(cx, |this, cx| {
                        this.restoring = None;
                        match token {
                            Ok(token) => this.become_signed_in(
                                SignIn::Cli {
                                    login: kept.login.clone(),
                                },
                                token,
                                cx,
                            ),
                            Err(error) => cx.emit(AccountEvent::NotRestored {
                                title: "Glint could not use the GitHub CLI's account".into(),
                                why: error.to_string(),
                            }),
                        }
                    })
                    .ok();
                }));
            }
            "token" => {
                let read = self.env.keychain.read(KEYCHAIN_URL, cx);
                self.restoring = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    let kept = read.await;
                    this.update(cx, |this, cx| {
                        this.restoring = None;
                        match kept {
                            Ok(kept) => {
                                let kept = kept.and_then(|(login, secret)| {
                                    let token = Token::new(&String::from_utf8(secret).ok()?)?;
                                    Some((login, token))
                                });
                                if let Some((login, token)) = kept {
                                    this.become_signed_in(SignIn::Token { login }, token, cx);
                                    return;
                                }
                                // Somebody took it out: the sign-in kept beside it goes too,
                                // so this is said once and not at every start.
                                this.sign_out(false, cx);
                                cx.emit(AccountEvent::NotRestored {
                                    title: "You are signed out of GitHub".into(),
                                    why: "The saved token is no longer in the keychain.".into(),
                                });
                            }
                            Err(error) => cx.emit(AccountEvent::NotRestored {
                                title: "Glint could not read the saved GitHub sign-in".into(),
                                why: format!("The keychain said: {error:#}"),
                            }),
                        }
                    })
                    .ok();
                }));
            }
            _ => {}
        }
    }

    fn become_signed_in(&mut self, sign_in: SignIn, token: Token, cx: &mut Context<Self>) {
        self.client = Some(Arc::new(Client::with_api(&self.env.api, token)));
        self.sign_in = sign_in;
        cx.emit(AccountEvent::SignedIn);
        cx.notify();
    }

    /// Signs in with the GitHub CLI's `token`, checked as `login`: the choice is kept as a
    /// flag, the token is not kept at all.
    pub fn sign_in_with_cli(&mut self, token: Token, login: String, cx: &mut Context<Self>) {
        self.restored = true;
        self.restoring = None;
        // A pasted token kept before is not the sign-in any more.
        self.forget_token(cx);
        self.keep("cli", &login);
        self.become_signed_in(SignIn::Cli { login }, token, cx);
    }

    /// Signs in with a pasted `token`, checked as `login`: kept in the keychain. The task
    /// ends when the keychain has it (or says why not).
    pub fn sign_in_with_token(
        &mut self,
        token: Token,
        login: String,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<()>> {
        self.restored = true;
        self.restoring = None;
        let write = self
            .env
            .keychain
            .write(KEYCHAIN_URL, &login, token.secret().as_bytes(), cx);
        self.keep("token", &login);
        self.become_signed_in(SignIn::Token { login }, token, cx);
        write
    }

    /// Signs out: deletes the keychain item or forgets the CLI's choice. `refused`: GitHub
    /// refused the sign-in (a 401), rather than the person signing out.
    // The kept sign-in is one small file in Glint's config folder, read or removed once per sign-in
    // or sign-out.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn sign_out(&mut self, refused: bool, cx: &mut Context<Self>) {
        if matches!(self.sign_in, SignIn::Token { .. }) {
            self.forget_token(cx);
        }
        if let Some(path) = self.env.state_path()
            && let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", path);
        }
        self.client = None;
        self.restoring = None;
        let was_in = self.sign_in != SignIn::Out;
        self.sign_in = SignIn::Out;
        if was_in {
            cx.emit(AccountEvent::SignedOut { refused });
        }
        cx.notify();
    }

    /// Deletes the keychain item of a pasted token (the task runs to its end).
    fn forget_token(&self, cx: &mut Context<Self>) {
        let delete = self.env.keychain.delete(KEYCHAIN_URL, cx);
        cx.background_spawn(async move {
            if let Err(error) = delete.await {
                log::warn!("GitHub: the keychain item could not be deleted: {error:#}");
            }
        })
        .detach();
    }

    /// Writes the sign-in's kind and login (never the token) to the state file.
    fn keep(&self, kind: &str, login: &str) {
        let Some(path) = self.env.state_path() else {
            return;
        };
        let kept = KeptSignIn {
            kind: kind.into(),
            login: login.into(),
        };
        if let Some(dir) = path.parent()
            && let Err(error) = std::fs::create_dir_all(dir)
        {
            log::warn!("could not create {:?}: {error}", dir);
        }
        if let Ok(text) = serde_json::to_vec_pretty(&kept)
            && let Err(error) = std::fs::write(&path, text)
        {
            log::warn!("GitHub: {} could not be written: {error}", path.display());
        }
    }
}

// ----- a window's runs -----

/// What a window's GitHub Actions asks of the workspace.
#[derive(Clone, Debug)]
pub enum GitHubEvent {
    /// Show a notification.
    Notify(Notification),
    /// Open the Run workflow form for a workflow.
    RunWorkflow(Box<RunRequest>),
    /// Open a job's log.
    OpenLog {
        /// The run.
        run: Box<Run>,
        /// The job.
        job: Box<Job>,
        /// The step to show; `None`: the first failed one.
        step: Option<u32>,
    },
}

/// A workflow file on disk that can be started by hand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalWorkflow {
    /// Its path in the repository, as GitHub names it: `.github/workflows/ci.yml`.
    pub path: String,
    /// The file.
    pub file: PathBuf,
    /// Its `workflow_dispatch`: its name and its inputs.
    pub dispatch: Dispatch,
}

impl LocalWorkflow {
    /// The file's name: `ci.yml`.
    pub fn file_name(&self) -> String {
        self.path
            .rsplit('/')
            .next()
            .unwrap_or(&self.path)
            .to_string()
    }
}

/// What the Run workflow form opens with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRequest {
    /// The workflow's file and inputs.
    pub workflow: LocalWorkflow,
    /// How the request names it: GitHub's id when the workflows are listed, else its file.
    pub id: WorkflowId,
    /// Its name: GitHub's, else the file's `name:`, else the file's name.
    pub name: String,
}

/// A command of the selected row of GitHub Actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowCommand {
    /// `glint.github.rerunSelectedRun`.
    Rerun,
    /// `glint.github.rerunSelectedFailedJobs`.
    RerunFailedJobs,
    /// `glint.github.cancelSelectedRun`.
    Cancel,
    /// `glint.github.runSelectedWorkflow`.
    RunWorkflow,
}

/// An action on a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunAction {
    /// Re-run every job.
    Rerun,
    /// Re-run the failed jobs.
    RerunFailedJobs,
    /// Cancel.
    Cancel,
}

impl RunAction {
    /// The title of its failure: "Could not re-run CI #412".
    fn failed(self, label: &str) -> String {
        match self {
            RunAction::Rerun => format!("Could not re-run {label}"),
            RunAction::RerunFailedJobs => format!("Could not re-run the failed jobs of {label}"),
            RunAction::Cancel => format!("Could not cancel {label}"),
        }
    }
}

/// What following a run waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    /// A re-run: an attempt after this one, or a status that is not `completed`.
    Attempt(u32),
    /// A cancel: the run has finished.
    Finished,
    /// A dispatch GitHub named the run of: that run, once GitHub has it.
    Started(u64),
    /// A dispatch without the run's id: a `workflow_dispatch` run made at or after `since`
    /// in the lists the window shows.
    Listed {
        workflow: Option<u64>,
        since: Timestamp,
    },
}

/// A write that GitHub did not answer, for Retry.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Write {
    action: RunAction,
    run: u64,
}

/// The title bar's dot: how the newest commit's runs add up, and its tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionsStatus {
    /// Failed, running or passed.
    pub outcome: Outcome,
    /// `Actions: 3 passed, 1 failed on a1b2c3d · 3 min ago`.
    pub tooltip: String,
}

struct Fetched {
    runs: Result<Vec<Run>, ApiError>,
    workflows: Option<Result<Vec<Workflow>, ApiError>>,
    workflow_runs: Vec<(u64, Result<Vec<Run>, ApiError>)>,
    jobs: Vec<(u64, Result<Vec<Job>, ApiError>)>,
}

/// One window's GitHub Actions. See the [module docs](self).
pub struct GitHubActions {
    project: Option<Entity<ProjectState>>,
    /// Who is signed in.
    pub account: Entity<Account>,
    /// The remote's name and its repository on github.com.
    remote: Option<(String, Repo)>,
    head: Option<Head>,
    /// The remotes have been read (or there is no repository).
    detected: bool,
    active: bool,
    /// The Actions tools of this window, to know what is open.
    tools: Vec<WeakEntity<ActionsTool>>,
    branch_runs: Option<Vec<Run>>,
    workflows: Option<Vec<Workflow>>,
    workflow_runs: HashMap<u64, Loaded<Vec<Run>>>,
    jobs: HashMap<u64, Loaded<Vec<Job>>>,
    problem: Option<Problem>,
    loading: bool,
    summary: Option<Summary>,
    /// Bumped when the repository, branch or sign-in changes: older answers are dropped.
    pub generation: u64,
    period: u64,
    /// `glint.github.titleBarStatus` as last seen.
    dot: bool,
    /// GitHub's limit is reached until then: the timer asks nothing before.
    limited_until: Option<Timestamp>,
    timer: Option<Task<()>>,
    fetch: Option<Task<()>>,
    detect_task: Option<Task<()>>,
    loads: Vec<Task<()>>,
    project_subscription: Option<Subscription>,
    /// The branch's upstream (`origin/feature/x`), from the last detection.
    upstream: Option<String>,
    /// The repository as GitHub answered: its default branch, the person's role.
    repository: Option<Repository>,
    /// The token's scopes (`None`: GitHub did not say, as for a fine-grained token).
    scopes: Scopes,
    /// A write was refused for a missing permission since the last Refresh or sign-in.
    write_refused: bool,
    access_task: Option<Task<()>>,
    /// The workflow files on disk that can be started by hand.
    local_workflows: Vec<LocalWorkflow>,
    local_task: Option<Task<()>>,
    /// Runs whose action is on its way.
    busy: HashSet<u64>,
    /// Runs whose cancel GitHub accepted, until they finish.
    cancelling: HashSet<u64>,
    /// The runs (or dispatches) followed, by a key of their own.
    follows: HashMap<String, Task<()>>,
    writes: Vec<Task<()>>,
    /// The last run action GitHub did not answer: what Retry sends.
    last_failed: Option<Write>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GitHubEvent> for GitHubActions {}

impl GitHubActions {
    /// The Actions of a window with `project` open.
    pub fn new(project: Option<Entity<ProjectState>>, cx: &mut Context<Self>) -> Self {
        let account = account(cx);
        let subscriptions = vec![
            cx.subscribe(&account, |this, _, event: &AccountEvent, cx| {
                this.account_changed(event, cx)
            }),
            cx.observe_global::<config::AppConfig>(|this, cx| this.settings_changed(cx)),
        ];
        let mut this = Self {
            project: None,
            account,
            remote: None,
            head: None,
            detected: false,
            active: false,
            tools: Vec::new(),
            branch_runs: None,
            workflows: None,
            workflow_runs: HashMap::new(),
            jobs: HashMap::new(),
            problem: None,
            loading: false,
            summary: None,
            generation: 0,
            period: 0,
            dot: config::settings(cx).github.title_bar_status,
            limited_until: None,
            timer: None,
            fetch: None,
            detect_task: None,
            loads: Vec::new(),
            project_subscription: None,
            upstream: None,
            repository: None,
            scopes: None,
            write_refused: false,
            access_task: None,
            local_workflows: Vec::new(),
            local_task: None,
            busy: HashSet::new(),
            cancelling: HashSet::new(),
            follows: HashMap::new(),
            writes: Vec::new(),
            last_failed: None,
            _subscriptions: subscriptions,
        };
        this.set_project(project, cx);
        this
    }

    /// The project changed (a folder was opened).
    pub fn set_project(&mut self, project: Option<Entity<ProjectState>>, cx: &mut Context<Self>) {
        self.project_subscription = project.as_ref().map(|project| {
            cx.subscribe(project, |this, _, update: &ProjectUpdate, cx| {
                if matches!(update, ProjectUpdate::Git | ProjectUpdate::Repository) {
                    this.detect(cx);
                }
            })
        });
        self.project = project;
        self.detected = false;
        self.detect(cx);
    }

    /// The repository on github.com, if the project has one.
    pub fn repo(&self) -> Option<&Repo> {
        self.remote.as_ref().map(|(_, repo)| repo)
    }

    /// Whether someone is signed in to GitHub.
    pub fn signed_in(&self, cx: &App) -> bool {
        self.account.read(cx).signed_in()
    }

    /// Whether the tool can show runs, and if not, why.
    pub fn access(&self, cx: &App) -> Access {
        if !self.detected {
            Access::Unknown
        } else if self.remote.is_none() {
            Access::NoRemote
        } else if self.signed_in(cx) {
            Access::SignedIn
        } else {
            Access::SignedOut
        }
    }

    /// What the Actions tool shows.
    pub fn model(&self, cx: &App) -> ActionsModel {
        ActionsModel {
            access: self.access(cx),
            repo: self.repo().cloned(),
            head: self.head.clone(),
            loading: self.loading,
            problem: self.problem.clone(),
            branch_runs: self.branch_runs.clone(),
            workflows: self.workflows.clone(),
            workflow_runs: self.workflow_runs.clone(),
            jobs: self.jobs.clone(),
            read_only: self.read_only_line(cx),
            dispatchable: self.dispatchable(),
            busy: self.busy.clone(),
            cancelling: self.cancelling.clone(),
            confirm_cancel: config::settings(cx).github.confirm_cancel_run,
        }
    }

    /// The title bar's dot, when it is drawn.
    pub fn status(&self, cx: &App) -> Option<ActionsStatus> {
        if !config::settings(cx).github.title_bar_status || self.access(cx) != Access::SignedIn {
            return None;
        }
        let summary = self.summary.as_ref()?;
        Some(ActionsStatus {
            outcome: summary.outcome,
            tooltip: summary.tooltip(Timestamp::now()),
        })
    }

    /// An Actions tool opened in this window: it is kept up to date from now on.
    pub fn tool_opened(&mut self, tool: &Entity<ActionsTool>, cx: &mut Context<Self>) {
        self.tools.retain(|t| t.upgrade().is_some());
        self.tools.push(tool.downgrade());
        if self.access(cx) == Access::SignedIn && self.workflows.is_none() {
            self.refresh(cx);
        }
    }

    /// The Actions tools open in this window.
    pub fn open_tools(&mut self) -> Vec<Entity<ActionsTool>> {
        self.tools.retain(|t| t.upgrade().is_some());
        self.tools.iter().filter_map(WeakEntity::upgrade).collect()
    }

    fn tool_is_open(&mut self) -> bool {
        self.tools.retain(|t| t.upgrade().is_some());
        !self.tools.is_empty()
    }

    /// The window became active (`true`) or not: an active window refreshes at once.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        let was = self.active;
        self.active = active;
        if active && !was && self.access(cx) == Access::SignedIn {
            self.refresh(cx);
        }
    }

    fn account_changed(&mut self, event: &AccountEvent, cx: &mut Context<Self>) {
        self.generation += 1;
        self.forget_writes();
        // Another sign-in may have another role and other scopes: GitHub is asked again.
        self.repository = None;
        self.scopes = None;
        self.fetch = None;
        self.loads.clear();
        self.loading = false;
        self.problem = None;
        self.branch_runs = None;
        self.workflows = None;
        self.workflow_runs.clear();
        self.jobs.clear();
        self.summary = None;
        match event {
            AccountEvent::SignedIn => {
                if self.remote.is_some() {
                    self.restart_timer(cx);
                    // An inactive window catches up when it becomes active.
                    if self.active {
                        self.refresh(cx);
                    }
                }
            }
            AccountEvent::NotRestored { title, why } => {
                if self.remote.is_some() {
                    cx.emit(GitHubEvent::Notify(
                        Notification::warning(title.clone())
                            .message(why.clone())
                            .action("Sign In…", "glint.github.signIn"),
                    ));
                }
            }
            AccountEvent::Restarted => {
                self.timer = None;
                if self.remote.is_some() {
                    self.account.update(cx, |account, cx| account.restore(cx));
                }
            }
            AccountEvent::SignedOut { refused } => {
                self.timer = None;
                if *refused && self.remote.is_some() {
                    cx.emit(GitHubEvent::Notify(
                        Notification::warning("GitHub refused the saved sign-in. Sign in again.")
                            .action("Sign In…", "glint.github.signIn"),
                    ));
                }
            }
        }
        cx.notify();
    }

    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let period = refresh_period(cx);
        if self.timer.is_some() && period != self.period {
            self.restart_timer(cx);
        }
        // The dot turned on again: its runs at once, not at the next tick.
        let dot = config::settings(cx).github.title_bar_status;
        if dot && !self.dot && self.active && self.access(cx) == Access::SignedIn {
            self.refresh(cx);
        }
        self.dot = dot;
        // Another remote name, perhaps.
        self.detect(cx);
        cx.notify();
    }

    /// Reads the remotes and the HEAD again (in the background).
    fn detect(&mut self, cx: &mut Context<Self>) {
        let repository = self
            .project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned());
        let Some(repository) = repository else {
            self.detect_task = None;
            self.apply_detected(None, None, cx);
            return;
        };
        let preferred = config::settings(cx).github.remote_name.clone();
        let task = cx.background_spawn(async move {
            let remotes: Vec<(String, String)> = repository
                .remotes()
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.name, r.url))
                .collect();
            let remote = choose_remote(&remotes, &preferred);
            let head = match repository.head() {
                Ok(GitHead::Branch { name, .. }) | Ok(GitHead::Unborn { name }) => {
                    Some(Head::Branch(name))
                }
                Ok(GitHead::Detached { oid }) => Some(Head::Commit(oid)),
                Err(_) => None,
            };
            let upstream = match head {
                Some(Head::Branch(_)) => repository.upstream().ok().flatten().map(|u| u.name),
                _ => None,
            };
            (remote, head, upstream)
        });
        self.detect_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let (remote, head, upstream) = task.await;
            this.update(cx, |this, cx| {
                this.upstream = upstream;
                this.apply_detected(remote, head, cx)
            })
            .ok();
        }));
    }

    fn apply_detected(
        &mut self,
        remote: Option<(String, Repo)>,
        head: Option<Head>,
        cx: &mut Context<Self>,
    ) {
        let first = !self.detected;
        self.detected = true;
        let repo_changed = self.repo() != remote.as_ref().map(|(_, r)| r);
        let head_changed = self.head != head;
        self.remote = remote;
        self.head = head;
        if repo_changed || head_changed {
            self.generation += 1;
            // A token GitHub refused stays refused on another branch (until Refresh or a
            // new sign-in); another repository is asked anew.
            let refused = self.write_refused && !repo_changed;
            self.forget_writes();
            self.write_refused = refused;
            if repo_changed {
                self.repository = None;
                self.scopes = None;
                self.local_workflows.clear();
            }
            self.fetch = None;
            self.loading = false;
            self.problem = None;
            self.branch_runs = None;
            self.summary = None;
            self.jobs.clear();
            if repo_changed {
                self.workflows = None;
                self.workflow_runs.clear();
            }
        }
        if self.remote.is_some() {
            // The kept sign-in is read once a window needs it.
            self.account.update(cx, |account, cx| account.restore(cx));
            if self.signed_in(cx) {
                if self.timer.is_none() {
                    self.restart_timer(cx);
                }
                if (first || repo_changed || head_changed) && self.active {
                    self.refresh(cx);
                }
            }
        } else {
            self.timer = None;
        }
        cx.notify();
    }

    fn restart_timer(&mut self, cx: &mut Context<Self>) {
        let period = refresh_period(cx);
        self.period = period;
        self.timer = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(period))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let limited = this
                        .limited_until
                        .is_some_and(|until| Timestamp::now() < until);
                    // A refresh still in flight (a slow network) is not stacked upon, and
                    // nothing is asked before GitHub's limit resets.
                    if this.active
                        && this.fetch.is_none()
                        && !limited
                        && this.access(cx) == Access::SignedIn
                    {
                        this.refresh(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Asks GitHub for the branch's runs again (and, while a tool is open, the workflows
    /// and whatever runs and workflows it has open). Signed out, nothing is asked.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.account.read(cx).client() else {
            return;
        };
        let (Some(repo), Some(head)) = (self.repo().cloned(), self.head.clone()) else {
            return;
        };
        let with_tool = self.tool_is_open();
        // The branch's runs are for the tool and the title bar's dot: with neither shown,
        // nothing is asked.
        if !with_tool && !config::settings(cx).github.title_bar_status {
            return;
        }
        if with_tool {
            // What the sign-in may write, once per repository (and again on Refresh), and
            // the workflow files, whose inputs may have changed.
            if self.repository.is_none() && self.access_task.is_none() {
                self.check_access(cx);
            }
            self.read_local_workflows(cx);
        }
        let (open_runs, open_workflows) = if with_tool {
            let mut runs = Vec::new();
            let mut workflows = Vec::new();
            for tool in self.tools.iter().filter_map(WeakEntity::upgrade) {
                let (r, w) = tool.read(cx).open_runs_and_workflows();
                runs.extend(r);
                workflows.extend(w);
            }
            runs.sort_unstable();
            runs.dedup();
            workflows.sort_unstable();
            workflows.dedup();
            (runs, workflows)
        } else {
            (Vec::new(), Vec::new())
        };
        self.loading = true;
        cx.notify();
        let generation = self.generation;
        let task = cx.background_spawn(async move {
            let runs = match &head {
                Head::Branch(branch) => client.branch_runs(&repo, branch, BRANCH_RUNS),
                Head::Commit(sha) => client.commit_runs(&repo, sha, BRANCH_RUNS),
            };
            if matches!(runs, Err(ApiError::SignedOut)) {
                return Fetched {
                    runs,
                    workflows: None,
                    workflow_runs: Vec::new(),
                    jobs: Vec::new(),
                };
            }
            Fetched {
                workflows: with_tool.then(|| client.workflows(&repo)),
                workflow_runs: open_workflows
                    .into_iter()
                    .map(|id| (id, client.workflow_runs(&repo, id, WORKFLOW_RUNS)))
                    .collect(),
                jobs: open_runs
                    .into_iter()
                    .map(|id| (id, client.jobs(&repo, id)))
                    .collect(),
                runs,
            }
        });
        self.fetch = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let fetched = task.await;
            this.update(cx, |this, cx| this.apply(generation, fetched, cx))
                .ok();
        }));
    }

    fn apply(&mut self, generation: u64, fetched: Fetched, cx: &mut Context<Self>) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        self.fetch = None;
        let refused = matches!(fetched.runs, Err(ApiError::SignedOut))
            || matches!(fetched.workflows, Some(Err(ApiError::SignedOut)));
        if refused {
            self.account
                .update(cx, |account, cx| account.sign_out(true, cx));
            return;
        }
        let Some(repo) = self.repo().cloned() else {
            return;
        };
        let mut problem = None;
        match fetched.runs {
            Ok(runs) => {
                self.limited_until = None;
                self.summary = Summary::of(&runs);
                self.branch_runs = Some(runs);
            }
            Err(error) => {
                if let ApiError::Limited { until } = error {
                    self.limited_until = Some(until);
                }
                problem = Some(describe(&error, &repo));
            }
        }
        match fetched.workflows {
            Some(Ok(workflows)) => self.workflows = Some(workflows),
            Some(Err(error)) => {
                problem.get_or_insert_with(|| describe(&error, &repo));
            }
            None => {}
        }
        for (id, runs) in fetched.workflow_runs {
            self.workflow_runs.insert(id, loaded(runs, &repo));
        }
        for (id, jobs) in fetched.jobs {
            self.jobs.insert(id, loaded(jobs, &repo));
        }
        self.problem = problem;
        cx.notify();
    }

    /// A run was opened in the tool: its jobs.
    pub fn load_jobs(&mut self, run: u64, cx: &mut Context<Self>) {
        let Some(client) = self.account.read(cx).client() else {
            return;
        };
        let Some(repo) = self.repo().cloned() else {
            return;
        };
        self.jobs.insert(run, Loaded::Loading);
        cx.notify();
        let generation = self.generation;
        let for_task = repo.clone();
        let task = cx.background_spawn(async move { client.jobs(&for_task, run) });
        self.loads
            .push(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let jobs = task.await;
                this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    if matches!(jobs, Err(ApiError::SignedOut)) {
                        this.account
                            .update(cx, |account, cx| account.sign_out(true, cx));
                        return;
                    }
                    this.jobs.insert(run, loaded(jobs, &repo));
                    cx.notify();
                })
                .ok();
            }));
    }

    /// A workflow was opened in the tool: its latest runs.
    pub fn load_workflow_runs(&mut self, workflow: u64, cx: &mut Context<Self>) {
        let Some(client) = self.account.read(cx).client() else {
            return;
        };
        let Some(repo) = self.repo().cloned() else {
            return;
        };
        self.workflow_runs.insert(workflow, Loaded::Loading);
        cx.notify();
        let generation = self.generation;
        let for_task = repo.clone();
        let task =
            cx.background_spawn(
                async move { client.workflow_runs(&for_task, workflow, WORKFLOW_RUNS) },
            );
        self.loads
            .push(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let runs = task.await;
                this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    if matches!(runs, Err(ApiError::SignedOut)) {
                        this.account
                            .update(cx, |account, cx| account.sign_out(true, cx));
                        return;
                    }
                    this.workflow_runs.insert(workflow, loaded(runs, &repo));
                    cx.notify();
                })
                .ok();
            }));
    }

    // ----- what changes runs -----

    /// Forgets everything about writes: a new repository, branch or sign-in.
    fn forget_writes(&mut self) {
        self.write_refused = false;
        self.busy.clear();
        self.cancelling.clear();
        self.follows.clear();
        self.writes.clear();
        self.last_failed = None;
        self.access_task = None;
    }

    /// Why the sign-in cannot write, if it cannot.
    pub fn read_only(&self) -> Option<ReadOnly> {
        read_only(
            self.repository
                .as_ref()
                .and_then(|r| r.permissions.as_ref()),
            self.scopes.as_deref(),
            self.write_refused,
        )
    }

    fn read_only_line(&self, cx: &App) -> Option<ReadOnlyLine> {
        let reason = self.read_only()?;
        let repo = self.repo()?;
        let cli = matches!(self.account.read(cx).sign_in(), SignIn::Cli { .. });
        Some(ReadOnlyLine {
            text: reason.sentence(repo, cli),
            remedy: reason.remedy(),
        })
    }

    /// The GitHub workflows (by id) whose file on disk has `workflow_dispatch`.
    fn dispatchable(&self) -> HashSet<u64> {
        self.workflows
            .iter()
            .flatten()
            .filter(|w| self.local_workflows.iter().any(|l| l.path == w.path))
            .map(|w| w.id)
            .collect()
    }

    /// The repository's default branch, once GitHub has said.
    pub fn default_branch(&self) -> Option<&str> {
        self.repository
            .as_ref()
            .map(|r| r.default_branch.as_str())
            .filter(|b| !b.is_empty())
    }

    /// The branch or tag the Run workflow form starts with: the current branch as GitHub
    /// has it (its upstream on the GitHub remote), else the default branch.
    pub fn initial_ref(&self) -> String {
        if let (Some(Head::Branch(_)), Some(upstream), Some((remote, _))) =
            (&self.head, &self.upstream, &self.remote)
            && let Some(branch) = upstream.strip_prefix(&format!("{remote}/"))
            && !branch.is_empty()
        {
            return branch.to_string();
        }
        self.default_branch().unwrap_or_default().to_string()
    }

    /// Asks GitHub for the repository (the person's role, the default branch) and the
    /// token's scopes.
    fn check_access(&mut self, cx: &mut Context<Self>) {
        self.access_task = Some(self.ask_access(cx));
    }

    /// What the sign-in may write, once GitHub has said: at once when it is known, else
    /// asked now (⇧⌘P Run Workflow… with GitHub Actions never opened).
    pub fn ensure_access(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if self.repository.is_some() {
            return Task::ready(());
        }
        self.ask_access(cx)
    }

    /// Asks GitHub for the repository and the token's scopes, and keeps what it says.
    fn ask_access(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(client) = self.account.read(cx).client() else {
            return Task::ready(());
        };
        let Some(repo) = self.repo().cloned() else {
            return Task::ready(());
        };
        let generation = self.generation;
        let task = cx
            .background_spawn(async move { (client.repository(&repo), client.user_and_scopes()) });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let (repository, user) = task.await;
            this.update(cx, |this, cx| {
                this.access_task = None;
                if generation != this.generation {
                    return;
                }
                if matches!(repository, Err(ApiError::SignedOut))
                    || matches!(user, Err(ApiError::SignedOut))
                {
                    this.account
                        .update(cx, |account, cx| account.sign_out(true, cx));
                    return;
                }
                if let Ok(repository) = repository {
                    this.repository = Some(repository);
                }
                if let Ok((_, scopes)) = user {
                    this.scopes = scopes;
                }
                cx.notify();
            })
            .ok();
        })
    }

    /// Reads the workflow files of the repository's `.github/workflows` (in the
    /// background) and keeps those that can be started by hand.
    fn read_local_workflows(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.work_dir(cx) else {
            return;
        };
        let generation = self.generation;
        let task = cx.background_spawn(async move { read_workflows(&root) });
        self.local_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let found = task.await;
            this.update(cx, |this, cx| {
                this.local_task = None;
                if generation == this.generation && this.local_workflows != found {
                    this.local_workflows = found;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The repository's working folder.
    fn work_dir(&self, cx: &App) -> Option<PathBuf> {
        self.project.as_ref().and_then(|p| {
            p.read(cx)
                .project()
                .repository()
                .map(|r| r.work_dir().to_path_buf())
        })
    }

    /// The workflow files that can be started by hand, read now (for ⇧⌘P and the form,
    /// which read the files again).
    pub fn read_workflows_now(&self, cx: &mut Context<Self>) -> Task<Vec<LocalWorkflow>> {
        match self.work_dir(cx) {
            Some(root) => cx.background_spawn(async move { read_workflows(&root) }),
            None => Task::ready(Vec::new()),
        }
    }

    /// What the form for `workflow` (a file that can be started by hand) opens with.
    pub fn run_request(&self, workflow: LocalWorkflow) -> RunRequest {
        let listed = self
            .workflows
            .iter()
            .flatten()
            .find(|w| w.path == workflow.path);
        let name = listed
            .map(|w| w.name.clone())
            .or_else(|| workflow.dispatch.name.clone())
            .unwrap_or_else(|| workflow.file_name());
        RunRequest {
            id: listed.map_or_else(
                || WorkflowId::File(workflow.file_name()),
                |w| WorkflowId::Id(w.id),
            ),
            name,
            workflow,
        }
    }

    /// Run Workflow… on a workflow of the tool: the form, for its file as it is now.
    pub fn request_run_form(&mut self, workflow: u64, cx: &mut Context<Self>) {
        let Some(path) = self
            .workflows
            .iter()
            .flatten()
            .find(|w| w.id == workflow)
            .map(|w| w.path.clone())
        else {
            return;
        };
        let read = self.read_workflows_now(cx);
        self.writes
            .push(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let found = read.await;
                this.update(cx, |this, cx| {
                    this.local_workflows = found.clone();
                    match found.into_iter().find(|l| l.path == path) {
                        Some(local) => {
                            let request = this.run_request(local);
                            cx.emit(GitHubEvent::RunWorkflow(Box::new(request)));
                        }
                        None => cx.emit(GitHubEvent::Notify(Notification::info(format!(
                            "{path} cannot be started by hand: it has no workflow_dispatch"
                        )))),
                    }
                    cx.notify();
                })
                .ok();
            }));
    }

    /// Lists the repository's environments, for an `environment` input.
    pub fn environments(&self, cx: &mut Context<Self>) -> Task<Result<Vec<Environment>, ApiError>> {
        let (Some(client), Some(repo)) = (self.account.read(cx).client(), self.repo().cloned())
        else {
            return Task::ready(Err(ApiError::SignedOut));
        };
        cx.background_spawn(async move { client.environments(&repo) })
    }

    /// A run of the lists, by its id.
    fn find_run(&self, id: u64) -> Option<&Run> {
        self.branch_runs
            .iter()
            .flatten()
            .chain(self.workflow_runs.values().flat_map(|runs| match runs {
                Loaded::Ready(runs) => runs.as_slice(),
                _ => &[],
            }))
            .find(|run| run.id == id)
    }

    /// `CI #412`: how a notification names a run.
    fn run_label(&self, id: u64) -> String {
        match self.find_run(id) {
            Some(run) => format!(
                "{} #{}",
                run.name.as_deref().unwrap_or("Workflow"),
                run.run_number
            ),
            None => format!("run {id}"),
        }
    }

    /// Re-runs, re-runs the failed jobs of, or cancels `run`. While GitHub is asked the
    /// run's actions wait; once it accepts, the run is followed.
    pub fn run_action(&mut self, action: RunAction, run: u64, cx: &mut Context<Self>) {
        let Some(client) = self.account.read(cx).client() else {
            return;
        };
        let Some(repo) = self.repo().cloned() else {
            return;
        };
        if !self.busy.insert(run) {
            return;
        }
        let attempt = self.find_run(run).map_or(1, |r| r.run_attempt);
        self.loading = true;
        cx.notify();
        let generation = self.generation;
        let task = cx.background_spawn(async move {
            match action {
                RunAction::Rerun => client.rerun(&repo, run),
                RunAction::RerunFailedJobs => client.rerun_failed_jobs(&repo, run),
                RunAction::Cancel => client.cancel(&repo, run),
            }
        });
        self.writes
            .push(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let answer = task.await;
                this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    this.busy.remove(&run);
                    this.loading = this.fetch.is_some();
                    match answer {
                        Ok(()) => {
                            this.last_failed = None;
                            match action {
                                RunAction::Cancel => {
                                    this.cancelling.insert(run);
                                    this.follow(run, Change::Finished, cx);
                                }
                                RunAction::Rerun | RunAction::RerunFailedJobs => {
                                    this.follow(run, Change::Attempt(attempt), cx);
                                }
                            }
                        }
                        Err(error) => this.run_action_failed(action, run, error, cx),
                    }
                    cx.notify();
                })
                .ok();
            }));
    }

    /// Whether [`Self::retry_last_action`] has a request to send again.
    pub fn can_retry(&self) -> bool {
        self.last_failed.is_some()
    }

    /// Retry on a run's action GitHub did not answer: the same request again (a cancel
    /// does not ask twice).
    pub fn retry_last_action(&mut self, cx: &mut Context<Self>) {
        if let Some(write) = self.last_failed.take() {
            self.run_action(write.action, write.run, cx);
        }
    }

    /// A run's action that GitHub refused or did not answer, in the person's words.
    fn run_action_failed(
        &mut self,
        action: RunAction,
        run: u64,
        error: ApiError,
        cx: &mut Context<Self>,
    ) {
        let label = self.run_label(run);
        let title = action.failed(&label);
        let notification = match error {
            ApiError::SignedOut => {
                self.account
                    .update(cx, |account, cx| account.sign_out(true, cx));
                return;
            }
            ApiError::CannotWrite => {
                self.write_refused = true;
                self.cannot_write_notification()
            }
            ApiError::Finished => {
                self.follow(run, Change::Finished, cx);
                Notification::info(format!("{label} has already finished"))
            }
            ApiError::NotFound | ApiError::NoAccess => {
                self.refresh(cx);
                Notification::error(title).message("GitHub has no such run any more")
            }
            ApiError::Network(_) => {
                self.last_failed = Some(Write { action, run });
                Notification::error(title)
                    .message(error.to_string())
                    .action("Retry", RETRY_COMMAND)
            }
            ApiError::Refused { status, message } if status >= 500 => {
                self.last_failed = Some(Write { action, run });
                Notification::error(title)
                    .message(message)
                    .action("Retry", RETRY_COMMAND)
            }
            ApiError::Refused { message, .. } => Notification::error(title).message(message),
            other => Notification::error(title).message(other.to_string()),
        };
        cx.emit(GitHubEvent::Notify(notification));
    }

    /// "This token can only read Actions", with what to do.
    fn cannot_write_notification(&self) -> Notification {
        let repo = self
            .repo()
            .map_or_else(|| "this repository".to_string(), ToString::to_string);
        Notification::warning("This token can only read Actions")
            .message(format!(
                "Give it Read and write access to Actions for {repo}, then Refresh."
            ))
            .action("Token Settings", TOKEN_SETTINGS_COMMAND)
            .secondary("Sign In…", "glint.github.signIn")
    }

    /// Refresh by hand (the tool's button, Retry, the command): what the sign-in may write
    /// is asked again, and a refused write is forgotten, since a fine-grained token's
    /// permissions can change on github.com without a new token.
    pub fn refresh_by_hand(&mut self, cx: &mut Context<Self>) {
        self.write_refused = false;
        if self.account.read(cx).signed_in() && self.access_task.is_none() {
            self.check_access(cx);
        }
        self.refresh(cx);
    }

    /// Follows a run (or a dispatch) after an action: asks at once, then every
    /// `glint.github.followSeconds`, until `change` shows or a minute has passed. An
    /// inactive window asks nothing.
    fn follow(&mut self, run: u64, change: Change, cx: &mut Context<Self>) {
        let key = match &change {
            Change::Listed { workflow, .. } => format!("dispatch:{}", workflow.unwrap_or(0)),
            _ => format!("run:{run}"),
        };
        let seconds = follow_period(cx);
        let rounds = FOLLOW_FOR.div_ceil(seconds).max(1);
        let generation = self.generation;
        let finished_key = key.clone();
        let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            for round in 0..=rounds {
                if round > 0 {
                    cx.background_executor()
                        .timer(Duration::from_secs(seconds))
                        .await;
                }
                let asked = this.update(cx, |this, cx| {
                    if generation != this.generation || !this.active {
                        return None;
                    }
                    this.ask_followed(run, &change, cx)
                });
                let Ok(asked) = asked else { return };
                let Some(asked) = asked else { continue };
                let done = asked.await;
                let Ok(done) = this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return true;
                    }
                    this.followed(run, &change, done, cx)
                }) else {
                    return;
                };
                if done {
                    break;
                }
            }
            this.update(cx, |this, cx| {
                if generation == this.generation {
                    this.follows.remove(&finished_key);
                    // A cancel that did not show within the minute is left to the refresh.
                    if matches!(change, Change::Finished) {
                        this.cancelling.remove(&run);
                    }
                    cx.notify();
                }
            })
            .ok();
        });
        self.follows.insert(key, task);
    }

    /// One look at a followed run: what GitHub says now.
    fn ask_followed(
        &mut self,
        run: u64,
        change: &Change,
        cx: &mut Context<Self>,
    ) -> Option<Task<Followed>> {
        let client = self.account.read(cx).client()?;
        let repo = self.repo().cloned()?;
        let head = self.head.clone();
        Some(match change.clone() {
            Change::Listed { workflow, .. } => cx.background_spawn(async move {
                let branch = match &head {
                    Some(Head::Branch(branch)) => {
                        Some(client.branch_runs(&repo, branch, BRANCH_RUNS))
                    }
                    Some(Head::Commit(sha)) => Some(client.commit_runs(&repo, sha, BRANCH_RUNS)),
                    None => None,
                };
                let listed =
                    workflow.map(|id| (id, client.workflow_runs(&repo, id, WORKFLOW_RUNS)));
                Followed::Lists {
                    branch,
                    workflow: listed,
                }
            }),
            _ => {
                cx.background_spawn(async move { Followed::Run(Box::new(client.run(&repo, run))) })
            }
        })
    }

    /// Takes in what a look at a followed run found; `true` once the change shows.
    fn followed(
        &mut self,
        run: u64,
        change: &Change,
        found: Followed,
        cx: &mut Context<Self>,
    ) -> bool {
        let signed_out = match &found {
            Followed::Run(answer) => matches!(**answer, Err(ApiError::SignedOut)),
            Followed::Lists { branch, .. } => matches!(branch, Some(Err(ApiError::SignedOut))),
        };
        if signed_out {
            self.account
                .update(cx, |account, cx| account.sign_out(true, cx));
            return true;
        }
        match found {
            Followed::Run(answer) => {
                // A dispatched run GitHub does not have yet, or a look that failed: next
                // time.
                let Ok(found) = *answer else {
                    return false;
                };
                let done = match change {
                    Change::Attempt(before) => found.run_attempt > *before || !found.finished(),
                    Change::Finished => found.finished(),
                    Change::Started(_) => true,
                    Change::Listed { .. } => false,
                };
                if found.finished() {
                    self.cancelling.remove(&found.id);
                }
                let id = found.id;
                self.apply_run(found, matches!(change, Change::Started(_)), cx);
                if done && self.jobs.contains_key(&id) {
                    self.load_jobs(id, cx);
                }
                done
            }
            Followed::Lists { branch, workflow } => {
                let Change::Listed {
                    since,
                    workflow: wanted,
                } = change
                else {
                    return true;
                };
                let started = |runs: &[Run]| {
                    runs.iter().any(|r| {
                        r.event == "workflow_dispatch"
                            && r.created().is_some_and(|c| c.0 >= since.0 - 5)
                    })
                };
                let mut done = false;
                if let Some(Ok(runs)) = branch {
                    done |= started(&runs);
                    self.summary = Summary::of(&runs);
                    self.branch_runs = Some(runs);
                }
                if let Some((id, Ok(runs))) = workflow {
                    done |= Some(id) == *wanted && started(&runs);
                    self.workflow_runs.insert(id, Loaded::Ready(runs));
                }
                let _ = run;
                cx.notify();
                done
            }
        }
    }

    /// Puts `run` as GitHub has it now wherever the lists show it; a run GitHub just
    /// started goes to the top of its workflow's runs, and of the branch's when it ran on
    /// the current branch.
    fn apply_run(&mut self, run: Run, new: bool, cx: &mut Context<Self>) {
        let mut seen = false;
        if let Some(runs) = self.branch_runs.as_mut() {
            for slot in runs.iter_mut().filter(|r| r.id == run.id) {
                *slot = run.clone();
                seen = true;
            }
        }
        for runs in self.workflow_runs.values_mut() {
            if let Loaded::Ready(runs) = runs {
                for slot in runs.iter_mut().filter(|r| r.id == run.id) {
                    *slot = run.clone();
                    seen = true;
                }
            }
        }
        if new && !seen {
            let on_branch = matches!(&self.head, Some(Head::Branch(b)) if run.head_branch.as_deref() == Some(b.as_str()));
            if on_branch && let Some(runs) = self.branch_runs.as_mut() {
                runs.insert(0, run.clone());
            }
            if let Some(Loaded::Ready(runs)) = self.workflow_runs.get_mut(&run.workflow_id) {
                runs.insert(0, run.clone());
            }
        }
        if let Some(runs) = &self.branch_runs {
            self.summary = Summary::of(runs);
        }
        cx.notify();
    }

    /// Starts `request`'s workflow on `git_ref` with `inputs`. GitHub's refusals come back
    /// as they are for the form to say; a 401 signs out, and a refusal for a missing
    /// permission takes the actions away. Once GitHub accepts, the new run is followed.
    pub fn dispatch(
        &mut self,
        request: &RunRequest,
        git_ref: String,
        inputs: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Dispatched, ApiError>> {
        let (Some(client), Some(repo)) = (self.account.read(cx).client(), self.repo().cloned())
        else {
            return Task::ready(Err(ApiError::SignedOut));
        };
        let workflow = request.id.clone();
        let listed = match &workflow {
            WorkflowId::Id(id) => Some(*id),
            WorkflowId::File(_) => None,
        };
        let since = Timestamp::now();
        let generation = self.generation;
        let task = cx
            .background_spawn(async move { client.dispatch(&repo, &workflow, &git_ref, &inputs) });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let answer = task.await;
            this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                match &answer {
                    Ok(dispatched) => {
                        match dispatched.run {
                            Some(run) => this.follow(run, Change::Started(run), cx),
                            None => this.follow(
                                0,
                                Change::Listed {
                                    workflow: listed,
                                    since,
                                },
                                cx,
                            ),
                        }
                        if let Some(id) = listed {
                            for tool in this.tools.iter().filter_map(WeakEntity::upgrade) {
                                tool.update(cx, |tool, cx| tool.reveal_workflow(id, cx));
                            }
                        }
                    }
                    Err(ApiError::SignedOut) => {
                        this.account
                            .update(cx, |account, cx| account.sign_out(true, cx));
                    }
                    Err(ApiError::CannotWrite) => this.write_refused = true,
                    Err(_) => {}
                }
                cx.notify();
            })
            .ok();
            answer
        })
    }

    /// Asks the workspace to open a job's log.
    pub fn request_log(
        &mut self,
        run: Box<Run>,
        job: Box<Job>,
        step: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(GitHubEvent::OpenLog { run, job, step });
    }

    /// Fetches a finished job's log and cuts it into its steps.
    pub fn fetch_log(
        &self,
        job: &Job,
        cx: &mut Context<Self>,
    ) -> Option<(Task<Result<JobLog, ApiError>>, Repo)> {
        let client = self.account.read(cx).client()?;
        let repo = self.repo().cloned()?;
        let id = job.id;
        let steps = job.steps.clone();
        let for_task = repo.clone();
        let task = cx.background_spawn(async move {
            client
                .job_log(&for_task, id)
                .map(|text| glint_github::cut(&text, &steps))
        });
        Some((task, repo))
    }
}

/// GitHub's refusal, at the foot of the form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The error in words.
    pub message: String,
    /// A muted line under it (what to do).
    pub hint: Option<String>,
}

/// The words at the foot of the Run workflow form for GitHub's refusal of `request` on `git_ref`.
pub fn dispatch_refusal(
    error: &ApiError,
    request: &RunRequest,
    git_ref: &str,
    repo: &str,
) -> Refusal {
    let plain = |message: String| Refusal {
        message,
        hint: None,
    };
    match error {
        ApiError::CannotWrite => Refusal {
            message: "This token can only read Actions".into(),
            hint: Some(format!(
                "Give it Read and write access to Actions for {repo}, then Refresh."
            )),
        },
        ApiError::NotFound | ApiError::NoAccess => plain(format!(
            "GitHub has no workflow at {} yet. A workflow can be started by hand once its file \
             is on the default branch.",
            request.workflow.path
        )),
        ApiError::Refused {
            status: 422,
            message,
        } => Refusal {
            message: message.clone(),
            hint: Some(format!(
                "GitHub reads {} as it is on {git_ref} there. If the file here is newer, push it \
                 first.",
                request.workflow.file_name()
            )),
        },
        other => plain(other.to_string()),
    }
}

/// Command id of the Open on GitHub button of "Requested a run": the page of the run
/// GitHub started last in this window.
pub const OPEN_STARTED_RUN_COMMAND: &str = "glint.github.openStartedRun";

/// What a look at a followed run found.
enum Followed {
    /// The run, as GitHub has it now (boxed: a run is large beside the lists).
    Run(Box<Result<Run, ApiError>>),
    /// The lists a dispatch without a run id is looked for in.
    Lists {
        branch: Option<Result<Vec<Run>, ApiError>>,
        workflow: Option<(u64, Result<Vec<Run>, ApiError>)>,
    },
}

/// The workflow files of `root`'s `.github/workflows` that have `workflow_dispatch`, by
/// path, in the order of their names.
fn read_workflows(root: &std::path::Path) -> Vec<LocalWorkflow> {
    let dir = root.join(".github").join("workflows");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<LocalWorkflow> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let yaml = name.ends_with(".yml") || name.ends_with(".yaml");
            if !yaml || !entry.file_type().is_ok_and(|t| t.is_file()) {
                return None;
            }
            // A workflow file is small; a large one is not read.
            if entry.metadata().is_ok_and(|m| m.len() > 1024 * 1024) {
                return None;
            }
            let text = std::fs::read_to_string(entry.path()).ok()?;
            let dispatch = dispatch_of(&text)?;
            Some(LocalWorkflow {
                path: format!(".github/workflows/{name}"),
                file: entry.path(),
                dispatch,
            })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// How often a followed run is asked about, in seconds (`glint.github.followSeconds`, at
/// least 1).
fn follow_period(cx: &App) -> u64 {
    let seconds = config::settings(cx).github.follow_seconds;
    if seconds.is_finite() {
        saturate::<u64>(seconds.round()).clamp(1, FOLLOW_FOR)
    } else {
        2
    }
}

fn refresh_period(cx: &App) -> u64 {
    let seconds = config::settings(cx).github.refresh_seconds;
    if seconds.is_finite() {
        // A week at most: a timer that long is "never" for a window.
        saturate::<u64>(seconds.round()).clamp(MIN_REFRESH, 7 * 24 * 3600)
    } else {
        MIN_REFRESH
    }
}

fn loaded<T>(result: Result<T, ApiError>, repo: &Repo) -> Loaded<T> {
    match result {
        Ok(value) => Loaded::Ready(value),
        Err(error) => Loaded::Failed(error.describe(repo)),
    }
}

/// An error of the whole list, in words, with a line of help where one helps.
fn describe(error: &ApiError, repo: &Repo) -> Problem {
    let help = match error {
        ApiError::NoAccess => {
            Some("A fine-grained token needs read access to Actions for this repository.".into())
        }
        _ => None,
    };
    Problem {
        title: error.describe(repo),
        help,
    }
}
