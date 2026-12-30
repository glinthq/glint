//! Tasks on another machine in a project window: where the runner places them, the worktree and the
//! chat there, the task file's sync, the push and the merge, and a lost machine.
//!
//! The other machine is a folder of the test's, reached through a stand-in `ssh`
//! ([`glint_platform::remote::stand_in_ssh`]) that runs each command line with `/bin/sh` in
//! it. The agents are the runner tests' stand-in CLIs ([`Fakes`]): one wrapper is Claude Code's
//! program here and there. The project's `origin` is a bare repository of the test's.
#![cfg(unix)]

extern crate gpui_kit as gpui;

use std::cell::Cell;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_app::workspace::work_asks::*;
use glint_pickers::machines::{self, Refusal};
use glint_platform::Platform;
use glint_settings::settings::MachineSettings;
use glint_settings::settings::worktree_setup::WorktreeCommands;
use glint_tasks::Stage;
use glint_tasks::fix::Step;
use glint_tasks::runner::Wait;
use glint_work_ui::{RunNote, WorkEvent};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};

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

/// The Machines part shows each machine's state and limit, what it lacks, and the selected
/// profile's account there; a profile signs in there from the machine's row.
#[gpui_kit::test]
fn the_machines_part_says_what_each_machine_has(cx: &mut TestAppContext) {
    let root = project("part");
    let fakes = Fakes::new(&root);
    let pc = Pc::new(&root);
    // `auth status` says the profile whose folder there has an `account` file is signed in as
    // what it holds; `auth login` prints its page and waits.
    let claude = root.with_extension("claude-auth");
    program(
        &claude,
        r#"case "$1 $2" in
'auth status') if [ -f "$CLAUDE_CONFIG_DIR/account" ]; then printf '{"loggedIn":true,"authMethod":"claude.ai","email":"%s"}\n' "$(cat "$CLAUDE_CONFIG_DIR/account")"; else echo '{"loggedIn":false}'; fi ;;
'auth login') echo 'visit: https://claude.ai/oauth?x=1'; read code ;;
*) echo '2.1.0 (Claude Code)' ;;
esac"#,
    );
    let profiles = pc.folder().join(".glint-profiles");
    std::fs::create_dir_all(profiles.join("work")).expect("the profile's folder there");
    std::fs::write(profiles.join("work/account"), "anna@example.com").expect("signed in");
    let claude = claude.display().to_string();
    let machines = [
        pc.entry("pc", "Home PC", 4, &claude),
        pc.entry("laptop", "Laptop", 1, &claude),
        pc.entry("old", "Old PC", 1, "/nonexistent/claude")
            .replace('}', r#", "codexPath": "/nonexistent/codex"}"#),
    ];
    setup(
        cx,
        &settings(
            &fakes,
            &pc.ssh_without_a_laptop(),
            &machines,
            r#"["local"]"#,
            r#", "glint.agent.profiles": [{"id": "work", "name": "Claude · work", "agent": "claude"},
                                          {"id": "home", "agent": "claude"}]"#,
        ),
    );
    let (window, ws) = window(cx, &root);
    cx.update_window(window, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_profiles(window, cx))
    })
    .expect("the window");
    let picker = cx
        .update(|cx| ws.read(cx).profiles_picker())
        .expect("the page");
    cx.update(|cx| picker.update(cx, |picker, _| picker.delegate.select("work")));
    let rows = |cx: &mut TestAppContext| cx.update(|cx| picker.read(cx).delegate.machine_rows());
    until(cx, "each machine checked", |cx| {
        rows(cx).iter().all(|(_, state, ..)| {
            ["Online", "Unreachable", "Not set up"]
                .iter()
                .any(|word| state.starts_with(word))
        })
    });
    let said: Vec<String> = rows(cx)
        .iter()
        .map(|(name, state, limit, account)| format!("{name}: {state}, {limit}, {account}"))
        .collect();
    let system = match Platform::native() {
        Platform::Mac => "macOS",
        Platform::Windows => "Windows",
        Platform::Linux => "Linux",
    };
    assert_eq!(
        said,
        [
            format!("Home PC: Online · {system}, limit 4, anna@example.com"),
            "Laptop: Unreachable: ssh: connect to host laptop port 22: Connection timed out, limit 1, —".into(),
            "Old PC: Not set up: Claude Code, Codex missing, limit 1, Not installed".into(),
        ]
    );

    // A profile signed out there signs in from the machine's row, after Check.
    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.delegate.select("home");
            cx.notify();
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("machine-action", 1_usize), cx);
    })
    .expect("the window");
    until(cx, "the sign-in there", |cx| {
        cx.update(|cx| {
            ws.read(cx)
                .items_of::<glint_tabs::items::tools::AgentItem>(cx)
                .iter()
                .any(|item| {
                    let view = item.read(cx).tool().read(cx);
                    view.machine_name() == Some("Home PC") && view.is_signing_in()
                })
        })
    });
    let home = profiles.join("home").display().to_string();
    until(cx, "auth login ran there", |_| {
        pc.log()
            .iter()
            .any(|line| line.contains("auth login --claudeai") && line.contains(&home))
    });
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
/// command, exit code and output, and the fixer opens there, in that folder. (Only tasks in
/// `task.md` go to another machine until PC sync, so the record is the runner's; `run.failed` in
/// `task.json` is checked in `work_fix`.)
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
