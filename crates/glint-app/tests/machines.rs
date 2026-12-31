//! Tasks on another machine in a project window: where the runner places them, the worktree and the
//! chat there, the task file's sync, the push and the merge, and a lost machine. And the Machines
//! page: what it lists, pairing from it, the list of what is left on a machine, and its settings.
//!
//! The other machine is a folder of the test's, reached through a stand-in `ssh`
//! ([`glint_platform::remote::stand_in_ssh`]) that runs each command line with `/bin/sh` in
//! it. The agents are the runner tests' stand-in CLIs ([`Fakes`]): one wrapper is Claude Code's
//! program here and there. The project's `origin` is a bare repository of the test's. The page's
//! tests also have a computer paired by code ([`There`]): a real host in this process, whose
//! programs are the test's.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_link::Host;
use glint_pickers::machine_setup::{Found, Mark, Need, Program};
use glint_pickers::machines::{self, Refusal};
use glint_pickers::machines_picker::MachinesPicker;
use glint_pickers::setup_card::{Setup, SetupCard, SignInStep};
use glint_platform::Platform;
use glint_settings::settings::MachineSettings;
use glint_settings::settings::worktree_setup::WorktreeCommands;
use glint_tabs::items::terminal::TerminalTool;
use glint_tasks::Stage;
use glint_tasks::fix::Step;
use glint_tasks::runner::Wait;
use glint_ui::picker::Picker;
use glint_work::host::work_asks::*;
use glint_work_ui::{RunNote, WorkEvent};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::common::{choose_option, click, keys, run, typed};
use super::pairing;
use super::work_runner::{
    self, Fakes, emit, field, git, note, setup, stage, task, until, until_within, window,
    worktree as local_worktree,
};

/// A project `name` with one commit, which it pushed to its `origin`.
pub(super) fn project(name: &str) -> PathBuf {
    let root = work_runner::project(name);
    let bare = bare(&root);
    std::fs::create_dir_all(&bare).expect("the bare repository");
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(
        &root,
        &["remote", "add", "origin", &bare.display().to_string()],
    );
    git(&root, &["push", "-q", "-u", "origin", "main"]);
    root
}

pub(super) fn bare(root: &Path) -> PathBuf {
    root.with_extension("git")
}

/// The other machine of a test: its folder ("home folder"), the stand-in `ssh` that reaches
/// it, and the folder its projects live in.
pub(super) struct Pc {
    home: PathBuf,
    pub(super) ssh: PathBuf,
}

impl Pc {
    pub(super) fn new(root: &Path) -> Pc {
        let home = root.with_extension("pc-home");
        let ssh = glint_platform::remote::stand_in_ssh(&root.with_extension("ssh"), &home)
            .expect("the stand-in ssh");
        Pc { home, ssh }
    }

    /// Where projects live there.
    fn folder(&self) -> PathBuf {
        self.home.join("work")
    }

    /// The task's worktree there.
    pub(super) fn worktree(&self, root: &Path, name: &str) -> PathBuf {
        worktree_in(&self.folder(), root, name)
    }

    /// The lines `ssh` ran there.
    fn log(&self) -> Vec<String> {
        glint_platform::remote::stand_in_log(&self.home)
    }

    /// While this file is there, the machine does not answer.
    fn gone(&self) -> PathBuf {
        self.home.join(".unreachable")
    }

    pub(super) fn away(&self, away: bool) {
        if away {
            std::fs::write(self.gone(), "").expect("away");
        } else {
            std::fs::remove_file(self.gone()).expect("back");
        }
    }

    /// An `ssh` that reaches this machine, and none named `laptop`.
    fn ssh_without_a_laptop(&self) -> PathBuf {
        let ssh = self.ssh.with_file_name("ssh-without-a-laptop");
        program(
            &ssh,
            &format!(
                "case \" $* \" in *\" -- laptop \"*) echo 'ssh: connect to host laptop port 22: Connection timed out' >&2; exit 255 ;; esac\nexec '{}' \"$@\"",
                self.ssh.display()
            ),
        );
        ssh
    }

    /// The machine's entry in `glint.machines`.
    pub(super) fn entry(&self, id: &str, name: &str, max: u32, claude: &str) -> String {
        format!(
            r#"{{"id": {id:?}, "name": {name:?}, "ssh": {id:?}, "folder": {:?}, "maxAgents": {max}, "claudePath": {claude:?}}}"#,
            self.folder().display().to_string()
        )
    }
}

/// The worktree of the task `name` of the project `root` on a machine whose projects live in
/// `folder`: in the clone's `.glint/worktrees`.
pub(super) fn worktree_in(folder: &Path, root: &Path, name: &str) -> PathBuf {
    let repository = root.file_name().expect("the project's name");
    folder.join(repository).join(".glint/worktrees").join(name)
}

/// Writes a program: a shell script.
fn program(path: &Path, script: &str) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
    std::fs::write(path, format!("#!/bin/sh\n{script}\n")).expect("the program");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("runs");
}

/// A shell line that sets `key: value` in the task's `task.md` (after `stage:`).
fn set_line(name: &str, line: &str) -> String {
    format!(
        "f=tasks/{name}/task.md; awk '{{print}} /^stage:/{{print \"{line}\"}}' \"$f\" > \"$f.tmp\" && mv \"$f.tmp\" \"$f\""
    )
}

/// A shell line that moves the task to `stage`.
pub(super) fn stage_to(name: &str, stage: &str) -> String {
    format!(
        "f=tasks/{name}/task.md; awk '/^stage:/{{print \"stage: {stage}\"; next}} {{print}}' \"$f\" > \"$f.tmp\" && mv \"$f.tmp\" \"$f\""
    )
}

/// The settings of a test: the runner tests', the machines, `runOn`, no pull request, and
/// `more`.
pub(super) fn settings(
    fakes: &Fakes,
    ssh: &Path,
    machines: &[String],
    run_on: &str,
    more: &str,
) -> String {
    let machines = machines.join(", ");
    work_runner::settings(
        fakes,
        &format!(
            r#", "glint.work.pullRequest": "never", "glint.sshPath": {ssh:?},
                "glint.machines": [{machines}], "glint.work.runOn": {run_on}{more}"#
        ),
    )
}

pub(super) fn on_machine(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    number: u32,
) -> Option<String> {
    cx.update(|cx| {
        ws.read(cx)
            .work_snapshot()
            .task(number)
            .and_then(|t| t.machine().map(str::to_owned))
    })
}

/// The machine the task's runner chat runs on, by name; `None` for a chat here.
pub(super) fn chat_machine(
    cx: &mut TestAppContext,
    ws: &Entity<Workspace>,
    number: u32,
) -> Option<String> {
    cx.update(|cx| {
        let (view, _) = ws.read(cx).runner_chats(number)?;
        view.read(cx).machine_name().map(str::to_owned)
    })
}

/// Takes the project's task on the machine, as the runner does off the main thread.
fn take(root: &Path, pc: &Pc, setup: Option<&str>) -> Result<PathBuf, Refusal> {
    let taken = machines::take_there(&machines::Take {
        project: root.to_path_buf(),
        data: work_runner::world().join("data"),
        number: 70,
        stage: Stage::Plan,
        config: glint_tasks::Config::new("tasks", &[]),
        settings: MachineSettings {
            id: "pc".into(),
            name: "Home PC".into(),
            ssh: "pc".into(),
            folder: pc.folder().display().to_string(),
            ..MachineSettings::default()
        },
        ssh: pc.ssh.clone(),
        branch_prefix: "glint/".into(),
        setup: setup.map(|line| WorktreeCommands::Commands(vec![line.into()])),
        locale: glint_l10n::Locale::En,
    });
    taken.map(|(placed, _)| placed.worktree.into())
}

/// A project without `origin` never runs on another machine; its tasks run here and a waiting card
/// says why.
#[gpui_kit::test]
fn no_origin_stays_local(cx: &mut TestAppContext) {
    let root = work_runner::project("no-origin");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    for name in ["070-a", "071-b"] {
        task(&root, name, "stage: plan", name);
        fakes.chat(name, 1, true, None);
    }
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    setup(
        cx,
        &settings(
            &fakes,
            &pc.ssh,
            &machines,
            r#"["pc", "local"]"#,
            r#", "glint.work.maxAgents": 1"#,
        ),
    );
    let (_window, ws) = window(cx, &root);
    until(cx, "the first task taken here", |cx| {
        cx.update(|cx| ws.read(cx).runner_chats(70).is_some())
    });
    assert!(local_worktree(&root, "070-a").is_dir());
    assert_eq!(chat_machine(cx, &ws, 70), None);
    until(
        cx,
        "the second says why it waits",
        |cx| matches!(note(cx, &ws, 71), Some(RunNote::HereOnly(why)) if why.contains("no origin")),
    );
    assert!(
        !pc.log().iter().any(|line| line.contains("clone")),
        "nothing was cloned there: {:?}",
        pc.log()
    );
}

/// Taking a task on the machine clones the project there, makes the worktree and branch there,
/// moves the task folder there, runs the setup there, and starts the role's chat there with the
/// profile's folder of that machine.
#[gpui_kit::test]
fn a_task_runs_on_the_machine(cx: &mut TestAppContext) {
    let root = project("take");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: plan\nplanner: home", "X");
    fakes.chat("070-x", 1, true, None);
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    setup(
        cx,
        &settings(
            &fakes,
            &pc.ssh,
            &machines,
            r#"["pc", "local"]"#,
            r#", "glint.agent.worktreeSetup": ["echo ready > set-up.txt"],
               "glint.agent.profiles": [{"id": "home", "agent": "claude"}]"#,
        ),
    );
    let (_window, ws) = window(cx, &root);
    until(cx, "the chat there", |cx| {
        chat_machine(cx, &ws, 70).as_deref() == Some("Home PC")
    });
    // The project was cloned there, and the worktree is on the task's branch.
    let there = pc.worktree(&root, "070-x");
    let clone = pc.folder().join(root.file_name().expect("a name"));
    assert!(clone.join(".git").is_dir());
    assert_eq!(
        git(&there, &["branch", "--show-current"]).trim(),
        "glint/070-x"
    );
    let copy = there.join("tasks/070-x/task.md");
    assert_eq!(field(&copy, "branch").as_deref(), Some("glint/070-x"));
    assert!(git(&there, &["log", "--format=%s", "-1"]).starts_with("Work: 070"));
    // The setup ran there.
    assert_eq!(
        std::fs::read_to_string(there.join("set-up.txt"))
            .expect("set up")
            .trim(),
        "ready"
    );
    // The main checkout's copy went; the board reads the task from its machine.
    assert!(!root.join("tasks/070-x").exists());
    until(cx, "the task on the machine", |cx| {
        on_machine(cx, &ws, 70).as_deref() == Some("pc")
    });
    // Nothing was made here.
    assert!(!local_worktree(&root, "070-x").exists());
    // The planner's chat runs there, in the worktree, with the profile's folder there.
    until(cx, "the plan prompt", |_| {
        fakes.received("070-x", 1).contains("tasks/070-x")
    });
    let started = pc
        .log()
        .into_iter()
        .find(|line| line.contains(&fakes.program()))
        .expect("the agent started there");
    let profile = pc.folder().join(".glint-profiles/home");
    assert!(
        started.contains(&format!("CLAUDE_CONFIG_DIR={}", profile.display())),
        "{started}"
    );
    assert!(
        started.contains(&format!("cd {} ", there.display())),
        "{started}"
    );
    // A file the chat names opens read-only, read from there.
    std::fs::write(there.join("notes.txt"), "written there\n").expect("a file there");
    let (view, _) = cx
        .update(|cx| ws.read(cx).runner_chats(70))
        .expect("the chat");
    cx.update(|cx| view.update(cx, |view, cx| view.open_link("notes.txt", cx)));
    until(cx, "the file from there", |cx| {
        cx.update(|cx| {
            ws.read(cx)
                .items_of::<glint_tabs::items::remote_file::RemoteFileItem>(cx)
                .iter()
                .any(|item| {
                    let view = item.read(cx).view().read(cx);
                    view.text(cx) == "written there\n"
                        && !view.is_editable(cx)
                        && view.bar(cx) == "On Home PC · read-only"
                })
        })
    });
    fakes.go("070-x", 1);
}

/// `runOn` places tasks in order within each machine's limit and skips a machine that does not
/// answer.
#[gpui_kit::test]
fn run_on_order_and_limits(cx: &mut TestAppContext) {
    let root = project("order");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    for name in ["070-a", "071-b", "072-c"] {
        task(&root, name, "stage: plan", name);
        fakes.chat(name, 1, true, None);
    }
    let machines = [
        pc.entry("laptop", "Laptop", 2, &fakes.program()),
        pc.entry("pc", "Home PC", 1, &fakes.program()),
    ];
    setup(
        cx,
        &settings(
            &fakes,
            &pc.ssh_without_a_laptop(),
            &machines,
            r#"["laptop", "pc", "local"]"#,
            r#", "glint.work.maxAgents": 1"#,
        ),
    );
    let (_window, ws) = window(cx, &root);
    until(cx, "two tasks taken", |cx| {
        cx.update(|cx| {
            ws.read(cx).runner_chats(70).is_some() && ws.read(cx).runner_chats(71).is_some()
        })
    });
    assert_eq!(chat_machine(cx, &ws, 70).as_deref(), Some("Home PC"));
    assert_eq!(chat_machine(cx, &ws, 71), None);
    assert!(local_worktree(&root, "071-b").is_dir());
    until(cx, "the third queued", |cx| {
        matches!(note(cx, &ws, 72), Some(RunNote::Queued(Wait::Limit(_))))
    });
    fakes.go("070-a", 1);
    fakes.go("071-b", 1);
}

/// A task's roles stay on its machine, also once `runOn` names this one first. What the agent
/// writes there reaches the board as its turn ends, even a turn that was over before the runner
/// looked at its chat again, and on the sync's timer. Approve and Send Back are written and
/// committed there.
#[gpui_kit::test]
fn a_tasks_roles_and_file_stay_on_its_machine(cx: &mut TestAppContext) {
    let root = project("roles");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: plan", "X");
    fakes.chat("070-x", 1, false, Some(set_line("070-x", "ready: true")));
    fakes.chat("070-x", 2, true, Some(stage_to("070-x", "review")));
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    let run_on = |order: &str| settings(&fakes, &pc.ssh, &machines, order, "");
    setup(cx, &run_on(r#"["pc", "local"]"#));
    let (_window, ws) = window(cx, &root);
    // How far the test's clock moves, less than the timer's 30 s: not a hang guard.
    let before_the_timer = Duration::from_secs(20);
    until_within(cx, "the plan ready", before_the_timer, |cx| {
        cx.update(|cx| {
            let task = ws.read(cx).work_snapshot().task(70);
            task.is_some_and(|t| t.task.file.fields.ready)
        })
    });

    let there = pc.worktree(&root, "070-x");
    let copy = there.join("tasks/070-x/task.md");
    let committed_there = |stage: &str| {
        field(&copy, "stage").as_deref() == Some(stage)
            && git(&there, &["status", "--porcelain", "--", "tasks"]).is_empty()
    };
    let local_first = run_on(r#"["local", "pc"]"#);
    cx.update(|cx| glint_base::config::set_user_settings_text(&local_first, cx));
    emit(cx, &ws, WorkEvent::ApprovePlan(70));
    until(cx, "approved there", |_| committed_there("in-progress"));
    until(cx, "the build there", |_| {
        fakes.received("070-x", 2).contains("Do task")
    });
    assert_eq!(chat_machine(cx, &ws, 70).as_deref(), Some("Home PC"));
    assert!(!local_worktree(&root, "070-x").exists());

    // What changes there in the middle of a turn comes in with the timer.
    let text = std::fs::read_to_string(&copy).expect("task.md");
    std::fs::write(&copy, text.replace("# X", "# X, renamed there")).expect("written");
    until(cx, "the new title", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update(|cx| {
            let task = ws.read(cx).work_snapshot().task(70);
            task.is_some_and(|t| t.task.title == "X, renamed there")
        })
    });

    fakes.go("070-x", 2);
    until_within(cx, "in review", before_the_timer, |cx| {
        stage(cx, &ws, 70) == Some(Stage::Review)
    });
    emit(cx, &ws, WorkEvent::SendBack(70, "Cover Windows".into()));
    until(cx, "sent back there", |_| committed_there("in-progress"));
    until(cx, "the builder told", |_| {
        fakes.received("070-x", 2).contains("Cover Windows")
    });
}

/// Review pushes the branch from there to `origin`; the merge is made here on the fetched branch;
/// the worktree there goes after it.
#[gpui_kit::test]
fn review_pushes_and_merge_fetches(cx: &mut TestAppContext) {
    let root = project("merge");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: in-progress", "X");
    fakes.chat(
        "070-x",
        1,
        false,
        Some(format!(
            "echo done > work.txt && git add work.txt && git commit -q -m Work && {}",
            stage_to("070-x", "review")
        )),
    );
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    setup(cx, &settings(&fakes, &pc.ssh, &machines, r#"["pc"]"#, ""));
    let (_window, ws) = window(cx, &root);
    until(cx, "in review", |cx| {
        stage(cx, &ws, 70) == Some(Stage::Review)
    });
    // The branch was pushed from there.
    until(cx, "the branch on origin", |_| {
        !git(&bare(&root), &["branch", "--list", "glint/070-x"]).is_empty()
    });
    emit(
        cx,
        &ws,
        WorkEvent::Arrange {
            task: 70,
            stage: Some(Stage::Done),
            column: vec![70],
            places: vec![70],
        },
    );
    until(cx, "merged here", |_| {
        let last = git(&root, &["log", "--format=%s", "-1"]);
        last.starts_with("Merge branch 'glint/070-x'")
    });
    assert!(root.join("work.txt").is_file());
    until(cx, "the worktree there removed", |_| {
        !pc.worktree(&root, "070-x").exists()
    });
    until(cx, "done on the board", |cx| {
        stage(cx, &ws, 70) == Some(Stage::Done) && on_machine(cx, &ws, 70).is_none()
    });
}

/// A machine that does not answer is waited for and is no failure. It goes away once in the middle
/// of the setup there and once under the chat. The card says what it waits for, no fixer opens, the
/// machine is asked again each minute, and once it answers the task goes on there from its task
/// file.
#[gpui_kit::test]
fn a_machine_that_goes_away_is_waited_for(cx: &mut TestAppContext) {
    let root = project("gone");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: plan", "X");
    let gone = pc.gone();
    // Only the first setup makes the machine go away: its next line cannot reach it.
    let first = format!("test -e went || touch went '{}'", gone.display());
    // The first chat's connection drops as the machine goes away again.
    program(
        &fakes.dir.join("070-x/run-1"),
        &format!(
            "touch '{}'\necho 'Connection to pc closed by remote host.' >&2\nexit 255",
            gone.display()
        ),
    );
    fakes.chat("070-x", 2, true, None);
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    let setup_there = format!(r#", "glint.agent.worktreeSetup": [{first:?}, "echo next"]"#);
    setup(
        cx,
        &settings(&fakes, &pc.ssh, &machines, r#"["pc"]"#, &setup_there),
    );
    let (_window, ws) = window(cx, &root);
    let waits = Some(RunNote::WaitingFor("Home PC".into()));
    until(cx, "the machine gone in the setup", |_| gone.exists());
    // Not on a machine yet, the task waits for the only one it may run on, not for its turn.
    until(cx, "the card waits", |cx| note(cx, &ws, 70).is_some());
    for _ in 0..20 {
        cx.run_until_parked();
        assert_eq!(note(cx, &ws, 70), waits);
    }
    assert_eq!(chat_machine(cx, &ws, 70), None, "no chat started there");

    pc.away(false);
    let lost = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let chat = ws.read(cx).runner_chats(70);
            chat.is_some_and(|(view, _)| view.read(cx).lost_machine())
        })
    };
    until(cx, "the first chat there, lost again", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        lost(cx)
    });
    until(cx, "the card waits again", |cx| note(cx, &ws, 70) == waits);

    // More than a minute on it is still away: the card still waits.
    let seconds = Cell::new(0);
    until(cx, "a minute", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        seconds.set(seconds.get() + 1);
        seconds.get() > 90
    });
    assert_eq!(note(cx, &ws, 70), waits);
    assert!(fakes.received("070-x", 2).is_empty());

    pc.away(false);
    until(cx, "a new chat there", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        fakes.received("070-x", 2).contains("tasks/070-x")
    });
    assert_eq!(chat_machine(cx, &ws, 70).as_deref(), Some("Home PC"));
    assert_eq!(on_machine(cx, &ws, 70).as_deref(), Some("pc"));
    cx.update(|cx| {
        assert!(ws.read(cx).fixer_chat(70).is_none());
        assert!(ws.read(cx).work_snapshot().fixes.is_empty());
        assert!(ws.read(cx).runner_failures().is_empty());
    });
    fakes.go("070-x", 2);
}

/// The worktree setup runs there only in a project the person trusted, as here.
#[test]
fn an_untrusted_project_sets_up_nothing_there() {
    // This process's rule: each test is a process of its own.
    glint_agent::program_path::use_trust(|folder| {
        !folder.to_string_lossy().contains("not-trusted")
    });
    for (name, sets_up) in [("trusted", true), ("not-trusted", false)] {
        let root = project(name);
        let pc = Pc::new(&root);
        task(&root, "070-x", "stage: plan", "X");
        let there = take(&root, &pc, Some("echo ready > set-up.txt")).expect("taken there");
        assert!(there.join("tasks/070-x/task.md").is_file(), "{name}");
        assert_eq!(there.join("set-up.txt").is_file(), sets_up, "{name}");
    }
}

/// A clone that fails on the machine is kept as a failure record with its step, machine, folder,
/// command, exit code and output, and the fixer opens there, in that folder. (A `task.md`
/// task keeps the record in the runner; `run.failed` in `task.json` is checked in `work_fix`.)
#[gpui_kit::test]
fn a_failed_clone_is_recorded_and_fixed_there(cx: &mut TestAppContext) {
    let root = project("fix-clone");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: plan", "X");
    // The project's origin is gone: the clone there fails.
    std::fs::rename(bare(&root), root.with_extension("gone")).expect("origin away");
    std::fs::create_dir_all(pc.folder()).expect("the projects' folder there");
    // The fixer runs in the projects' folder there: the chat of `work`.
    fakes.chat("work", 1, true, None);
    let machines = [pc.entry("pc", "Home PC", 2, &fakes.program())];
    setup(cx, &settings(&fakes, &pc.ssh, &machines, r#"["pc"]"#, ""));
    let (_window, ws) = window(cx, &root);
    let kept = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let fixes = &ws.read(cx).work_snapshot().fixes;
            fixes.get(&70).map(|note| note.failure().clone())
        })
    };
    until(cx, "the failure kept", |cx| kept(cx).is_some());
    let failure = kept(cx).expect("the failure");
    assert_eq!(failure.step, Step::Clone);
    assert_eq!(failure.machine, "pc");
    assert_eq!(Path::new(&failure.folder), pc.folder());
    assert!(failure.command.contains("git clone"), "{failure:?}");
    assert!(failure.exit.is_some_and(|code| code != 0), "{failure:?}");
    assert!(!failure.output.is_empty());
    assert!(failure.summary().contains("Home PC"), "{failure:?}");
    assert_eq!(
        field(&root.join("tasks/070-x/task.md"), "autostart").as_deref(),
        Some("false")
    );
    until(cx, "the fixer's prompt there", |_| {
        fakes.received("work", 1).contains("clone")
    });
    let machine = cx.update(|cx| {
        ws.read(cx)
            .fixer_chat(70)
            .and_then(|view| view.read(cx).machine_name().map(str::to_owned))
    });
    assert_eq!(machine.as_deref(), Some("Home PC"));
    fakes.go("work", 1);
}

/// The folder for projects there is a checkout of another repository: the clone step fails with
/// that said, and nothing is made in the folder.
#[test]
fn another_repository_there_is_said() {
    let root = project("other-repository");
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: plan", "X");
    let folder = pc.folder();
    std::fs::create_dir_all(&folder).expect("the projects' folder there");
    git(&folder, &["init", "-q", "-b", "main"]);
    let notes = "git@github.com:anna/notes.git";
    git(&folder, &["remote", "add", "origin", notes]);
    let failure = match take(&root, &pc, None) {
        Err(Refusal::Step(failure)) => failure,
        taken => panic!("not refused: {taken:?}"),
    };
    assert_eq!(failure.step, Step::Clone);
    assert_eq!(failure.exit, None);
    assert_eq!(failure.command, "", "git did not run");
    let said = failure.summary();
    for words in [
        "is a checkout of github.com/anna/notes, not ",
        "glint.machines",
    ] {
        assert!(said.contains(words), "{said}");
    }
    let made: Vec<_> = std::fs::read_dir(&folder)
        .expect("the folder")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(made, [".git"]);
}

/// Claude Code of a machine: `auth status` says who the file `account` holds, in the profile's
/// folder or, for the default one, in `home`; `auth login` prints its page, takes the code and
/// signs `anna@example.com` in.
fn claude(home: &Path) -> String {
    format!(
        r#"home='{}'
case "$CLAUDE_CONFIG_DIR" in *.glint-profiles*) home="$CLAUDE_CONFIG_DIR" ;; esac
case "$1 $2" in
'auth status') if [ -f "$home/account" ]; then printf '{{"loggedIn":true,"authMethod":"claude.ai","email":"%s"}}\n' "$(cat "$home/account")"; else echo '{{"loggedIn":false}}'; fi ;;
'auth login') echo 'visit: https://claude.ai/oauth?x=1'; read code; echo "$code" > "$home/code"; echo anna@example.com > "$home/account" ;;
*) echo '2.1.0 (Claude Code)' ;;
esac"#,
        home.display()
    )
}

/// Codex that keeps its sign-in in `home`: a file `codex` there. Its device code is typed once there is
/// a file `typed`.
fn codex(home: &Path) -> String {
    let home = home.display();
    format!(
        r#"case "$*" in
'login status') [ -f '{home}/codex' ] && echo 'Logged in using ChatGPT' || {{ echo 'Not logged in'; exit 1; }} ;;
'login --device-auth') echo '   https://auth.openai.com/codex/device'; echo '   ABCD-12345'; while [ ! -f '{home}/typed' ]; do sleep 0.01; done; echo yes > '{home}/codex' ;;
*) echo 'codex-cli 1.0.0' ;;
esac"#
    )
}

/// A computer that another Glint hosts on: a real host in this process. What is installed there is
/// what its `bin` has: a shell and its tools, and what a test adds.
struct There {
    host: Host,
    name: String,
    home: PathBuf,
}

impl There {
    fn new(name: &str) -> There {
        pairing::helper();
        let home = pairing::dir(&format!("there-{name}"));
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).expect("its programs");
        std::fs::create_dir_all(home.join("work")).expect("its projects");
        let host = pairing::host_on(
            name,
            glint_link::VERSION,
            &home.join("work"),
            Some(bin.as_path()),
        );
        let there = There {
            host,
            name: name.to_owned(),
            home,
        };
        for tool in [
            "sh", "bash", "cat", "cp", "chmod", "env", "sleep", "true", "uname",
        ] {
            there.has(tool);
        }
        there
    }

    /// Installs this computer's `tool` there.
    fn has(&self, tool: &str) {
        let path = std::env::var_os("PATH").expect("a PATH");
        let here = std::env::split_paths(&path).map(|folder| folder.join(tool));
        let here = here.into_iter().find(|path| path.is_file());
        let here = here.unwrap_or_else(|| panic!("no {tool} here"));
        std::os::unix::fs::symlink(here, self.home.join("bin").join(tool)).expect("the tool");
    }

    /// Installs a program there: a shell script.
    fn installs(&self, name: &str, script: &str) {
        program(&self.home.join("bin").join(name), script);
    }

    fn has_claude(&self) {
        self.installs("claude", &claude(&self.home));
    }

    fn is_signed_in(&self, who: &str) {
        std::fs::write(self.home.join("account"), who).expect("signed in");
    }

    /// Pairs this Glint with it by code, and returns its entry in `glint.machines`.
    fn pairs(&self) -> String {
        let (code, _) = self.host.new_code().expect("a code");
        let hosts = [pairing::found(&self.host, &self.name)];
        let data = work_runner::world().join("data");
        let paired =
            glint_base::link::connect_by_code(&data, &code, &hosts, &[]).expect("it pairs");
        glint_base::link::entry(&paired.settings).to_string()
    }
}

/// A window on the project `root` with the Machines page's machines in its settings; `more` as in
/// [`settings`]. Claude Code is signed in here.
fn page_window(
    cx: &mut TestAppContext,
    root: &Path,
    ssh: &Path,
    machines: &[String],
    more: &str,
) -> (Entity<Workspace>, VisualTestContext) {
    let fakes = Fakes::new(root);
    let here = root.with_extension("here");
    std::fs::create_dir_all(&here).expect("a folder");
    std::fs::write(here.join("account"), "me@example.com").expect("signed in here");
    program(&fakes.dir.join("claude"), &claude(&here));
    let more = format!(r#", "glint.agent.codexPath": "/nonexistent/codex"{more}"#);
    setup(cx, &settings(&fakes, ssh, machines, r#"["local"]"#, &more));
    let (window, ws) = window(cx, root);
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.update(|window, _| window.activate_window());
    (ws, cx)
}

type Page = Entity<Picker<MachinesPicker>>;

fn page(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Page> {
    cx.update(|_, cx| ws.read(cx).machines_page())
}

/// Opens the page and waits until every machine answered.
fn open_page(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Page {
    run("glint.machines.show", ws, cx);
    let page = page(ws, cx).expect("the page");
    all_answered(&page, cx);
    page
}

fn all_answered(page: &Page, cx: &mut VisualTestContext) {
    until(cx, "each machine's answers", |cx| {
        cx.update(|cx| {
            let machines = page.read(cx).delegate.machines();
            machines.iter().all(|machine| {
                let state = machine.report.header_in(glint_l10n::Locale::En);
                state != "Checking…" && state != "Not checked"
            })
        })
    });
}

fn rows(page: &Page, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| page.read(cx).delegate.row_texts())
}

fn select(page: &Page, id: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.delegate.select(id);
            cx.notify();
        })
    });
    cx.run_until_parked();
}

/// The list of what is left on a machine.
fn card(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<SetupCard> {
    cx.update(|_, cx| ws.read(cx).setup_card().cloned())
        .expect("the list of what is left")
}

fn shown(card: &Entity<SetupCard>, cx: &mut VisualTestContext) -> Setup {
    cx.update(|_, cx| card.read(cx).setup().clone())
}

/// The card's rows, each with whether it is good, and the state in its head.
fn said(card: &Entity<SetupCard>, cx: &mut VisualTestContext) -> (Vec<String>, String) {
    let locale = glint_l10n::Locale::En;
    cx.update(|_, cx| {
        let card = card.read(cx);
        let rows = card.rows(locale).into_iter().map(|row| {
            let mark = match row.mark {
                Mark::Good => "good",
                Mark::Left => "left",
                _ => "",
            };
            format!("{}: {} [{mark}]", row.name, row.says)
        });
        (rows.collect(), card.header(locale))
    })
}

fn user_setting(key: &str, cx: &mut VisualTestContext) -> Option<Value> {
    cx.update(|_, cx| {
        glint_base::config::layer_value(glint_settings::settings::LayerKind::User, key, cx)
    })
}

/// The page lists this computer first, then each machine with its system, how it is reached, its
/// state and how many agents work there. The command that opens the page closes it.
#[gpui_kit::test]
fn the_page_lists_every_machine(cx: &mut TestAppContext) {
    let root = project("page");
    let pc = Pc::new(&root);
    let there = root.with_extension("claude-there");
    program(&there, &claude(&pc.home));
    std::fs::write(pc.home.join("account"), "anna@example.com").expect("signed in there");
    let there = there.display().to_string();
    let machines = [
        pc.entry("pc", "Home PC", 4, &there),
        pc.entry("laptop", "Laptop", 1, &there),
        pc.entry("old", "Old PC", 2, "/nonexistent/claude"),
    ];
    let ssh = pc.ssh_without_a_laptop();
    let more = r#", "glint.work.maxAgents": 3"#;
    let (ws, mut cx) = page_window(cx, &root, &ssh, &machines, more);
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    let system = glint_pickers::machine_setup::system_name(Platform::native());
    assert_eq!(
        rows(&page, cx),
        [
            "This Mac · macOS · 0 of 3 agents".to_owned(),
            format!("Home PC · {system} · over SSH · Online · 0 of 4 agents"),
            "Laptop · over SSH · Unreachable · 0 of 1 agent".to_owned(),
            format!("Old PC · {system} · over SSH · 2 things left · 0 of 2 agents"),
            "Add over SSH · type user@host".to_owned(),
        ]
    );
    run("glint.machines.show", &ws, cx);
    assert!(self::page(&ws, cx).is_none());
}

/// A click on a machine selects it and does nothing more, whatever is in the field; ↵ and Check open
/// what is left there. The other rows do what they say.
#[gpui_kit::test]
fn a_click_selects_a_machine(cx: &mut TestAppContext) {
    let root = project("click");
    let there = There::new("Home PC");
    let machines = [there.pairs()];
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &machines, "");
    let cx = &mut cx;
    cx.update(|_, cx| ws.update(cx, |ws, _| ws.stand_in_network(Vec::new())));
    let page = open_page(&ws, cx);
    let selected = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| page.read(cx).delegate.selected_machine().map(str::to_owned))
    };
    let row = |ix: usize| ("glint-picker-row", ix);
    click(row(1), cx);
    assert_eq!(selected(cx).as_deref(), Some("home-pc"));
    assert!(cx.update(|_, cx| ws.read(cx).setup_card().is_none()));

    // Rename… puts the name into the field; another row selected leaves it as it was.
    let name = |cx: &mut VisualTestContext| {
        let machines = user_setting("glint.machines", cx).expect("the machines");
        machines[0]["name"].as_str().expect("a name").to_owned()
    };
    let field = |cx: &mut VisualTestContext| cx.update(|_, cx| page.read(cx).query(cx));
    click("machines-rename", cx);
    assert_eq!(field(cx), "Home PC");
    typed(" 2", cx);
    click(row(0), cx);
    assert_eq!((field(cx).as_ref(), name(cx).as_str()), ("", "Home PC"));
    assert_eq!(selected(cx).as_deref(), Some("local"));
    // Esc gives up the new name, not the page.
    click(row(1), cx);
    click("machines-rename", cx);
    keys("escape", cx);
    assert_eq!((field(cx).as_ref(), name(cx).as_str()), ("", "Home PC"));
    assert_eq!(selected(cx).as_deref(), Some("home-pc"));
    click("machines-rename", cx);
    typed(" 2", cx);
    keys("enter", cx);
    assert_eq!((field(cx).as_ref(), name(cx).as_str()), ("", "Home PC 2"));
    assert!(cx.update(|_, cx| ws.read(cx).setup_card().is_none()));

    // A code that did not work is still in the field: the click does not try it again.
    typed("000000", cx);
    until(cx, "the code tried", |cx| {
        let status = cx.update(|cx| page.read(cx).delegate.status_text());
        status.is_some_and(|status| status.starts_with("No computer"))
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click(row(0), cx);
    });
    cx.run_until_parked();
    let status = cx.update(|_, cx| page.read(cx).delegate.status_text());
    assert!(status.is_some_and(|status| status.starts_with("No computer")));
    assert_eq!(selected(cx).as_deref(), Some("local"));
    click(row(2), cx);
    assert!(cx.update(|_, cx| ws.read(cx).ssh_page().is_some()));
}

/// Connect by Code, Add Machine, Check and the counts in the status bar lead to the page.
#[gpui_kit::test]
fn every_way_leads_to_the_page(cx: &mut TestAppContext) {
    let root = project("ways");
    let pc = Pc::new(&root);
    let machines = [pc.entry("pc", "Home PC", 4, "/nonexistent/claude")];
    let (ws, mut cx) = page_window(cx, &root, &pc.ssh, &machines, "");
    let cx = &mut cx;
    let selected = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        let page = page(ws, cx).expect("the page");
        cx.update(|_, cx| page.read(cx).delegate.selected_machine().map(str::to_owned))
    };
    for command in ["glint.machines.connect", "glint.machines.check"] {
        run(command, &ws, cx);
        assert_eq!(selected(&ws, cx).as_deref(), Some("local"), "{command}");
        keys("escape", cx);
        assert!(page(&ws, cx).is_none(), "{command}");
    }
    // Add Machine has Add over SSH selected, which ↵ opens.
    run("glint.machines.add", &ws, cx);
    assert_eq!(selected(&ws, cx), None);
    keys("enter", cx);
    assert!(page(&ws, cx).is_none());
    assert!(cx.update(|_, cx| ws.read(cx).ssh_page().is_some()));
    keys("escape", cx);

    // The counts are there while an agent works on a machine or somebody uses it.
    cx.update(|_, cx| ws.update(cx, |ws, cx| ws.set_machine_load("pc", 5, 5, true, cx)));
    until(cx, "the counts", |cx| {
        cx.update(|cx| ws.read(cx).machines_status(cx).is_some())
    });
    super::common::frame(cx);
    let counts = cx.debug_bounds("info-agents-working").expect("the counts");
    cx.simulate_click(counts.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    let page = page(&ws, cx).expect("the page");
    all_answered(&page, cx);
    // With the page open, Check asks the selected machine and shows what is left there.
    select(&page, "pc", cx);
    run("glint.machines.check", &ws, cx);
    let card = card(&ws, cx);
    assert_eq!(shown(&card, cx).name, "Home PC");
    keys("escape", cx);
    assert_eq!(selected(&ws, cx).as_deref(), Some("pc"));

    // With another row selected it asks them all, and the page stays.
    cx.update(|_, cx| page.update(cx, |page, _| page.delegate.select_add()));
    all_answered(&page, cx);
    let asked = pc.log().len();
    run("glint.machines.check", &ws, cx);
    until(cx, "asked again", |_| pc.log().len() > asked);
    assert!(cx.update(|_, cx| ws.read(cx).setup_card().is_none()));
    assert_eq!(self::page(&ws, cx), Some(page));
}

/// This computer is mended here: its state names what it lacks, and Install runs the vendor's
/// command in the terminal.
#[gpui_kit::test]
fn this_computer_installs_in_its_terminal(cx: &mut TestAppContext) {
    let root = project("here");
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &[], "");
    let cx = &mut cx;
    super::common::terminal_without_a_shell(cx);
    cx.update(|_, cx| {
        let nowhere = json!("/nonexistent/claude");
        glint_base::config::write_user_setting("glint.agent.claudePath", nowhere, cx)
    })
    .expect("the setting");
    let page = open_page(&ws, cx);
    let state = |cx: &mut VisualTestContext| {
        let locale = glint_l10n::Locale::En;
        cx.update(|_, cx| {
            page.read(cx).delegate.machines()[0]
                .report
                .header_here(locale)
        })
    };
    assert_eq!(state(cx), "Not installed here: Claude Code");
    click("machines-fix", cx);
    assert!(self::page(&ws, cx).is_none());
    let shown = cx.update(|_, cx| {
        let ws = ws.read(cx);
        let terminals = ws.items_of::<TerminalTool>(cx).into_iter();
        let shown = terminals.filter(|terminal| ws.is_shown(terminal.entity_id(), cx));
        shown.count()
    });
    assert_eq!(shown, 1);
}

/// The page of a window with no other machine, once it lists the computer nearby that shows a code:
/// that computer, the window, the page and the code.
fn beside_a_pc(
    name: &str,
    cx: &mut TestAppContext,
) -> (There, Entity<Workspace>, VisualTestContext, Page, String) {
    let root = project(name);
    let there = There::new("Home PC");
    let (ws, mut window) = page_window(cx, &root, Path::new(""), &[], "");
    let cx = &mut window;
    let (code, _) = there.host.new_code().expect("a code");
    let hosts = vec![pairing::found(&there.host, "Home PC")];
    cx.update(|_, cx| ws.update(cx, |ws, _| ws.stand_in_network(hosts)));
    run("glint.machines.connect", &ws, cx);
    let page = page(&ws, cx).expect("the page");
    until(cx, "the computer nearby", |cx| {
        let rows = cx.update(|cx| page.read(cx).delegate.row_texts());
        rows[..2]
            == [
                "COMPUTERS NEARBY",
                "Home PC · on this network · shows a code",
            ]
    });
    (there, ws, window, page, code)
}

/// Six digits that are not `code`.
fn another_code(code: &str) -> &'static str {
    if code == "000000" { "111111" } else { "000000" }
}

/// What the page says of the code.
fn status(page: &Page, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| page.read(cx).delegate.status_text())
}

/// `text` in the field at once, with no time for what it starts to end.
fn put(page: &Page, text: &str, cx: &mut VisualTestContext) {
    let text = text.to_owned();
    cx.update(|window, cx| page.update(cx, |page, cx| page.set_query(text, window, cx)));
}

/// The six digits pair by themselves. A wrong code says so and can be typed again; then the machine
/// is in the settings, Auto does not start tasks there, and the list of what is left there opens.
#[gpui_kit::test]
fn a_code_pairs_from_the_page(cx: &mut TestAppContext) {
    let (_there, ws, mut cx, page, code) = beside_a_pc("code", cx);
    let cx = &mut cx;
    typed(another_code(&code), cx);
    until(cx, "the wrong code said", |cx| {
        let status = cx.update(|cx| page.read(cx).delegate.status_text());
        status.as_deref() == Some("Wrong code. Check the code on the PC.")
    });
    assert_eq!(user_setting("glint.machines", cx), Some(json!([])));

    for _ in 0..6 {
        keys("backspace", cx);
    }
    typed(&format!("{} {}", &code[..3], &code[3..]), cx);
    until(cx, "paired", |cx| {
        cx.update(|cx| ws.read(cx).setup_card().is_some())
    });
    // Its code is used: it is one of the machines now, not a computer nearby that shows one.
    let rows = cx.update(|_, cx| page.read(cx).delegate.row_texts());
    assert!(
        !rows.iter().any(|row| row.contains("shows a code")),
        "{rows:?}"
    );
    let card = card(&ws, cx);
    assert_eq!(shown(&card, cx).name, "Home PC");
    let machines = user_setting("glint.machines", cx).expect("the machine");
    assert_eq!(machines[0]["kind"], "link");
    assert_eq!(machines[0]["name"], "Home PC");
    assert_eq!(user_setting("glint.work.runOn", cx), Some(json!(["local"])));
    assert!(!shown(&card, cx).auto);
}

/// A code put right while the wrong one is still tried is tried after it, with no Enter.
#[gpui_kit::test]
fn a_code_put_right_while_it_is_tried(cx: &mut TestAppContext) {
    let (there, ws, mut cx, page, code) = beside_a_pc("put-right", cx);
    let cx = &mut cx;
    put(&page, another_code(&code), cx);
    assert_eq!(status(&page, cx).as_deref(), Some("Pairing…"));
    put(&page, &code, cx);
    until(cx, "paired", |cx| {
        cx.update(|cx| ws.read(cx).setup_card().is_some())
    });
    assert_eq!(there.host.clients().len(), 1);
}

/// The page closed once the other computer took the code: the machine is kept, and nothing opens over
/// what the person went on to.
#[gpui_kit::test]
fn a_machine_that_pairs_after_the_page_closed(cx: &mut TestAppContext) {
    let (there, ws, mut cx, page, code) = beside_a_pc("closed", cx);
    let cx = &mut cx;
    put(&page, &code, cx);
    while there.host.clients().is_empty() {
        assert!(cx.executor().tick(), "nothing pairs any more");
    }
    assert_eq!(status(&page, cx).as_deref(), Some("Pairing…"));
    cx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_machines(window, cx)));
    super::common::settle(cx);
    let machines = user_setting("glint.machines", cx).expect("the machines");
    assert_eq!(machines[0]["name"], "Home PC", "{machines}");
    cx.update(|_, cx| {
        assert!(ws.read(cx).machines_page().is_none());
        assert!(ws.read(cx).setup_card().is_none());
    });
}

/// A computer nearby that is chosen gets the code, no other one does; the words about it go once
/// another row is selected, and once it is paired.
#[gpui_kit::test]
fn the_code_goes_to_the_computer_chosen(cx: &mut TestAppContext) {
    let (there, ws, mut cx, page, home) = beside_a_pc("chosen", cx);
    let cx = &mut cx;
    let office = There::new("Office PC");
    let (code, _) = office.host.new_code().expect("a code");
    let hosts = vec![
        pairing::found(&there.host, "Home PC"),
        pairing::found(&office.host, "Office PC"),
    ];
    cx.update(|_, cx| ws.update(cx, |ws, _| ws.stand_in_network(hosts)));
    until(cx, "both computers", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update(|cx| page.read(cx).delegate.row_texts())[2].starts_with("Office PC")
    });
    let asks = Some("Type the code that Office PC shows.".to_owned());
    click(("glint-picker-row", 2usize), cx);
    assert_eq!(status(&page, cx), asks);
    click(("glint-picker-row", 4usize), cx);
    assert_eq!(status(&page, cx), None);

    click(("glint-picker-row", 2usize), cx);
    put(&page, &home, cx);
    until(cx, "the wrong code said", |cx| {
        let status = cx.update(|cx| page.read(cx).delegate.status_text());
        status.as_deref() == Some("Wrong code. Check the code on the PC.")
    });
    assert!(there.host.clients().is_empty(), "Home PC was not chosen");
    put(&page, "", cx);
    assert_eq!(status(&page, cx), asks);
    put(&page, &code, cx);
    until(cx, "paired", |cx| {
        cx.update(|cx| ws.read(cx).setup_card().is_some())
    });
    let card = card(&ws, cx);
    assert_eq!(shown(&card, cx).name, "Office PC");
    keys("escape", cx);
    super::common::settle(cx);
    assert_eq!(status(&page, cx), None);
    let selected = cx.update(|_, cx| page.read(cx).delegate.selected_machine().map(str::to_owned));
    assert_eq!(selected.as_deref(), Some("office-pc"));
}

/// What the page says of a code that did not pair is what the other computer said: it shows none, the
/// digits are others, or it has a new one after too many tries. Typing takes the words away.
#[gpui_kit::test]
fn a_code_that_does_not_pair_says_why(cx: &mut TestAppContext) {
    let root = project("no-code");
    let there = There::new("Home PC");
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &[], "");
    let cx = &mut cx;
    cx.update(|_, cx| ws.update(cx, |ws, _| ws.stand_in_network(Vec::new())));
    run("glint.machines.connect", &ws, cx);
    let page = page(&ws, cx).expect("the page");
    let says = |words: &str, cx: &mut VisualTestContext| {
        until(cx, words, |cx| {
            let status = cx.update(|cx| page.read(cx).delegate.status_text());
            status.as_deref() == Some(words)
        });
    };
    typed("000000", cx);
    says(
        "No computer with Glint was found on this network or on Tailscale.",
        cx,
    );
    let hosts = vec![pairing::found(&there.host, "Home PC")];
    cx.update(|_, cx| ws.update(cx, |ws, _| ws.stand_in_network(hosts)));
    keys("enter", cx);
    says(
        "The PC shows no code now. Press Show Code on the PC for a new one.",
        cx,
    );

    // Typing goes on: the words are of the code before, and do not come back.
    keys("backspace", cx);
    super::common::settle(cx);
    let status = cx.update(|_, cx| page.read(cx).delegate.status_text());
    assert_eq!(status, None);

    let (code, _) = there.host.new_code().expect("a code");
    let last = if code == "000001" { "2" } else { "1" };
    typed(last, cx);
    says("Wrong code. Check the code on the PC.", cx);
    keys("enter", cx);
    says("Wrong code. Check the code on the PC.", cx);
    until(cx, "the computer nearby", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update(|cx| page.read(cx).delegate.row_texts())[0] == "COMPUTERS NEARBY"
    });
    keys("enter", cx);
    says("Wrong code. The PC shows a new one now.", cx);
}

/// One pass asks everything, goes on past what is missing, and counts what is left; Codex is not
/// counted. Check asks again.
#[gpui_kit::test]
fn one_pass_finds_everything(cx: &mut TestAppContext) {
    let root = project("pass");
    let there = There::new("Home PC");
    there.has_claude();
    let machines = [there.pairs()];
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    select(&page, "home-pc", cx);
    keys("enter", cx);
    let card = card(&ws, cx);
    let rows = [
        "Git: not installed [left]",
        "Claude Code: found [good]",
        "Claude account: not signed in there [left]",
        "The project's origin: needs Git first [left]",
        "Codex: not installed, optional []",
    ];
    assert_eq!(
        said(&card, cx),
        (rows.map(str::to_owned).into(), "3 things left".to_owned())
    );

    there.has("git");
    there.is_signed_in("anna@example.com");
    click("machine-setup-check", cx);
    until(cx, "asked again", |cx| {
        let locale = glint_l10n::Locale::En;
        cx.update(|cx| card.read(cx).header(locale)) == "Ready for tasks"
    });
    let rows = [
        "Git: found [good]",
        "Claude Code: found [good]",
        "Claude account: anna@example.com [good]",
        "The project's origin: can fetch this project [good]",
        "Codex: not installed, optional []",
    ];
    assert_eq!(said(&card, cx).0, rows);
}

/// Somebody whose tasks run with Codex is not asked for Claude Code, here or there: Codex and its
/// account are what is left. Once a role runs with Claude Code both are needed, and each account has
/// a Sign In of its own.
#[gpui_kit::test]
fn codex_alone_needs_no_claude(cx: &mut TestAppContext) {
    let root = project("codex-alone");
    let there = There::new("Home PC");
    there.has("git");
    let machines = [there.pairs()];
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &machines, "");
    let cx = &mut cx;
    let set = |key: &str, value: Value, cx: &mut VisualTestContext| {
        cx.update(|_, cx| glint_base::config::write_user_setting(key, value, cx))
            .expect("the setting");
    };
    let here = root.with_extension("codex-here");
    std::fs::create_dir_all(&here).expect("a folder");
    std::fs::write(here.join("codex"), "yes").expect("signed in here");
    let codex_here = root.with_extension("codex-program");
    program(&codex_here, &codex(&here));
    let codex_here = codex_here.display().to_string();
    set("glint.agent.claudePath", json!("/nonexistent/claude"), cx);
    set("glint.agent.codexPath", json!(codex_here), cx);
    set("glint.agent.defaultAgent", json!("codex"), cx);

    let page = open_page(&ws, cx);
    let headers = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let machines = page.read(cx).delegate.machines();
            let locale = glint_l10n::Locale::En;
            [
                machines[0].report.header_here(locale),
                machines[1].report.header_in(locale),
            ]
        })
    };
    until(cx, "this computer is ready with Codex", |cx| {
        headers(cx) == ["Ready for tasks", "2 things left"]
    });
    select(&page, "home-pc", cx);
    keys("enter", cx);
    let card = card(&ws, cx);
    let rows = [
        "Git: found [good]",
        "Codex: not installed [left]",
        "Codex account: needs Codex first [left]",
        "The project's origin: can fetch this project [good]",
        "Claude Code: not installed, optional []",
    ];
    assert_eq!(
        said(&card, cx),
        (rows.map(str::to_owned).into(), "2 things left".to_owned())
    );
    there.installs("codex", &codex(&there.home));
    std::fs::write(there.home.join("codex"), "yes").expect("signed in there");
    click("machine-setup-check", cx);
    let header = |cx: &mut TestAppContext| {
        let locale = glint_l10n::Locale::En;
        cx.update(|cx| card.read(cx).header(locale))
    };
    until(cx, "ready with Codex", |cx| header(cx) == "Ready for tasks");
    assert_eq!(
        said(&card, cx).0[2],
        "Codex account: Logged in using ChatGPT [good]"
    );

    // The reviewer's agent counts while there is a reviewer.
    set("glint.work.reviewAgent", json!("claude"), cx);
    cx.run_until_parked();
    assert_eq!(header(cx), "Ready for tasks");
    set("glint.work.reviewer", json!(true), cx);
    until(cx, "Claude Code is needed too", |cx| {
        header(cx) == "2 things left"
    });
    there.has_claude();
    std::fs::remove_file(there.home.join("codex")).expect("signed out there");
    click("machine-setup-check", cx);
    let rows = [
        "Git: found [good]",
        "Claude Code: found [good]",
        "Claude account: not signed in there [left]",
        "Codex: found [good]",
        "Codex account: not signed in there [left]",
        "The project's origin: can fetch this project [good]",
    ];
    until(cx, "both accounts are left", |cx| {
        let locale = glint_l10n::Locale::En;
        let said = cx.update(|cx| card.read(cx).rows(locale));
        said.iter().filter(|row| row.fix.is_some()).count() == 2
    });
    assert_eq!(
        said(&card, cx),
        (rows.map(str::to_owned).into(), "2 things left".to_owned())
    );
    let signing_in = |cx: &mut TestAppContext| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup.signing_in.map(|(key, _)| key)
    };
    for (button, agent) in [
        ("machine-setup-sign-in-codex", "codex"),
        ("machine-setup-sign-in-claude", "claude"),
    ] {
        click(button, cx);
        until(cx, "a sign-in", |cx| signing_in(cx).is_some());
        assert_eq!(signing_in(cx).as_deref(), Some(agent));
        click("machine-setup-stop-sign-in", cx);
        until(cx, "it stopped", |cx| signing_in(cx).is_none());
    }
}

/// Install runs the vendor's command there and shows its output; the program's row turns good, and
/// what needs it is asked. An installer that fails keeps its last lines and says its exit code.
#[gpui_kit::test]
fn installs_what_is_missing_there(cx: &mut TestAppContext) {
    let root = project("install");
    let there = There::new("Home PC");
    there.has("git");
    let home = there.home.display();
    // The installer waits, so that its output is seen while it runs.
    program(&there.home.join("claude-new"), &claude(&there.home));
    there.installs(
        "curl",
        &format!(
            "echo \"$*\" > '{home}/asked'\n\
             echo \"echo 'Setting up Claude Code...'; while [ ! -f '{home}/go' ]; do sleep 0.01; done; cp '{home}/claude-new' '{home}/bin/claude'\""
        ),
    );
    let machines = [there.pairs()];
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    select(&page, "home-pc", cx);
    keys("enter", cx);
    let card = card(&ws, cx);
    assert_eq!(said(&card, cx).1, "2 things left");

    click("machine-setup-install-claude", cx);
    until(cx, "its output", |cx| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        let running = setup.installing.expect("it runs");
        running.program == Program::Claude && running.lines == ["Setting up Claude Code..."]
    });
    let asked = std::fs::read_to_string(there.home.join("asked")).expect("curl ran");
    assert_eq!(asked.trim(), "-fsSL https://claude.ai/install.sh");
    std::fs::write(there.home.join("go"), "").expect("the installer goes on");
    until(cx, "installed", |cx| {
        cx.update(|cx| card.read(cx).setup().installing.is_none())
    });
    let rows = said(&card, cx).0;
    assert_eq!(rows[1], "Claude Code: found [good]");
    assert_eq!(rows[2], "Claude account: not signed in there [left]");

    // One that fails, then one that says it worked and did not.
    there.installs(
        "npm",
        "for n in 1 2 3 4 5 6 7 8 9 10; do echo \"line $n\"; done; exit 7",
    );
    let failed = |cx: &mut TestAppContext| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup.installing.and_then(|install| install.failed)
    };
    click("machine-setup-install-codex", cx);
    until(cx, "the failure", |cx| failed(cx).is_some());
    let install = shown(&card, cx).installing.expect("it stays");
    assert_eq!(install.failed.as_deref(), Some("exit code 7"));
    assert_eq!(install.lines.first().map(String::as_str), Some("line 3"));
    assert_eq!(install.lines.last().map(String::as_str), Some("line 10"));
    there.installs("npm", "echo 'added 1 package'");
    click("machine-setup-install-codex", cx);
    until(cx, "not found after it", |cx| {
        failed(cx).as_deref() == Some("The installer ended, but Codex is not found there.")
    });
    // Installed there by hand, then asked again: the failure is no longer said.
    there.installs("codex", "echo 'codex-cli 1.0.0'");
    click("machine-setup-check", cx);
    until(cx, "Codex found", |cx| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup.report.codex == Found::Yes
    });
    assert_eq!(shown(&card, cx).installing, None);
}

/// Sign In opens the agent's page in this computer's browser, and the code of the page goes there;
/// Codex shows a code to type on its page. The account's row turns good.
#[gpui_kit::test]
fn signs_in_there_from_here(cx: &mut TestAppContext) {
    let root = project("sign-in");
    let there = There::new("Home PC");
    there.has("git");
    there.has_claude();
    there.installs("codex", &codex(&there.home));
    let machines = [there.pairs()];
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    select(&page, "home-pc", cx);
    keys("enter", cx);
    let card = card(&ws, cx);
    let step = |cx: &mut TestAppContext| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup.signing_in.map(|(_, step)| step)
    };
    click("machine-setup-sign-in-claude", cx);
    until(cx, "Claude's page", |cx| {
        matches!(step(cx), Some(SignInStep::Page { code: None, .. }))
    });
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://claude.ai/oauth?x=1")
    );
    // The field for the page's code has the keyboard.
    typed("the-code", cx);
    keys("enter", cx);
    until(cx, "signed in", |cx| step(cx).is_none());
    let account = |cx: &mut VisualTestContext| {
        until(cx, "who is signed in", |cx| {
            cx.update(|cx| card.read(cx).header(glint_l10n::Locale::En)) != "Checking…"
        });
        said(&card, cx).0[2].clone()
    };
    assert_eq!(account(cx), "Claude account: anna@example.com [good]");
    let code = std::fs::read_to_string(there.home.join("code")).expect("the code went there");
    assert_eq!(code.trim(), "the-code");
    keys("escape", cx);

    // Codex, from its account on the page.
    click(("machines-sign-in", 1_usize), cx);
    let card = self::card(&ws, cx);
    let step = |cx: &mut TestAppContext| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup.signing_in
    };
    until(cx, "Codex's page", |cx| {
        let page = SignInStep::Page {
            url: "https://auth.openai.com/codex/device".into(),
            code: Some("ABCD-12345".into()),
        };
        step(cx) == Some(("codex".into(), page))
    });
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://auth.openai.com/codex/device")
    );
    std::fs::write(there.home.join("typed"), "").expect("the code typed on the page");
    until(cx, "signed in to Codex", |cx| step(cx).is_none());
    let codex = |cx: &mut TestAppContext| {
        cx.update(|cx| card.read(cx).setup().report.account("codex").cloned())
    };
    until(cx, "Codex's account", |cx| {
        use glint_pickers::account::Account;
        matches!(codex(cx), Some(Account::SignedIn(_)))
    });
}

/// The row of GitHub asks the machine's git for this project's `origin`, and says what to do when
/// it cannot read it. A project without one has nothing to ask about, and nothing is left.
#[gpui_kit::test]
fn github_is_asked_for_this_project(cx: &mut TestAppContext) {
    let root = project("github");
    let there = There::new("Home PC");
    there.has_claude();
    there.is_signed_in("anna@example.com");
    let home = there.home.display();
    there.installs(
        "git",
        &format!(
            "echo \"$*\" >> '{home}/asked'\n\
             case \"$*\" in *ls-remote*) [ -f '{home}/key' ] && exit 0; echo 'fatal: could not read Username for https://github.com: terminal prompts disabled' >&2; exit 128 ;; esac\n\
             echo 'git version 2.50.0'"
        ),
    );
    let origin = "https://github.com/anna/notes.git";
    git(&root, &["remote", "set-url", "origin", origin]);
    let machines = [there.pairs()];
    let (ws, mut cx) = page_window(cx, &root, Path::new(""), &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    select(&page, "home-pc", cx);
    keys("enter", cx);
    let card = card(&ws, cx);
    assert_eq!(
        said(&card, cx),
        (
            [
                "Git: found [good]",
                "Claude Code: found [good]",
                "Claude account: anna@example.com [good]",
                "GitHub: cannot fetch this project [left]",
                "Codex: not installed, optional []",
            ]
            .map(str::to_owned)
            .into(),
            "1 thing left".to_owned()
        )
    );
    let row = cx.update(|_, cx| {
        let rows = card.read(cx).rows(glint_l10n::Locale::En).into_iter();
        rows.into_iter().find(|row| row.need == Need::Origin)
    });
    let row = row.expect("the row");
    let advice = row.advice.expect("what to do");
    assert!(
        advice.starts_with("github.com asks for a sign-in."),
        "{advice}"
    );
    assert_eq!(row.command, Some(format!("git ls-remote {origin}")));
    let asked = std::fs::read_to_string(there.home.join("asked")).expect("git ran");
    assert!(asked.contains(&format!("-- {origin} HEAD")), "{asked}");

    let ready = |cx: &mut TestAppContext| {
        cx.update(|cx| card.read(cx).header(glint_l10n::Locale::En)) == "Ready for tasks"
    };
    std::fs::write(there.home.join("key"), "").expect("the key is there");
    click("machine-setup-check", cx);
    until(cx, "it reads it", |cx| ready(cx));
    assert_eq!(
        said(&card, cx).0[3],
        "GitHub: can fetch this project [good]"
    );

    // Without an origin the machine is not asked, though it could not read it.
    std::fs::remove_file(there.home.join("key")).expect("signed out there");
    git(&root, &["remote", "remove", "origin"]);
    keys("escape", cx);
    click("machines-check", cx);
    let card = self::card(&ws, cx);
    let ready = |cx: &mut TestAppContext| {
        cx.update(|cx| card.read(cx).header(glint_l10n::Locale::En)) == "Ready for tasks"
    };
    until(cx, "no origin", |cx| ready(cx));
    assert_eq!(
        said(&card, cx).0[3],
        "GitHub: this project has no origin []"
    );
}

/// New tasks says per machine whether Auto may start them there: it writes `glint.work.runOn`, in
/// which a new machine is not, and which the last machine cannot leave.
#[gpui_kit::test]
fn auto_is_a_switch_per_machine(cx: &mut TestAppContext) {
    let root = project("auto");
    let pc = Pc::new(&root);
    let machines = [pc.entry("pc", "Home PC", 4, "/nonexistent/claude")];
    let (ws, mut cx) = page_window(cx, &root, &pc.ssh, &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    let auto = |id: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let machines = page.read(cx).delegate.machines().iter();
            machines
                .filter(|machine| machine.auto && machine.id == id)
                .count()
                == 1
        })
    };
    assert!(auto("local", cx) && !auto("pc", cx));
    let run_on = |cx: &mut VisualTestContext| user_setting("glint.work.runOn", cx);
    select(&page, "pc", cx);
    click("machines-auto", cx);
    choose_option("Auto may start them here", cx);
    assert_eq!(run_on(cx), Some(json!(["local", "pc"])));
    assert!(auto("pc", cx));
    select(&page, "local", cx);
    click("machines-auto", cx);
    choose_option("Only when I choose it", cx);
    assert_eq!(run_on(cx), Some(json!(["pc"])));
    // The last one stays: Auto needs one machine.
    select(&page, "pc", cx);
    super::common::frame(cx);
    cx.update(|window, _| {
        assert_eq!(window.find("machines-auto").disabled(), Some(true));
    });
}

/// A project that chooses its own machines for Auto dims the switch, and what the page writes goes
/// from the person's own list: a machine that is forgotten leaves it, and the project's machines do
/// not come into it.
#[gpui_kit::test]
fn a_projects_own_list_of_auto(cx: &mut TestAppContext) {
    let root = project("own-auto");
    std::fs::create_dir_all(root.join(".glint")).expect("the project's folder");
    let own = r#"{ "glint.work.runOn": ["old", "third"] }"#;
    std::fs::write(root.join(".glint/settings.json"), own).expect("its settings");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    let entry = |id: &str| pc.entry(id, id, 2, "/nonexistent/claude");
    let machines = [entry("pc"), entry("old"), entry("third")];
    let run_on = r#"["pc", "gone", "local"]"#;
    setup(cx, &settings(&fakes, &pc.ssh, &machines, run_on, ""));
    let (window, ws) = window(cx, &root);
    let mut cx = VisualTestContext::from_window(window, cx);
    let cx = &mut cx;
    cx.update(|window, _| window.activate_window());
    run("glint.machines.show", &ws, cx);
    let page = page(&ws, cx).expect("the page");
    let auto = cx.update(|_, cx| {
        let machines = page.read(cx).delegate.machines().iter();
        let auto = machines.filter(|machine| machine.auto);
        auto.map(|machine| machine.id.clone()).collect::<Vec<_>>()
    });
    assert_eq!(auto, ["old", "third"], "the project's");
    let own = |cx: &mut VisualTestContext| user_setting("glint.work.runOn", cx);
    select(&page, "old", cx);
    super::common::frame(cx);
    cx.update(|window, _| {
        assert_eq!(window.find("machines-auto").disabled(), Some(true));
    });
    click("machines-forget", cx);
    assert_eq!(own(cx), Some(json!(["pc", "gone", "local"])));
    select(&page, "pc", cx);
    click("machines-forget", cx);
    assert_eq!(own(cx), Some(json!(["gone", "local"])));
}

/// Agents at once writes the machine's `maxAgents`, and `glint.work.maxAgents` for this computer.
#[gpui_kit::test]
fn the_limit_is_set_on_the_page(cx: &mut TestAppContext) {
    let root = project("limit");
    let pc = Pc::new(&root);
    let machines = [pc.entry("pc", "Home PC", 4, "/nonexistent/claude")];
    let (ws, mut cx) = page_window(cx, &root, &pc.ssh, &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);
    select(&page, "pc", cx);
    click("machines-limit", cx);
    choose_option("2", cx);
    let machines = user_setting("glint.machines", cx).expect("the machines");
    assert_eq!(machines[0]["maxAgents"], 2);
    assert_eq!(machines[0]["name"], "Home PC", "the rest stays");
    select(&page, "local", cx);
    click("machines-limit", cx);
    choose_option("5", cx);
    assert_eq!(user_setting("glint.work.maxAgents", cx), Some(json!(5)));
    let rows = rows(&page, cx);
    assert!(rows[0].ends_with("0 of 5 agents"), "{rows:?}");
    assert!(rows[1].ends_with("0 of 2 agents"), "{rows:?}");
}

/// Forget… asks when an agent works there, naming the tasks; without one it forgets at once. The
/// machine leaves Auto's list too.
#[gpui_kit::test]
fn forget_names_what_runs_there(cx: &mut TestAppContext) {
    let root = project("forget");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    task(&root, "070-x", "stage: plan", "Fix the caret");
    fakes.chat("070-x", 1, true, None);
    let machines = [
        pc.entry("pc", "Home PC", 2, &fakes.program()),
        pc.entry("old", "Old PC", 2, "/nonexistent/claude"),
    ];
    let run_on = r#"["pc", "local"]"#;
    setup(cx, &settings(&fakes, &pc.ssh, &machines, run_on, ""));
    let (window, ws) = window(cx, &root);
    until(cx, "the chat there", |cx| {
        chat_machine(cx, &ws, 70).as_deref() == Some("Home PC")
    });
    let mut cx = VisualTestContext::from_window(window, cx);
    let cx = &mut cx;
    cx.update(|window, _| window.activate_window());
    run("glint.machines.show", &ws, cx);
    let page = page(&ws, cx).expect("the page");
    assert!(rows(&page, cx)[1].ends_with("1 of 2 agents"));
    let question =
        |cx: &mut VisualTestContext| cx.update(|_, cx| page.read(cx).delegate.forget_question());
    let names = |cx: &mut VisualTestContext| {
        let machines = user_setting("glint.machines", cx).expect("the machines");
        let names = machines.as_array().expect("a list").iter();
        names
            .map(|machine| machine["name"].as_str().expect("a name").to_owned())
            .collect::<Vec<_>>()
    };
    select(&page, "pc", cx);
    click("machines-forget", cx);
    assert!(question(cx).expect("it asks").contains("Fix the caret"));
    click("machines-forget-no", cx);
    assert_eq!(question(cx), None);
    click("machines-forget", cx);
    keys("escape", cx);
    assert_eq!(question(cx), None);
    assert!(
        cx.update(|_, cx| ws.read(cx).machines_page().is_some()),
        "the page stays"
    );
    assert_eq!(names(cx), ["Home PC", "Old PC"]);

    select(&page, "old", cx);
    click("machines-forget", cx);
    assert_eq!(names(cx), ["Home PC"]);

    select(&page, "pc", cx);
    click("machines-forget", cx);
    click("machines-forget-yes", cx);
    assert!(names(cx).is_empty());
    assert_eq!(user_setting("glint.work.runOn", cx), Some(json!(["local"])));
    fakes.go("070-x", 1);
}

/// Takes the sign-in that the list shows to its end: its page, then the page's code.
fn signs_in(card: &Entity<SetupCard>, cx: &mut VisualTestContext) {
    let step = |cx: &mut TestAppContext| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup.signing_in.map(|(_, step)| step)
    };
    until(cx, "its page", |cx| {
        matches!(step(cx), Some(SignInStep::Page { .. }))
    });
    typed("the-code", cx);
    keys("enter", cx);
    until(cx, "signed in", |cx| step(cx).is_none());
}

/// The pass, a sign-in and an installer send nothing that signs this computer in: not its agents'
/// accounts, not a key of its environment, not the password in the project's `origin`.
#[gpui_kit::test]
fn nothing_secret_is_sent(cx: &mut TestAppContext) {
    let root = project("sent");
    let data = work_runner::world().join("claude/.credentials.json");
    std::fs::write(data, r#"{"accessToken": "secret-token"}"#).expect("an account here");
    // SAFETY: this test is a process of its own, and nothing of it runs yet.
    unsafe {
        std::env::set_var("ANTHROPIC_API_KEY", "secret-key");
        std::env::set_var("GITHUB_TOKEN", "secret-github");
    }
    let origin = "https://anna:secret-password@github.com/anna/notes.git";
    git(&root, &["remote", "set-url", "origin", origin]);
    let pc = Pc::new(&root);
    let there = root.with_extension("claude-there");
    program(&there, &claude(&pc.home));
    // git there writes down what it is asked, and fetches nothing.
    let bin = pc.home.join("bin");
    program(&bin.join("git"), "echo 'git version 2.50.0'");
    let ssh = pc.ssh.with_file_name("ssh-with-git");
    program(
        &ssh,
        &format!(
            "PATH='{}':\"$PATH\" exec '{}' \"$@\"",
            bin.display(),
            pc.ssh.display()
        ),
    );
    // A computer paired by code, whose programs write down what they are asked too.
    let paired = There::new("Office PC");
    let written = |name: &str, does: &str| {
        let asked = paired.home.join("asked");
        std::fs::remove_file(paired.home.join("bin").join(name)).ok();
        paired.installs(
            name,
            &format!("echo \"{name} $*\" >> '{}'\n{does}", asked.display()),
        );
    };
    written("sh", "exec /bin/sh \"$@\"");
    written("git", "echo 'git version 2.50.0'");
    written("claude", &claude(&paired.home));
    written("npm", "echo 'added 1 package'");
    let machines = [
        pc.entry("pc", "Home PC", 4, &there.display().to_string()),
        paired.pairs(),
    ];
    let (ws, mut cx) = page_window(cx, &root, &ssh, &machines, "");
    let cx = &mut cx;
    let page = open_page(&ws, cx);

    select(&page, "office-pc", cx);
    keys("enter", cx);
    let card = self::card(&ws, cx);
    click("machine-setup-install-codex", cx);
    until(cx, "the installer's end", |cx| {
        let setup = cx.update(|cx| card.read(cx).setup().clone());
        setup
            .installing
            .is_some_and(|install| install.failed.is_some())
    });
    click("machine-setup-sign-in-claude", cx);
    signs_in(&card, cx);
    keys("escape", cx);

    select(&page, "pc", cx);
    keys("enter", cx);
    let card = self::card(&ws, cx);
    click("machine-setup-sign-in-claude", cx);
    signs_in(&card, cx);

    let asked = std::fs::read_to_string(paired.home.join("asked")).expect("programs ran there");
    assert!(asked.contains("npm install"), "{asked}");
    for sent in [pc.log().join("\n"), asked] {
        assert!(
            sent.contains("ls-remote"),
            "it was asked for origin: {sent}"
        );
        assert!(sent.contains("auth login"), "{sent}");
        assert!(!sent.contains("secret"), "{sent}");
    }
    let mut folders = vec![pc.home, paired.home.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder there") {
            let path = entry.expect("an entry").path();
            if path.is_symlink() {
                // One of this computer's own tools.
            } else if path.is_dir() {
                folders.push(path);
            } else {
                let text = std::fs::read(&path).expect("a file there");
                let text = String::from_utf8_lossy(&text);
                assert!(!text.contains("secret"), "{}: {text}", path.display());
            }
        }
    }
}
