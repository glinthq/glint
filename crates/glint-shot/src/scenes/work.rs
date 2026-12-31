//! The Work tool: tasks, the board, the runner, reviews and New Task.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_base::tools::ToolId;
use glint_work::host::work_asks::*;
use glint_work_ui::places::{Load, Says};
use gpui_kit::{App, px};

use super::usage::PROFILE_SETTINGS;
use crate::demo::{Demo, git};
use crate::scene::{Scene, Step, click_on, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &[
    "work-panel-overview",
    // Whose turn on the board, the List and the Work tool.
    "work-board-turn",
    "work-board-stopped",
    "work-board-broken-task",
    "work-list-turn",
    "work-tool-queue",
    "work-roles-profiles",
    "work-new-task-stage",
    "work-new-task-where",
    "work-new-task-where-list",
    // A task that works in rounds.
    "work-loop-board",
    "work-loop-off",
    "work-loop-filled",
    "work-loop-rounds",
    "work-loop-stopped",
    "work-loop-narrow",
];

/// The scenes of this file.
pub(crate) fn scenes(_demo: &Demo) -> Vec<Scene> {
    let mut scenes = Vec::new();
    // The Work tool and the task panel, each on a fresh copy of the demo project with tasks in
    // every stage, so no other scene shows them.
    for (name, shot, locale) in [
        ("work-list", WorkShot::List, glint_l10n::Locale::En),
        (
            "work-panel-overview",
            WorkShot::Overview,
            glint_l10n::Locale::En,
        ),
        ("work-panel-spec", WorkShot::Spec, glint_l10n::Locale::En),
        (
            "work-panel-changes",
            WorkShot::Changes,
            glint_l10n::Locale::En,
        ),
        ("work-empty", WorkShot::Empty, glint_l10n::Locale::En),
        (
            "work-panel-not-a-task",
            WorkShot::NotATask,
            glint_l10n::Locale::En,
        ),
        ("ru-work-list", WorkShot::List, glint_l10n::Locale::Ru),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, work_steps(shot))
        });
    }
    // The board and New Task, on the same tasks.
    for (name, shot, locale) in [
        (
            "work-board-stopped",
            BoardShot::Finished,
            glint_l10n::Locale::En,
        ),
        (
            "work-board-broken-task",
            BoardShot::Broken,
            glint_l10n::Locale::En,
        ),
        ("work-board", BoardShot::Board, glint_l10n::Locale::En),
        ("work-board-list", BoardShot::List, glint_l10n::Locale::En),
        ("work-board-drag", BoardShot::Drag, glint_l10n::Locale::En),
        (
            "work-board-filter",
            BoardShot::Filter,
            glint_l10n::Locale::En,
        ),
        ("work-new-task", BoardShot::NewTask, glint_l10n::Locale::En),
        ("work-board-empty", BoardShot::Empty, glint_l10n::Locale::En),
        ("ru-work-board", BoardShot::Board, glint_l10n::Locale::Ru),
        (
            "work-board-finished",
            BoardShot::Finished,
            glint_l10n::Locale::En,
        ),
        (
            "work-board-finished-list",
            BoardShot::FinishedList,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-board-finished",
            BoardShot::Finished,
            glint_l10n::Locale::Ru,
        ),
        // Whose turn on the board, the List and the Work tool.
        ("work-board-turn", BoardShot::Turn, glint_l10n::Locale::En),
        (
            "work-list-turn",
            BoardShot::TurnList,
            glint_l10n::Locale::En,
        ),
        (
            "work-tool-queue",
            BoardShot::ToolQueue,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-board-turn",
            BoardShot::Turn,
            glint_l10n::Locale::Ru,
        ),
    ] {
        // Its board is checked at 1280 px, where nothing may clip.
        let width = if matches!(shot, BoardShot::Turn | BoardShot::TurnList)
            && locale == glint_l10n::Locale::En
        {
            1280.
        } else {
            1440.
        };
        scenes.push(Scene {
            fresh: true,
            locale,
            width,
            ..scene(name, board_steps(shot))
        });
    }
    // The runner and its gates, on the same tasks, the runner held and its state given.
    for (name, shot, locale) in [
        (
            "work-runner-board",
            RunnerShot::Board,
            glint_l10n::Locale::En,
        ),
        (
            "work-gate-plan",
            RunnerShot::PlanGate,
            glint_l10n::Locale::En,
        ),
        ("work-review", RunnerShot::Review, glint_l10n::Locale::En),
        (
            "work-review-waiting",
            RunnerShot::ReviewWaiting,
            glint_l10n::Locale::En,
        ),
        ("work-status-bar", RunnerShot::Board, glint_l10n::Locale::En),
        (
            "ru-work-gate-plan",
            RunnerShot::PlanGate,
            glint_l10n::Locale::Ru,
        ),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, runner_steps(shot))
        });
    }
    // A failed step and its fixer, on the same tasks, the runner held.
    for (name, shot, locale) in [
        ("work-board-fixing", FixShot::Fixing, glint_l10n::Locale::En),
        (
            "work-board-failed-ask",
            FixShot::Offered,
            glint_l10n::Locale::En,
        ),
        ("work-panel-failed", FixShot::Panel, glint_l10n::Locale::En),
        (
            "work-panel-couldnt-fix",
            FixShot::CouldntFix,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-panel-failed",
            FixShot::Panel,
            glint_l10n::Locale::Ru,
        ),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, fix_steps(shot))
        });
    }
    // A done task's worktree: why it stayed, the two cards, and the notifications.
    for (name, shot, locale) in [
        (
            "work-worktree-kept",
            CleanupShot::Kept,
            glint_l10n::Locale::En,
        ),
        (
            "work-worktree-asking",
            CleanupShot::Asking,
            glint_l10n::Locale::En,
        ),
        (
            "work-worktree-cleanup-failed",
            CleanupShot::CleanupFailed,
            glint_l10n::Locale::En,
        ),
        (
            "work-worktree-removed",
            CleanupShot::Removed,
            glint_l10n::Locale::En,
        ),
        (
            "work-remove-done-summary",
            CleanupShot::Summary,
            glint_l10n::Locale::En,
        ),
        (
            "work-remove-done-kept",
            CleanupShot::KeptList,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-worktree-kept",
            CleanupShot::Kept,
            glint_l10n::Locale::Ru,
        ),
        (
            "ru-work-remove-done-summary",
            CleanupShot::Summary,
            glint_l10n::Locale::Ru,
        ),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, cleanup_steps(shot))
        });
    }
    // Templates and their runs, on the same tasks, the runner held and the clock set.
    for (name, panel, locale) in [
        ("work-schedule-board", false, glint_l10n::Locale::En),
        ("work-schedule-panel", true, glint_l10n::Locale::En),
        ("ru-work-schedule-panel", true, glint_l10n::Locale::Ru),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, schedule_steps(panel))
        });
    }
    // Tasks that work in rounds until a check passes, the runner held.
    for (name, shot, locale) in [
        ("work-loop-board", LoopShot::Board, glint_l10n::Locale::En),
        ("work-loop-off", LoopShot::Off, glint_l10n::Locale::En),
        ("work-loop-filled", LoopShot::Filled, glint_l10n::Locale::En),
        ("work-loop-rounds", LoopShot::Rounds, glint_l10n::Locale::En),
        (
            "work-loop-stopped",
            LoopShot::Stopped,
            glint_l10n::Locale::En,
        ),
        ("work-loop-narrow", LoopShot::Narrow, glint_l10n::Locale::En),
        (
            "ru-work-loop-board",
            LoopShot::Board,
            glint_l10n::Locale::Ru,
        ),
        (
            "ru-work-loop-stopped",
            LoopShot::Stopped,
            glint_l10n::Locale::Ru,
        ),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, loop_steps(shot))
        });
    }
    // New Task from text, the roles and the reviewer, on the same tasks.
    for (name, shot, locale) in [
        (
            "work-new-task-text",
            RolesShot::NewTaskText,
            glint_l10n::Locale::En,
        ),
        (
            "work-new-task-attachments",
            RolesShot::NewTaskAttachments,
            glint_l10n::Locale::En,
        ),
        (
            "work-new-task-assembling",
            RolesShot::NewTaskAssembling,
            glint_l10n::Locale::En,
        ),
        (
            "work-new-task-form",
            RolesShot::NewTaskForm,
            glint_l10n::Locale::En,
        ),
        ("work-roles", RolesShot::Roles, glint_l10n::Locale::En),
        (
            "work-roles-profiles",
            RolesShot::RolesProfiles,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-roles-profiles",
            RolesShot::RolesProfiles,
            glint_l10n::Locale::Ru,
        ),
        ("work-reviewer", RolesShot::Reviewer, glint_l10n::Locale::En),
        (
            "work-sent-back",
            RolesShot::SentBack,
            glint_l10n::Locale::En,
        ),
        // The open task, the owner's turn and an agent's.
        (
            "work-task-needs-you",
            RolesShot::TaskNeedsYou,
            glint_l10n::Locale::En,
        ),
        (
            "work-task-agent",
            RolesShot::TaskAgent,
            glint_l10n::Locale::En,
        ),
        (
            "ru-work-task-needs-you",
            RolesShot::TaskNeedsYou,
            glint_l10n::Locale::Ru,
        ),
        (
            "ru-work-new-task-form",
            RolesShot::NewTaskForm,
            glint_l10n::Locale::Ru,
        ),
        (
            "ru-work-new-task-assembling",
            RolesShot::NewTaskAssembling,
            glint_l10n::Locale::Ru,
        ),
    ] {
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, roles_steps(shot))
        });
    }
    // A list to choose from, open over the row it chooses.
    let mut stage = roles_steps(RolesShot::NewTaskForm);
    stage.push(step(|_, _, _| {}));
    stage.push(click_on("new-task-stage"));
    scenes.push(Scene {
        fresh: true,
        ..scene("work-new-task-stage", stage)
    });
    // With a PC set up: Auto says which machine it would take now, and the list of them.
    for (name, open, locale) in [
        ("work-new-task-where", false, glint_l10n::Locale::En),
        ("work-new-task-where-list", true, glint_l10n::Locale::En),
        ("ru-work-new-task-where-list", true, glint_l10n::Locale::Ru),
    ] {
        let mut steps = vec![step(|_, _, cx| {
            glint_base::config::set_user_settings_text(super::machines::MACHINE_SETTINGS, cx);
        })];
        steps.extend(roles_steps(RolesShot::NewTaskForm));
        steps.push(step(|ws, _, cx| {
            let load = |busy, limit| Says::Room(Load { busy, limit });
            let auto = vec![("pc".into(), load(0, 4)), ("local".into(), load(1, 2))];
            if let Some(dialog) = ws.new_task_dialog().cloned() {
                dialog.update(cx, |dialog, cx| dialog.set_auto(auto, cx));
            }
        }));
        if open {
            steps.extend([click_on("new-task-where"), step(|_, _, _| {})]);
        }
        scenes.push(Scene {
            fresh: true,
            locale,
            ..scene(name, steps)
        });
    }
    let mut reviewer = roles_steps(RolesShot::RolesProfiles);
    reviewer.extend([step(|_, _, _| {}), click_on("task-role-review")]);
    reviewer.push(step(|_, _, _| {}));
    scenes.push(Scene {
        fresh: true,
        ..scene("work-roles-profiles-list", reviewer)
    });
    scenes
}

/// What a Work scene shows.
#[derive(Clone, Copy, PartialEq)]
enum WorkShot {
    List,
    Overview,
    Spec,
    Changes,
    Empty,
    NotATask,
}

/// Tasks in every stage in the demo project at `root`: 066 taken into a worktree, with a
/// branch that changes files, research and a spec; 067 with a plan ready; 065 in review.
pub(crate) fn make_work_tasks(root: &Path) -> std::io::Result<()> {
    let task = |name: &str, front: &str, title: &str, body: &str| -> std::io::Result<PathBuf> {
        let dir = root.join("tasks").join(name);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("task.md"),
            format!("---\n{front}\ncreated: 2026-12-14\n---\n# {title}\n\n{body}\n"),
        )?;
        Ok(dir)
    };
    task(
        "064-shadcn-remainder",
        // Moved to Done today, so the board's strip counts it this week.
        &format!("stage: done\ndone: {}", glint_tasks::format::today()),
        "Shadcn remainder",
        "",
    )?;
    task("065-task-format", "stage: review", "Task format", "")?;
    let work = task(
        "066-work-tool",
        "stage: plan\nagent: claude\nowns: [crates/glint-tools/src/work/, crates/glint-app/src/workspace/work.rs]",
        "Work tool and task panel",
        "The project's tasks beside Files and Git, and the task of the tab in front on the right.\n\n\
         ## Decisions\n\n1. Work is the third tab of the left island; Files stays in front.\n\
         2. The panel follows the tab in front, as Structure does.\n\n\
         ## Pain points\n\n- 2026-12-13: The index read every worktree twice; it reads each once now.\n\
         - 2026-12-14: A refresh lost the selection; rows are kept by their folder.\n\n\
         ## Open questions\n\n- Should Done tasks leave the list after a week?",
    )?;
    std::fs::write(
        work.join("research.md"),
        "# Research\n\nLinear's Workbench lists tasks with their chats; Backlog.md keeps tasks as files.\n",
    )?;
    std::fs::write(
        work.join("spec.md"),
        "# Work tool and task panel\n\n## Behavior\n\nThe list, from the top: tasks that need you, tasks being worked on, the rest.\n",
    )?;
    task(
        "067-board",
        "stage: plan\nready: true",
        "Board and New Task",
        "",
    )?;
    task("068-runner", "stage: in-progress", "Runner and gates", "")?;
    task(
        "069-import-specs",
        "stage: inbox",
        "Import specs as tasks",
        "",
    )?;
    task(
        "070-github-issues",
        "stage: inbox",
        "GitHub issues as tasks",
        "",
    )?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Tasks"])?;
    // 066 is taken: its copy in its worktree is the live one, and its branch changes code.
    let worktree = root.join(".glint/worktrees/066-work-tool");
    git(
        root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "glint/066-work-tool",
            &worktree.display().to_string(),
        ],
    )?;
    let taken = worktree.join("tasks/066-work-tool/task.md");
    let text = std::fs::read_to_string(&taken)?;
    let front = "stage: in-progress\nbranch: glint/066-work-tool";
    std::fs::write(&taken, text.replacen("stage: plan", front, 1))?;
    git(
        &worktree,
        &["commit", "-q", "-am", "Work: 066 to in-progress"],
    )?;
    let code = worktree.join("crates/glint-tools/src/work");
    std::fs::create_dir_all(&code)?;
    std::fs::write(
        code.join("list.rs"),
        "//! The Work tool's list.\n\npub fn lines() -> Vec<String> {\n    Vec::new()\n}\n",
    )?;
    std::fs::write(
        code.join("panel.rs"),
        "//! The task panel.\n\npub struct Overview;\n",
    )?;
    git(&worktree, &["add", "-A"])?;
    git(
        &worktree,
        &["commit", "-q", "-m", "Work: the list and the panel"],
    )?;
    Ok(())
}

/// What a runner scene shows.
#[derive(Clone, Copy, PartialEq)]
enum RunnerShot {
    /// The board: 067 at the plan gate, 068 queued after it, 066 stopped; two agents at
    /// work in the status bar.
    Board,
    /// The panel on 067, its plan ready to approve.
    PlanGate,
    /// The panel on 065 in review: its pull request, a finding, Ready to merge.
    Review,
    /// The same, its merge waiting for the checks.
    ReviewWaiting,
}

/// The steps of a runner scene: the demo tasks, the runner held with its state given.
fn runner_steps(shot: RunnerShot) -> Vec<Step> {
    use glint_work_ui::gates::{PullRequestInfo, PullRequestState, ReviewFinding};
    use glint_work_ui::{MergeProgress, ReviewData, RunNote};
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_work_tasks(&root) {
            eprintln!("work tasks: {err}");
        }
        ws.pause_runner();
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        if shot == RunnerShot::Board {
            ws.open_board(window, cx);
        }
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        let runs = std::collections::HashMap::from([
            (68, RunNote::Queued(glint_tasks::runner::Wait::After(67))),
            (66, RunNote::Stopped),
        ]);
        let merge = if shot == RunnerShot::ReviewWaiting {
            MergeProgress::WhenReady
        } else {
            MergeProgress::Idle
        };
        let reviews = std::collections::HashMap::from([(
            65,
            ReviewData {
                pull_request: Some(PullRequestInfo {
                    number: 30,
                    url: "https://github.com/glinthq/glint/pull/30".into(),
                    state: PullRequestState::Open,
                }),
                findings: vec![ReviewFinding {
                    title: "A task folder without task.md is skipped silently".into(),
                    place: "crates/glint-tasks/src/index.rs:212".into(),
                    open: true,
                }],
                merge,
                // These scenes show review without the reviewer agent.
                reviewer: None,
            },
        )]);
        ws.show_runner_state(runs, reviews, (2, 2), cx);
        let file = match shot {
            RunnerShot::Board => None,
            RunnerShot::PlanGate => Some(root.join("tasks/067-board/task.md")),
            RunnerShot::Review | RunnerShot::ReviewWaiting => {
                Some(root.join("tasks/065-task-format/task.md"))
            }
        };
        if let Some(file) = file {
            ws.open_path(&file, OpenMode::Permanent, None, window, cx);
        }
    }));
    steps.push(step(|_, _, _| {}));
    steps
}

/// What a scene of a task that works in rounds shows.
#[derive(Clone, Copy, PartialEq)]
enum LoopShot {
    /// The board: 081 in its seventh round, 082 being checked, 083 stopped by itself, 084
    /// paused after a restart.
    Board,
    /// The panel on 085: the Loop part, closed.
    Off,
    /// The same, open, its command and rounds typed.
    Filled,
    /// The panel on 081: seven rounds, the last at work.
    Rounds,
    /// The panel on 083: no progress in three rounds.
    Stopped,
    /// The panel on 083 at 280px.
    Narrow,
}

/// The tasks of the loop scenes: `task.json` tasks in progress, four of them in rounds.
fn make_loop_tasks(root: &Path) -> anyhow::Result<()> {
    let ago =
        |minutes: i64| (chrono::Local::now() - chrono::TimeDelta::minutes(minutes)).to_rfc3339();
    let stuck = serde_json::json!({ "kind": "no-progress", "rounds": 3 });
    let none = serde_json::Value::Null;
    for (number, slug, title, check, state, why, rounds) in [
        (
            81,
            "clippy-warnings",
            "Clear every Clippy warning",
            "cargo clippy --all-targets -- -D warnings",
            "running",
            &none,
            7,
        ),
        (
            82,
            "parser-coverage",
            "Cover the parser with tests",
            "cargo llvm-cov --fail-under-lines 90",
            "running",
            &none,
            7,
        ),
        (
            83,
            "faster-start",
            "Open a window in 200 ms",
            "cargo perf-test -p glint-app",
            "stopped",
            &stuck,
            7,
        ),
        (
            84,
            "new-git-api",
            "Move to the new git API",
            "cargo nextest run -p glint-project",
            "running",
            &none,
            3,
        ),
        (
            85,
            "typed-errors",
            "Typed errors everywhere",
            "",
            "",
            &none,
            0,
        ),
    ] {
        let dir = root.join("tasks").join(format!("{number:03}-{slug}"));
        std::fs::create_dir_all(&dir)?;
        glint_tasks::json::create(
            &dir,
            number,
            &format!("---\nstage: in-progress\nautostart: true\n---\n# {title}"),
            None,
        )?;
        if check.is_empty() {
            continue;
        }
        let log: Vec<serde_json::Value> = (1..=rounds)
            .map(|n: i64| {
                let from = (rounds - n) * 18 + 15;
                let now = n == rounds && number == 81;
                let left = 41 - n.min(4) * 6;
                let mut round = serde_json::json!({
                    "n": n, "chat": format!("c-{n}"), "started": ago(from), "commits": 0
                });
                if !now {
                    round["ended"] = ago(from - 14).into();
                    round["commits"] = (if n > 4 && number == 83 { 0 } else { n % 3 + 1 }).into();
                    round["exit"] = 101.into();
                    round["last"] = match number {
                        83 => "open_window: 312 ms, the limit is 200 ms".to_owned(),
                        84 => format!("{left} tests failed, 214 passed"),
                        _ => format!(
                            "error: could not compile `glint-tools` due to {left} previous errors"
                        ),
                    }
                    .into();
                    round["progress"] = (n <= 4 || number != 83).into();
                }
                round
            })
            .collect();
        glint_tasks::json::update(&dir, |document| {
            document["loop"] = serde_json::json!({
                "check": check, "rounds": 20, "state": state, "why": why, "log": log
            });
            document["chats"] = (1..=rounds)
                .map(|n| {
                    serde_json::json!({
                        "id": format!("c-{n}"), "agent": "claude", "role": "builder",
                        "session": format!("round-{number}-{n}")
                    })
                })
                .collect();
            Ok(())
        })?;
    }
    Ok(())
}

/// The chats of the rounds of task `number`, the seventh at work when `works`.
fn round_chats(
    root: &Path,
    number: u32,
    works: bool,
) -> Vec<glint_agent_ui::agent::chats_list::Row> {
    use glint_agent_ui::agent::chats_list::{Row, State};
    (1..=7)
        .map(|n| {
            let id = format!("round-{number}-{n}");
            let minutes = (7 - n) * 18 + 1;
            let summary = glint_agent::history::SessionSummary {
                title: id.clone(),
                modified: std::time::SystemTime::now() - Duration::from_secs(minutes * 60),
                path: root.join(format!("{id}.jsonl")),
                id,
                agent: glint_agent::Agent::Claude,
                folder: root.to_path_buf(),
                branch: None,
                profile: None,
                machine: None,
            };
            let mut row = Row::past(&summary, root);
            if works && n == 7 {
                row.state = Some(State::Working);
                row.working_since =
                    Some(std::time::SystemTime::now() - Duration::from_secs(15 * 60));
            }
            row
        })
        .collect()
}

/// The steps of a loop scene.
fn loop_steps(shot: LoopShot) -> Vec<Step> {
    use glint_work_ui::LoopNote;
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_loop_tasks(&root) {
            eprintln!("loop tasks: {err}");
        }
        // A check runs commands, so a folder has loops only once it is trusted.
        glint_app::app::trust_folder(&root, cx);
        ws.pause_runner();
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        ws.open_board(window, cx);
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let number = match shot {
            LoopShot::Board | LoopShot::Rounds => 81,
            LoopShot::Off | LoopShot::Filled => 85,
            LoopShot::Stopped | LoopShot::Narrow => 83,
        };
        ws.show_task(number, window, cx);
        ws.show_loops(
            std::collections::HashMap::from([
                (81, LoopNote::Working),
                (82, LoopNote::Checking),
                (84, LoopNote::Paused),
            ]),
            cx,
        );
        if shot == LoopShot::Narrow {
            ws.set_dock_size(glint_base::tools::Dock::Right, 280., cx);
        }
        if shot == LoopShot::Filled {
            for item in ws.items_of::<glint_tabs::items::work::TaskItem>(cx) {
                let panel = item.read(cx).panel().clone();
                panel.update(cx, |panel, cx| {
                    panel.open_loop(window, cx);
                    panel.type_loop(
                        "cargo clippy --all-targets -- -D warnings",
                        "20",
                        window,
                        cx,
                    );
                });
            }
        }
    }));
    // After the window's own word on the task: its rounds' chats, and the worktree they work in.
    if let Some(number) = match shot {
        LoopShot::Board | LoopShot::Rounds => Some(81),
        LoopShot::Stopped | LoopShot::Narrow => Some(83),
        LoopShot::Off | LoopShot::Filled => None,
    } {
        steps.push(step(|_, _, _| {}));
        steps.push(step(move |ws, _, cx| {
            if let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) {
                let chats = round_chats(&root, number, number == 81);
                for item in ws.items_of::<glint_tabs::items::work::TaskItem>(cx) {
                    let panel = item.read(cx).panel().clone();
                    panel.update(cx, |panel, cx| {
                        let mut entry = panel.task().cloned();
                        // The rounds work in the task's worktree, and Check Now runs there.
                        if let Some(entry) = &mut entry {
                            entry.branch = Some(glint_work_ui::BranchInfo {
                                worktree: Some(root.clone()),
                                ..Default::default()
                            });
                        }
                        panel.set_task(entry, chats.clone(), cx);
                    });
                }
            }
        }));
    }
    steps.push(step(|_, _, _| {}));
    steps
}

/// What a scene of a failed step shows.
#[derive(Clone, Copy, PartialEq)]
enum FixShot {
    /// The board: 068's clone on the PC failed and its fixer works on it.
    Fixing,
    /// The board: the same failure with `glint.work.fixer: ask`, Fix… on the card.
    Offered,
    /// The panel on 068: the failure block, its output folded to its last lines, Fix….
    Panel,
    /// The panel on 068: its fixer stopped without a retry.
    CouldntFix,
}

/// The failure of the fixer's scenes: a clone on a paired PC that does not know github.com.
fn scene_failure() -> glint_tasks::fix::Failure {
    let mut output: Vec<String> = (1..=8)
        .map(|n| format!("debug1: Reading configuration data line {n}"))
        .collect();
    output.extend([
        "Cloning into 'app'...".to_owned(),
        "No ED25519 host key is known for github.com and you have requested strict checking."
            .to_owned(),
        "Host key verification failed.".to_owned(),
        "fatal: Could not read from remote repository.".to_owned(),
        String::new(),
        "Please make sure you have the correct access rights".to_owned(),
        "and the repository exists.".to_owned(),
    ]);
    glint_tasks::fix::Failure::new(
        glint_tasks::fix::Step::Clone,
        "home-pc",
        "D:\\work",
        "git clone -- git@github.com:example/app.git app",
        &output.join("\n"),
        Some(128),
    )
    .named("Home PC")
}

/// The steps of a fixer scene: the demo tasks, the runner held with 068's failure given.
fn fix_steps(shot: FixShot) -> Vec<Step> {
    use glint_work_ui::{FixNote, RunNote};
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_work_tasks(&root) {
            eprintln!("work tasks: {err}");
        }
        ws.pause_runner();
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        if matches!(shot, FixShot::Fixing | FixShot::Offered) {
            ws.open_board(window, cx);
        }
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        let failure = scene_failure();
        let locale = glint_ui::locale(cx);
        let runs = std::collections::HashMap::from([(
            68,
            RunNote::Failed(glint_work_ui::fix_summary(&failure, locale)),
        )]);
        ws.show_runner_state(runs, std::collections::HashMap::new(), (1, 2), cx);
        let note = match shot {
            FixShot::Fixing => FixNote::Fixing(Box::new(failure)),
            FixShot::Offered | FixShot::Panel => FixNote::Offered(Box::new(failure)),
            FixShot::CouldntFix => FixNote::CouldntFix(Box::new(failure)),
        };
        ws.show_fix_notes(std::collections::HashMap::from([(68, note)]), cx);
        if matches!(shot, FixShot::Panel | FixShot::CouldntFix) {
            let file = root.join("tasks/068-runner/task.md");
            ws.open_path(&file, OpenMode::Permanent, None, window, cx);
        }
    }));
    steps.push(step(|_, _, _| {}));
    steps
}

/// What a scene of a done task's worktree shows.
#[derive(Clone, Copy, PartialEq)]
enum CleanupShot {
    /// The Overview's line of a worktree with work that is not committed.
    Kept,
    /// The question before such a worktree goes.
    Asking,
    /// A cleanup command failed.
    CleanupFailed,
    /// The notification with Undo.
    Removed,
    /// What "Remove Done Worktrees" did.
    Summary,
    /// Show Kept's list.
    KeptList,
}

/// The steps of such a scene: the demo tasks, the panel on the done one, and the state
/// given.
fn cleanup_steps(shot: CleanupShot) -> Vec<Step> {
    use glint_tasks::cleanup::{Busy, Kept};
    use glint_work_ui::{Loses, WorktreeNote};
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_work_tasks(&root) {
            eprintln!("work tasks: {err}");
        }
        ws.pause_runner();
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        ws.open_board(window, cx);
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    let settle = || step(|_, _, _| std::thread::sleep(Duration::from_millis(300)));
    steps.push(settle());
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| ws.show_task(64, window, cx)));
    steps.push(settle());
    steps.push(step(move |ws, window, cx| {
        let note = match shot {
            CleanupShot::Kept => WorktreeNote::Kept(Kept::Uncommitted(3)),
            CleanupShot::Asking => WorktreeNote::Asking(Loses {
                branch: Some("glint/064-shadcn-remainder".into()),
                files: ["button.rs", "dialog.rs", "notes.txt"]
                    .iter()
                    .map(|name| Path::new("crates/glint-ui/src").join(name))
                    .collect(),
                loose_commits: 0,
                unmerged_commits: 2,
                base: "main".into(),
            }),
            CleanupShot::CleanupFailed => WorktreeNote::CleanupFailed {
                why: "docker compose down exited with code 1".into(),
                lines: vec![
                    "Stopping the database".into(),
                    "Error: no such service: cache".into(),
                ],
            },
            CleanupShot::Removed => {
                return ws.show_worktree_removed(
                    64,
                    "glint/064-shadcn-remainder",
                    2,
                    4_509_715_661,
                    cx,
                );
            }
            CleanupShot::Summary | CleanupShot::KeptList => {
                let kept = vec![
                    (64, WorktreeNote::Kept(Kept::Uncommitted(3))),
                    (65, WorktreeNote::Waiting(Busy::Agent)),
                ];
                ws.show_worktree_summary(6, 24_803_434_291, kept, cx);
                if shot == CleanupShot::KeptList {
                    let action = ws
                        .notifications()
                        .entries()
                        .last()
                        .and_then(|entry| entry.notification.action.clone());
                    if let Some(action) = action {
                        ws.run_notification_action(
                            &action.command,
                            action.argument.as_deref(),
                            window,
                            cx,
                        );
                    }
                }
                return;
            }
        };
        ws.show_worktree_notes(std::collections::HashMap::from([(64, note)]), cx);
    }));
    steps.push(step(|_, _, _| {}));
    steps
}

/// The steps of a schedule scene: the demo tasks with a template, 071, and its open run, 072; the
/// board, or the panel on the template.
fn schedule_steps(panel: bool) -> Vec<Step> {
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_work_tasks(&root).and_then(|()| make_schedule_tasks(&root)) {
            eprintln!("work tasks: {err}");
        }
        ws.pause_runner();
        // Thursday 2026-12-17, 14:37 (UTC: the scene's clock has no zone).
        let now = glint_tasks::schedule::parse_local(
            "2026-12-17 14:37",
            &glint_tasks::schedule::FixedZone(0),
        )
        .unwrap_or_default();
        ws.set_schedule_clock(now, cx);
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        if !panel {
            ws.open_board(window, cx);
        }
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if panel {
            ws.open_path(
                &root.join("tasks/071-nightly-deps/task.md"),
                OpenMode::Permanent,
                None,
                window,
                cx,
            );
        }
    }));
    steps.push(step(|_, _, _| {}));
    steps
}

/// A template that runs on weekdays with a gate, three runs in its `## Runs`, and its open
/// run.
fn make_schedule_tasks(root: &Path) -> std::io::Result<()> {
    let template = root.join("tasks/071-nightly-deps");
    std::fs::create_dir_all(&template)?;
    std::fs::write(
        template.join("task.md"),
        "---\nstage: inbox\nevery: weekdays 09:00\ngate: scripts/outdated.sh\nbuilder: claude\n\
         created: 2026-12-14\n---\n# Nightly deps\n\nUpdate the crates `scripts/outdated.sh` \
         lists, one commit each, and run the tests.\n\n## Decisions\n\n## Pain points\n\n\
         ## Open questions\n\n## Runs\n\n- 2026-12-15 09:00: run 060, nothing changed: all \
         up to date\n- 2026-12-16 09:00: run 061 (caught up, 2 missed)\n\
         - 2026-12-17 09:00: run 072\n",
    )?;
    let run = root.join("tasks/072-nightly-deps");
    std::fs::create_dir_all(&run)?;
    std::fs::write(
        run.join("task.md"),
        "---\nstage: in-progress\nautostart: true\nfrom: 71\nbuilder: claude\n\
         created: 2026-12-17\n---\n# Nightly deps — 2026-12-17\n\nUpdate the crates \
         `scripts/outdated.sh` lists, one commit each, and run the tests.\n\n\
         ## Gate output\n\n```\nserde 1.0.218 -> 1.0.219\n```\n\n## Decisions\n\n\
         ## Pain points\n\n## Open questions\n",
    )?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Schedule"])?;
    Ok(())
}

/// What a scene of the task roles shows.
#[derive(Clone, Copy, PartialEq)]
enum RolesShot {
    /// New Task at its text step, a problem with a link typed in.
    NewTaskText,
    /// The text step with a pasted screenshot and a dropped log as chips under the field.
    NewTaskAttachments,
    /// The same, sent: the agent assembles the task.
    NewTaskAssembling,
    /// The form the agent filled in: the description with its Context list, the roles.
    NewTaskForm,
    /// The panel on 066: its Roles.
    Roles,
    /// The same with profiles: the planner a profile, the reviewer one this machine lacks.
    RolesProfiles,
    /// The panel on 066 in review: the reviewer's second round, its lines and a new lesson.
    Reviewer,
    /// The board: 066 sent back once by the reviewer.
    SentBack,
    /// The panel on 066 after the reviewer's last round, with a finding only the owner can close
    /// and three new lessons.
    TaskNeedsYou,
    /// The panel on 066 while Claude builds it.
    TaskAgent,
}

/// The problem typed into New Task in the scenes of the task roles.
const SCENE_PROBLEM: &str = "A card made from a chat opens only the chat, not the task panel. \
     https://youtrack.example/issue/ADM-12 — and its title became the link. Screenshot: ~/Desktop/card.png";

/// The steps of a scene of the task roles: the demo tasks, the runner held.
fn roles_steps(shot: RolesShot) -> Vec<Step> {
    use glint_work_ui::gates::ReviewerRounds;
    use glint_work_ui::{ReviewData, RunNote};
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if let Err(err) = make_work_tasks(&root) {
            eprintln!("work tasks: {err}");
        }
        if shot == RolesShot::Reviewer
            && let Err(err) = review_066(&root)
        {
            eprintln!("the review: {err}");
        }
        if shot == RolesShot::TaskNeedsYou
            && let Err(err) = needs_you_066(&root)
        {
            eprintln!("the review: {err}");
        }
        if shot == RolesShot::RolesProfiles {
            glint_base::config::set_user_settings_text(PROFILE_SETTINGS, cx);
            // 066 was taken into its worktree: its live copy is there.
            let path = root.join(".glint/worktrees/066-work-tool/tasks/066-work-tool/task.md");
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let text = text.replace(
                        "agent: claude\n",
                        "agent: claude\nplanner: work\nreviewer: laptop-review\n",
                    );
                    if let Err(err) = std::fs::write(&path, text) {
                        eprintln!("066's roles: {err}");
                    }
                }
                Err(err) => eprintln!("066's roles: {}: {err}", path.display()),
            }
        }
        ws.pause_runner();
        // The assembling agent stands in: it never answers within the scene.
        ws.set_assemble_command(Some("cat >/dev/null; sleep 30".into()));
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        if shot == RolesShot::SentBack {
            ws.open_board(window, cx);
        }
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        match shot {
            RolesShot::NewTaskText
            | RolesShot::NewTaskAttachments
            | RolesShot::NewTaskAssembling
            | RolesShot::NewTaskForm => {
                ws.open_new_task(None, window, cx);
                let Some(dialog) = ws.new_task_dialog().cloned() else {
                    return;
                };
                dialog.update(cx, |dialog, cx| {
                    dialog.set_problem(SCENE_PROBLEM, window, cx);
                    if shot == RolesShot::NewTaskAttachments {
                        // A pasted screenshot (the app icon stands in for it) and a dropped
                        // log, which need not exist to show its chip.
                        let dir = std::env::temp_dir().join("glint-shot-new-task");
                        std::fs::create_dir_all(&dir).ok();
                        let picture = dir.join("card.png");
                        std::fs::copy(
                            concat!(
                                env!("CARGO_MANIFEST_DIR"),
                                "/../../assets/brand/png/app-icon-256.png"
                            ),
                            &picture,
                        )
                        .ok();
                        dialog.attach_paths([picture, dir.join("console.log")], cx);
                    }
                    if matches!(shot, RolesShot::NewTaskAssembling | RolesShot::NewTaskForm) {
                        dialog.assemble_text(SCENE_PROBLEM, cx);
                    }
                    if shot == RolesShot::NewTaskForm {
                        let answer = r#"{"title": "A card made from a chat opens only the chat", "description": "A click on a card made from a chat opens the chat instead of the task panel, and the card's title is the YouTrack link.", "context": ["https://youtrack.example/issue/ADM-12", "~/Desktop/card.png"], "stage": "plan"}"#;
                        dialog.assembled(Ok(answer.into()), window, cx);
                    }
                });
            }
            RolesShot::Roles | RolesShot::RolesProfiles => ws.show_task(66, window, cx),
            RolesShot::Reviewer => {
                let reviews = std::collections::HashMap::from([(
                    66,
                    ReviewData {
                        reviewer: Some(ReviewerRounds {
                            round: 2,
                            sent_back: 1,
                            limit: 3,
                            working: false,
                            sent_open: vec!["no test for a folder without task.md".into()],
                        }),
                        ..ReviewData::default()
                    },
                )]);
                ws.show_runner_state(std::collections::HashMap::new(), reviews, (1, 2), cx);
                ws.show_task(66, window, cx);
            }
            RolesShot::SentBack => {
                let runs = std::collections::HashMap::from([(66, RunNote::SentBack(1))]);
                ws.show_runner_state(runs, std::collections::HashMap::new(), (1, 2), cx);
            }
            RolesShot::TaskNeedsYou => {
                let runs = std::collections::HashMap::from([(66, RunNote::OutOfRounds(3))]);
                let reviews = std::collections::HashMap::from([(
                    66,
                    ReviewData {
                        reviewer: Some(ReviewerRounds {
                            round: 3,
                            sent_back: 3,
                            limit: 3,
                            working: false,
                            sent_open: vec![
                                "The branch grew from another task's branch, not from main."
                                    .into(),
                            ],
                        }),
                        ..ReviewData::default()
                    },
                )]);
                ws.show_runner_state(runs, reviews, (0, 2), cx);
                ws.show_task(66, window, cx);
            }
            RolesShot::TaskAgent => ws.show_task(66, window, cx),
        }
    }));
    // The chats of 066's roles stand in for live ones: done ones, or Claude building.
    if matches!(shot, RolesShot::TaskNeedsYou | RolesShot::TaskAgent) {
        steps.push(step(move |ws, _, cx| {
            use glint_agent_ui::agent::chats_list::{Row, State};
            use glint_tabs::items::work::TaskItem;
            let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
                return;
            };
            let chat = |id: &str, state: Option<State>, minutes: u64| {
                let summary = glint_agent::history::SessionSummary {
                    id: id.into(),
                    title: id.into(),
                    modified: std::time::SystemTime::now() - Duration::from_secs(minutes * 60),
                    path: root.join(format!("{id}.jsonl")),
                    agent: glint_agent::Agent::Claude,
                    folder: root.to_path_buf(),
                    branch: None,
                    profile: None,
                    machine: None,
                };
                let mut row = Row::past(&summary, &root);
                row.state = state;
                if state == Some(State::Working) {
                    row.working_since =
                        Some(std::time::SystemTime::now() - Duration::from_secs(minutes * 60 + 5));
                }
                row
            };
            let chats = match shot {
                RolesShot::TaskAgent => vec![
                    chat("plan-066", None, 190),
                    chat("build-066", Some(State::Working), 14),
                ],
                _ => vec![
                    chat("plan-066", None, 210),
                    chat("build-066", None, 30),
                    chat("review-066", None, 4),
                ],
            };
            let mut known = glint_work_ui::RoleChats::default();
            for (role, row) in glint_tasks::Role::ALL.into_iter().zip(&chats) {
                if let Some(key) = glint_work_ui::chat_key(row) {
                    known.set(role, key);
                }
            }
            if shot == RolesShot::TaskNeedsYou {
                known.sent_back = 3;
            }
            let Some(item) = ws.items_of::<TaskItem>(cx).first().cloned() else {
                return;
            };
            let panel = item.read(cx).panel().clone();
            let config = panel.read(cx).roles_config();
            panel.update(cx, |panel, cx| {
                let entry = panel.task().cloned();
                panel.set_task(entry, chats, cx);
                panel.set_roles(Some(known), config, cx);
            });
        }));
    }
    steps.push(step(|_, _, _| {}));
    steps
}

/// 066 after the reviewer's third and last round: one finding only the owner can close, one the
/// builder fixed, and three lessons its branch adds.
fn needs_you_066(root: &Path) -> std::io::Result<()> {
    let worktree = root.join(".glint/worktrees/066-work-tool");
    let file = worktree.join("tasks/066-work-tool/task.md");
    let text = std::fs::read_to_string(&file)?;
    std::fs::write(
        &file,
        format!(
            "{}\n## Notes\n\n- The panel's header moved above its tabs.\n- Folds start closed.\n\n## Review\n\n- owner: Checks 3–11 on the staging server (the bodies of POST and PUT) are not done: they need a token or QA.\n- fixed: The branch grew from another task's branch, not from main.\n",
            text.replace("stage: in-progress", "stage: review")
        ),
    )?;
    std::fs::write(
        worktree.join("tasks/LESSONS.md"),
        "- Before starting, check the branch grew from main (git log main..HEAD), or the pull request drags another task's commits. (066)\n\
         - Run the linter without dist: after a build it reports thousands of errors in built files. (066)\n\
         - Criteria only the staging server can check go to the owner at plan time (a token or QA). (066)\n",
    )?;
    git(&worktree, &["add", "-A"])?;
    git(&worktree, &["commit", "-q", "-m", "Review: round 3"])
}

/// 066 in review after the reviewer's second round: its `## Review` lines, and a lesson
/// its branch adds.
fn review_066(root: &Path) -> std::io::Result<()> {
    let worktree = root.join(".glint/worktrees/066-work-tool");
    let file = worktree.join("tasks/066-work-tool/task.md");
    let text = std::fs::read_to_string(&file)?;
    std::fs::write(
        &file,
        format!(
            "{}\n## Review\n\n- fixed: the list kept a removed task's row\n- fixed: no test for a folder without task.md\n- open: the panel's tabs wrap at 280 px\n",
            text.replace("stage: in-progress", "stage: review")
        ),
    )?;
    std::fs::write(
        worktree.join("tasks/LESSONS.md"),
        "- Read a task's folder once per worktree: a second read doubles the index. (066)\n",
    )?;
    git(&worktree, &["add", "-A"])?;
    git(&worktree, &["commit", "-q", "-m", "Review: round 2"])
}

/// What a board scene shows.
#[derive(Clone, Copy, PartialEq)]
enum BoardShot {
    Broken,
    Board,
    List,
    Drag,
    Filter,
    NewTask,
    Empty,
    /// 068's builder has finished, on the board and in the list.
    Finished,
    FinishedList,
    /// Every whose-turn state on the board, Done folded into its strip.
    Turn,
    /// The same, in the List grouped by whose turn.
    TurnList,
    /// The same in the Work tool: waiting, working, queued.
    ToolQueue,
}

impl BoardShot {
    fn turn(self) -> bool {
        matches!(
            self,
            BoardShot::Turn | BoardShot::TurnList | BoardShot::ToolQueue
        )
    }
}

/// The tasks the whose-turn scenes add to the demo tasks, one per state the runner gives.
fn make_turn_tasks(root: &Path) -> std::io::Result<()> {
    for (name, front, title) in [
        (
            "071-close-tabs",
            "stage: in-progress",
            "Close many tabs at once",
        ),
        (
            "072-retry-downloads",
            "stage: in-progress",
            "Retry failed downloads",
        ),
        (
            "073-language-rulers",
            "stage: in-progress",
            "Rulers per language",
        ),
        (
            "074-commit-search",
            "stage: review",
            "Search commits by author",
        ),
        (
            "075-history-page",
            "stage: plan\nafter: [67]",
            "Settings history page",
        ),
    ] {
        let dir = root.join("tasks").join(name);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("task.md"),
            format!("---\n{front}\ncreated: 2026-12-16\n---\n# {title}\n"),
        )?;
    }
    Ok(())
}

/// What the runner and the chats say of the demo tasks in the whose-turn scenes: 066 is researched
/// and 068 built by agents, 070's chat asks, 071 waits for a slot, 072 was stopped, 073 failed, 074
/// used its rounds, 075 waits for 067.
fn turn_state(
    snapshot: &glint_work_ui::Snapshot,
    root: &Path,
) -> (
    glint_work_ui::Snapshot,
    Vec<glint_agent_ui::agent::chats_list::Row>,
    glint_work_ui::ChatLinks,
) {
    use glint_agent_ui::agent::chats_list::{Row, State};
    use glint_work_ui::RunNote;
    let mut snap = snapshot.clone();
    let chat = |id: &str, agent: glint_agent::Agent, state: State, minutes: u64| {
        let summary = glint_agent::history::SessionSummary {
            id: id.into(),
            title: id.into(),
            modified: std::time::SystemTime::now(),
            path: root.join(format!("{id}.jsonl")),
            agent,
            folder: root.to_path_buf(),
            branch: None,
            profile: None,
            machine: None,
        };
        let mut row = Row::past(&summary, root);
        row.state = Some(state);
        if state == State::Working {
            row.working_since =
                Some(std::time::SystemTime::now() - Duration::from_secs(minutes * 60 + 5));
        }
        row
    };
    let chats = vec![
        chat("plan-066", glint_agent::Agent::Claude, State::Working, 6),
        chat("build-068", glint_agent::Agent::Codex, State::Working, 14),
        chat("ask-070", glint_agent::Agent::Codex, State::NeedsYou, 0),
    ];
    let links = glint_work_ui::ChatLinks::new(
        [("plan-066", 66), ("build-068", 68), ("ask-070", 70)]
            .into_iter()
            .zip(&chats)
            .map(|((id, task), row)| (row.agent.as_str().to_string(), id.to_string(), task)),
    );
    snap.runs
        .insert(71, RunNote::Queued(glint_tasks::runner::Wait::Limit(2)));
    snap.runs.insert(72, RunNote::Stopped);
    snap.runs
        .insert(73, RunNote::Failed("the worktree was not made".into()));
    snap.runs.insert(74, RunNote::OutOfRounds(3));
    snap.runs
        .insert(75, RunNote::Queued(glint_tasks::runner::Wait::After(67)));
    snap.agent_limit = 2;
    snap.agents_working = 2;
    // The project's agents per role, as the runner reads them from settings: the column
    // headers show their marks.
    snap.roles_config.agents = vec![
        ("claude".into(), "Claude Code".into()),
        ("codex".into(), "Codex".into()),
    ];
    snap.roles_config.defaults = glint_tasks::roles::RoleDefaults {
        plan: "claude".into(),
        build: "codex".into(),
        review: "claude".into(),
        default: "claude".into(),
    };
    (snap, chats, links)
}

/// The steps of a board scene: the demo tasks, the board in front with 067 selected.
fn board_steps(shot: BoardShot) -> Vec<Step> {
    use glint_tabs::items::work::BoardItem;
    let board = |ws: &Workspace, cx: &App| {
        ws.items_of::<BoardItem>(cx)
            .first()
            .map(|item| item.read(cx).board().clone())
    };
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if shot != BoardShot::Empty
            && let Err(err) = make_work_tasks(&root)
        {
            eprintln!("work tasks: {err}");
        }
        if matches!(shot, BoardShot::Finished | BoardShot::FinishedList) {
            let dir = root.join("tasks/068-runner");
            if let Err(e) = glint_tasks::json::create(&dir,68,"---\nstage: in-progress\n---\n# Runner and gates",None)
                .and_then(|()| glint_tasks::json::update(&dir,|v|{
                    v["chats"]=serde_json::json!([{"id":"c-1","agent":"claude","role":"builder","session":"build-068","title":"Runner and gates","stopped_at":"in-progress","last_sentence":"The queue tests pass."}]);
                    Ok(())
                })) { eprintln!("{e}"); }
        }
        if shot.turn()
            && let Err(err) = make_turn_tasks(&root)
        {
            eprintln!("turn tasks: {err}");
        }
        // The scenes draw tasks; no agent starts for them.
        ws.pause_runner();
        if shot == BoardShot::ToolQueue {
            ws.focus_tool(ToolId::Work, window, cx);
        }
        // The 1280 px board and List are the board alone; the others, the Russian one too, show the
        // task panel beside it.
        if !matches!(shot, BoardShot::Turn | BoardShot::TurnList)
            || glint_ui::locale(cx) == glint_l10n::Locale::Ru
        {
            ws.focus_tool(ToolId::Task, window, cx);
        }
        ws.open_board(window, cx);
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let Some(board) = board(ws, cx) else {
            return;
        };
        let root = ws
            .host()
            .read(cx)
            .root()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        board.update(cx, |board, cx| match shot {
            BoardShot::Board | BoardShot::Drag => board.select(67, cx),
            BoardShot::List => {
                board.select(67, cx);
                board.set_mode(glint_work_ui::BoardViewMode::List, cx);
            }
            BoardShot::Filter => board.set_filter(
                glint_work_ui::BoardFilter {
                    text: "tasks".into(),
                    ..Default::default()
                },
                window,
                cx,
            ),
            BoardShot::Broken => {
                let mut snap = board.snapshot_shown();
                if let Some(t) = snap.tasks.iter_mut().find(|t| t.number() == 68) {
                    t.task
                        .problems
                        .push("task.json: line 12: expected a value".into());
                }
                board.set_snapshot(snap, cx);
            }
            BoardShot::Finished | BoardShot::FinishedList => {
                // A chat linked to 068 whose turn has ended: its agent has finished.
                let summary = glint_agent::history::SessionSummary {
                    id: "build-068".into(),
                    title: "Runner and gates".into(),
                    modified: std::time::SystemTime::now(),
                    path: root.join("build-068.jsonl"),
                    agent: glint_agent::Agent::Claude,
                    folder: root.clone(),
                    branch: None,
                    profile: None,
                    machine: None,
                };
                let mut row =
                    glint_agent_ui::agent::chats_list::Row::past(&summary, &summary.folder);
                row.state = Some(glint_agent_ui::agent::chats_list::State::Idle);
                let links = glint_work_ui::ChatLinks::new([(
                    glint_agent::Agent::Claude.as_str().to_string(),
                    "build-068".to_string(),
                    68,
                )]);
                board.set_chats(vec![row], links, cx);
                board.select(68, cx);
                if shot == BoardShot::FinishedList {
                    board.set_mode(glint_work_ui::BoardViewMode::List, cx);
                }
            }
            BoardShot::Turn | BoardShot::TurnList | BoardShot::ToolQueue => {
                let (snap, chats, links) = turn_state(&board.snapshot_shown(), &root);
                board.set_snapshot(snap, cx);
                board.set_chats(chats, links, cx);
                board.select(65, cx);
                if shot == BoardShot::TurnList {
                    board.set_mode(glint_work_ui::BoardViewMode::List, cx);
                }
            }
            BoardShot::NewTask | BoardShot::Empty => {}
        });
        if shot.turn() {
            use glint_tabs::items::work::WorkItem;
            let (snap, chats, links) = turn_state(ws.work_snapshot(), &root);
            for item in ws.items_of::<WorkItem>(cx) {
                let list = item.read(cx).list().clone();
                let (snap, chats, links) = (snap.clone(), chats.clone(), links.clone());
                list.update(cx, |list, cx| {
                    list.set_snapshot(snap, cx);
                    list.set_chats(chats, links, cx);
                    list.set_current(Some(65), cx);
                });
            }
        }
        if shot == BoardShot::NewTask {
            ws.open_new_task(Some(glint_tasks::Stage::Plan), window, cx);
            if let Some(dialog) = ws.new_task_dialog().cloned() {
                dialog.update(cx, |dialog, cx| {
                    dialog.set_text(
                        "Show checks on cards",
                        "The card's footer says when the pull request's checks fail.",
                        window,
                        cx,
                    )
                });
            }
        }
    }));
    if shot == BoardShot::Drag {
        // A card picked up in Plan and carried over In Progress. The board fills the centre:
        // Plan is the second of five columns, its first card under its header.
        steps.push(step(|_, window, cx| {
            use gpui_kit::{
                Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, PlatformInput, point,
            };
            let size = window.viewport_size();
            let at = point(size.width * 0.42, px(190.));
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            for step in 1..=6 {
                let x = at.x + (size.width * 0.12) * (step as f32 / 6.);
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(x, at.y + px(30.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    }),
                    cx,
                );
            }
        }));
    }
    steps.push(step(|_, _, _| {}));
    steps
}

/// The steps of a Work scene.
fn work_steps(shot: WorkShot) -> Vec<Step> {
    use glint_tabs::items::work::{TaskItem, WorkItem};
    let mut steps = vec![step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if shot != WorkShot::Empty
            && let Err(err) = make_work_tasks(&root)
        {
            eprintln!("work tasks: {err}");
        }
        ws.pause_runner();
        ws.focus_tool(ToolId::Work, window, cx);
        ws.focus_tool(ToolId::Task, window, cx);
        ws.read_work(cx);
    })];
    // The read runs off the main thread.
    steps.push(step(|_, _, _| {
        std::thread::sleep(Duration::from_millis(300))
    }));
    steps.push(step(|_, _, _| {}));
    steps.push(step(move |ws, window, cx| {
        let Some(root) = ws.host().read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        let worktree = root.join(".glint/worktrees/066-work-tool");
        match shot {
            WorkShot::List => {
                if let Some(item) = ws.items_of::<WorkItem>(cx).first() {
                    let list = item.read(cx).list().clone();
                    list.update(cx, |list, cx| list.toggle_task("066-work-tool", cx));
                }
            }
            WorkShot::Overview | WorkShot::Spec | WorkShot::Changes => {
                let file = worktree.join("tasks/066-work-tool/task.md");
                ws.open_path(&file, OpenMode::Permanent, None, window, cx);
            }
            WorkShot::NotATask => {
                ws.open_path(
                    &root.join("README.md"),
                    OpenMode::Permanent,
                    None,
                    window,
                    cx,
                );
            }
            WorkShot::Empty => {}
        }
    }));
    steps.push(step(move |ws, _, cx| {
        let Some(item) = ws.items_of::<TaskItem>(cx).first().cloned() else {
            return;
        };
        let panel = item.read(cx).panel().clone();
        let tab = panel.read(cx).task().and_then(|entry| {
            glint_work_ui::panel::tabs(entry).into_iter().find(|tab| {
                matches!(
                    (shot, tab),
                    (WorkShot::Spec, glint_work_ui::PanelTab::Spec)
                        | (WorkShot::Changes, glint_work_ui::PanelTab::Changes)
                )
            })
        });
        if let Some(tab) = tab {
            panel.update(cx, |panel, cx| panel.show_tab(tab, cx));
        }
    }));
    steps.push(step(|_, _, _| {}));
    steps
}
