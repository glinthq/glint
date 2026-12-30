//! GitHub in a window: signing in, GitHub Actions, the title bar's dot, and what re-runs, cancels
//! and starts workflows. GitHub is `glint_github::fake`, the GitHub CLI a script the test writes,
//! the keychain one in memory: no test talks to GitHub, reads a keychain or runs the `gh` of
//! whoever runs the tests.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_app::workspace::github_run::{ControlKind, RunFormEvent, RunWorkflowDialog};
use glint_app::workspace::github_sign_in::{CliChoice, SignInDialog};
use glint_base::github::{
    self, GitHubEnv, Keychain, LocalWorkflow, MemoryKeychain, RETRY_COMMAND, RunRequest, SignIn,
    TOKEN_SETTINGS_COMMAND, dispatch_refusal,
};
use glint_base::item::OpenMode;
use glint_base::tools::{Dock, ToolId};
use glint_github::fake::{Reply, Server, answers};
use glint_github::{Error, Outcome, Timestamp, WorkflowId, dispatch_of};
use glint_tabs::items::log::LogItem;
use glint_tabs::items::tools::ActionsItem;
use glint_tools::actions::{ActionsTool, MenuEntry};
use gpui_kit::base::input::{Enter, SelectAll};
use gpui_kit::{
    AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext,
};

#[cfg(unix)]
use crate::common::said;
use crate::common::{
    Project, choose, choose_option, click, frame, isolate, open, options, right_click, settings,
    typed, window,
};

const REFRESH: &str = "glint.github.refreshActions";
const SIGN_IN: &str = "glint.github.signIn";
const SIGN_OUT: &str = "glint.github.signOut";
const RERUN: &str = "glint.github.rerunSelectedRun";
const RERUN_FAILED: &str = "glint.github.rerunSelectedFailedJobs";
const CANCEL: &str = "glint.github.cancelSelectedRun";
const RUN_WORKFLOW: &str = "glint.github.runWorkflow";
const RUN_SELECTED: &str = "glint.github.runSelectedWorkflow";

/// The buttons of a notification, as `heard` gives them.
const SIGN_IN_BUTTON: &str = "Sign In… = glint.github.signIn";
const RETRY_BUTTON: &str = "Retry = glint.github.retryLastAction";

/// What GitHub Actions says to somebody who is not signed in.
const SIGN_IN_TO_SEE: &str = "Sign in to GitHub to see this repository's workflow runs";

const CI: (&str, &str) = (
    ".github/workflows/ci.yml",
    "name: CI\non: [push, workflow_dispatch]\njobs: {}\n",
);
const SITE: (&str, &str) = (
    ".github/workflows/site.yml",
    "name: Site\non:\n  push:\n    branches: [main]\njobs: {}\n",
);
const RELEASE: (&str, &str) = (
    ".github/workflows/release.yml",
    r#"name: Release
on:
  push:
    tags: [ "v*" ]
  workflow_dispatch:
    inputs:
      version:
        description: Version to publish
        required: true
      channel:
        type: choice
        options: [ stable, preview ]
        default: stable
      dry_run:
        description: Build without publishing
        type: boolean
        default: true
      retries:
        type: number
        default: 3
      target:
        description: Environment
        type: environment
        default: production
      note:
        default: hello
      extra:
        description: Anything else
jobs: {}
"#,
);

/// GitHub as one test has it: its server, the keychain, and a folder with the GitHub CLI's program,
/// when the test writes one.
struct Stand {
    server: Server,
    keychain: MemoryKeychain,
    home: Project,
}

impl Stand {
    fn new() -> Self {
        Self {
            server: Server::github(),
            keychain: MemoryKeychain::default(),
            home: Project::new(&[("bin/README", "`gh` is looked for here alone")]),
        }
    }

    fn env(&self) -> GitHubEnv {
        GitHubEnv {
            api: self.server.url().to_string(),
            path: Some(self.home.path("bin").into_os_string()),
            keychain: Keychain::Memory(self.keychain.clone()),
            state_file: None,
        }
    }

    /// A window on `project`.
    fn window<'a>(
        &self,
        project: &Project,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.update(|cx| github::install(self.env(), cx));
        window(Some(project.root()), options(), cx)
    }

    /// Glint starts again: who is signed in is read from where it was kept.
    fn start_again(&self, cx: &mut VisualTestContext) {
        cx.update(|_, cx| github::install(self.env(), cx));
        cx.run_until_parked();
    }

    /// How often GitHub was asked for this.
    fn asked(&self, path: &str) -> usize {
        self.server.requests_to("GET", path).len()
    }

    /// How often it was told to do this to a run.
    fn told(&self, action: &str, run: u64) -> usize {
        let path = answers::run_action_path(run, action);
        self.server.requests_to("POST", &path).len()
    }

    /// The branch's runs, the newest of them minutes old (GitHub re-runs a run for 30 days), each as
    /// `change` leaves it, in the list and on its own.
    fn runs(&self, change: impl Fn(u64, &mut serde_json::Value)) -> String {
        let recent = answers::recent(answers::BRANCH_RUNS, 3);
        let mut list: serde_json::Value = serde_json::from_str(&recent).expect("the runs");
        for run in list["workflow_runs"].as_array_mut().expect("a list") {
            change(run["id"].as_u64().expect("an id"), run);
            let path = answers::run_path(run["id"].as_u64().expect("an id"));
            self.server.route(&path, Reply::json(200, &run.to_string()));
        }
        let branch = answers::branch_runs_path(answers::BRANCH);
        self.server
            .route(&branch, Reply::json(200, &list.to_string()));
        list.to_string()
    }
}

/// `run` of the list `runs`, as `change` leaves it.
fn run_of(runs: &str, run: u64, change: impl Fn(&mut serde_json::Value)) -> Reply {
    let one = answers::run_of(runs, run).expect("a run");
    let mut one: serde_json::Value = serde_json::from_str(&one).expect("a run");
    change(&mut one);
    Reply::json(200, &one.to_string())
}

fn in_progress(run: &mut serde_json::Value) {
    run["status"] = "in_progress".into();
    run["conclusion"] = serde_json::Value::Null;
}

fn refused(status: u16, message: &str) -> Reply {
    Reply::json(
        status,
        &serde_json::json!({ "message": message }).to_string(),
    )
}

/// A repository on `main` whose `origin` is on GitHub.
fn repository(files: &[(&str, &str)]) -> Project {
    let project = Project::new(files);
    project.write("README.md", "# demo\n");
    project.commit();
    let github = "https://github.com/glinthq/glint.git";
    project.git(&["remote", "add", "origin", github]);
    project
}

/// Git changed in a terminal outside Glint, and Glint noticed.
fn git_changed(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let project = cx.update(|_, cx| workspace.read(cx).project().cloned());
    project
        .expect("a project")
        .update(cx, |project, cx| project.refresh_git(cx));
    cx.run_until_parked();
}

/// Runs a command. No clock moves: what shows after it did not wait for a timer.
fn run(command: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |ws, window, cx| ws.run_command(command, window, cx));
    cx.run_until_parked();
}

/// Time passes.
fn pass(seconds: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(seconds));
    cx.run_until_parked();
}

/// What the window said since the last look: title, message, the buttons with their commands.
fn heard(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(String, String, Vec<String>)> {
    workspace.update(cx, |ws, _| {
        let entries = ws.notifications().entries().iter();
        let entries: Vec<_> = entries.map(|e| (e.id, e.notification.clone())).collect();
        let taken = entries.into_iter().map(|(id, said)| {
            ws.notifications_mut().remove(id);
            let buttons = said.action.iter().chain(said.secondary.iter());
            (
                said.title.to_string(),
                said.message
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                buttons
                    .map(|button| format!("{} = {}", button.label, button.command))
                    .collect(),
            )
        });
        taken.collect()
    })
}

fn signed_in(cx: &mut VisualTestContext) -> SignIn {
    cx.update(|_, cx| github::account(cx).read(cx).sign_in().clone())
}

fn dialog(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<SignInDialog>> {
    cx.update(|_, cx| workspace.read(cx).github_sign_in())
}

/// Signs in with a pasted token.
fn sign_in(token: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    run(SIGN_IN, workspace, cx);
    typed(token, cx);
    enter(cx);
    assert!(matches!(signed_in(cx), SignIn::Token { .. }), "{token}");
}

/// ↵ in a text field.
fn enter(cx: &mut VisualTestContext) {
    cx.dispatch_action(Enter {
        secondary: false,
        shift: false,
    });
    cx.run_until_parked();
}

/// GitHub Actions of the window, if it is open.
fn open_actions(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<ActionsTool>> {
    cx.update(|_, cx| {
        let items = workspace.read(cx).items_of::<ActionsItem>(cx);
        items.first().map(|item| item.read(cx).tool().clone())
    })
}

/// Opens GitHub Actions.
fn actions(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ActionsTool> {
    run("glint.github.showActions", workspace, cx);
    open_actions(workspace, cx).expect("GitHub Actions")
}

fn rows(tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| tool.read(cx).visible_rows())
}

/// The number of the row that has `label`.
fn row(label: &str, tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) -> usize {
    let rows = rows(tool, cx);
    let row = rows.iter().position(|row| row.contains(label));
    row.unwrap_or_else(|| panic!("no {label:?} in {rows:#?}"))
}

/// The second line of a run's row.
fn under(label: &str, tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) -> String {
    let row = row(label, tool, cx);
    let line = cx.update(|_, cx| tool.read(cx).row_meta(row, Timestamp::now()));
    line.expect("a run's row")
}

/// What stands in place of the rows.
fn instead(tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| tool.read(cx).empty_state().map(|(title, _)| title))
}

fn select(label: &str, tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) {
    let found = tool.update(cx, |tool, cx| tool.select_row(label, cx));
    assert!(found, "no {label:?} in {:#?}", rows(tool, cx));
}

/// Presses keys on the row that has `label`.
fn press(keys: &str, label: &str, tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) {
    select(label, tool, cx);
    cx.update(|window, cx| {
        let handle = tool.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

/// What the menu of the row offers now.
fn offered(label: &str, tool: &Entity<ActionsTool>, cx: &mut VisualTestContext) -> Vec<MenuEntry> {
    select(label, tool, cx);
    let entries = cx.update(|_, cx| tool.read(cx).menu_entries(Timestamp::now()));
    let entries = entries.into_iter().filter(|(_, enabled)| *enabled);
    entries.map(|(entry, _)| entry).collect()
}

/// The files under `folders` that have `text` in them.
fn files_with(text: &str, folders: &[&Path]) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = folders.iter().map(|folder| folder.to_path_buf()).collect();
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap_or_default();
                if String::from_utf8_lossy(&bytes).contains(text) {
                    found.push(path);
                }
            }
        }
    }
    found
}

// ----- signing in -----

/// Signed out, and in a project that is not on GitHub, each command says why it does nothing, and
/// nothing is sent.
#[gpui_kit::test]
fn nothing_goes_to_github_before_sign_in(cx: &mut TestAppContext) {
    let project = repository(&[CI]);
    let stand = Stand::new();
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    let beside_files = cx.update(|_, cx| {
        let pane = workspace.read(cx).dock(Dock::Left).pane.read(cx);
        let mut tabs = pane.tabs().iter();
        tabs.any(|tab| tab.item.tool_id(cx) == Some(ToolId::Actions))
    });
    assert!(beside_files, "it opens in the left island");
    assert_eq!(instead(&tool, cx).as_deref(), Some(SIGN_IN_TO_SEE));

    let writes = "Sign in to GitHub to re-run and cancel workflow runs";
    let starts = "Sign in to GitHub to start workflows";
    for (command, why, button) in [
        (REFRESH, SIGN_IN_TO_SEE, Some(SIGN_IN_BUTTON)),
        (RERUN, writes, Some(SIGN_IN_BUTTON)),
        (RERUN_FAILED, writes, Some(SIGN_IN_BUTTON)),
        (CANCEL, writes, Some(SIGN_IN_BUTTON)),
        (RUN_WORKFLOW, starts, Some(SIGN_IN_BUTTON)),
        (RUN_SELECTED, starts, Some(SIGN_IN_BUTTON)),
        (SIGN_OUT, "You are not signed in to GitHub", None),
    ] {
        run(command, &workspace, cx);
        let buttons = button.map(str::to_string).into_iter().collect();
        let said = vec![(why.to_string(), String::new(), buttons)];
        assert_eq!(heard(&workspace, cx), said, "{command}");
    }
    for _ in 0..4 {
        pass(60, cx);
    }

    let elsewhere = "https://gitlab.com/glinthq/glint.git";
    project.git(&["remote", "set-url", "origin", elsewhere]);
    git_changed(&workspace, cx);
    let why = "This project has no GitHub remote";
    for command in [
        REFRESH,
        RERUN,
        RERUN_FAILED,
        CANCEL,
        RUN_WORKFLOW,
        RUN_SELECTED,
        "glint.github.openInBrowser",
    ] {
        run(command, &workspace, cx);
        let said = vec![(why.to_string(), String::new(), Vec::new())];
        assert_eq!(heard(&workspace, cx), said, "{command}");
    }
    assert_eq!(instead(&tool, cx).as_deref(), Some(why));
    let asked: Vec<String> = stand
        .server
        .requests()
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert_eq!(asked, Vec::<String>::new());
}

/// The GitHub CLI's account signs in, and its token is kept nowhere.
#[cfg(unix)]
#[gpui_kit::test]
fn sign_in_with_the_github_cli(cx: &mut TestAppContext) {
    const TOKEN: &str = "gho_standin_cli_7Q2";
    let project = repository(&[]);
    let stand = Stand::new();
    // One that cannot start has not said that nobody is signed in.
    stand.home.program("bin/gh", "#!/no/such/interpreter\n");
    let (workspace, cx) = stand.window(&project, cx);
    run(SIGN_IN, &workspace, cx);
    let open = dialog(&workspace, cx).expect("the dialog");
    let cli = cx.update(|_, cx| open.read(cx).cli());
    assert!(matches!(cli, CliChoice::Failed(_)), "{cli:?}");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(dialog(&workspace, cx).is_none(), "esc cancels");

    let log = stand.home.path("calls");
    let question = "auth token --hostname github.com";
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\n[ \"$*\" = '{question}' ] && echo {TOKEN}\n",
        log.display()
    );
    stand.home.program("bin/gh", &script);
    let calls = || std::fs::read_to_string(&log).unwrap_or_default();
    run(SIGN_IN, &workspace, cx);
    assert_eq!(calls(), format!("{question}\n"));
    assert!(stand.server.requests().is_empty(), "nobody has chosen yet");
    click("github-sign-in-cli", cx);
    let octocat = SignIn::Cli {
        login: "octocat".into(),
    };
    assert_eq!(signed_in(cx), octocat);
    assert!(dialog(&workspace, cx).is_none(), "the dialog is done");
    assert_eq!(said(&workspace, cx), ["Signed in to GitHub as octocat"]);
    let checked = &stand.server.requests_to("GET", "/user")[0];
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(checked.header("authorization"), Some(bearer.as_str()));

    stand.start_again(cx);
    assert_eq!(signed_in(cx), octocat);
    assert_eq!(calls(), format!("{question}\n{question}\n"), "asked again");
    assert!(stand.keychain.is_empty());
    let kept = files_with(TOKEN, &[&isolate(), project.root()]);
    assert_eq!(kept, Vec::<PathBuf>::new());

    run(SIGN_OUT, &workspace, cx);
    stand.start_again(cx);
    assert_eq!(signed_in(cx), SignIn::Out);
    assert_eq!(calls().lines().count(), 2, "its choice is forgotten");
}

/// A pasted token is kept in the keychain and nowhere else, until Sign Out.
#[gpui_kit::test]
fn a_pasted_token_is_kept_in_the_keychain(cx: &mut TestAppContext) {
    const TOKEN: &str = "github_pat_standin_P4st";
    let project = repository(&[]);
    let stand = Stand::new();
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    let user = Reply::json(200, answers::USER);
    stand.server.route("/user", refused(401, "Bad credentials"));
    run(SIGN_IN, &workspace, cx);
    let open = dialog(&workspace, cx).expect("the dialog");
    let cli = cx.update(|_, cx| open.read(cx).cli());
    assert_eq!(cli, CliChoice::NotInstalled);
    typed("github_pat_wrong", cx);
    enter(cx);
    let error = cx.update(|_, cx| open.read(cx).error().map(str::to_string));
    assert_eq!(error.as_deref(), Some("GitHub did not accept this token"));
    assert_eq!(dialog(&workspace, cx), Some(open), "the dialog stays");
    assert_eq!(signed_in(cx), SignIn::Out);
    assert!(stand.keychain.is_empty());

    stand.server.route("/user", user);
    cx.dispatch_action(SelectAll);
    typed(TOKEN, cx);
    enter(cx);
    let octocat = SignIn::Token {
        login: "octocat".into(),
    };
    assert_eq!(signed_in(cx), octocat);
    let kept = ("octocat".to_string(), TOKEN.as_bytes().to_vec());
    assert_eq!(stand.keychain.get("https://api.github.com"), Some(kept));

    stand.start_again(cx);
    assert_eq!(signed_in(cx), octocat);
    stand.server.clear_requests();
    run(REFRESH, &workspace, cx);
    let asked = stand.server.requests();
    assert!(!asked.is_empty(), "GitHub is asked");
    let bearer = format!("Bearer {TOKEN}");
    for request in asked {
        let sent = request.header("authorization");
        assert_eq!(sent, Some(bearer.as_str()), "{}", request.path);
    }
    assert_eq!(instead(&tool, cx), None, "the runs are listed");
    let kept = files_with(TOKEN, &[&isolate(), project.root()]);
    assert_eq!(kept, Vec::<PathBuf>::new());

    run(SIGN_OUT, &workspace, cx);
    assert_eq!(signed_in(cx), SignIn::Out);
    assert!(stand.keychain.is_empty());
    assert_eq!(instead(&tool, cx).as_deref(), Some(SIGN_IN_TO_SEE));
    stand.server.clear_requests();
    for _ in 0..3 {
        pass(31, cx);
    }
    assert!(stand.server.requests().is_empty(), "nobody is asked");

    // The token went from the keychain while Glint was closed: said once.
    heard(&workspace, cx);
    let kept = r#"{ "signIn": "token", "login": "octocat" }"#;
    std::fs::write(isolate().join("data/github.json"), kept).expect("the sign-in");
    stand.start_again(cx);
    assert_eq!(signed_in(cx), SignIn::Out);
    let (title, _, buttons) = heard(&workspace, cx).remove(0);
    assert_eq!(title, "You are signed out of GitHub");
    assert_eq!(buttons, [SIGN_IN_BUTTON]);
    stand.start_again(cx);
    assert_eq!(heard(&workspace, cx), []);

    // Another day the CLI's account was chosen, and there is no `gh` any more.
    heard(&workspace, cx);
    let chosen = r#"{ "signIn": "cli", "login": "octocat" }"#;
    std::fs::write(isolate().join("data/github.json"), chosen).expect("the choice");
    stand.start_again(cx);
    assert_eq!(signed_in(cx), SignIn::Out);
    let (title, _, buttons) = heard(&workspace, cx).remove(0);
    assert_eq!(title, "Glint could not use the GitHub CLI's account");
    assert_eq!(buttons, [SIGN_IN_BUTTON]);
}

// ----- the runs, their jobs and their logs -----

/// Runs, jobs, steps, and the runs of a commit no branch is on.
#[gpui_kit::test]
fn the_tool_lists_runs_jobs_and_steps(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    sign_in("github_pat_rows", &workspace, cx);
    let (title, repo) = cx.update(|_, cx| tool.read(cx).header());
    assert_eq!(title, "GitHub Actions");
    assert_eq!(repo.as_deref(), Some("glinthq/glint"));
    assert_eq!(
        rows(&tool, cx),
        [
            "▾ Current branch · main",
            "  ▸ ✗ Language servers: references and rename · CI · #412",
            "  ▸ ✓ Language servers: references and rename · Site · #87",
            "  ▸ ✓ Merge research on eight VS Code extensions, and specs 010-012 · CI · #411",
            "  ▸ ⊘ Agents use the code graph · CI · #410",
            "▾ Workflows",
            "  ▸ CI",
            "  ▸ Release",
            "  ▸ Site",
        ]
    );
    let now = Timestamp::parse("2026-11-29T10:04:42Z").expect("a moment");
    let line = cx.update(|_, cx| tool.read(cx).row_meta(1, now));
    assert_eq!(line.as_deref(), Some("CI · #412 · 3 min ago · 1m 42s"));

    press("right", "#412", &tool, cx);
    press("right", "test (macos-latest)", &tool, cx);
    let shown = rows(&tool, cx);
    let jobs = [
        "    ▸ ✓ fmt + clippy",
        "    ▾ ✗ test (macos-latest)",
        "      ✓ Set up job",
        "      ✗ Run cargo test --workspace",
        "      ⊘ Upload screenshots",
        "    ▸ ⊘ test (windows-latest)",
    ];
    for row in jobs {
        assert!(shown.iter().any(|r| r == row), "{row:?} in {shown:#?}");
    }
    press("left", "test (macos-latest)", &tool, cx);
    let shown = rows(&tool, cx);
    assert!(
        !shown.iter().any(|r| r.contains("Set up job")),
        "{shown:#?}"
    );
    press("right", "▸ CI", &tool, cx);
    let shown = rows(&tool, cx);
    let older = "    ▸ ✓ Specs: 010, 011 and 012 · CI · #409";
    assert!(shown.iter().any(|r| r == older), "{shown:#?}");

    let sha = project.git(&["rev-parse", "HEAD"]);
    let sha = sha.trim();
    let of_commit = answers::commit_runs_path(sha);
    let runs = Reply::json(200, answers::BRANCH_RUNS);
    stand.server.route(&of_commit, runs);
    project.git(&["checkout", "-q", "--detach"]);
    git_changed(&workspace, cx);
    let shown = rows(&tool, cx);
    assert_eq!(shown[0], format!("▾ Current commit · {}", &sha[..7]));
    let run = "  ▸ ✗ Language servers: references and rename · CI · #412";
    assert_eq!(shown[1], run);
    assert_eq!(stand.asked(&of_commit), 1);
}

/// The log in front.
fn log(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<LogItem> {
    let log = cx.update(|_, cx| {
        let pane = workspace.read(cx).active_pane().read(cx);
        pane.active_item()?
            .to_any_entity()
            .downcast::<LogItem>()
            .ok()
    });
    log.expect("a job's log")
}

/// The headers of the log's steps, `▸` before a folded one and `▾` before one that is open or has no lines,
/// and the line the caret is on.
fn steps(log: &Entity<LogItem>, cx: &mut VisualTestContext) -> (Vec<String>, String) {
    cx.update(|_, cx| {
        let editor = log.read(cx).editor().read(cx);
        let folded: Vec<usize> = editor.folded_rows().iter().map(|fold| fold.0).collect();
        let text = editor.document().read(cx).text().to_string();
        let headers = text.lines().enumerate();
        let headers = headers.filter(|(_, line)| !line.is_empty() && !line.starts_with(' '));
        let headers = headers.map(|(row, line)| {
            let mark = if folded.contains(&row) { '▸' } else { '▾' };
            format!("{mark} {line}")
        });
        let (caret, _) = editor.cursor_position(cx);
        let at = text.lines().nth(caret - 1).unwrap_or_default();
        (headers.collect(), at.to_owned())
    })
}

/// A job opens its log at the step that failed, the others folded; a log that could not be read yet
/// is read when the job is opened again, in the same tab.
#[gpui_kit::test]
fn a_job_opens_its_log_folded_by_steps(cx: &mut TestAppContext) {
    const JOB: &str = "test (macos-latest)";
    let project = repository(&[]);
    let stand = Stand::new();
    let mut jobs: serde_json::Value = serde_json::from_str(answers::JOBS).expect("the jobs");
    for job in jobs["jobs"].as_array_mut().expect("a list") {
        if job["id"] == answers::FAILED_JOB {
            in_progress(job);
            job["completed_at"] = serde_json::Value::Null;
        }
    }
    let of_run = answers::jobs_path(answers::RUN);
    stand
        .server
        .route(&of_run, Reply::json(200, &jobs.to_string()));
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    sign_in("github_pat_log", &workspace, cx);
    // Beside the file that was in front.
    let readme = project.path("README.md");
    open(&readme, OpenMode::Permanent, &workspace, cx);
    press("right", "#412", &tool, cx);
    press("enter", JOB, &tool, cx);
    let tab = log(&workspace, cx);
    // Its text's once it has one, else its own.
    let has_keyboard = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| tab.read(cx).focus_handle(cx).is_focused(window))
    };
    assert!(has_keyboard(cx));
    let of_job = answers::log_path(answers::FAILED_JOB);
    assert_eq!(
        stand.asked(&of_job),
        0,
        "GitHub has none while the job runs"
    );

    // It has ended. GitHub fails once, and then has the log.
    stand.server.route(&of_run, Reply::json(200, answers::JOBS));
    let stored = answers::stored_log_path(answers::FAILED_JOB);
    let stored = format!("{}{stored}", stand.server.url());
    let replies = vec![refused(500, "Server Error"), Reply::redirect(&stored)];
    stand.server.route_in_turn(&of_job, replies);
    run(REFRESH, &workspace, cx);
    press("enter", JOB, &tool, cx);
    assert!(cx.update(|_, cx| tab.read(cx).log().is_none()));
    press("enter", JOB, &tool, cx);
    assert!(cx.update(|_, cx| tab.read(cx).log().is_some()));
    let (title, editable) = cx.update(|_, cx| {
        let item = tab.read(cx);
        let document = item.editor().read(cx).document().read(cx);
        (item.title().to_string(), document.is_editable())
    });
    assert_eq!(title, "test (macos-latest) · #412");
    assert!(!editable);
    let (shown, caret) = steps(&tab, cx);
    assert_eq!(
        shown,
        [
            "▸ ✓ Set up job · 2s",
            "▸ ✓ Run actions/checkout@v4 · 2s",
            "▸ ✓ Cache cargo · 6s",
            "▾ ✗ Run cargo test --workspace · 1m 23s",
            "▾ ⊘ Upload screenshots",
            "▸ ✓ Post Run actions/checkout@v4 · 1s",
            "▾ ✓ Complete job · 1s",
        ]
    );
    assert_eq!(caret, "✗ Run cargo test --workspace · 1m 23s");
    assert!(has_keyboard(cx), "the caret is where the keys go");

    // ↵ on a step.
    press("right", JOB, &tool, cx);
    press("enter", "Set up job", &tool, cx);
    let (shown, caret) = steps(&tab, cx);
    assert_eq!(shown[0], "▾ ✓ Set up job · 2s");
    assert_eq!(caret, "✓ Set up job · 2s");
    let logs = cx.update(|_, cx| workspace.read(cx).items_of::<LogItem>(cx));
    assert_eq!(logs, [tab], "one tab for a job");
}

/// GitHub is asked every 30 seconds while the window is active, and never while it is not or before
/// GitHub's limit is over.
#[gpui_kit::test]
fn refreshes_only_while_active(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    let (workspace, cx) = stand.window(&project, cx);
    sign_in("github_pat_refresh", &workspace, cx);
    let main = answers::branch_runs_path(answers::BRANCH);
    let other = answers::branch_runs_path("other");
    stand
        .server
        .route(&other, Reply::json(200, answers::NO_RUNS));

    stand.server.clear_requests();
    pass(29, cx);
    assert_eq!(stand.asked(&main), 0);
    pass(2, cx);
    let asked = stand.server.requests_to("GET", &main);
    assert_eq!(asked.len(), 1);
    let kept = asked[0].header("if-none-match");
    assert_eq!(
        kept,
        Some("W/\"branch-runs-1\""),
        "an unchanged answer is free"
    );

    // Whatever happens in it.
    cx.deactivate_window();
    stand.server.clear_requests();
    project.git(&["checkout", "-q", "-b", "other"]);
    git_changed(&workspace, cx);
    settings(r#"{ "glint.github.titleBarStatus": false }"#, cx);
    settings("{}", cx);
    for _ in 0..4 {
        pass(31, cx);
    }
    assert!(stand.server.requests().is_empty(), "inactive");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(stand.asked(&other), 1, "it catches up at once");

    settings(r#"{ "glint.github.refreshSeconds": 120 }"#, cx);
    stand.server.clear_requests();
    pass(61, cx);
    assert_eq!(stand.asked(&other), 0);
    pass(60, cx);
    assert_eq!(stand.asked(&other), 1);

    settings("{}", cx);
    let reset = Timestamp::now().0 + 3600;
    let limit = refused(403, "API rate limit exceeded")
        .header("x-ratelimit-remaining", "0")
        .header("x-ratelimit-reset", &reset.to_string());
    stand.server.route(&other, limit);
    run(REFRESH, &workspace, cx);
    stand.server.clear_requests();
    for _ in 0..4 {
        pass(31, cx);
    }
    assert!(stand.server.requests().is_empty(), "the limit is reached");
    run(REFRESH, &workspace, cx);
    assert_eq!(stand.asked(&other), 1, "a person may ask");
}

/// The dot after the branch.
#[gpui_kit::test]
fn the_title_bar_dot(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    // Signed in another day: the first window that needs it reads the sign-in.
    let keychain = "https://api.github.com";
    stand
        .keychain
        .insert(keychain, "octocat", b"github_pat_dot");
    let data = isolate().join("data");
    std::fs::create_dir_all(&data).expect("the data folder");
    let kept = r#"{ "signIn": "token", "login": "octocat" }"#;
    std::fs::write(data.join("github.json"), kept).expect("the choice");
    let (workspace, cx) = stand.window(&project, cx);
    let dot = |cx: &mut VisualTestContext| {
        let status = cx.update(|_, cx| workspace.read(cx).actions_status(cx));
        status.map(|status| (status.outcome, status.tooltip))
    };
    let (outcome, tooltip) = dot(cx).expect("a dot");
    assert_eq!(outcome, Outcome::Failed);
    let words = "Actions: 1 passed, 1 failed on a1b2c3d · ";
    assert!(tooltip.starts_with(words), "{tooltip}");

    settings(r#"{ "glint.github.titleBarStatus": false }"#, cx);
    assert_eq!(dot(cx), None);
    stand.server.clear_requests();
    pass(31, cx);
    assert!(stand.server.requests().is_empty(), "nothing shows the runs");
    cx.update(|_, cx| glint_base::config::set_user_settings_text("{}", cx));
    cx.run_until_parked();
    assert!(dot(cx).is_some());
    let runs = answers::branch_runs_path(answers::BRANCH);
    let asked = stand.asked(&runs);
    assert_eq!(asked, 1, "at once, not with the next refresh");

    assert!(open_actions(&workspace, cx).is_none());
    frame(cx);
    let at = cx.debug_bounds("workspace-actions-status").expect("a dot");
    cx.simulate_click(at.center(), Modifiers::default());
    cx.run_until_parked();
    let tool = open_actions(&workspace, cx).expect("a click opens GitHub Actions");
    let branches = cx.update(|_, cx| workspace.read(cx).branch_picker().is_some());
    assert!(!branches, "the click is the dot's, not the branch's");

    stand
        .server
        .route(&runs, Reply::json(200, answers::NO_RUNS));
    run(REFRESH, &workspace, cx);
    assert_eq!(dot(cx), None, "no runs");
    stand
        .server
        .route(&runs, Reply::json(200, answers::BRANCH_RUNS));
    run(REFRESH, &workspace, cx);
    assert!(dot(cx).is_some());

    // GitHub refuses the sign-in, this time to a log.
    let of_job = answers::log_path(answers::FAILED_JOB);
    stand.server.route(&of_job, refused(401, "Bad credentials"));
    press("right", "#412", &tool, cx);
    heard(&workspace, cx);
    press("enter", "test (macos-latest)", &tool, cx);
    assert_eq!(signed_in(cx), SignIn::Out);
    assert_eq!(dot(cx), None);
    let why = "GitHub refused the saved sign-in. Sign in again.";
    assert_eq!(heard(&workspace, cx)[0].0, why);
}

/// A branch without runs, an answer GitHub could not give, and a token it does not take any more.
#[gpui_kit::test]
fn empty_and_error_states(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    let runs = answers::branch_runs_path(answers::BRANCH);
    stand
        .server
        .route(&runs, Reply::json(200, answers::NO_RUNS));
    sign_in("github_pat_states", &workspace, cx);
    let none = "    No workflow runs on main yet";
    assert_eq!(rows(&tool, cx)[..2], ["▾ Current branch · main", none]);

    let words = "Server Error: something went wrong";
    stand.server.route(&runs, refused(500, words));
    run(REFRESH, &workspace, cx);
    assert_eq!(instead(&tool, cx).as_deref(), Some(words));
    stand
        .server
        .route(&runs, Reply::json(200, answers::BRANCH_RUNS));
    click("actions-retry", cx);
    assert_eq!(instead(&tool, cx), None);

    heard(&workspace, cx);
    stand.server.route(&runs, refused(401, "Bad credentials"));
    pass(31, cx);
    assert_eq!(signed_in(cx), SignIn::Out);
    assert!(stand.keychain.is_empty());
    let why = "GitHub refused the saved sign-in. Sign in again.".to_string();
    let said = [(why, String::new(), vec![SIGN_IN_BUTTON.to_string()])];
    assert_eq!(heard(&workspace, cx), said);
    assert_eq!(instead(&tool, cx).as_deref(), Some(SIGN_IN_TO_SEE));
}

// ----- re-running, cancelling, starting -----

/// A re-run is sent at once, and followed until its new attempt shows.
#[gpui_kit::test]
fn rerun_shows_the_new_attempt(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    let runs = stand.runs(|_, _| {});
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    // What shows below did not come with the refresh.
    settings(r#"{ "glint.github.refreshSeconds": 3600 }"#, cx);
    sign_in("github_pat_rerun", &workspace, cx);
    let of_run = answers::run_path(answers::RUN);
    let looks = || stand.asked(&of_run);

    // GitHub goes on showing the attempt that has ended.
    let again = [MenuEntry::Rerun, MenuEntry::RerunFailedJobs];
    let menu = offered("#412", &tool, cx);
    assert_eq!(menu, [&again[..], &[MenuEntry::OpenOnGitHub]].concat());
    run(RERUN, &workspace, cx);
    assert_eq!(stand.told("rerun", answers::RUN), 1, "without a question");
    assert_eq!(looks(), 1, "at once");
    pass(2, cx);
    assert_eq!(looks(), 2);
    cx.deactivate_window();
    pass(10, cx);
    assert_eq!(looks(), 2, "inactive");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    for _ in 0..30 {
        pass(2, cx);
    }
    let minute = looks();
    assert!((21..=31).contains(&minute), "every 2 s: {minute}");
    pass(20, cx);
    assert_eq!(looks(), minute, "for a minute at most");

    let faster = r#"{ "glint.github.refreshSeconds": 3600, "glint.github.followSeconds": 5 }"#;
    settings(faster, cx);
    let queued = run_of(&runs, answers::RUN, |run| {
        run["run_attempt"] = 2.into();
        run["status"] = "queued".into();
        run["conclusion"] = serde_json::Value::Null;
    });
    let replies = vec![run_of(&runs, answers::RUN, |_| {}), queued];
    stand.server.route_in_turn(&of_run, replies);
    let start = looks();
    right_click(("actions-row", row("#412", &tool, cx)), cx);
    choose("Re-run", cx);
    assert_eq!(stand.told("rerun", answers::RUN), 2);
    assert_eq!(looks(), start + 1);
    pass(5, cx);
    assert_eq!(looks(), start + 2);
    let shown = "  ▸ ○ Language servers: references and rename · CI · #412";
    assert_eq!(rows(&tool, cx)[1], shown);
    let line = under("#412", &tool, cx);
    assert!(line.starts_with("CI · #412 · attempt 2"), "{line}");
    pass(20, cx);
    assert_eq!(looks(), start + 2, "nothing more to wait for");

    stand.runs(|_, _| {});
    run(REFRESH, &workspace, cx);
    select("#412", &tool, cx);
    run(RERUN_FAILED, &workspace, cx);
    assert_eq!(stand.told("rerun-failed-jobs", answers::RUN), 1);
    assert_eq!(stand.told("rerun", answers::RUN), 2);
}

/// Cancel Run asks first, unless asked not to; the run says that it is being cancelled, and then
/// that it was.
#[gpui_kit::test]
fn cancel_asks_first(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    let runs = stand.runs(|id, run| {
        if id != answers::RUN {
            in_progress(run);
        }
    });
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    sign_in("github_pat_cancel", &workspace, cx);
    let asking = |cx: &mut VisualTestContext| {
        let question = cx.update(|_, cx| tool.read(cx).cancel_question());
        question.map(|(title, _)| title)
    };
    let menu = offered("#411", &tool, cx);
    assert_eq!(menu, [MenuEntry::CancelRun, MenuEntry::OpenOnGitHub]);
    run(CANCEL, &workspace, cx);
    assert_eq!(asking(cx).as_deref(), Some("Cancel CI #411?"));
    press("escape", "#411", &tool, cx);
    assert_eq!(asking(cx), None);
    run(CANCEL, &workspace, cx);
    assert_eq!(stand.told("cancel", 9003), 0, "nobody has said yes");

    let ended = run_of(&runs, 9003, |run| {
        run["status"] = "completed".into();
        run["conclusion"] = "cancelled".into();
    });
    let replies = vec![run_of(&runs, 9003, |_| {}), ended];
    stand
        .server
        .route_in_turn(&answers::run_path(9003), replies);
    press("enter", "#411", &tool, cx);
    assert_eq!(stand.told("cancel", 9003), 1);
    assert_eq!(under("#411", &tool, cx), "CI · #411 · cancelling…");
    pass(2, cx);
    let shown = "  ▸ ⊘ Merge research on eight VS Code extensions, and specs 010-012 · CI · #411";
    assert_eq!(rows(&tool, cx)[3], shown);
    let line = under("#411", &tool, cx);
    assert!(!line.contains("cancelling"), "{line}");

    select("#410", &tool, cx);
    run(CANCEL, &workspace, cx);
    click("glint-confirm-dont-ask", cx);
    click("glint-confirm-ok", cx);
    assert_eq!(stand.told("cancel", 9004), 1);
    let kept = cx.update(|_, cx| glint_base::config::user_settings_text(cx));
    let kept = kept.expect("the settings");
    assert!(
        kept.contains(r#""glint.github.confirmCancelRun": false"#),
        "{kept}"
    );
    select("#87", &tool, cx);
    run(CANCEL, &workspace, cx);
    assert_eq!(asking(cx), None);
    assert_eq!(stand.told("cancel", 9002), 1, "from now on at once");
}

/// A sign-in that can only read is offered nothing else and told why, until it is another one or
/// may do more.
#[gpui_kit::test]
fn a_sign_in_that_cannot_write_says_why(cx: &mut TestAppContext) {
    let project = repository(&[CI]);
    let stand = Stand::new();
    stand.runs(|_, _| {});
    let role = r#"{"default_branch":"main","permissions":{"admin":false,"maintain":false,"push":false,"triage":false,"pull":true}}"#;
    let repo = answers::repository_path();
    stand.server.route(&repo, Reply::json(200, role));
    let (workspace, cx) = stand.window(&project, cx);
    sign_in("github_pat_reader", &workspace, cx);
    heard(&workspace, cx);
    let why = "Your account can read glinthq/glint but not write to it, so runs cannot be re-run, \
               cancelled or started from here.";
    // Before GitHub Actions was opened nobody has asked what the account may do.
    run(RUN_WORKFLOW, &workspace, cx);
    assert_eq!(heard(&workspace, cx)[0].0, why);
    assert!(form(&workspace, cx).is_none());

    let tool = actions(&workspace, cx);
    let line = |cx: &mut VisualTestContext| {
        let line = cx.update(|_, cx| tool.read(cx).model().read_only.clone());
        line.map(|line| line.text)
    };
    let nothing = [MenuEntry::OpenOnGitHub];
    assert_eq!(line(cx).as_deref(), Some(why));
    for row in ["#412", "▸ CI"] {
        assert_eq!(offered(row, &tool, cx), nothing, "{row}");
    }
    select("#412", &tool, cx);
    for command in [RERUN, RUN_WORKFLOW] {
        run(command, &workspace, cx);
        assert_eq!(heard(&workspace, cx)[0].0, why, "{command}");
    }
    assert_eq!(stand.told("rerun", answers::RUN), 0);
    assert!(form(&workspace, cx).is_none());

    // A classic token of somebody who may write, without the scope for it; then one that has it.
    let writer = Reply::json(200, answers::REPOSITORY);
    stand.server.route(&repo, writer);
    let user = |scopes: &str| Reply::json(200, answers::USER).header("X-OAuth-Scopes", scopes);
    stand.server.route("/user", user("gist, read:org"));
    run(REFRESH, &workspace, cx);
    let why = "This token lacks the repo scope, so it can only read runs.";
    assert_eq!(line(cx).as_deref(), Some(why));
    run(SIGN_OUT, &workspace, cx);
    stand.server.route("/user", user("gist, read:org, repo"));
    sign_in("github_pat_with_repo", &workspace, cx);
    assert_eq!(line(cx), None, "the new one was asked about");
    assert!(offered("#412", &tool, cx).contains(&MenuEntry::Rerun));

    // GitHub does not say what a fine-grained token may do before it refuses.
    let rerun = answers::run_action_path(answers::RUN, "rerun");
    let rerun = format!("POST {rerun}");
    let no = Reply::json(403, answers::NOT_ACCESSIBLE);
    stand.server.route(&rerun, no);
    heard(&workspace, cx);
    run(RERUN, &workspace, cx);
    let title = "This token can only read Actions".to_string();
    let remedy = "Give it Read and write access to Actions for glinthq/glint, then Refresh.";
    let settings = format!("Token Settings = {TOKEN_SETTINGS_COMMAND}");
    let buttons = vec![settings, SIGN_IN_BUTTON.to_string()];
    let said = [(title, remedy.to_string(), buttons)];
    assert_eq!(heard(&workspace, cx), said);
    let why = "This token can only read Actions. Give it Read and write access to Actions for \
               glinthq/glint to re-run, cancel and start workflows, then Refresh.";
    assert_eq!(line(cx).as_deref(), Some(why));
    assert_eq!(offered("#412", &tool, cx), nothing);
    let other = answers::branch_runs_path("other");
    stand
        .server
        .route(&other, Reply::json(200, answers::NO_RUNS));
    project.git(&["checkout", "-q", "-b", "other"]);
    git_changed(&workspace, cx);
    assert_eq!(line(cx).as_deref(), Some(why), "on another branch too");
    project.git(&["checkout", "-q", "main"]);
    git_changed(&workspace, cx);

    // It was given the access on github.com.
    stand.server.route(&rerun, Reply::json(201, "{}"));
    run(REFRESH, &workspace, cx);
    assert_eq!(line(cx), None);
    assert!(offered("#412", &tool, cx).contains(&MenuEntry::Rerun));
}

/// The Run workflow form, while it shows.
fn form(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<RunWorkflowDialog>> {
    cx.update(|_, cx| workspace.read(cx).github_run_form())
}

/// The branch or tag the form of the workflow in `row` starts on. The form is closed again.
fn starts_on(
    row: &str,
    tool: &Entity<ActionsTool>,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> String {
    select(row, tool, cx);
    run(RUN_SELECTED, workspace, cx);
    let open = form(workspace, cx).expect("the form");
    let branch = cx.update(|_, cx| open.read(cx).git_ref(cx));
    click("github-run-cancel", cx);
    assert!(form(workspace, cx).is_none(), "Cancel closes it");
    branch
}

/// Run Workflow is offered for the workflows whose file here can be started by hand, the open
/// file's first, on the branch as GitHub has it.
#[gpui_kit::test]
fn run_workflow_is_offered_where_it_can_run(cx: &mut TestAppContext) {
    let project = repository(&[CI, SITE]);
    let stand = Stand::new();
    let (workspace, cx) = stand.window(&project, cx);
    sign_in("github_pat_offered", &workspace, cx);

    // With one of them its form opens at once, also when GitHub Actions never was.
    run(RUN_WORKFLOW, &workspace, cx);
    let open = form(&workspace, cx).expect("the form");
    let (path, branch) = cx.update(|_, cx| {
        let open = open.read(cx);
        (open.request().workflow.path.clone(), open.git_ref(cx))
    });
    assert_eq!(path, CI.0);
    assert_eq!(branch, "main", "the repository's default");
    click("github-run-cancel", cx);

    let tool = actions(&workspace, cx);
    let can_run = [MenuEntry::RunWorkflow, MenuEntry::OpenOnGitHub];
    for (row, offers) in [
        ("▸ CI", &can_run[..]),
        ("▸ Site", &can_run[1..]),
        ("▸ Release", &can_run[1..]),
    ] {
        assert_eq!(offered(row, &tool, cx), offers, "{row}");
    }

    // A branch that has another name on GitHub, and then no branch.
    let commit = project.git(&["rev-parse", "HEAD"]);
    for path in [
        answers::branch_runs_path("mine"),
        answers::commit_runs_path(commit.trim()),
    ] {
        let no_runs = Reply::json(200, answers::NO_RUNS);
        stand.server.route(&path, no_runs);
    }
    project.git(&["checkout", "-q", "-b", "mine"]);
    project.git(&["update-ref", "refs/remotes/origin/feature/x", "HEAD"]);
    project.git(&["branch", "-q", "--set-upstream-to", "origin/feature/x"]);
    git_changed(&workspace, cx);
    assert_eq!(starts_on("▸ CI", &tool, &workspace, cx), "feature/x");
    project.git(&["checkout", "-q", "--detach"]);
    git_changed(&workspace, cx);
    assert_eq!(starts_on("▸ CI", &tool, &workspace, cx), "main");

    // With two there is a choice.
    project.write(RELEASE.0, RELEASE.1);
    workspace.update_in(cx, |ws, window, cx| {
        let release = project.path(RELEASE.0);
        ws.open_path(&release, OpenMode::Permanent, None, window, cx)
    });
    cx.run_until_parked();
    run(RUN_WORKFLOW, &workspace, cx);
    let picker = cx.update(|_, cx| workspace.read(cx).workflow_picker().cloned());
    let picker = picker.expect("the workflows");
    let listed =
        |cx: &mut VisualTestContext| cx.update(|_, cx| picker.read(cx).delegate.row_labels());
    let release = format!("Release {}", RELEASE.0);
    let ci = format!("CI {}", CI.0);
    assert_eq!(listed(cx), [release, ci.clone()], "the open file's first");
    typed("ci", cx);
    assert_eq!(listed(cx), [ci]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let open = form(&workspace, cx).expect("the form");
    let (path, list) = cx.update(|_, cx| {
        let list = workspace.read(cx).workflow_picker().is_some();
        (open.read(cx).request().workflow.path.clone(), list)
    });
    assert_eq!(path, CI.0);
    assert!(!list, "the list is done");
    click("github-run-cancel", cx);

    for (path, _) in [CI, RELEASE] {
        project.write(path, SITE.1);
    }
    heard(&workspace, cx);
    run(RUN_WORKFLOW, &workspace, cx);
    let none = "No workflow in this project can be started by hand: none has workflow_dispatch";
    assert_eq!(heard(&workspace, cx)[0].0, none);
}

/// A control for each input of the file; a wrong field sends nothing, and then what the form shows
/// is sent.
#[gpui_kit::test]
fn the_form_is_built_from_the_file_and_sends_what_it_shows(cx: &mut TestAppContext) {
    isolate();
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
    });
    let request = RunRequest {
        workflow: LocalWorkflow {
            path: RELEASE.0.into(),
            file: PathBuf::from("release.yml"),
            dispatch: dispatch_of(RELEASE.1).expect("a workflow to start by hand"),
        },
        id: WorkflowId::Id(answers::RELEASE),
        name: "Release".into(),
    };
    let not_listed = request.clone();
    let mut built = None;
    // The kit's root is around it as in Glint: Tab goes from one control to the next there.
    let (_, cx) = cx.add_window_view(|window, cx| {
        let form = cx.new(|cx| RunWorkflowDialog::new(request, "main".into(), window, cx));
        built = Some(form.clone());
        gpui_kit::base::Root::new(form, window, cx)
    });
    let form = built.expect("the form");
    let list = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
    };
    let environments = list(&["staging", "production"]);
    form.update_in(cx, |form, window, cx| {
        assert!(form.wants_environments());
        form.set_environments(Ok(environments.clone()), window, cx);
        form.take_focus(window, cx);
    });
    let shown = cx.update(|_, cx| {
        let form = form.read(cx);
        let controls = form.controls().into_iter().zip(form.labels());
        let shown = controls.map(|((id, control), label)| {
            let value = form.value(&id, cx).unwrap_or_default();
            (label, control, value)
        });
        shown.collect::<Vec<_>>()
    });
    let channels = ControlKind::Dropdown(list(&["stable", "preview"]));
    let expected = [
        ("Version to publish *", ControlKind::Text, ""),
        ("channel", channels, "stable"),
        ("Build without publishing", ControlKind::Checkbox, "true"),
        ("retries", ControlKind::Number, "3"),
        (
            "Environment",
            ControlKind::Dropdown(environments),
            "production",
        ),
        ("note", ControlKind::Text, "hello"),
        ("Anything else", ControlKind::Text, ""),
    ];
    let expected = expected.map(|(label, control, value)| (label.into(), control, value.into()));
    assert_eq!(shown, expected);

    let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let events = sent.clone();
    cx.update(|_, cx| {
        let listen =
            move |_, event: &RunFormEvent, _: &mut _| events.borrow_mut().push(event.clone());
        cx.subscribe(&form, listen).detach()
    });
    let errors = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let form = form.read(cx);
            ["version", "retries", "note"].map(|id| form.field_error(Some(id)))
        })
    };
    // Tab goes down everything a person fills in: the version, the channel, the tick box, the
    // retries, the environment; ⇧Tab goes back.
    cx.simulate_keystrokes("tab tab tab tab tab shift-tab");
    cx.dispatch_action(SelectAll);
    typed("inf", cx);
    click("github-run-submit", cx);
    assert_eq!(errors(cx), [Some("Required"), Some("Not a number"), None]);
    // The first wrong one has the keyboard.
    typed("0.5.0", cx);
    assert_eq!(errors(cx), [None; 3], "it is looked at again with Run");
    cx.simulate_keystrokes("tab tab tab");
    cx.dispatch_action(SelectAll);
    typed("three", cx);
    enter(cx);
    assert_eq!(errors(cx), [None, Some("Not a number"), None]);
    assert_eq!(sent.take(), [], "nothing is sent with a wrong field");

    cx.dispatch_action(SelectAll);
    typed("4", cx);
    cx.simulate_keystrokes("tab tab");
    cx.dispatch_action(SelectAll);
    cx.simulate_keystrokes("backspace");
    click(("github-run-choice", 1_usize), cx);
    choose_option("preview", cx);
    click(("github-run-choice", 4_usize), cx);
    choose_option("staging", cx);
    click(("github-run-check", 2_usize), cx);
    click("github-run-submit", cx);
    let inputs = [
        ("version", "0.5.0"),
        ("channel", "preview"),
        ("dry_run", "false"),
        ("retries", "4"),
        ("target", "staging"),
        // Emptied, so that GitHub does not put its default back; `extra` never had one.
        ("note", ""),
    ];
    let inputs = inputs.map(|(id, value)| (id.to_string(), value.to_string()));
    let run = RunFormEvent::Run {
        git_ref: "main".into(),
        inputs: inputs.to_vec(),
    };
    assert_eq!(sent.take(), [run]);

    // GitHub does not say which environments there are.
    let form = cx.update(|window, cx| {
        let form = cx.new(|cx| RunWorkflowDialog::new(not_listed, "main".into(), window, cx));
        form.update(cx, |form, cx| {
            let error = Error::Refused {
                status: 403,
                message: "Resource not accessible".into(),
            };
            form.set_environments(Err(error), window, cx);
        });
        form
    });
    cx.update(|_, cx| {
        let form = form.read(cx);
        assert_eq!(form.controls()[4], ("target".into(), ControlKind::Text));
        assert_eq!(form.value("target", cx).as_deref(), Some("production"));
        let note = "Glint could not list the environments: Resource not accessible";
        assert_eq!(form.field_note("target"), Some(note));
    });
}

/// A run GitHub refuses leaves the form as it was; one it starts shows in the lists, whether GitHub
/// names it or not.
#[gpui_kit::test]
fn a_started_run_shows_in_the_list(cx: &mut TestAppContext) {
    let project = repository(&[RELEASE]);
    let stand = Stand::new();
    let of_workflow = answers::workflow_runs_path(answers::RELEASE);
    let no_runs = || Reply::json(200, answers::NO_RUNS);
    stand.server.route(&of_workflow, no_runs());
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    sign_in("github_pat_started", &workspace, cx);
    heard(&workspace, cx);
    let started = |id: u64, number: u64, title: &str| {
        let recent = answers::recent(answers::BRANCH_RUNS, 0);
        let run = answers::run_of(&recent, answers::RUN).expect("a run");
        let mut run: serde_json::Value = serde_json::from_str(&run).expect("a run");
        run["id"] = id.into();
        run["run_number"] = number.into();
        run["name"] = "Release".into();
        run["workflow_id"] = answers::RELEASE.into();
        run["event"] = "workflow_dispatch".into();
        run["display_title"] = title.into();
        run["status"] = "queued".into();
        run["conclusion"] = serde_json::Value::Null;
        run
    };
    let send = |version: &str, cx: &mut VisualTestContext| {
        select("▸ Release", &tool, cx);
        run(RUN_SELECTED, &workspace, cx);
        cx.simulate_keystrokes("tab");
        typed(version, cx);
        enter(cx);
    };
    let dispatch = answers::dispatch_path("102");
    let to_dispatch = format!("POST {dispatch}");

    let refusal = |cx: &mut VisualTestContext| {
        let open = form(&workspace, cx).expect("the form stays");
        cx.update(|_, cx| {
            let open = open.read(cx);
            assert_eq!(open.value("version", cx).as_deref(), Some("0.5.0"));
            let refusal = open.refusal().expect("what GitHub said");
            let hint = refusal.hint.clone().unwrap_or_default();
            [refusal.message.to_string(), hint]
        })
    };
    let not_allowed = "'stable' is not allowed";
    stand.server.route(&to_dispatch, refused(422, not_allowed));
    send("0.5.0", cx);
    assert_eq!(stand.asked(&answers::environments_path()), 1);
    let hint = "GitHub reads release.yml as it is on main there. If the file here is newer, push it first.";
    assert_eq!(refusal(cx), [not_allowed, hint]);
    let no = Reply::json(403, answers::NOT_ACCESSIBLE);
    stand.server.route(&to_dispatch, no);
    enter(cx);
    let hint = "Give it Read and write access to Actions for glinthq/glint, then Refresh.";
    assert_eq!(refusal(cx), ["This token can only read Actions", hint]);
    let read_only = cx.update(|_, cx| tool.read(cx).model().read_only.is_some());
    assert!(read_only, "GitHub Actions knows it too");

    // GitHub names the run it starts, and has it a moment later.
    let accepted = Reply::json(200, answers::DISPATCHED);
    stand.server.route(&to_dispatch, accepted);
    let of_run = answers::run_path(answers::DISPATCHED_RUN);
    let first = started(answers::DISPATCHED_RUN, 7, "Publish 0.5.0");
    let replies = vec![
        refused(404, "Not Found"),
        Reply::json(200, &first.to_string()),
    ];
    stand.server.route_in_turn(&of_run, replies);
    stand.server.clear_requests();
    enter(cx);
    assert!(form(&workspace, cx).is_none());
    let sent = &stand.server.requests_to("POST", &dispatch)[0];
    let body = serde_json::json!({
        "ref": "main",
        "inputs": {
            "version": "0.5.0", "channel": "stable", "dry_run": "true", "retries": "3",
            "target": "production", "note": "hello",
        },
        "return_run_details": true,
    });
    assert_eq!(sent.json(), Some(body));
    let title = "Requested a run of Release on main".to_string();
    let open = vec!["Open on GitHub = glint.github.openStartedRun".to_string()];
    assert_eq!(
        heard(&workspace, cx),
        [(title.clone(), String::new(), open)]
    );
    pass(2, cx);
    let shown = rows(&tool, cx);
    assert_eq!(shown[1], "  ▸ ○ Publish 0.5.0 · Release · #7", "{shown:#?}");
    let release = shown.iter().position(|row| row == "  ▾ Release");
    let release = release.expect("its workflow, opened");
    assert_eq!(shown[release + 1], "    ▸ ○ Publish 0.5.0 · Release · #7");
    pass(10, cx);
    assert_eq!(stand.asked(&of_run), 2, "found, and not looked for again");

    // The refusal stands until Refresh, as its sentence says.
    run(RUN_SELECTED, &workspace, cx);
    assert!(form(&workspace, cx).is_none());
    run(REFRESH, &workspace, cx);
    heard(&workspace, cx);

    // It names none: the lists are read until the run is in one of them.
    stand.server.route(&to_dispatch, Reply::json(204, ""));
    let second = started(9101, 8, "Publish 0.5.1");
    let list = serde_json::json!({ "total_count": 1, "workflow_runs": [second] });
    let replies = vec![no_runs(), Reply::json(200, &list.to_string())];
    stand.server.route_in_turn(&of_workflow, replies);
    press("left", "▾ Release", &tool, cx);
    send("0.5.1", cx);
    assert_eq!(heard(&workspace, cx), [(title, String::new(), Vec::new())]);
    pass(2, cx);
    let shown = rows(&tool, cx);
    let release = shown.iter().position(|row| row == "  ▾ Release");
    let release = release.expect("its workflow, opened");
    assert_eq!(shown[release + 1], "    ▸ ○ Publish 0.5.1 · Release · #8");
}

/// What the form says of each refusal, and what to do about it.
#[test]
fn a_refused_run_says_what_to_do() {
    let request = RunRequest {
        workflow: LocalWorkflow {
            path: RELEASE.0.into(),
            file: PathBuf::from("release.yml"),
            dispatch: dispatch_of(RELEASE.1).expect("a workflow to start by hand"),
        },
        id: WorkflowId::Id(answers::RELEASE),
        name: "Release".into(),
    };
    let not_there = "GitHub has no workflow at .github/workflows/release.yml yet. A workflow can be started by \
                     hand once its file is on the default branch.";
    let refused = |status, message: &str| Error::Refused {
        status,
        message: message.into(),
    };
    for (error, message, hint) in [
        (
            Error::CannotWrite,
            "This token can only read Actions",
            Some("Give it Read and write access to Actions for glinthq/glint, then Refresh."),
        ),
        (Error::NotFound, not_there, None),
        (Error::NoAccess, not_there, None),
        (
            refused(422, "'nightly' is not allowed"),
            "'nightly' is not allowed",
            Some(
                "GitHub reads release.yml as it is on main there. If the file here is newer, push it \
                 first.",
            ),
        ),
        (refused(500, "Server Error"), "Server Error", None),
    ] {
        let said = dispatch_refusal(&error, &request, "main", "glinthq/glint");
        assert_eq!(said.message, message, "{error:?}");
        assert_eq!(said.hint.as_deref(), hint, "{error:?}");
    }
}

/// What a refused or unanswered action says, with Retry where asking again may help.
#[gpui_kit::test]
fn a_failed_action_says_what_happened(cx: &mut TestAppContext) {
    let project = repository(&[]);
    let stand = Stand::new();
    stand.runs(|id, run| {
        if id == 9003 {
            in_progress(run);
        }
    });
    let (workspace, cx) = stand.window(&project, cx);
    let tool = actions(&workspace, cx);
    settings(r#"{ "glint.github.confirmCancelRun": false }"#, cx);
    sign_in("github_pat_failed", &workspace, cx);
    heard(&workspace, cx);
    let route = |action: &str, run: u64, reply: Reply| {
        let path = answers::run_action_path(run, action);
        stand.server.route(&format!("POST {path}"), reply);
    };
    let could_not = "Could not re-run CI #412";
    let reset = Timestamp::now().0 + 3600;
    let limited = refused(403, "API rate limit exceeded")
        .header("x-ratelimit-remaining", "0")
        .header("x-ratelimit-reset", &reset.to_string());
    for (reply, message, retry) in [
        (Reply::hang_up(), "Could not reach GitHub: ", true),
        (
            Reply::text(502, "bad gateway"),
            "GitHub answered 502 (Bad Gateway)",
            true,
        ),
        (
            refused(404, "Not Found"),
            "GitHub has no such run any more",
            false,
        ),
        (
            refused(422, "This workflow run cannot be retried"),
            "This workflow run cannot be retried",
            false,
        ),
        (limited, "GitHub's limit is reached until ", false),
    ] {
        route("rerun", answers::RUN, reply);
        select("#412", &tool, cx);
        run(RERUN, &workspace, cx);
        let (title, said, buttons) = heard(&workspace, cx).remove(0);
        assert_eq!(title, could_not, "{message}");
        assert!(said.starts_with(message), "{message}: {said}");
        let retries = if retry { &[RETRY_BUTTON][..] } else { &[] };
        assert_eq!(buttons, retries, "{message}");
        // Retry sends the same request again.
        route("rerun", answers::RUN, Reply::json(201, "{}"));
        let before = stand.told("rerun", answers::RUN);
        run(RETRY_COMMAND, &workspace, cx);
        let sent = stand.told("rerun", answers::RUN) - before;
        assert_eq!(sent, usize::from(retry), "{message}");
        heard(&workspace, cx);
    }

    // A run that has ended meanwhile cannot be cancelled: GitHub is asked how it ended.
    let over = refused(409, "Cannot cancel a workflow run that is completed.");
    route("cancel", 9003, over);
    let of_run = answers::run_path(9003);
    let before = stand.asked(&of_run);
    select("#411", &tool, cx);
    run(CANCEL, &workspace, cx);
    let title = "CI #411 has already finished".to_string();
    assert_eq!(heard(&workspace, cx), [(title, String::new(), Vec::new())]);
    assert!(stand.asked(&of_run) > before);

    route("rerun", answers::RUN, refused(401, "Bad credentials"));
    select("#412", &tool, cx);
    run(RERUN, &workspace, cx);
    assert_eq!(signed_in(cx), SignIn::Out);
}
