//! The task runner in a project window: the queue and its limit, taking a task into its worktree,
//! the two gates, stopping and starting, merging, Import Specs, notifications and the status bar.
//!
//! The agents are stand-in CLIs (`glint_agent::fake`): one wrapper is Claude Code's program,
//! and it starts the script written for the worktree it runs in, a new one for each chat
//! there, so each chat has a session of its own. A script that should keep working waits at
//! a gate the test opens.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_agent::Agent;
use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{AgentView, chats_list};
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::tools::ToolId;
use glint_platform::process::Spawn as _;
use glint_platform::timing::HANG_GUARD;
use glint_tabs::items::tools::AgentItem;
use glint_tasks::Stage;
use glint_tasks::runner::Wait;
use glint_work::host::work_asks::*;
use glint_work_ui::{MergeProgress, RunNote, TaskChecks, Turn, WorkEvent, WorkList};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, Entity, TestAppContext, Window};
use serde_json::{Value, json};

pub(super) fn world() -> &'static PathBuf {
    static WORLD: OnceLock<PathBuf> = OnceLock::new();
    WORLD.get_or_init(|| {
        let dir = glint_platform::temp::run_dir("glint-app-work-runner");
        std::fs::remove_dir_all(&dir).ok();
        for sub in ["config", "data", "claude"] {
            std::fs::create_dir_all(dir.join(sub)).expect("the test's folders");
        }
        // SAFETY: set once, before any test reads them.
        unsafe {
            std::env::set_var("GLINT_CONFIG_DIR", dir.join("config"));
            std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
            std::env::set_var("CLAUDE_CONFIG_DIR", dir.join("claude"));
            // The app's own git calls (worktrees, commits, merges), here and on a stand-in for
            // another machine, see no signing or hooks of the machine's git settings, and
            // commit under the test's name.
            std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            for (key, value) in [
                ("GIT_AUTHOR_NAME", "Glint Test"),
                ("GIT_AUTHOR_EMAIL", "glint@example.invalid"),
                ("GIT_COMMITTER_NAME", "Glint Test"),
                ("GIT_COMMITTER_EMAIL", "glint@example.invalid"),
            ] {
                std::env::set_var(key, value);
            }
        }
        dir
    })
}

pub(super) fn git(root: &Path, args: &[&str]) -> String {
    world();
    let output = glint_platform::command("git")
        .current_dir(root)
        .args(args)
        .output_alone()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub(super) fn project(name: &str) -> PathBuf {
    world();
    let root = glint_platform::temp::run_dir(&format!("glint-app-runner-{name}"));
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).expect("the project");
    std::fs::write(root.join("README.md"), "hello\n").expect("readme");
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    root
}

pub(super) fn task(checkout: &Path, name: &str, front: &str, title: &str) -> PathBuf {
    let dir = checkout.join("tasks").join(name);
    std::fs::create_dir_all(&dir).expect("the task's folder");
    std::fs::write(
        dir.join("task.md"),
        format!("---\n{front}\n---\n# {title}\n"),
    )
    .expect("task.md");
    dir
}

/// What a stand-in agent answers, and how it ends its turn.
pub(super) const ANSWER: &str =
    r#"{"type":"assistant","message":{"id":"m","content":[{"type":"text","text":"Done."}]}}"#;
pub(super) const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"total_cost_usd":0.01}"#;

/// The stand-in agents of a test: Claude Code's program is a wrapper that starts, in a
/// worktree `name`, the next script written for `name`.
pub(super) struct Fakes {
    pub(super) dir: PathBuf,
}

/// How each chat begins: a session of its own, and the first message read.
fn begins(name: &str, n: usize) -> Vec<Step> {
    vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(&format!("{name}-{n}")),
        Step::Read,
    ]
}

impl Fakes {
    pub(super) fn new(root: &Path) -> Fakes {
        let dir = root.with_extension("fakes");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("the fakes' folder");
        let wrapper = dir.join("claude");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nd='{}'/\"$(basename \"$PWD\")\"\nn=$(cat \"$d/count\" 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > \"$d/count\"\nexec \"$d/run-$n\" \"$@\"\n",
                dir.display()
            ),
        )
        .expect("the wrapper");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).expect("runs");
        Fakes { dir }
    }

    pub(super) fn program(&self) -> String {
        self.dir.join("claude").display().to_string()
    }

    /// The `n`-th chat in the worktree `name`: session `<name>-<n>`; its first turn waits
    /// at the gate `go` (when `hold`), runs `shell` in the worktree, and ends.
    pub(super) fn chat(&self, name: &str, n: usize, hold: bool, shell: Option<String>) {
        self.chat_then(name, n, hold, shell, Vec::new());
    }

    /// The same, whose first turn begins a workflow; `then` is what comes after that turn.
    fn workflow_chat(&self, name: &str, n: usize, then: Vec<Step>) {
        self.chat_then(name, n, false, None, then);
    }

    /// The same with a turn for each of `turns`, which runs that shell line.
    pub(super) fn turns(&self, name: &str, n: usize, turns: &[Option<String>]) {
        let mut steps = begins(name, n);
        for (at, shell) in turns.iter().enumerate() {
            if at > 0 {
                steps.push(Step::ReadFor(r#""role":"user""#.into()));
            }
            steps.extend(shell.clone().map(Step::Shell));
            steps.push(Step::Say(ANSWER.into()));
            steps.push(Step::Say(RESULT.into()));
        }
        steps.push(Step::Read);
        self.script(name, n, &steps);
    }

    fn chat_then(&self, name: &str, n: usize, hold: bool, shell: Option<String>, then: Vec<Step>) {
        let mut steps = begins(name, n);
        if hold {
            steps.push(Step::Wait("go".into()));
        }
        if !then.is_empty() {
            steps.extend(fake::workflow::launched("w1", "greet"));
        }
        if let Some(shell) = shell {
            steps.push(Step::Shell(shell));
        }
        steps.push(Step::Say(ANSWER.into()));
        steps.push(Step::Say(RESULT.into()));
        steps.extend(then);
        steps.push(Step::Read);
        self.script(name, n, &steps);
    }

    /// The `n`-th chat in the worktree `name`, whole.
    pub(super) fn script(&self, name: &str, n: usize, steps: &[Step]) {
        let dir = self.dir.join(name).join(format!("s{n}"));
        let script = fake::write(&dir, steps).expect("the stand-in");
        let link = self.dir.join(name).join(format!("run-{n}"));
        std::fs::remove_file(&link).ok();
        std::os::unix::fs::symlink(&script, &link).expect("the link");
    }

    /// Lets the `n`-th chat in `name` go on.
    pub(super) fn go(&self, name: &str, n: usize) {
        fake::open_gate(&self.dir.join(name).join(format!("s{n}")), "go").expect("the gate");
    }

    /// What the `n`-th chat in `name` was sent first.
    pub(super) fn received(&self, name: &str, n: usize) -> String {
        fake::received(&self.dir.join(name).join(format!("s{n}"))).join("\n")
    }
}

/// A shell line that sets `key: value` in the task's `task.md` (after `stage:`).
fn set_line(line: &str) -> String {
    format!(
        "f=\"$GLINT_TASK/task.md\"; awk '{{print}} /^stage:/{{print \"{line}\"}}' \"$f\" > \"$f.tmp\" && mv \"$f.tmp\" \"$f\""
    )
}

pub(super) fn options() -> WorkspaceOptions {
    WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: false,
        chrome: None,
        animate: false,
        first_run: false,
    }
}

pub(super) fn setup(cx: &mut TestAppContext, settings: &str) {
    world();
    cx.executor().allow_parking();
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
        glint_base::config::set_user_settings_text(settings, cx);
    });
}

/// The settings of a test: the stand-in Claude Code, and `more`. Most tests are about review
/// without the reviewer agent, so a test that does not name `glint.work.reviewer` has it off.
pub(super) fn settings(fakes: &Fakes, more: &str) -> String {
    let reviewer = if more.contains("glint.work.reviewer") {
        ""
    } else {
        ", \"glint.work.reviewer\": false"
    };
    format!(
        "{{ \"glint.agent.claudePath\": {:?}, \"glint.agents.notifications\": \"always\"{reviewer}{more} }}",
        fakes.program()
    )
}

pub(super) fn window(cx: &mut TestAppContext, root: &Path) -> (AnyWindowHandle, Entity<Workspace>) {
    let root = root.to_path_buf();
    let (window, workspace) = glint_ui::testing::open_window(
        cx,
        gpui_kit::WindowOptions::default(),
        move |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(Some(root), options(), window, cx));
            glint_app::app::track_workspace(&workspace, window, cx);
            workspace
        },
    );
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.focus_tool(ToolId::Work, window, cx);
            ws.focus_tool(ToolId::Task, window, cx);
        })
    })
    .expect("the window");
    frame(cx, window);
    SHOWN.with(|shown| shown.borrow_mut().push(workspace.clone()));
    until(cx, "the tasks read", |cx| {
        cx.update(|cx| workspace.read(cx).work_reads() > 0)
    });
    (window, workspace)
}

thread_local! {
    /// The waits read nothing again by themselves: what changes must come from the app.
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The test's windows' workspaces: read again while waiting, and shown when a wait fails.
    static SHOWN: std::cell::RefCell<Vec<Entity<Workspace>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `ws`'s window is closed: nothing here keeps it alive.
pub(super) fn forget_window(ws: &Entity<Workspace>) {
    SHOWN.with(|shown| shown.borrow_mut().retain(|shown| shown != ws));
}

pub(super) fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("the window");
    cx.run_until_parked();
}

/// Waits until `done` holds, while the chats take in what their agents did and the tasks
/// are read again (the tests follow no files).
pub(super) fn until(
    cx: &mut TestAppContext,
    what: &str,
    done: impl Fn(&mut TestAppContext) -> bool,
) {
    until_within(cx, what, Duration::MAX, done);
}

/// [`until`], with the test's clock stopped once it has moved on by `clock`: what waits for a
/// longer timer never comes, however slow the machine is.
pub(super) fn until_within(
    cx: &mut TestAppContext,
    what: &str,
    mut clock: Duration,
    done: impl Fn(&mut TestAppContext) -> bool,
) {
    let started = Instant::now();
    let mut turn = 0;
    loop {
        cx.run_until_parked();
        let live = cx.update(|cx| chats_list::chats(cx).read(cx).live());
        cx.update(|cx| {
            for chat in &live {
                chat.update(cx, |chat, cx| chat.pump(cx));
            }
        });
        let step = Duration::from_millis(50).min(clock);
        clock -= step;
        cx.executor().advance_clock(step);
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        turn += 1;
        if turn % 10 == 0 && !QUIET.with(std::cell::Cell::get) {
            let workspaces = SHOWN.with(|shown| shown.borrow().clone());
            for ws in workspaces {
                cx.update(|cx| ws.update(cx, |ws, cx| ws.read_work(cx)));
            }
        }
        if started.elapsed() >= HANG_GUARD {
            let shown = SHOWN.with(|shown| shown.borrow().clone());
            let said: Vec<String> = cx.update(|cx| {
                shown
                    .iter()
                    .map(|ws| {
                        let ws = ws.read(cx);
                        format!(
                            "failures {:?}, runs {:?}, tasks {:?}",
                            ws.runner_failures(),
                            ws.work_snapshot().runs,
                            ws.work_snapshot()
                                .tasks
                                .iter()
                                .map(|t| (t.number(), t.stage(), t.task.live.clone()))
                                .collect::<Vec<_>>()
                        )
                    })
                    .collect()
            });
            panic!("waited too long for {what}: {said:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn worktree(root: &Path, name: &str) -> PathBuf {
    root.join(".glint/worktrees").join(name)
}

pub(super) fn note(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    number: u32,
) -> Option<RunNote> {
    cx.update(|cx| ws.read(cx).work_snapshot().runs.get(&number).cloned())
}

pub(super) fn stage(cx: &mut TestAppContext, ws: &Entity<Workspace>, number: u32) -> Option<Stage> {
    cx.update(|cx| ws.read(cx).work_snapshot().task(number).map(|t| t.stage()))
}

pub(super) fn field(path: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(&format!("{key}: ")))
        .map(str::to_owned)
}

/// Sends `event` as the Work tool would.
pub(super) fn emit(cx: &mut TestAppContext, ws: &Entity<Workspace>, event: WorkEvent) {
    let list: Entity<WorkList> = cx.update(|cx| {
        ws.read(cx)
            .items_of::<glint_tabs::items::work::WorkItem>(cx)[0]
            .read(cx)
            .list()
            .clone()
    });
    cx.update(|cx| list.update(cx, |_, cx| cx.emit(event)));
}

fn chats(cx: &mut TestAppContext, ws: &Entity<Workspace>) -> usize {
    cx.update(|cx| ws.read(cx).items_of::<AgentItem>(cx).len())
}

/// A window over a project of tasks, and what the person does there.
pub(super) struct Board<'a> {
    pub(super) window: AnyWindowHandle,
    pub(super) ws: Entity<Workspace>,
    pub(super) cx: &'a mut TestAppContext,
}

impl<'a> Board<'a> {
    /// The app with these settings and its window over the project at `root`.
    pub(super) fn open(root: &Path, settings: &str, cx: &'a mut TestAppContext) -> Board<'a> {
        setup(cx, settings);
        Board::over(root, cx)
    }

    /// [`Board::open`] in an app that is set up already.
    pub(super) fn over(root: &Path, cx: &'a mut TestAppContext) -> Board<'a> {
        let (window, ws) = window(cx, root);
        Board { window, ws, cx }
    }

    /// The person's settings are `text` from now on.
    pub(super) fn set_settings(&mut self, text: &str) {
        self.cx
            .update(|cx| glint_base::config::set_user_settings_text(text, cx));
    }

    /// Waits as [`until`] does.
    #[track_caller]
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&mut Board) -> bool) {
        let (window, ws) = (self.window, self.ws.clone());
        until(self.cx, what, |cx| {
            done(&mut Board {
                window,
                ws: ws.clone(),
                cx,
            })
        });
    }

    pub(super) fn read<T>(&mut self, read: impl FnOnce(&Workspace, &App) -> T) -> T {
        self.cx.update(|cx| read(self.ws.read(cx), cx))
    }

    pub(super) fn act(
        &mut self,
        act: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
    ) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                self.ws.update(cx, |ws, cx| act(ws, window, cx));
            })
            .expect("the window");
        self.cx.run_until_parked();
    }

    pub(super) fn run(&mut self, command: &str) {
        self.act(|ws, window, cx| ws.run_command(command, window, cx));
    }

    /// Sends `event` as the Work tool would.
    pub(super) fn emit(&mut self, event: WorkEvent) {
        emit(self.cx, &self.ws, event);
    }

    /// Drags the card of `task` to the column `stage`.
    pub(super) fn moves(&mut self, task: u32, stage: Stage) {
        move_card(self.cx, &self.ws, task, stage);
    }

    pub(super) fn stage(&mut self, task: u32) -> Option<Stage> {
        stage(self.cx, &self.ws, task)
    }

    pub(super) fn note(&mut self, task: u32) -> Option<RunNote> {
        note(self.cx, &self.ws, task)
    }

    /// The titles and messages of the window's notifications, the newest first.
    pub(super) fn said(&mut self) -> Vec<(String, String)> {
        self.read(|ws, _| {
            let entries = ws.notifications().entries();
            entries
                .iter()
                .map(|entry| {
                    let message = entry.notification.message.clone().unwrap_or_default();
                    (entry.notification.title.to_string(), message.to_string())
                })
                .collect()
        })
    }

    /// Presses the first button of the notification whose title starts with `title`.
    #[track_caller]
    pub(super) fn press(&mut self, title: &str) {
        let action = self
            .read(|ws, _| {
                let entries = ws.notifications().entries();
                entries
                    .iter()
                    .find(|entry| entry.notification.title.starts_with(title))
                    .and_then(|entry| entry.notification.action.clone())
            })
            .unwrap_or_else(|| panic!("no button of {title:?} in {:?}", self.said()));
        self.act(|ws, window, cx| {
            ws.run_notification_action(&action.command, action.argument.as_deref(), window, cx);
        });
    }

    /// Lets the runner look at the tasks a few times more, so that what it should not do had
    /// its chance.
    pub(super) fn reads_more(&mut self) {
        reads_more(self.cx, &self.ws, 3);
    }
}

/// The settings of a test in which nothing is pushed or opened on GitHub.
const NO_PULL_REQUEST: &str = r#", "glint.work.pullRequest": "never""#;

/// A card dragged to the column `stage`.
fn arrange(task: u32, stage: Stage) -> WorkEvent {
    WorkEvent::Arrange {
        task,
        stage: Some(stage),
        column: vec![task],
        places: vec![task],
    }
}

pub(super) fn move_card(cx: &mut TestAppContext, ws: &Entity<Workspace>, task: u32, stage: Stage) {
    emit(cx, ws, arrange(task, stage));
}

/// Waits until the tasks were read `n` more times, so a pass of the runner saw what changed.
fn reads_more(cx: &mut TestAppContext, ws: &Entity<Workspace>, n: usize) {
    let before = cx.update(|cx| ws.read(cx).work_reads());
    until(cx, "more reads", |cx| {
        cx.update(|cx| ws.read(cx).work_reads()) >= before + n
    });
}

/// A JSON task `name` in `tasks/`, whose text is `front` and a title; returns its folder.
pub(super) fn json_task(root: &Path, name: &str, number: u32, front: &str) -> PathBuf {
    let dir = root.join("tasks").join(name);
    std::fs::create_dir_all(&dir).expect("the task's folder");
    glint_tasks::json::create(&dir, number, &format!("---\n{front}\n---\n# X"), None)
        .expect("task.json");
    dir
}

/// The worktree of a task already taken, on `glint/<name>`, with a commit of `<name>.txt`.
pub(super) fn work(root: &Path, name: &str) -> PathBuf {
    let path = worktree(root, name);
    let (branch, at) = (format!("glint/{name}"), path.display().to_string());
    git(root, &["worktree", "add", "-q", "-b", &branch, &at]);
    std::fs::write(path.join(format!("{name}.txt")), "done\n").expect("work");
    git(&path, &["add", "-A"]);
    git(&path, &["commit", "-q", "-m", "Work"]);
    path
}

/// [`work`] with the task itself, in Markdown, in the same branch; returns its `task.md`.
pub(super) fn taken_task(root: &Path, name: &str, front: &str) -> PathBuf {
    let path = work(root, name);
    let dir = task(&path, name, &format!("{front}\nbranch: glint/{name}"), "X");
    git(&path, &["add", "-A"]);
    git(&path, &["commit", "-q", "-m", "The task"]);
    dir.join("task.md")
}

/// The person edits the file at `path`.
#[track_caller]
pub(super) fn rewrite(path: &Path, old: &str, new: &str) {
    let text = std::fs::read_to_string(path).expect("the file");
    assert!(text.contains(old), "no {old:?} in {text}");
    std::fs::write(path, text.replace(old, new)).expect("the edit");
}

pub(super) fn folder_settings(root: &Path, json: &str) {
    let folder = root.join(".glint");
    std::fs::create_dir_all(&folder).expect("the settings folder");
    std::fs::write(folder.join("settings.json"), json).expect("the folder's settings");
}

pub(super) fn replacement_task(root: &Path, front: &str) {
    let folder = root.join("backlog").join("070-new");
    std::fs::create_dir_all(&folder).expect("the replacement's folder");
    std::fs::write(
        folder.join("task.md"),
        format!("---\n{front}\n---\n# New\n"),
    )
    .expect("the replacement");
}

/// Wait for the first user message whatever it says, so a mismatch shows the actual prompt.
pub(super) fn first_prompt(cx: &mut TestAppContext, fakes: &Fakes, name: &str, n: usize) -> String {
    let prompt = || {
        fakes.received(name, n).lines().find_map(|line| {
            let request: Value = serde_json::from_str(line).ok()?;
            let message = &request["message"];
            (message["role"] == "user")
                .then(|| message["content"].as_str().expect("text").to_owned())
        })
    };
    until(cx, &format!("the first message of {name} chat {n}"), |_| {
        prompt().is_some()
    });
    prompt().expect("the first message")
}

impl Board<'_> {
    pub(super) fn chats(&mut self) -> usize {
        chats(self.cx, &self.ws)
    }

    /// The runner's chat of `task`, and whether it builds.
    #[track_caller]
    fn chat_of(&mut self, task: u32) -> (Entity<AgentView>, bool) {
        self.read(|ws, _| ws.runner_chats(task))
            .expect("the runner's chat")
    }

    /// Waits until the runner's chat of `task` works on a turn.
    #[track_caller]
    fn at_work(&mut self, task: u32) -> Entity<AgentView> {
        self.until("its agent at work", |board| {
            let chat = board.read(|ws, _| ws.runner_chats(task));
            let runs = |cx: &mut App, chat: Entity<AgentView>| {
                chat.read(cx).session().thread().is_running()
            };
            chat.is_some_and(|(chat, _)| board.cx.update(|cx| runs(cx, chat)))
        });
        self.chat_of(task).0
    }

    /// The chat the app lists last: the one that opened last.
    #[track_caller]
    fn live_chat(&mut self) -> Entity<AgentView> {
        let live = self.cx.update(|cx| chats_list::chats(cx).read(cx).live());
        live.last().expect("a chat").clone()
    }

    fn reviewer(&mut self, task: u32) -> Option<Entity<AgentView>> {
        self.read(|ws, _| ws.reviewer_chat(task))
    }

    fn rounds(&mut self, task: u32) -> u32 {
        self.read(|ws, _| ws.rounds_sent_back(task))
    }

    /// Whether the plan of `task` waits for the person's yes.
    fn is_ready(&mut self, task: u32) -> bool {
        self.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            snapshot
                .task(task)
                .is_some_and(|entry| entry.task.file.fields.ready)
        })
    }

    /// Whether the system was told of `task` in words that start with `title`.
    pub(super) fn notified(&mut self, task: u32, title: &str) -> bool {
        self.cx.update(|cx| {
            let posted = glint_app::os_notifications::posted_task_notifications(cx);
            posted
                .iter()
                .any(|(number, said)| *number == task && said.starts_with(title))
        })
    }

    /// What waits for the person, as the title bar counts it.
    fn waiting(&mut self) -> usize {
        self.cx
            .update(|cx| chats_list::chats(cx).read(cx).waiting())
    }

    /// "Merge into main" while the checks of the pull request of `task` run.
    #[track_caller]
    fn waits_for_checks(&mut self, task: u32) {
        self.until("checks running", |board| {
            let entry = board.read(|ws, _| ws.work_snapshot().task(task).cloned());
            let branch = entry.and_then(|entry| entry.branch);
            branch.is_some_and(|branch| branch.checks == Some(TaskChecks::Running))
        });
        self.emit(WorkEvent::MergeTask(task));
        self.until("the merge waiting for them", |board| {
            let review = board.read(|ws, _| ws.work_snapshot().reviews.get(&task).cloned());
            review.is_some_and(|review| review.merge == MergeProgress::WhenReady)
        });
    }
}

/// The two slots go to the first tasks on the board, and each of the others says what it waits for.
/// A plan that is ready frees its slot. Both gates notify, and count in the title bar.
#[gpui_kit::test]
fn the_queue_waits_and_a_gate_frees_a_slot(cx: &mut TestAppContext) {
    let root = project("queue");
    let fakes = Fakes::new(&root);
    taken_task(&root, "070-x", "stage: review");
    for (name, front) in [
        ("071-a", "stage: plan\nowns: [crates/glint-editor/]"),
        ("072-b", "stage: plan"),
        ("073-c", "stage: plan"),
        ("074-d", "stage: plan\nowns: [crates/glint-editor/src/]"),
        ("075-e", "stage: plan\nafter: [71]"),
        ("076-f", "stage: plan\nautostart: false"),
        ("077-g", "stage: plan\nready: true\nautostart: false"),
    ] {
        task(&root, name, front, name);
    }
    fakes.chat("071-a", 1, true, Some(set_line("ready: true")));
    fakes.chat("072-b", 1, true, None);
    fakes.chat("073-c", 1, true, None);
    // Nobody is signed in to GitHub: a review opens no pull request, and says nothing of it.
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.until("two at work", |board| {
        board.read(|ws, _| ws.agents_working()) == (2, 2)
    });
    let owner = Wait::Owns(71, "crates/glint-editor/".into());
    for (number, wait) in [(73, Wait::Limit(2)), (74, owner), (75, Wait::After(71))] {
        let says = Some(RunNote::Queued(wait));
        board.until(&format!("what {number} waits for"), |board| {
            board.note(number) == says
        });
    }
    assert_eq!(board.note(76), None, "Autostart is off");
    // The board's "Agents N / M" is the status bar's.
    let counted = board.read(|ws, _| {
        let snapshot = ws.work_snapshot();
        (snapshot.agents_working, snapshot.agent_limit)
    });
    assert_eq!(counted, (2, 2));
    for (name, taken) in [
        ("071-a", true),
        ("072-b", true),
        ("073-c", false),
        ("074-d", false),
        ("075-e", false),
        ("076-f", false),
    ] {
        assert_eq!(worktree(&root, name).is_dir(), taken, "{name}");
    }
    board.until("both gates notified", |board| {
        board.notified(70, "Ready for review") && board.notified(77, "Plan ready to approve")
    });
    assert_eq!(board.waiting(), 2, "both gates count");

    fakes.go("071-a", 1);
    board.until("the next one taken", |board| {
        board.read(|ws, _| ws.runner_chats(73).is_some())
    });
    board.until("the new gate notified", |board| {
        board.notified(71, "Plan ready to approve")
    });
    assert_eq!(board.waiting(), 3);
    let of_pull_requests = |said: &(String, String)| said.0.contains("pull request");
    let said = board.said();
    assert!(!said.iter().any(of_pull_requests), "{said:?}");
}

/// A Plan task gets its worktree, its branch and a chat of the planner's agent, which is linked to
/// it. Approve starts the builder's agent in a new chat in the same worktree.
#[gpui_kit::test]
fn a_task_is_planned_and_built_in_one_worktree(cx: &mut TestAppContext) {
    let root = project("plan-build");
    let fakes = Fakes::new(&root);
    let copy = task(&root, "070-x", "stage: plan\nplanner: codex", "X").join("task.md");
    let codex_dir = root.with_extension("codex");
    std::fs::remove_dir_all(&codex_dir).ok();
    let mut steps = fake::codex::handshake(true);
    steps.extend(fake::codex::thread("th-plan"));
    steps.extend(fake::codex::next_turn("turn-1"));
    steps.push(Step::Shell(set_line("ready: true")));
    steps.extend(fake::codex::says("msg-1", "Planned."));
    steps.extend(fake::codex::turn_ended("turn-1"));
    steps.push(Step::Read);
    let codex = fake::write(&codex_dir, &steps).expect("the stand-in");
    fakes.chat("070-x", 1, true, None);
    let more = format!(
        r#", "glint.agent.codexPath": {:?}"#,
        codex.display().to_string()
    );
    let mut board = Board::open(&root, &settings(&fakes, &more), cx);
    board.until("the plan ready", |board| board.is_ready(70));
    let (plan, builds) = board.chat_of(70);
    assert!(!builds);
    assert_eq!(board.cx.update(|cx| plan.read(cx).agent()), Agent::Codex);
    let asked = fake::received(&codex_dir).join("\n");
    assert!(
        asked.contains("Read tasks/LESSONS.md first if it exists.") && asked.contains("task show"),
        "{asked}"
    );
    assert_eq!(field(&copy, "branch").as_deref(), Some("glint/070-x"));
    assert_eq!(field(&copy, "stage").as_deref(), Some("plan"));
    let tree = worktree(&root, "070-x");
    assert!(tree.is_dir() && !tree.join("tasks/070-x").exists());

    board.emit(WorkEvent::ApprovePlan(70));
    let prompt = first_prompt(board.cx, &fakes, "070-x", 1);
    assert!(
        prompt.starts_with("Read tasks/LESSONS.md first if it exists.")
            && prompt.contains("Do task 070 in tasks/070-x"),
        "{prompt}"
    );
    let (build, builds) = board.chat_of(70);
    assert!(builds);
    assert_eq!(board.cx.update(|cx| build.read(cx).agent()), Agent::Claude);
    assert_eq!(field(&copy, "stage").as_deref(), Some("in-progress"));
    assert_eq!(field(&copy, "ready").as_deref(), Some("false"));
    assert_eq!(board.chats(), 2, "the plan chat stays open");
    let data = glint_settings::paths::data_dir().expect("the data folder");
    board.until("both chats linked", |_| {
        let links = glint_tasks::Links::open(&data, &root);
        links.task_of("codex", "th-plan") == Some(70)
            && links.task_of("claude", "070-x-1") == Some(70)
    });
}

/// Moving a plan to In Progress approves it when it is ready, and is refused with a reason while
/// its agent still writes it. Back to Research sends the text to the plan's chat, and the plan is
/// not ready any more.
#[gpui_kit::test]
fn a_move_approves_only_a_ready_plan(cx: &mut TestAppContext) {
    let root = project("approve");
    let fakes = Fakes::new(&root);
    let copy = task(&root, "070-x", "stage: plan", "X").join("task.md");
    fakes.chat("070-x", 1, true, Some(set_line("ready: true")));
    let ready = "stage: plan\nready: true\nautostart: false";
    task(&root, "071-y", ready, "Y");
    task(&root, "072-z", ready, "Z");
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    let chat = board.at_work(70);
    type Moves = fn(u32, Stage) -> WorkEvent;
    let ways: [(&str, Moves, u32); 2] = [("a drag", arrange, 71), ("a menu", WorkEvent::Move, 72)];
    for (way, moves, ready) in ways {
        board.emit(moves(70, Stage::InProgress));
        board.until(&format!("{way} refused"), |board| {
            let said = board.said();
            said.iter()
                .any(|(title, _)| title.contains("its agent is still writing it"))
        });
        board.act(|ws, _, _| ws.notifications_mut().clear());
        board.emit(moves(ready, Stage::InProgress));
        board.until(&format!("{way} approved"), |board| {
            board.stage(ready) == Some(Stage::InProgress)
        });
        assert!(!board.is_ready(ready), "{way}");
    }
    assert_eq!(field(&copy, "stage").as_deref(), Some("plan"));

    // The plan comes in; the owner sends it back with a note.
    fakes.go("070-x", 1);
    board.until("the plan ready", |board| {
        board.is_ready(70)
            && board
                .cx
                .update(|cx| !chat.read(cx).session().thread().is_running())
    });
    let note = "Look at Backlog.md first";
    board.emit(WorkEvent::BackToResearch(70, note.into()));
    board.until("the note in the plan's chat", |_| {
        fakes.received("070-x", 1).contains(note)
    });
    board.until("ready cleared", |_| {
        field(&copy, "ready").as_deref() == Some("false")
    });
    assert_eq!(field(&copy, "stage").as_deref(), Some("plan"));
}

/// Stop Task interrupts the agent and turns Autostart off. Start Task turns it on again, and the
/// task starts in a new chat, also while the interrupted turn still has a result on its way.
#[gpui_kit::test]
fn stop_and_start(cx: &mut TestAppContext) {
    let root = project("stop-start");
    let fakes = Fakes::new(&root);
    let copy = task(&root, "070-x", "stage: plan", "X").join("task.md");
    for n in 1..=3 {
        fakes.chat("070-x", n, true, None);
    }
    let asked = |n: usize| fakes.received("070-x", n).contains("Read tasks/");
    let stopped = |board: &mut Board| {
        board.note(70) == Some(RunNote::Stopped)
            && field(&copy, "autostart").as_deref() == Some("false")
    };
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.at_work(70);
    board.act(|ws, _, cx| ws.stop_task(70, cx));
    board.until("stopped", stopped);
    // The stand-in reads the interrupt once its turn goes on.
    fakes.go("070-x", 1);
    board.until("the turn interrupted", |_| {
        fakes.received("070-x", 1).contains("interrupt")
    });
    board.act(|ws, _, cx| ws.start_task(70, cx));
    board.until("started again", |_| asked(2));
    assert_eq!(field(&copy, "autostart").as_deref(), Some("true"));
    assert_eq!(board.note(70), None);

    board.at_work(70);
    board.act(|ws, _, cx| ws.stop_task(70, cx));
    board.until("stopped again", stopped);
    board.act(|ws, _, cx| ws.start_task(70, cx));
    fakes.go("070-x", 2);
    board.until("started though the turn ended later", |_| asked(3));
}

/// Closing a runner chat's tab only hides it: its agent goes on with the same turn, and
/// the runner starts no second chat from the beginning (the owner, 2026-12-17).
#[gpui_kit::test]
fn a_closed_runner_chat_keeps_working(cx: &mut TestAppContext) {
    let root = project("close-runner-chat");
    let fakes = Fakes::new(&root);
    task(&root, "070-x", "stage: plan", "X");
    fakes.chat("070-x", 1, true, Some(set_line("ready: true")));
    // What a restart would run: it must never start.
    fakes.chat("070-x", 2, true, None);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    let chat = board.at_work(70);
    assert_eq!(board.chats(), 1);

    // The tab's ×.
    board.act(|ws, window, cx| ws.close_chat_here(&chat, true, window, cx));
    let weak = chat.downgrade();
    drop(chat);
    frame(board.cx, board.window);
    assert_eq!(board.chats(), 0, "the tab is closed");
    board.reads_more();
    let chat = weak.upgrade().expect("the closed chat lives on");
    let (runs, listed) = board.cx.update(|cx| {
        let listed = chats_list::chats(cx).read(cx).live().contains(&chat);
        (chat.read(cx).session().thread().is_running(), listed)
    });
    assert!(runs, "its turn goes on");
    assert!(listed, "the Chats list still has it");

    // The same turn ends as it would have with its tab open.
    fakes.go("070-x", 1);
    board.until("the plan ready", |board| board.is_ready(70));
    assert_eq!(started(&fakes, "070-x"), 1, "one chat, from start to end");
}

/// "Merge into main", a card dragged from Review to Done and a menu's Done merge the branch before
/// the task is done, and commit nothing to it. A merge that conflicts leaves the task in review and
/// says so; it is the builder's, so no fixer starts.
#[gpui_kit::test]
fn a_local_merge_sets_done_or_says_the_conflict(cx: &mut TestAppContext) {
    let root = project("local-merge");
    let fakes = Fakes::new(&root);
    let names = ["070-a", "071-b", "072-c", "073-d"];
    for name in names {
        taken_task(&root, name, "stage: review");
    }
    // The same task as JSON, in the main checkout.
    let json = json_task(&root, "074-e", 74, "stage: review\nbranch: glint/074-e");
    work(&root, "074-e");
    let conflicts = worktree(&root, "073-d");
    std::fs::write(conflicts.join("README.md"), "the branch's\n").expect("work");
    git(&conflicts, &["commit", "-q", "-am", "The branch's"]);
    std::fs::write(root.join("README.md"), "main's\n").expect("main");
    git(&root, &["commit", "-q", "-am", "Main's"]);
    let heads = || {
        let refs = ["070-a", "071-b", "072-c", "074-e"].map(|name| format!("glint/{name}"));
        refs.map(|name| git(&root, &["rev-parse", &name]))
    };
    let before = heads();
    let mut board = Board::open(&root, &settings(&fakes, NO_PULL_REQUEST), cx);
    board.until("all in review", |board| {
        (70..=74).all(|number| board.stage(number) == Some(Stage::Review))
    });

    for (way, number, name, event) in [
        ("a drag", 70, "070-a", arrange(70, Stage::Done)),
        ("Merge into main", 71, "071-b", WorkEvent::MergeTask(71)),
        ("a menu", 72, "072-c", WorkEvent::Move(72, Stage::Done)),
        ("a JSON task", 74, "074-e", WorkEvent::MergeTask(74)),
    ] {
        board.emit(event);
        board.until(way, |board| board.stage(number) == Some(Stage::Done));
        assert!(root.join(format!("{name}.txt")).is_file(), "{way} merges");
    }
    assert_eq!(heads(), before, "the branches got no commit");
    let doc = glint_tasks::json::read(&json).expect("task.json");
    assert_eq!(doc["stage"], "done");

    board.moves(73, Stage::Done);
    board.until("the conflict", |board| {
        let turn = board.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            snapshot
                .task(73)
                .map(|entry| Turn::of(entry, &[], snapshot))
        });
        matches!(turn, Some(Turn::Failed(why)) if why.contains("conflicts"))
    });
    assert_eq!(board.stage(73), Some(Stage::Review));
    let fixer = board.read(|ws, _| {
        let offered = ws.work_snapshot().fixes.contains_key(&73);
        offered || ws.fixer_chat(73).is_some()
    });
    assert!(!fixer);
    assert_eq!(board.chats(), 0);
}

/// With the reviewer off a review runs Find Issues in the build chat and opens no other. Send Back
/// puts the text into that chat, takes `reviewed` away and returns the task to In Progress.
#[gpui_kit::test]
fn send_back_returns_the_task(cx: &mut TestAppContext) {
    let root = project("send-back");
    let fakes = Fakes::new(&root);
    let copy = task(&root, "070-x", "stage: in-progress", "X").join("task.md");
    fakes.turns("070-x", 1, &[Some(stage_to("review")), None]);
    let mut board = Board::open(&root, &settings(&fakes, NO_PULL_REQUEST), cx);
    board.until("the findings asked for", |_| {
        let sent = fakes.received("070-x", 1);
        sent.contains("Find issues in the changes")
    });
    let (chat, _) = board.chat_of(70);
    board.until("the turn ended", |board| {
        board
            .cx
            .update(|cx| !chat.read(cx).session().thread().is_running())
    });
    assert!(board.reviewer(70).is_none());
    assert_eq!(started(&fakes, "070-x"), 1);

    rewrite(&copy, "stage: review", "stage: review\nreviewed: true");
    board.until("reviewed", |board| {
        let read = board.read(|ws, _| ws.work_snapshot().task(70).cloned());
        read.is_some_and(|entry| entry.task.file.fields.reviewed)
    });
    let text = "Handle the empty case";
    board.emit(WorkEvent::SendBack(70, text.into()));
    board.until("back in progress", |_| {
        field(&copy, "stage").as_deref() == Some("in-progress")
    });
    assert_eq!(field(&copy, "reviewed"), None);
    let sent = sent_to(board.cx, &chat);
    assert!(sent.iter().any(|sent| sent.contains(text)), "{sent:?}");
}

/// Import Specs makes a task of each spec that is not done and has none, and starts no agent. Which
/// has one is asked of the folder that the settings name now, though its tasks were not read yet.
#[gpui_kit::test]
fn import_specs(cx: &mut TestAppContext) {
    let root = project("import");
    task(&root, "071-old", "stage: inbox", "Old");
    let specs = root.join("docs/specs");
    std::fs::create_dir_all(&specs).expect("the specs");
    for (name, status) in [
        ("070-x", "approved"),
        ("071-y", "approved"),
        ("072-z", "approved"),
        ("073-w", "done"),
    ] {
        let text = format!("# Spec\n\n- **Status:** {status}\n");
        std::fs::write(specs.join(format!("{name}.md")), text).expect("the spec");
    }
    let mut board = Board::open(&root, &settings(&Fakes::new(&root), ""), cx);
    window(board.cx, &project("import-b"));
    replacement_task(&root, "stage: inbox");
    folder_settings(
        &root,
        r#"{"glint.work.folder":"backlog","glint.work.alsoNumbered":["docs/specs"]}"#,
    );
    board.run("glint.work.importSpecs");
    board.until("the last spec imported", |board| {
        board.stage(72) == Some(Stage::InProgress)
    });
    for (name, made) in [("070-x", false), ("071-y", true), ("073-w", false)] {
        assert_eq!(root.join("backlog").join(name).exists(), made, "{name}");
    }
    board.reads_more();
    assert!(board.read(|ws, _| ws.runner_chats(71).is_none()));
}

// ----- GitHub (a stand-in) -----
//
// The project's `origin` reads as GitHub; git's pushes go to a bare repository of the test's
// own (`url.<bare>.pushInsteadOf`). Nothing reaches the real GitHub or a real remote.

use glint_base::github::{self as app_github, GitHubEnv, Keychain, MemoryKeychain};
use glint_github::fake::{Reply, Server, answers};

const GITHUB_URL: &str = "https://github.com/glinthq/glint.git";

struct Hub {
    server: Server,
    bare: PathBuf,
    folder: PathBuf,
}

impl Hub {
    fn new(root: &Path) -> Hub {
        let bare = root.with_extension("remote");
        let folder = root.with_extension("github");
        std::fs::remove_dir_all(&bare).ok();
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&bare).expect("the bare repository");
        std::fs::create_dir_all(folder.join("bin")).expect("an empty PATH");
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        git(root, &["remote", "add", "origin", GITHUB_URL]);
        git(
            root,
            &[
                "config",
                &format!("url.{}.pushInsteadOf", bare.display()),
                GITHUB_URL,
            ],
        );
        git(root, &["push", "-q", "-u", "origin", "main"]);
        let server = Server::github();
        // No pull request yet; opening one answers it.
        server.route(
            &answers::branch_pulls_path("glint/070-x"),
            Reply::json(200, "[]"),
        );
        server.route(
            &format!("POST {}", answers::create_pull_path()),
            Reply::json(201, &answers::pull(7, "glint/070-x", "X", "open")),
        );
        Hub {
            server,
            bare,
            folder,
        }
    }

    fn env(&self) -> GitHubEnv {
        GitHubEnv {
            api: self.server.url().to_string(),
            path: Some(self.folder.join("bin").into_os_string()),
            keychain: Keychain::Memory(MemoryKeychain::default()),
            state_file: Some(self.folder.join("github-state.json")),
        }
    }

    fn opened(&self) -> usize {
        self.server
            .requests_to("POST", &answers::create_pull_path())
            .len()
    }

    fn has_branch(&self, branch: &str) -> bool {
        glint_platform::command("git")
            .current_dir(&self.bare)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "rev-parse",
                "--verify",
                "-q",
                &format!("refs/heads/{branch}"),
            ])
            .output_alone()
            .is_ok_and(|out| out.status.success())
    }

    /// The pull request of `glint/070-x` is open from now on.
    fn has_pull(&self) {
        self.server.route(
            &answers::branch_pulls_path("glint/070-x"),
            Reply::json(
                200,
                &format!("[{}]", answers::pull(7, "glint/070-x", "X", "open")),
            ),
        );
    }

    /// The pull request's checks: one, `status` (`in_progress` or `completed`) with
    /// `conclusion`.
    fn checks(&self, status: &str, conclusion: Option<&str>) {
        let run = json!({
            "total_count": 1,
            "check_runs": [{
                "id": 80001, "name": "test", "head_sha": answers::HEAD_SHA,
                "html_url": "https://github.com/glinthq/glint/actions/runs/9001/job/80001",
                "details_url": "https://github.com/glinthq/glint/actions/runs/9001/job/80001",
                "status": status, "conclusion": conclusion,
                "started_at": "2026-11-29T10:00:05Z", "completed_at": null,
                "app": {"id": 15368, "slug": "github-actions", "name": "GitHub Actions"},
                "pull_requests": []
            }]
        });
        self.server.route(
            &answers::check_runs_path(answers::HEAD_SHA),
            Reply::json(200, &run.to_string()),
        );
        self.server.route(
            &answers::status_path(answers::HEAD_SHA),
            Reply::json(200, r#"{"state":"pending","statuses":[]}"#),
        );
    }
}

/// [`setup`] with the stand-in GitHub, signed in.
fn setup_hub(cx: &mut TestAppContext, settings: &str, hub: &Hub) {
    setup(cx, settings);
    cx.update(|cx| {
        app_github::install(hub.env(), cx);
        let account = app_github::account(cx);
        account.update(cx, |account, cx| {
            let token = glint_github::Token::new("github_pat_standin_0123456789").expect("a token");
            let _kept = account.sign_in_with_token(token, "octocat".into(), cx);
        });
    });
}

/// A task that comes to review has its branch pushed and its pull request opened, unless
/// `glint.work.pullRequest` is `never`.
#[gpui_kit::test]
fn review_opens_a_pull_request_unless_never(cx: &mut TestAppContext) {
    let root = project("review-pr");
    let fakes = Fakes::new(&root);
    let hub = Hub::new(&root);
    taken_task(&root, "070-x", "stage: review\nautostart: false");
    setup_hub(cx, &settings(&fakes, NO_PULL_REQUEST), &hub);
    let mut board = Board::over(&root, cx);
    board.until("in review", |board| board.stage(70) == Some(Stage::Review));
    board.reads_more();
    assert_eq!(hub.opened(), 0);
    assert!(!hub.has_branch("glint/070-x"));

    board.set_settings(&settings(&fakes, ""));
    board.emit(WorkEvent::SendBack(70, "Once more".into()));
    board.until("back in progress", |board| {
        board.stage(70) == Some(Stage::InProgress)
    });
    board.moves(70, Stage::Review);
    board.until("the pull request opened", |_| hub.opened() == 1);
    assert!(hub.has_branch("glint/070-x"), "the branch was pushed");
    let body = hub.server.requests_to("POST", &answers::create_pull_path())[0]
        .json()
        .expect("JSON");
    assert_eq!(body["head"], "glint/070-x");
    assert_eq!(body["title"], "X");
    board.until("the review shows it", |board| {
        let review = board.read(|ws, _| ws.work_snapshot().reviews.get(&70).cloned());
        let pull = review.and_then(|review| review.pull_request);
        pull.is_some_and(|pull| pull.number == 7)
    });
}

/// While the pull request's checks run, Merge waits for them and merges once they pass.
#[gpui_kit::test]
fn merge_waits_for_checks(cx: &mut TestAppContext) {
    let root = project("when-ready");
    let fakes = Fakes::new(&root);
    let hub = Hub::new(&root);
    taken_task(&root, "070-x", "stage: review");
    hub.has_pull();
    hub.checks("in_progress", None);
    let merge = answers::merge_path(7);
    hub.server
        .route(&format!("PUT {merge}"), Reply::json(200, answers::MERGED));
    setup_hub(cx, &settings(&fakes, ""), &hub);
    let mut board = Board::over(&root, cx);
    board.waits_for_checks(70);
    assert!(hub.server.requests_to("PUT", &merge).is_empty());
    // The task stays in review while it waits.
    assert_eq!(board.stage(70), Some(Stage::Review));
    hub.checks("completed", Some("success"));
    // Nothing on disk changes when checks pass: the app asks GitHub again by itself.
    QUIET.with(|quiet| quiet.set(true));
    board.until("merged on GitHub", |_| {
        !hub.server.requests_to("PUT", &merge).is_empty()
    });
}

/// Two windows on one folder share its queue, so only one of them takes a task.
#[gpui_kit::test]
fn one_runner_per_folder(cx: &mut TestAppContext) {
    let root = project("one-runner");
    let fakes = Fakes::new(&root);
    task(&root, "070-format", "stage: plan", "Tasks format");
    fakes.chat("070-format", 1, false, None);
    let mut first = Board::open(&root, &settings(&fakes, ""), cx);
    let (_, second) = window(first.cx, &root);
    first.until("the chat linked", |_| {
        fakes.received("070-format", 1).contains("Read tasks/")
    });
    first.reads_more();
    let opened = first.chats() + chats(first.cx, &second);
    assert_eq!(opened, 1, "one window's runner took the task");
    assert_eq!(started(&fakes, "070-format"), 1);
}

// ----- the roles and the reviewer -----

/// A shell line that sets the task's stage to `stage` (every `stage:` line).
fn stage_to(stage: &str) -> String {
    format!(
        "f=\"$GLINT_TASK/task.md\"; awk '/^stage:/{{print \"stage: {stage}\"; next}} {{print}}' \"$f\" > \"$f.tmp\" && mv \"$f.tmp\" \"$f\""
    )
}

/// The settings of a reviewer test: no pull request unless `more` asks for one.
fn reviewer_settings(fakes: &Fakes, more: &str) -> String {
    settings(
        fakes,
        &format!("{NO_PULL_REQUEST}, \"glint.work.reviewer\": true{more}"),
    )
}

/// What the person sent a chat, in order.
fn sent_to(cx: &mut TestAppContext, chat: &Entity<AgentView>) -> Vec<String> {
    cx.update(|cx| {
        chat.read(cx)
            .session()
            .thread()
            .entries()
            .iter()
            .filter_map(|e| match &e.kind {
                glint_agent::thread::EntryKind::User { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    })
}

/// How many chats Claude Code's stand-in started in the worktree `name`.
fn started(fakes: &Fakes, name: &str) -> usize {
    std::fs::read_to_string(fakes.dir.join(name).join("count"))
        .ok()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0)
}

/// `stage: review` opens a new reviewer chat in the task's worktree, which holds a slot, and whose
/// first message is the review prompt alone. Find Issues does not run. The person takes the task
/// back in a menu while the reviewer works: that is no round of the reviewer's, and the builder is
/// not told that it was.
#[gpui_kit::test]
fn review_starts_a_new_reviewer_chat(cx: &mut TestAppContext) {
    let root = project("reviewer-new");
    let fakes = Fakes::new(&root);
    task(&root, "070-x", "stage: in-progress", "X");
    fakes.chat("070-x", 1, false, Some(stage_to("review")));
    fakes.chat("070-x", 2, true, None);
    fakes.chat("070-x", 3, true, None);
    let mut board = Board::open(&root, &reviewer_settings(&fakes, ""), cx);
    board.until("the reviewer was asked", |board| {
        board.reviewer(70).is_some() && fakes.received("070-x", 2).contains("Review task 070")
    });
    let reviewer = board.reviewer(70).expect("the reviewer");
    let (build, _) = board.chat_of(70);
    assert_ne!(reviewer.entity_id(), build.entity_id(), "a chat of its own");
    let prompt = first_prompt(board.cx, &fakes, "070-x", 2);
    let folder = Path::new("tasks").join("070-x").display().to_string();
    assert!(
        prompt.contains("with a fresh eye") && prompt.contains(&folder),
        "{prompt}"
    );
    // Nothing of the build chat: neither its prompt nor its reply.
    assert!(fakes.received("070-x", 1).contains("Do task 070"));
    let got = fakes.received("070-x", 2);
    assert!(!got.contains("Do task") && !got.contains("Done."), "{got}");
    // A session of its own, in the worktree. Glint reads its name a moment after the agent
    // has the text.
    board.until("a session of its own", |board| {
        let reviewer = reviewer.clone();
        let session = move |cx: &mut App| {
            let chat = reviewer.read(cx);
            chat.known_session().map(str::to_owned)
        };
        board.cx.update(session).as_deref() == Some("070-x-2")
    });
    assert_eq!(sent_to(board.cx, &build).len(), 1, "no Find Issues");
    board.until("the board counts the reviewer", |board| {
        board.read(|ws, _| (ws.agents_working(), ws.work_snapshot().agents_working)) == ((1, 2), 1)
    });

    board.emit(WorkEvent::Move(70, Stage::InProgress));
    board.until("back in progress", |board| {
        board.stage(70) == Some(Stage::InProgress)
    });
    board.reads_more();
    assert_eq!(board.rounds(70), 0);
    let told = sent_to(board.cx, &build);
    assert!(
        !told.iter().any(|t| t.contains("The reviewer sent task")),
        "{told:?}"
    );
    assert!(board.reviewer(70).is_none());
}

/// A reviewer that sets `stage: in-progress` sends the task back to its builder, who is told where
/// the open lines are. The next review is another new chat that knows its round. After
/// `reviewRounds` rounds no reviewer starts: the task waits for the person and notifies.
#[gpui_kit::test]
fn a_review_goes_round_until_the_limit(cx: &mut TestAppContext) {
    let root = project("reviewer-rounds");
    let fakes = Fakes::new(&root);
    let copy = task(&root, "070-x", "stage: in-progress", "X").join("task.md");
    let sends_back = |lines: &str| {
        let write = format!("printf -- '{lines}\\n' >> \"$GLINT_TASK/task.md\"");
        Some(format!("{write} && {}", stage_to("in-progress")))
    };
    fakes.turns("070-x", 1, &[Some(stage_to("review")), None, None]);
    let first = "\\n## Review\\n\\n- fixed: a typo\\n- open: no test for the empty list";
    fakes.chat("070-x", 2, false, sends_back(first));
    fakes.chat("070-x", 3, true, sends_back("- open: a word is missing"));
    let rounds = r#", "glint.work.reviewRounds": 2"#;
    let mut board = Board::open(&root, &reviewer_settings(&fakes, rounds), cx);
    board.until("sent back", |board| board.rounds(70) == 1);
    let (build, _) = board.chat_of(70);
    let told = |board: &mut Board| {
        let sent = sent_to(board.cx, &build);
        let start = "The reviewer sent task 070 back. Fix every `open:` line in `## Review` of ";
        sent.iter().find_map(|text| {
            let path = text.strip_prefix(start)?;
            path.strip_suffix(", mark each `fixed:`, then set `stage: review` and stop.")
                .map(str::to_owned)
        })
    };
    board.until("the builder was told", |board| told(board).is_some());
    // The task is not in git, so not in the worktree either: the path leads to where it is.
    let path = told(&mut board).expect("the message");
    assert!(
        worktree(&root, "070-x").join(&path).is_file(),
        "no {path} from the worktree"
    );
    board.until("the card says it", |board| {
        board.note(70) == Some(RunNote::SentBack(1))
    });
    assert!(board.reviewer(70).is_none(), "the builder works now");
    // The machine's links keep the round and which chat is the reviewer's, so a restart
    // neither resets the limit nor sends the builder's messages to the reviewer.
    let links = glint_tasks::Links::open(&world().join("data"), &root);
    let kept = links.rounds(70).expect("the rounds kept");
    assert_eq!(kept.sent_back, 1);
    assert_eq!(kept.sent_open, ["no test for the empty list".to_owned()]);
    let role = |session: &str| links.role_of("claude", session);
    assert_eq!(role("070-x-1"), Some(glint_tasks::Role::Build));
    assert_eq!(role("070-x-2"), Some(glint_tasks::Role::Review));

    // The builder fixes it and sets review again.
    rewrite(&copy, "- open: no test", "- fixed: no test");
    rewrite(&copy, "stage: in-progress", "stage: review");
    let second = first_prompt(board.cx, &fakes, "070-x", 3);
    assert!(
        second.contains("Review task 070") && second.contains("This is round 2"),
        "{second}"
    );
    // The review lists the line the builder fixed.
    board.until("the round shown", |board| {
        let review = board.read(|ws, _| ws.work_snapshot().reviews.get(&70).cloned());
        let reviewer = review.and_then(|review| review.reviewer);
        reviewer.is_some_and(|reviewer| {
            reviewer.round == 2 && reviewer.sent_open == ["no test for the empty list".to_owned()]
        })
    });
    fakes.go("070-x", 3);
    board.until("sent back again", |board| board.rounds(70) == 2);

    rewrite(&copy, "stage: in-progress", "stage: review");
    board.until("out of rounds", |board| {
        board.note(70) == Some(RunNote::OutOfRounds(2))
    });
    board.until("the owner notified", |board| {
        board.notified(70, "Ready for review")
    });
    board.reads_more();
    assert!(board.reviewer(70).is_none());
    assert_eq!(started(&fakes, "070-x"), 3, "no further chat");
}

/// The pull request opens only once the reviewer sets `reviewed: true`.
#[gpui_kit::test]
fn the_pull_request_waits_for_the_reviewer(cx: &mut TestAppContext) {
    let root = project("reviewer-pr");
    let fakes = Fakes::new(&root);
    let hub = Hub::new(&root);
    taken_task(&root, "070-x", "stage: review");
    fakes.chat("070-x", 1, true, Some(set_line("reviewed: true")));
    setup_hub(
        cx,
        &settings(&fakes, r#", "glint.work.reviewer": true"#),
        &hub,
    );
    let mut board = Board::over(&root, cx);
    board.until("the reviewer chat", |board| board.reviewer(70).is_some());
    board.reads_more();
    assert_eq!(hub.opened(), 0, "the reviewer has not approved yet");
    fakes.go("070-x", 1);
    board.until("the pull request opened", |_| hub.opened() == 1);
    board.until("ready to merge", |board| {
        board.notified(70, "Ready for review")
    });
}

/// A new Work file must follow the same rule. Worktrees outside Work have their own options.
#[test]
fn work_reads_its_folders_settings() {
    let work = concat!(env!("CARGO_MANIFEST_DIR"), "/../glint-work/src/host");
    let window = concat!(env!("CARGO_MANIFEST_DIR"), "/src/workspace");
    let mut problems = Vec::new();
    let mut fallback = false;
    let sources = [work, window].map(|dir| std::fs::read_dir(dir).expect("Work's sources"));
    for entry in sources.into_iter().flatten() {
        let path = entry.expect("a source file").path();
        let name = path.file_name().expect("a file name").to_string_lossy();
        if name != "work.rs" && !(name.starts_with("work_") && name.ends_with(".rs")) {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("Work source");
        let mut in_helper = false;
        let mut importing = false;
        for (index, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default().trim_end();
            if code.contains("fn work_settings(") {
                in_helper = true;
            } else if code == "    }" {
                in_helper = false;
            }
            for _ in code.matches("config::settings(") {
                if in_helper && !fallback {
                    fallback = true;
                } else {
                    problems.push(format!("{name}:{}: {code}", index + 1));
                }
            }
            // Rustfmt may spread a grouped import over several lines.
            if code.contains("use glint_base::config::") {
                importing = true;
            }
            if importing {
                if code
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word == "settings")
                {
                    problems.push(format!("{name}:{}: {code}", index + 1));
                }
                importing = !code.contains(';');
            }
        }
    }
    if !fallback {
        problems.push("work.rs: missing the no-folder fallback in fn work_settings".into());
    }
    assert!(
        problems.is_empty(),
        "Use Workspace::work_settings (see the 2026-12-01 lesson about file filters):\n{}",
        problems.join("\n")
    );
}

/// The folder's settings change while a merge waits for its checks: the task that has the same
/// number in the new folder has no merge waiting.
#[gpui_kit::test]
fn a_changed_folder_keeps_the_new_task_out_of_an_old_merge(cx: &mut TestAppContext) {
    let root = project("merge-folder-a");
    let fakes = Fakes::new(&root);
    let hub = Hub::new(&root);
    taken_task(&root, "070-x", "stage: review");
    hub.has_pull();
    hub.checks("in_progress", None);
    setup_hub(cx, &settings(&fakes, ""), &hub);
    let mut board = Board::over(&root, cx);
    window(board.cx, &project("merge-folder-b"));
    board.waits_for_checks(70);
    replacement_task(&root, "stage: review");
    folder_settings(&root, r#"{"glint.work.folder":"backlog"}"#);
    board.act(|ws, _, cx| ws.read_work(cx));
    let merge = |board: &mut Board| {
        board.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            let review = snapshot.reviews.get(&70)?;
            (snapshot.folder == Path::new("backlog")).then(|| review.merge.clone())
        })
    };
    board.until("the new task in review", |board| merge(board).is_some());
    assert_eq!(merge(&mut board), Some(MergeProgress::Idle));
}

/// And the lesson of 2026-12-01: a task's chats follow the settings of the task's folder, though
/// another window's folder is the app's project now: the prompts with their `{number}`,
/// `{lessons}`, `{base}` and `{round}`, and the worktree's setup. What was edited since reaches the
/// next chat.
#[gpui_kit::test]
fn a_task_chat_follows_its_folders_settings(cx: &mut TestAppContext) {
    let root = project("folder-a");
    let fakes = Fakes::new(&root);
    for name in ["070-x", "071-y", "072-z"] {
        task(&root, name, "stage: inbox", name);
    }
    folder_settings(
        &root,
        r#"{
            "glint.work.planPrompt": "Plan {number}, lessons {lessons}.",
            "glint.agent.worktreeSetup": ["echo ready > setup-from-a"]
        }"#,
    );
    fakes.chat("070-x", 1, false, None);
    fakes.chat("071-y", 1, false, None);
    fakes.chat("072-z", 1, false, Some(stage_to("review")));
    fakes.chat("072-z", 2, true, None);
    let lessons = r#", "glint.work.maxAgents": 4, "glint.work.lessons": "docs/user-lessons.md""#;
    let mut board = Board::open(&root, &settings(&fakes, lessons), cx);
    window(board.cx, &project("folder-b"));
    board.moves(70, Stage::Plan);
    assert_eq!(
        first_prompt(board.cx, &fakes, "070-x", 1),
        "Plan 070, lessons docs/user-lessons.md."
    );
    // Setup must have finished by the time the first message reaches the agent.
    assert!(worktree(&root, "070-x").join("setup-from-a").is_file());

    folder_settings(
        &root,
        r#"{
            "glint.work.planPrompt": "Plan {number} again.",
            "glint.work.buildPrompt": "Build {number}.",
            "glint.work.reviewPrompt": "Review {number}: {lessons} {base} {round}",
            "glint.work.lessons": "docs/folder-lessons.md",
            "glint.work.pullRequest": "never",
            "glint.work.reviewer": true
        }"#,
    );
    board.moves(71, Stage::Plan);
    board.moves(72, Stage::InProgress);
    for (name, n, prompt) in [
        ("071-y", 1, "Plan 071 again."),
        ("072-z", 1, "Build 072."),
        ("072-z", 2, "Review 072: docs/folder-lessons.md main 1"),
    ] {
        assert_eq!(first_prompt(board.cx, &fakes, name, n), prompt);
    }
}

/// A task's chat takes its folder's settings, and leaves the app what the person chose: the
/// model and the runs that the next chat offers, and the language of dictation. That holds with
/// no chat open anywhere yet, and with one open in the other window.
#[gpui_kit::test]
fn a_task_chat_leaves_the_apps_choices_alone(cx: &mut TestAppContext) {
    use glint_agent_ui::agent::{DictationLanguage, KeptRuns, last_picked};

    let root = project("choices-a");
    folder_settings(
        &root,
        r#"{
            "glint.agent.codexModel": "model-a",
            "glint.agent.codexEffort": "low",
            "glint.agent.runs": [{"agent":"codex","model":"model-a"}],
            "glint.agent.dictationLanguage": "ru-RU"
        }"#,
    );
    let fakes = Fakes::new(&root);
    for name in ["070-x", "071-y"] {
        task(&root, name, "stage: inbox", name);
        fakes.chat(name, 1, false, None);
    }
    let person = r#",
        "glint.agent.codexModel": "model-b",
        "glint.agent.codexEffort": "high",
        "glint.agent.runs": [{"agent":"codex","model":"model-b"}],
        "glint.agent.dictationLanguage": "en-US""#;
    let mut board = Board::open(&root, &settings(&fakes, person), cx);
    let (window, other) = window(board.cx, &project("choices-b"));
    let assert_the_persons = |board: &mut Board, when: &str| {
        board.cx.update(|cx| {
            let picked = last_picked(Agent::Codex, cx);
            assert_eq!(picked.model, "model-b", "{when}");
            assert_eq!(picked.effort.as_deref(), Some("high"), "{when}");
            let runs = &cx.global::<KeptRuns>().0;
            let models: Vec<&str> = runs.iter().map(|run| run.model.as_str()).collect();
            assert_eq!(models, ["model-b"], "{when}");
            let language = cx.global::<DictationLanguage>().0.as_deref();
            assert_eq!(language, Some("en-US"), "{when}");
        });
    };
    board.moves(70, Stage::Plan);
    first_prompt(board.cx, &fakes, "070-x", 1);
    assert_the_persons(&mut board, "with no other chat");

    board
        .cx
        .update_window(window, |_, window, cx| {
            other.update(cx, |ws, cx| ws.open_agent_chat(window, cx));
        })
        .expect("the other window's chat");
    assert_the_persons(&mut board, "with a chat open");
    board.moves(71, Stage::Plan);
    first_prompt(board.cx, &fakes, "071-y", 1);
    assert_the_persons(&mut board, "after one more task");
}

/// A builder's chat is in `task.json` before its agent starts, and gets its session as soon as that
/// has a name; nothing of the task is in the worktree. A builder that ends its turn with the stage
/// as it was has stopped, and the task says so.
#[gpui_kit::test]
fn a_builder_is_linked_as_it_starts_and_a_silent_stop_is_shown(cx: &mut TestAppContext) {
    let root = project("json-chat");
    let fakes = Fakes::new(&root);
    let dir = json_task(&root, "070-x", 70, "stage: in-progress");
    fakes.chat("070-x", 1, false, None);
    let script = fakes.dir.join("070-x/run-1");
    let old = std::fs::read_to_string(&script).expect("the script");
    let (first, rest) = old.split_once('\n').expect("its first line");
    let copies = format!("{first}\ncp \"$GLINT_TASK/task.json\" before-session\n{rest}");
    std::fs::write(&script, copies).expect("the script");
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    let read = || glint_tasks::json::read(&dir).expect("task.json");
    board.until("a linked session and a stopped builder", |_| {
        let chat = &read()["chats"][0];
        chat["session"] == "070-x-1" && chat["stopped_at"] == "in-progress"
    });
    board.until("the task says its agent stopped", |board| {
        board.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            snapshot.task(70).is_some_and(|entry| {
                let turn = Turn::of(entry, &[], snapshot);
                turn.text(SystemTime::now(), glint_l10n::Locale::En) == "Claude stopped"
            })
        })
    });
    let doc = read();
    assert_eq!(doc["stage"], "in-progress");
    assert_eq!(doc["chats"][0]["last_sentence"], "Done.");

    let tree = worktree(&root, "070-x");
    let before = std::fs::read(tree.join("before-session")).expect("the copy");
    let before: Value = serde_json::from_slice(&before).expect("JSON");
    assert_eq!(before["chats"][0]["role"], "builder");
    assert!(before["chats"][0]["session"].is_null());
    assert!(!tree.join("tasks/070-x").exists());
    assert_eq!(
        git(&tree, &["rev-parse", "HEAD"]),
        git(&root, &["rev-parse", "HEAD"]),
        "Glint commits nothing"
    );
}

/// A usage limit moves a task's chat to the next profile, and it stays one chat in the task's
/// record. A session that cannot go along, here for want of its transcript, is followed by a second
/// one; one that goes on names its new profile.
#[gpui_kit::test]
fn a_switched_task_chat_is_one_row(cx: &mut TestAppContext) {
    let root = project("switched");
    let fakes = Fakes::new(&root);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let resets = now.expect("after 1970").as_secs() + 3600;
    let reached = format!("Claude AI usage limit reached|{resets}");
    let limit = [
        json!({"type": "rate_limit_event", "rate_limit_info":
            {"status": "rejected", "resetsAt": resets, "rateLimitType": "five_hour"}}),
        json!({"type": "assistant", "error": "rate_limit", "message":
            {"id": "x", "content": [{"type": "text", "text": reached}]}}),
        json!({"type": "result", "subtype": "success", "is_error": true, "result": reached}),
    ];
    let limit = limit.map(|line| Step::Say(line.to_string()));
    // The record takes a session while its agent is there: the limit waits for that.
    let first = |name: &str| {
        [
            begins(name, 1),
            vec![Step::Wait("go".into())],
            limit.to_vec(),
        ]
    };
    let [afresh, resumed] = [("070-afresh", 70, 2), ("071-resumed", 71, 1)].map(|task| {
        let (name, number, session) = task;
        let then = [begins(name, session), vec![Step::Say(RESULT.into())]];
        fakes.script(name, 1, &first(name).concat());
        fakes.script(name, 2, &then.concat());
        json_task(&root, name, number, "stage: in-progress\nbuilder: work")
    });
    let profiles = r#", "glint.agent.profiles": [
        { "id": "work", "agent": "claude" }, { "id": "home", "agent": "claude" }
    ]"#;
    let mut board = Board::open(&root, &settings(&fakes, profiles), cx);
    let sessions = |task: &Path| -> Vec<String> {
        let record = glint_tasks::json::read(task).expect("task.json");
        let chats = record["chats"].as_array().into_iter().flatten();
        let said = |value: &Value| value.as_str().unwrap_or("none").to_owned();
        let chats = chats.map(|chat| [&chat["session"], &chat["profile"]].map(said));
        chats.map(|chat| chat.join(" on ")).collect()
    };
    board.until("both sessions in the records", |_| {
        sessions(&afresh) == ["070-afresh-1 on work"]
            && sessions(&resumed) == ["071-resumed-1 on work"]
    });
    let work = board
        .cx
        .update(|cx| glint_tools::agents::profile("work", cx));
    let tree = worktree(&root, "071-resumed");
    let transcript = glint_agent::switch::claude_transcript(work.as_ref(), &tree, "071-resumed-1");
    let transcript = transcript.expect("its place");
    std::fs::create_dir_all(transcript.parent().expect("a folder")).expect("the folder");
    std::fs::write(&transcript, "{\"type\":\"user\"}\n").expect("the transcript");
    fakes.go("070-afresh", 1);
    fakes.go("071-resumed", 1);

    board.until("a second session", |_| {
        sessions(&afresh) == ["070-afresh-1 on work", "070-afresh-2 on home"]
    });
    let record = glint_tasks::json::read(&afresh).expect("task.json");
    let rows = glint_tasks::json::chains(&record);
    assert_eq!(rows.len(), 1, "{record:#}");
    board.until("the session's new profile", |_| {
        sessions(&resumed) == ["071-resumed-1 on home"]
    });
}

/// A task that was reviewed and whose branch is in `main` stays in Review until the person moves
/// it.
#[gpui_kit::test]
fn glint_never_moves_a_stage(cx: &mut TestAppContext) {
    let root = project("json-reviewed");
    let fakes = Fakes::new(&root);
    work(&root, "070-x");
    let front = "stage: review\nreviewed: true\nbranch: glint/070-x";
    let dir = json_task(&root, "070-x", 70, front);
    let chat = json!({"agent":"claude","role":"reviewer"});
    let id = glint_tasks::json::start_chat(&dir, chat).expect("the reviewer's chat");
    glint_tasks::json::end_chat(&dir, &id).expect("its end");
    git(
        &root,
        &["merge", "-q", "--no-ff", "-m", "Merge", "glint/070-x"],
    );
    let reviewer = r#", "glint.work.reviewer": true"#;
    let mut board = Board::open(&root, &settings(&fakes, reviewer), cx);
    board.until("reviewed and merged", |board| {
        let read = board.read(|ws, _| ws.work_snapshot().task(70).cloned());
        read.is_some_and(|entry| entry.task.merged && entry.task.file.fields.reviewed)
    });
    board.reads_more();
    assert_eq!(board.stage(70), Some(Stage::Review));
    let doc = glint_tasks::json::read(&dir).expect("task.json");
    assert_eq!(doc["stage"], "review");
}

/// A chat in a task's worktree is the task's; one it starts there stands under it and gets no
/// record of its own.
#[gpui_kit::test]
fn a_chat_in_the_worktree_is_linked(cx: &mut TestAppContext) {
    use glint_agent::children::server::Request;
    use glint_agent::children::tools::{Call, Start};

    let root = project("manual-json");
    let fakes = Fakes::new(&root);
    fakes.chat("070-x", 1, false, None);
    fakes.chat("070-x", 2, false, None);
    work(&root, "070-x");
    let front = "stage: plan\nready: true\nbranch: glint/070-x";
    let dir = json_task(&root, "070-x", 70, front);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    let tree = worktree(&root, "070-x");
    board.act(|ws, window, cx| {
        ws.open_agent_chat(window, cx);
        let chat = ws.items_of::<AgentItem>(cx)[0].read(cx).tool().clone();
        chat.update(cx, |chat, cx| {
            chat.set_program(&fakes.program(), window, cx);
            assert!(chat.start_task(&tree, "glint/070-x", false, "A manual question", cx));
        });
    });
    let read = || glint_tasks::json::read(&dir).expect("task.json");
    board.until("the person's worktree session", |_| {
        read()["chats"][0]["session"] == "070-x-1"
    });

    let parent = board.live_chat();
    board.cx.update(|cx| {
        let call = Call::Start(Start {
            prompt: "Review it".into(),
            title: None,
            agent: None,
            model: None,
            effort: None,
            access: None,
            worktree: false,
        });
        let (request, answer) = Request::new(parent.read(cx).chats_token(), call);
        glint_agent_ui::agent::children::called(request, cx);
        assert!(matches!(answer.now(), Some((_, false))));
    });
    let child = board.live_chat();
    assert!(board.cx.update(|cx| child.read(cx).is_child()));
    board.until("its session", |board| {
        board
            .cx
            .update(|cx| child.read(cx).known_session() == Some("070-x-2"))
    });
    board.reads_more();
    let doc = read();
    assert_eq!(doc["chats"].as_array().map(Vec::len), Some(1), "{doc}");
}

/// Another task's commit in `main` merges no task whose branch has no work yet: not one an agent
/// took, in Markdown or in JSON, nor one that an earlier Glint had called merged.
#[gpui_kit::test]
fn main_moving_on_merges_no_task(cx: &mut TestAppContext) {
    let root = project("main-moves");
    let fakes = Fakes::new(&root);
    let markdown = task(&root, "070-x", "stage: plan", "X");
    let json = json_task(&root, "071-y", 71, "stage: plan");
    fakes.chat("070-x", 1, false, None);
    fakes.chat("071-y", 1, false, None);
    git(&root, &["branch", "glint/072-z"]);
    let start = git(&root, &["rev-parse", "HEAD"]).trim().to_owned();
    let front = "stage: plan\nautostart: false\nbranch: glint/072-z";
    let idle = json_task(&root, "072-z", 72, front);
    glint_tasks::json::update(&idle, |task| {
        task["branch_start"] = start.as_str().into();
        task["merged"] = true.into();
        Ok(())
    })
    .expect("an earlier Glint's");
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.until("the planners", |_| {
        ["070-x", "071-y"]
            .iter()
            .all(|name| !fakes.received(name, 1).is_empty())
    });
    assert_eq!(
        field(&markdown.join("task.md"), "branch_start"),
        Some(start.clone())
    );
    let doc = glint_tasks::json::read(&json).expect("task.json");
    assert_eq!(doc["branch_start"], start.as_str());

    git(&root, &["commit", "--allow-empty", "-qm", "Another task"]);
    board.reads_more();
    for number in [70, 71, 72] {
        let merged = board.read(|ws, _| {
            let snapshot = ws.work_snapshot();
            snapshot.task(number).map(|entry| entry.task.merged)
        });
        assert_eq!(merged, Some(false), "{number}");
    }
}

/// A task whose chat left a workflow behind its turn is still at work. It keeps its slot until
/// Claude Code went on and ended, and is not started again. Stop Task stops the workflow too.
#[gpui_kit::test]
fn a_workflow_keeps_its_task_at_work(cx: &mut TestAppContext) {
    use glint_agent::fake::workflow;

    let root = project("workflow-task");
    let fakes = Fakes::new(&root);
    task(&root, "070-x", "stage: plan", "X");
    task(&root, "071-y", "stage: plan", "Y");
    let mut then = vec![
        Step::Wait("go".into()),
        workflow::ended("w1", "completed"),
        Step::Shell(set_line("ready: true")),
    ];
    then.extend(workflow::own_turn("070-x-1", "All greeted."));
    then.push(workflow::own_turn_result());
    fakes.workflow_chat("070-x", 1, then);
    let stops = Step::ReadFor(r#""subtype":"stop_task""#.into());
    fakes.workflow_chat("071-y", 1, vec![stops, workflow::ended("w1", "stopped")]);
    let mut board = Board::open(&root, &settings(&fakes, ""), cx);
    board.until("the launching turns' end", |board| {
        [70, 71].iter().all(|number| {
            let chat = board.read(|ws, _| ws.runner_chats(*number));
            chat.is_some_and(|(chat, _)| {
                let chat = |cx: &mut App| {
                    let chat = chat.read(cx);
                    chat.runs_workflow() && !chat.session().thread().is_running()
                };
                board.cx.update(chat)
            })
        })
    });
    board.reads_more();
    let working = |board: &mut Board| board.read(|ws, _| ws.agents_working());
    assert_eq!(working(&mut board), (2, 2));
    assert_eq!(started(&fakes, "070-x"), 1);

    board.act(|ws, _, cx| ws.stop_task(71, cx));
    board.until("stopped", |board| {
        working(board) == (1, 2) && board.note(71) == Some(RunNote::Stopped)
    });
    let sent = fakes.received("071-y", 1);
    assert!(sent.contains(r#""task_id":"task-w1""#), "{sent}");
    fakes.go("070-x", 1);
    board.until("none at work", |board| working(board) == (0, 2));
}

/// A task in review that has no branch, or whose work is in `main` already, is just done, by a menu
/// and by a drag: merged on GitHub, or by hand with a squash or a fast-forward, with its branch
/// still there or deleted. One with work of its own and no worktree stays in review, and the notice
/// says what to do; doing it helps.
#[gpui_kit::test]
fn done_with_nothing_to_merge(cx: &mut TestAppContext) {
    let root = project("nothing-to-merge");
    let fakes = Fakes::new(&root);
    let front = "stage: review\nautostart: false";
    // A task whose branch has a commit of its own, and no worktree.
    let branched = |name: &str, number: u32| {
        let (branch, file) = (format!("glint/{name}"), format!("{name}.txt"));
        git(&root, &["checkout", "-qb", &branch, "main"]);
        std::fs::write(root.join(&file), "done\n").expect("work");
        git(&root, &["add", &file]);
        git(&root, &["commit", "-qm", "Work"]);
        git(&root, &["checkout", "-q", "main"]);
        json_task(&root, name, number, &format!("{front}\nbranch: {branch}"))
    };
    let on_github = branched("070-github", 70);
    glint_tasks::json::update(&on_github, |task| {
        task["pull_request"] = json!({"number": 7, "state": "merged"});
        Ok(())
    })
    .expect("the pull request");
    for (name, number) in [("071-squashed", 71), ("072-deleted", 72)] {
        branched(name, number);
        git(
            &root,
            &["merge", "-q", "--squash", &format!("glint/{name}")],
        );
        git(&root, &["commit", "-qm", "Squashed"]);
    }
    git(&root, &["branch", "-qD", "glint/072-deleted"]);
    json_task(&root, "073-no-branch", 73, front);
    json_task(&root, "074-no-branch", 74, front);
    branched("075-own-work", 75);
    branched("076-forwarded", 76);
    let head = || git(&root, &["rev-parse", "HEAD"]);
    let before = head();
    let mut board = Board::open(&root, &settings(&fakes, NO_PULL_REQUEST), cx);
    board.until("in review, one merged", |board| {
        board.stage(76) == Some(Stage::Review)
            && board.read(|ws, _| {
                let snapshot = ws.work_snapshot();
                snapshot.task(70).is_some_and(|entry| entry.task.merged)
            })
    });
    for number in [70, 71, 73] {
        board.emit(WorkEvent::Move(number, Stage::Done));
    }
    for number in [72, 74] {
        board.moves(number, Stage::Done);
    }
    for number in 70..=74 {
        board.until(&format!("{number} done"), |board| {
            board.stage(number) == Some(Stage::Done)
        });
    }
    assert_eq!(head(), before, "nothing merged");
    assert!(!root.join("070-github.txt").exists());

    board.emit(WorkEvent::Move(75, Stage::Done));
    board.until("the notice", |board| {
        let said = board.said();
        said.iter()
            .any(|(title, _)| title.contains("merge its branch by hand, or delete the branch"))
    });
    assert_eq!(board.stage(75), Some(Stage::Review));
    assert_eq!(head(), before, "nothing merged");
    // The person does what the notice says: one branch is deleted, one fast-forwarded into.
    git(&root, &["branch", "-qD", "glint/075-own-work"]);
    git(&root, &["checkout", "-q", "glint/076-forwarded"]);
    git(&root, &["merge", "-q", "main"]);
    git(&root, &["checkout", "-q", "main"]);
    git(&root, &["merge", "-q", "--ff-only", "glint/076-forwarded"]);
    for number in [75, 76] {
        board.emit(WorkEvent::Move(number, Stage::Done));
        board.until(&format!("{number} done"), |board| {
            board.stage(number) == Some(Stage::Done)
        });
    }
}

/// A pull request merged in an earlier round does not stand for the commits made after it: Done
/// merges them.
#[gpui_kit::test]
fn new_commits_after_a_merge_are_merged(cx: &mut TestAppContext) {
    let root = project("merged-before");
    let fakes = Fakes::new(&root);
    let hub = Hub::new(&root);
    work(&root, "070-x");
    let front = "stage: review\nautostart: false\nbranch: glint/070-x";
    let dir = json_task(&root, "070-x", 70, front);
    glint_tasks::json::update(&dir, |task| {
        task["pull_request"] = json!({"number": 7, "state": "merged"});
        Ok(())
    })
    .expect("the pull request");
    // GitHub merged the branch as it was before the work it has now.
    let first = git(&root, &["rev-parse", "main"]);
    let pull = answers::pull_at(7, "glint/070-x", "X", "merged", first.trim());
    hub.server.route(
        &answers::branch_pulls_path("glint/070-x"),
        Reply::json(200, &format!("[{pull}]")),
    );
    setup_hub(cx, &settings(&fakes, ""), &hub);
    let mut board = Board::over(&root, cx);
    board.until("in review, merged once", |board| {
        board.stage(70) == Some(Stage::Review)
            && board.read(|ws, _| {
                let snapshot = ws.work_snapshot();
                snapshot.task(70).is_some_and(|entry| entry.task.merged)
            })
    });
    board.emit(WorkEvent::Move(70, Stage::Done));
    board.until("done", |board| board.stage(70) == Some(Stage::Done));
    assert!(root.join("070-x.txt").is_file(), "the new work was merged");
}

/// Another program holds the lock of the task in `dir`.
fn locked(dir: &Path) -> std::fs::File {
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("task.json.lock"))
        .expect("the lock file");
    lock.lock().expect("the lock");
    lock
}

/// The rounds of a review are the window's at once, taken away by the person's Send Back and added
/// by the reviewer's. Writing them waits for the task's lock in the background, not on the UI
/// thread.
#[gpui_kit::test]
fn rounds_do_not_wait_for_the_lock(cx: &mut TestAppContext) {
    let root = project("round-lock");
    let fakes = Fakes::new(&root);
    work(&root, "070-x");
    let reviewed = json_task(&root, "070-x", 70, "stage: review\nbranch: glint/070-x");
    fakes.chat("070-x", 1, true, None);
    fakes.chat("070-x", 2, true, None);
    let persons = json_task(&root, "071-y", 71, "stage: review\nautostart: false");
    glint_tasks::json::update(&persons, |task| {
        task["rounds_sent_back"] = 1.into();
        task["sent_open"] = json!(["no test"]);
        Ok(())
    })
    .expect("a round");
    let written = |dir: &Path| {
        let doc = glint_tasks::json::read(dir).expect("task.json");
        doc["rounds_sent_back"].as_u64()
    };
    let mut board = Board::open(&root, &reviewer_settings(&fakes, ""), cx);
    board.until("the round read, and the reviewer at work", |board| {
        board.rounds(71) == 1
            && board.reviewer(70).is_some()
            && fakes.received("070-x", 1).contains("Review task 070")
    });

    let lock = locked(&persons);
    // The call itself, with no background work run yet: it must not wait for the lock.
    let started = Instant::now();
    board
        .cx
        .update(|cx| board.ws.update(cx, |ws, cx| ws.send_back(71, "Again", cx)));
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the UI thread waited for the lock"
    );
    assert_eq!(board.rounds(71), 0);
    assert_eq!(
        written(&persons),
        Some(1),
        "nothing writes under another program's lock"
    );
    drop(lock);
    board.until("no round written", |_| written(&persons).is_none());
    assert_eq!(board.rounds(71), 0);

    let lock = locked(&reviewed);
    // The lock's holder writes the reviewer's answer.
    let mut doc = glint_tasks::json::read(&reviewed).expect("task.json");
    doc["stage"] = "in-progress".into();
    let text = serde_json::to_string_pretty(&doc).expect("JSON");
    std::fs::write(reviewed.join("task.json"), text).expect("the stage");
    // The background work, one step at a time: the round counts before the step that writes it.
    let started = Instant::now();
    while board.rounds(70) == 0 {
        assert!(started.elapsed() < HANG_GUARD, "the round never counted");
        if !board.cx.executor().tick() {
            board.cx.executor().advance_clock(Duration::from_millis(50));
            board
                .cx
                .update(|cx| board.ws.update(cx, |ws, cx| ws.read_work(cx)));
        }
    }
    assert_eq!(
        written(&reviewed),
        None,
        "nothing writes under another program's lock"
    );
    drop(lock);
    board.until("the round written", |_| written(&reviewed) == Some(1));
}

/// A prompt of the project's own names files that the agent can open. A Markdown task is in the
/// worktree only when git has it, otherwise it gets the path of the main checkout's; `{spec}` of a
/// versioned spec is its path in the project, and of the task's own the main checkout's file.
#[gpui_kit::test]
fn a_prompt_names_files_its_agent_can_open(cx: &mut TestAppContext) {
    let root = project("prompt-paths");
    let fakes = Fakes::new(&root);
    std::fs::create_dir_all(root.join("docs/specs")).expect("the specs");
    std::fs::write(root.join("docs/specs/120-x.md"), "# Plan").expect("the spec");
    let front = "stage: in-progress";
    task(&root, "070-committed", front, "X");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "The task and the spec"]);
    task(&root, "071-loose", front, "X");
    let own = json_task(&root, "072-own", 72, front);
    std::fs::write(own.join("spec.md"), "# Own").expect("the task's spec");
    let versioned = json_task(&root, "073-versioned", 73, front);
    for (dir, spec) in [(&own, "spec.md"), (&versioned, "../../docs/specs/120-x.md")] {
        glint_tasks::json::update(dir, |task| {
            task["docs"]["spec"] = spec.into();
            Ok(())
        })
        .expect("the link");
    }
    for name in ["070-committed", "071-loose", "072-own", "073-versioned"] {
        fakes.chat(name, 1, true, None);
    }
    let more = r#", "glint.work.maxAgents": 4, "glint.work.buildPrompt": "{task}/task.md {spec}""#;
    let board = Board::open(&root, &settings(&fakes, more), cx);
    let mut told = |name: &str| {
        let prompt = first_prompt(board.cx, &fakes, name, 1);
        let (task, spec) = prompt.split_once(' ').expect("two paths");
        (task.to_owned(), spec.to_owned())
    };
    assert_eq!(told("070-committed").0, "tasks/070-committed/task.md");
    let (path, _) = told("071-loose");
    assert!(
        worktree(&root, "071-loose").join(&path).is_file(),
        "no {path} from the worktree"
    );
    let (_, spec) = told("072-own");
    assert_eq!(
        std::fs::canonicalize(&spec).expect("a whole path"),
        own.join("spec.md").canonicalize().expect("the spec")
    );
    assert_eq!(told("073-versioned").1, "docs/specs/120-x.md");
}
