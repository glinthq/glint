//! Whose turn a task is: one value per task, the same chip on the board, the List and the Work
//! tool, an agent's time that moves, the column's agent, the header's chips.
//!
//! Each test makes a project of its own and reads it as the window does; what the runner
//! knows (its notes, reviews, roles) is put into the snapshot as the host would. Chats are
//! stand-in rows: past chats with the state a live chat would have.

extern crate gpui_kit as gpui;

use crate::common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use common::*;
use glint_agent::Agent;
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_l10n::Locale::En;
use glint_project::git::CommitFileKind;
use glint_tasks::fix::{Failure, Step};
use glint_tasks::runner::Wait;
use glint_tasks::{Change, Place, Role, Stage};
use glint_work_ui::board::{self, BoardFilter, BoardView, GroupBy};
use glint_work_ui::gates::{PullRequestInfo, PullRequestState, ReviewerRounds};
use glint_work_ui::list::{self, Line, ListState};
use glint_work_ui::turn::Look;
use glint_work_ui::{
    Away, BoardViewMode, BranchInfo, ChangedFile, ChatLinks, FixNote, MergeProgress, ReviewData,
    RoleChats, RunNote, Snapshot, TaskChecks, TaskPanel, Turn, TurnGroup, WorkEvent, WorkList, You,
};
use gpui_kit::TestAppContext;

/// A chat of a task in a table.
struct Chat {
    agent: Agent,
    state: State,
    /// How long its turn has gone on, in minutes.
    minutes: Option<u64>,
    role: Option<Role>,
}

impl Chat {
    fn role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }
}

fn works(agent: Agent, minutes: u64) -> Chat {
    Chat {
        minutes: Some(minutes),
        ..stands(agent, State::Working)
    }
}

fn stands(agent: Agent, state: State) -> Chat {
    Chat {
        agent,
        state,
        minutes: None,
        role: None,
    }
}

/// What the host knows of a task beyond its file and its chats.
enum Known {
    Nothing,
    /// What the runner says.
    Run(RunNote),
    /// How its merge goes.
    Merge(MergeProgress),
    /// Its reviewer's round.
    Round(u32),
    /// Where its fixer stands.
    Fix(FixNote),
}

impl Known {
    fn put(self, number: u32, snap: &mut Snapshot) {
        let mut review = ReviewData::default();
        match self {
            Known::Nothing => {}
            Known::Run(note) => drop(snap.runs.insert(number, note)),
            Known::Fix(note) => drop(snap.fixes.insert(number, note)),
            Known::Merge(merge) => {
                review.merge = merge;
                snap.reviews.insert(number, review);
            }
            Known::Round(round) => {
                review.reviewer = Some(ReviewerRounds {
                    round,
                    ..ReviewerRounds::default()
                });
                snap.reviews.insert(number, review);
            }
        }
    }
}

/// Every state of a task has one turn, its chip and its group; the card and the Work tool's row
/// show the same chip. What needs the person comes before what an agent does.
#[test]
fn every_state_has_one_turn() {
    use Agent::{Claude, Codex};
    use Known::{Fix, Merge, Nothing, Round, Run};

    let pc = || "Home PC".to_owned();
    let failure = || {
        let (command, output) = ("git clone", "Host key verification failed.");
        let failure = Failure::new(Step::Clone, "pc", "", command, output, Some(128));
        Box::new(failure.named("Home PC"))
    };
    let building = "stage: in-progress";
    let done = format!("stage: done\ndone: {}", glint_tasks::format::today());
    let done = done.as_str();
    type Case<'a> = (&'a str, Vec<Chat>, Known, &'a str);
    #[rustfmt::skip]
    let groups: Vec<(TurnGroup, Look, Vec<Case>)> = vec![
        (TurnGroup::Waiting, Look::You, vec![
            (building, vec![stands(Codex, State::NeedsYou)], Nothing, "You: answer Codex"),
            (building, vec![works(Claude, 1), stands(Codex, State::NeedsYou)], Nothing, "You: answer Codex"),
            (building, vec![], Fix(FixNote::Asks(failure(), "Codex".into())), "You: answer Codex"),
            ("stage: plan\nready: true", vec![], Nothing, "You: approve plan"),
            (building, vec![stands(Claude, State::Unseen)], Nothing, "Claude stopped"),
            // The builder's chat, whichever came last.
            (building, vec![stands(Codex, State::Unseen).role(Role::Build), stands(Claude, State::Idle).role(Role::Plan)],
                Nothing, "Codex stopped"),
            // "Merge" comes only after the reviewer's word.
            ("stage: review", vec![], Nothing, "You: review"),
            ("stage: review\nreviewed: true", vec![], Nothing, "You: merge"),
            ("stage: review", vec![], Run(RunNote::OutOfRounds(3)), "You: decide · 3 rounds"),
        ]),
        // It moves only when the person acts.
        (TurnGroup::Waiting, Look::Failed, vec![
            (building, vec![], Run(RunNote::Failed("worktree not made".into())), "Failed: worktree not made"),
            ("stage: review", vec![], Merge(MergeProgress::Failed("conflict".into())), "Failed: conflict"),
            (building, vec![], Fix(FixNote::Offered(failure())),
                "Failed: clone on Home PC: Host key verification failed."),
            (building, vec![], Fix(FixNote::CouldntFix(failure())), "Couldn't fix: clone on Home PC"),
        ]),
        (TurnGroup::Working, Look::Agent, vec![
            ("stage: plan", vec![works(Claude, 5)], Nothing, "Claude · research 5m"),
            (building, vec![works(Codex, 14)], Nothing, "Codex · building 14m"),
            ("stage: review", vec![works(Claude, 3)], Round(2), "Claude · reviewing 3m · round 2"),
            // What its role does, also in another stage.
            (building, vec![works(Claude, 3).role(Role::Review)], Round(2), "Claude · reviewing 3m · round 2"),
            (building, vec![], Fix(FixNote::Fixing(failure())), "Fixing: clone on Home PC"),
        ]),
        (TurnGroup::Queued, Look::Queued, vec![
            (building, vec![], Run(RunNote::Queued(Wait::Limit(3))), "Queued · slots 3/3"),
            ("stage: plan", vec![], Run(RunNote::Queued(Wait::After(4))), "Waits for 004"),
            (building, vec![], Run(RunNote::Queued(Wait::Owns(12, "src".into()))), "Waits for 012"),
            (building, vec![], Run(RunNote::Stopped), "Stopped"),
            (building, vec![], Run(RunNote::WaitingFor(pc())), "Waiting for Home PC"),
            // Its agent may be at work there, so it is not idle.
            (
                building,
                vec![stands(Claude, State::Idle)],
                Run(RunNote::NoAnswer { machine: pc(), as_of: None }),
                "Waiting for Home PC",
            ),
            (building, vec![], Run(RunNote::Busy(pc())), "Home PC busy"),
            ("stage: review", vec![], Merge(MergeProgress::Merging), "Merging"),
            ("stage: review", vec![], Merge(MergeProgress::WhenReady), "Merges when checks pass"),
        ]),
        (TurnGroup::NotStarted, Look::Quiet, vec![
            ("stage: inbox", vec![], Nothing, "Not started"),
            ("stage: plan", vec![], Nothing, "Not started"),
            // Its plan was approved with its stage; the word that it is ready stayed in the file.
            ("stage: in-progress\nready: true", vec![], Nothing, "Not started"),
            ("stage: plan", vec![stands(Claude, State::Idle)], Nothing, "Idle"),
            ("every: day 09:00", vec![], Nothing, "every day 09:00"),
        ]),
        (TurnGroup::Done, Look::Quiet, vec![
            (done, vec![], Nothing, "Done · today"),
            (done, vec![stands(Codex, State::NeedsYou)], Nothing, "Done · today"),
        ]),
    ];

    let project = Project::folder();
    let mut tasks = Vec::new();
    for (group, look, cases) in groups {
        for (front, chats, known, chip) in cases {
            tasks.push((group, look, front, chats, known, chip));
        }
    }
    for (number, (_, _, front, ..)) in (1..).zip(&tasks) {
        project.task(&format!("{number:03}-task"), front, "# A task");
    }
    let mut snap = project.read();
    let now = SystemTime::now();
    let (mut chats, mut linked, mut expected) = (Vec::new(), Vec::new(), Vec::new());
    for (number, (group, look, front, of_task, known, chip)) in (1..).zip(tasks) {
        let mut roles = RoleChats::default();
        for chat in of_task {
            let mut row = project.chat(chat.agent, &format!("{}", chats.len()), Some(chat.state));
            row.working_since = chat.minutes.map(|m| now - Duration::from_secs(m * 60));
            if let Some(role) = chat.role {
                roles.set(role, key(&row));
                snap.roles.insert(number, roles.clone());
            }
            chats.push(row);
            linked.push(number);
        }
        known.put(number, &mut snap);
        expected.push((number, front, group, look, chip));
    }
    let links = links(&chats.iter().zip(linked).collect::<Vec<_>>());

    let all = cards(&snap, &chats, &links);
    let rows = list::lines(&snap, &chats, &links, &ListState::default());
    let in_the_tool = |number: u32| {
        rows.iter().find_map(|line| match line {
            Line::Task {
                number: n, turn, ..
            } if *n == number => Some(turn.text(now, En)),
            _ => None,
        })
    };
    for (number, front, group, look, chip) in expected {
        let turn = &card(&all, number).turn;
        assert_eq!(turn.text(now, En), chip, "{front:?}");
        assert_eq!((turn.group(), turn.look()), (group, look), "{chip}");
        assert_eq!(turn.is_you(), group == TurnGroup::Waiting, "{chip}");
        let listed = (group != TurnGroup::Done).then(|| chip.to_owned());
        assert_eq!(in_the_tool(number), listed, "the Work tool's row");
    }
    let groups = board::turn_groups(&all, &BoardFilter::default(), now);
    let listed: usize = groups.iter().map(|(_, cards)| cards.len()).sum();
    assert_eq!(listed, all.len(), "each task is in one group");
}

/// A chat that stopped is the person's turn in the stage it stopped in, whatever chats came later,
/// and in no other.
#[test]
fn a_stopped_chat_counts_in_its_own_stage() {
    let project = Project::folder();
    let stopped = |stage: Stage| serde_json::json!({"agent": "codex", "stopped_at": stage});
    for (number, stage) in (1..).zip(Stage::ALL) {
        project.json_task(
            &format!("{number:03}-task"),
            &format!("stage: {}", stage.as_str()),
            |task| task["chats"] = serde_json::json!([stopped(stage)]),
        );
    }
    project.json_task("006-moved-on", "stage: in-progress", |task| {
        task["chats"] = serde_json::json!([stopped(Stage::Plan)]);
    });
    project.json_task("007-another-chat", "stage: in-progress", |task| {
        task["chats"] = serde_json::json!([stopped(Stage::InProgress), {"agent": "claude"}]);
        task["pull_request"] = serde_json::json!({"state": "merged", "number": 30});
    });
    let snap = project.read();
    let theirs = |number: u32| {
        let entry = snap.task(number).expect("the task");
        Turn::of(entry, &[], &snap) == Turn::You(You::Stopped("Codex".into()))
    };
    let waiting: Vec<u32> = (1..=7).filter(|number| theirs(*number)).collect();
    // Plan, In Progress, Review; and In Progress with a later chat and a merged branch.
    assert_eq!(waiting, [2, 3, 4, 7]);
}

/// The line under a card's chip, in its order: what went on elsewhere, where the task is, why it waits, its
/// pull request and checks, what its branch changes; "from a chat" when it says nothing else.
#[test]
fn the_line_under_a_card() {
    let project = Project::folder();
    for number in 1..=8 {
        project.task(
            &format!("{number:03}-task"),
            "stage: in-progress",
            "# A task",
        );
    }
    project.json_task("009-merged", "stage: review\nbranch: glint/009", |task| {
        task["pull_request"] = serde_json::json!({"state": "merged", "number": 30});
    });
    let mut snap = project.read();
    snap.roles_config.machines = vec![("pc".into(), "Home PC".into())];
    let away = Away {
        machine: "Home PC".into(),
        since: SystemTime::now(),
    };
    snap.away.insert(1, away);
    snap.runs
        .insert(2, RunNote::Queued(Wait::Owns(12, "src".into())));
    snap.runs.insert(3, RunNote::HereOnly("no origin".into()));
    snap.runs.insert(4, RunNote::SentBack(1));
    let branch = |checks| BranchInfo {
        checks: Some(checks),
        ..BranchInfo::default()
    };
    for entry in &mut snap.tasks {
        match entry.number() {
            1 => {
                entry.task.live = Place::Machine {
                    machine: "pc".into(),
                    branch: "glint/001-task".into(),
                }
            }
            4 => {
                let changed = |path: &str, lines| ChangedFile {
                    path: path.into(),
                    kind: CommitFileKind::Modified,
                    lines: Some(lines),
                };
                let mut branch = branch(TaskChecks::Done {
                    passed: 3,
                    total: 4,
                });
                branch.files = vec![changed("a.rs", (3, 1)), changed("b.rs", (0, 1))];
                entry.branch = Some(branch);
            }
            5 => entry.branch = Some(branch(TaskChecks::Running)),
            6 => entry.branch = Some(branch(TaskChecks::Failing(2))),
            _ => {}
        }
    }
    let pull_request = PullRequestInfo {
        number: 12,
        url: "https://github.example/pull/12".into(),
        state: PullRequestState::Open,
    };
    let review = ReviewData {
        pull_request: Some(pull_request),
        ..ReviewData::default()
    };
    snap.reviews.insert(4, review);
    let chats = ["one", "two"].map(|id| project.chat(Agent::Claude, id, Some(State::Idle)));
    let links = links(&[(&chats[0], 7), (&chats[1], 2)]);
    let all = cards(&snap, &chats, &links);
    let lines: [(u32, &[&str]); 9] = [
        (1, &["went on while you were away", "on Home PC"]),
        (2, &["src"]),
        (3, &["no origin"]),
        (4, &["sent back · 1", "PR #12 · open", "CI 3/4", "+3 −2"]),
        (5, &["CI running"]),
        (6, &["CI 2 failed"]),
        (7, &["from a chat"]),
        (8, &[]),
        (9, &["Branch merged"]),
    ];
    for (number, line) in lines {
        assert_eq!(card(&all, number).meta, line, "task {number}");
    }
    // Once its branch has changes, a task nobody works on is not one that never started.
    let turn = |number| card(&all, number).turn.clone();
    assert_eq!([turn(4), turn(8)], [Turn::Idle, Turn::NotStarted]);
}

/// The header counts the tasks that wait for the person and the agents' slots, and shows those
/// tasks alone; Done is a strip with this week's count until it is opened; the List groups by whose
/// turn, or by stage.
#[gpui_kit::test]
fn the_boards_header_filters_and_folds(cx: &mut TestAppContext) {
    let project = Project::folder();
    let done = format!("stage: done\ndone: {}", glint_tasks::format::today());
    for (name, front) in [
        ("001-inbox", "stage: inbox"),
        ("002-ready", "stage: plan\nready: true"),
        ("003-works", "stage: in-progress"),
        ("004-waits", "stage: in-progress"),
        ("005-review", "stage: review"),
        ("006-done", &done),
    ] {
        project.task(name, front, "# A task");
    }
    let mut snap = project.read();
    snap.runs.insert(4, RunNote::Queued(Wait::Limit(3)));
    (snap.agents_working, snap.agent_limit) = (2, 3);
    let chat = project.chat(Agent::Codex, "one", Some(State::Working));
    let links = links(&[(&chat, 3)]);
    let (window, view) = open(cx, BoardView::new);
    cx.update(|cx| {
        view.update(cx, |board, cx| {
            board.set_snapshot(snap, cx);
            board.set_chats(vec![chat], links, cx);
        })
    });
    settle(cx, window);
    let columns = |cx: &mut TestAppContext| -> Vec<u32> {
        let columns = cx.update(|cx| view.read(cx).columns());
        let cards = columns.into_iter().flat_map(|column| column.cards);
        cards.map(|card| card.number).collect()
    };
    let chips = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).header_chips().texts(En));
    assert_eq!(chips(cx), ["Waiting for you 2", "Agents 2 / 3"]);
    assert_eq!(columns(cx), [1, 2, 3, 4, 5, 6]);
    click(cx, window, "work-board-waiting");
    assert_eq!(columns(cx), [2, 5]);
    assert_eq!(chips(cx)[0], "Waiting for you 2", "it keeps its count");
    click(cx, window, "work-board-waiting");
    assert_eq!(columns(cx), [1, 2, 3, 4, 5, 6]);

    let strip = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).done_strip(En));
    assert_eq!(strip(cx).as_deref(), Some("Done · 1 this week"));
    click(cx, window, "work-done-strip");
    assert_eq!(strip(cx), None);
    assert!(!drawn(cx, window, "work-done-strip"));
    // Its button folds it, also while one of its cards is selected.
    cx.update(|cx| view.update(cx, |board, cx| board.select(6, cx)));
    click_id(cx, window, "work-done-fold");
    assert!(drawn(cx, window, "work-done-strip"));
    cx.update(|cx| view.update(cx, |board, cx| board.select(6, cx)));
    settle(cx, window);
    assert!(
        !drawn(cx, window, "work-done-strip"),
        "a card in it is selected"
    );

    cx.update(|cx| view.update(cx, |board, cx| board.set_mode(BoardViewMode::List, cx)));
    let groups = cx.update(|cx| view.read(cx).turn_groups(SystemTime::now()));
    let groups: Vec<TurnGroup> = groups.into_iter().map(|(group, _)| group).collect();
    assert_eq!(groups, TurnGroup::ALL);
    settle(cx, window);
    assert!(drawn(cx, window, "work-list-turn-group-0"));
    choose(cx, window, "work-board-group-by", 1);
    assert_eq!(cx.update(|cx| view.read(cx).group_by()), GroupBy::Stage);
    assert!(!drawn(cx, window, "work-list-turn-group-0"));
    let groups = cx.update(|cx| view.read(cx).groups());
    let groups: Vec<Stage> = groups.into_iter().map(|(stage, _)| stage).collect();
    assert_eq!(groups, Stage::ALL);
}

/// An agent's time counts from its turn's start and moves after a minute without a rebuild: the
/// board and the Work tool redraw once a minute while it does. The task's panel, which says how long
/// its reviewer has worked, does as long as it shows a task.
#[gpui_kit::test]
fn agent_time_moves(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-a", "stage: in-progress", "# Build");
    let snap = project.read();
    let mut chat = project.chat(Agent::Claude, "one", Some(State::Working));
    chat.working_since = Some(SystemTime::now() - Duration::from_secs(5 * 60 + 10));
    let links = links(&[(&chat, 1)]);
    let (_window, board) = open(cx, BoardView::new);
    let (_window, tool) = open(cx, WorkList::new);
    let (_window, panel) = open(cx, TaskPanel::new);
    let task = snap.task(1).cloned();
    cx.update(|cx| panel.update(cx, |panel, cx| panel.set_task(task, vec![chat.clone()], cx)));
    let set_chat = |chat: &Row, cx: &mut TestAppContext| {
        cx.update(|cx| {
            board.update(cx, |board, cx| {
                board.set_chats(vec![chat.clone()], links.clone(), cx)
            });
            tool.update(cx, |tool, cx| {
                tool.set_chats(vec![chat.clone()], links.clone(), cx)
            });
        })
    };
    cx.update(|cx| {
        board.update(cx, |board, cx| board.set_snapshot(snap.clone(), cx));
        tool.update(cx, |tool, cx| tool.set_snapshot(snap, cx));
    });
    set_chat(&chat, cx);
    let card = cx.update(|cx| board.read(cx).cards()[0].clone());
    let now = SystemTime::now();
    for (later, says) in [(0, "building 5m"), (60, "building 6m")] {
        let says = format!("· Claude · {says}");
        let described = card.describe_at(now + Duration::from_secs(later));
        assert!(described.ends_with(&says), "{described}");
    }
    let redraws = Rc::new(Cell::new([0, 0]));
    let panel_redraws = Rc::new(Cell::new(0));
    cx.update(|cx| {
        let seen = redraws.clone();
        cx.observe(&board, move |_, _| {
            seen.update(|[board, tool]| [board + 1, tool])
        })
        .detach();
        let seen = redraws.clone();
        cx.observe(&tool, move |_, _| {
            seen.update(|[board, tool]| [board, tool + 1])
        })
        .detach();
        let seen = panel_redraws.clone();
        cx.observe(&panel, move |_, _| seen.update(|panel| panel + 1))
            .detach();
    });
    let redraws_after = |seconds, cx: &mut TestAppContext| {
        cx.run_until_parked();
        redraws.set([0, 0]);
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
        redraws.get()
    };
    // The panel draws itself once more for what it reads about its task.
    cx.run_until_parked();
    panel_redraws.set(0);
    assert_eq!(redraws_after(59, cx), [0, 0]);
    assert_eq!(panel_redraws.get(), 0);
    assert_eq!(redraws_after(1, cx), [1, 1]);
    assert_eq!(redraws_after(60, cx), [1, 1]);
    assert_eq!(panel_redraws.get(), 2);

    // The turn ends: nothing moves.
    chat.state = Some(State::Idle);
    chat.working_since = None;
    set_chat(&chat, cx);
    assert_eq!(redraws_after(120, cx), [0, 0]);
}

/// A column's header shows the project's agent for its role, and picking another writes that role's
/// key.
#[gpui_kit::test]
fn column_agent_writes_setting(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-a", "stage: plan", "# A task");
    let mut snap = project.read();
    snap.roles_config.agents = vec![
        ("claude".into(), "Claude Code".into()),
        ("codex".into(), "Codex".into()),
    ];
    snap.roles_config.defaults.default = "claude".into();
    snap.roles_config.defaults.build = "codex".into();
    let (window, view) = open(cx, BoardView::new);
    let events = record::<_, WorkEvent>(cx, &view);
    cx.update(|cx| view.update(cx, |board, cx| board.set_snapshot(snap, cx)));
    let agents = Stage::ALL.map(|stage| cx.update(|cx| view.read(cx).column_agent(stage)));
    assert_eq!(
        agents.each_ref().map(Option::as_deref),
        [None, Some("claude"), Some("codex"), Some("claude"), None]
    );

    let in_progress = Stage::InProgress as usize;
    choose(cx, window, ("work-column-agent", in_progress), 0);
    let written = events.borrow().iter().find_map(|event| match event {
        WorkEvent::SetRoleSetting(key, agent) => Some(format!("{key}: {agent}")),
        _ => None,
    });
    assert_eq!(written.as_deref(), Some("glint.work.buildAgent: claude"));
}

/// "this week" counts the day Glint moved a task to Done (`done:`). A done task with no such day
/// (an agent or a person set `stage: done` by editing `task.md`) falls back to when its `task.md`
/// last changed, so the folded strip counts what the open column shows (the owner, 2026-12-17: the
/// strip said 0 with five tasks done today). An old `done:` day wins over a fresh file.
#[test]
fn done_this_week_is_the_done_day() {
    let project = Project::folder();
    let today = format!("stage: done\ndone: {}", glint_tasks::format::today());
    project.task("001-a", "stage: done", "# No day");
    project.task("002-b", "stage: done\ndone: 2020-01-02", "# Long ago");
    project.task("003-c", &today, "# Today");
    let all = cards(&project.read(), &[], &ChatLinks::default());
    let now = SystemTime::now();
    let counted = all.iter().filter(|card| card.done_this_week(now));
    let mut counted: Vec<u32> = counted.map(|card| card.number).collect();
    counted.sort_unstable();
    assert_eq!(counted, [1, 3]);
    assert_eq!(board::done_this_week(&all, &BoardFilter::default(), now), 2);
    assert_eq!(card(&all, 1).turn.text(now, En), "Done · today");
    // A month later its file is as old.
    let later = now + Duration::from_secs(30 * 24 * 60 * 60);
    assert!(!card(&all, 1).done_this_week(later));
    assert_eq!(card(&all, 1).turn.text(later, En), "Done · 30d");
    // A branch's copy has neither.
    let merged = Turn::Done {
        when: None,
        merged: true,
    };
    assert_eq!(merged.text(now, En), "Merged");
}

/// A task whose branch is merged says so on its card and in its panel; one whose branch is not says
/// nothing of it.
#[gpui_kit::test]
fn a_merged_branch_is_drawn(cx: &mut TestAppContext) {
    let project = Project::repository();
    for (name, state) in [("001-one", "merged"), ("002-two", "open")] {
        project.json_task(name, "stage: review\nbranch: glint/one", |task| {
            task["pull_request"] = serde_json::json!({"number": 30, "state": state});
        });
    }
    let snap = project.read();
    let (window, board) = open(cx, BoardView::new);
    cx.update(|cx| board.update(cx, |board, cx| board.set_snapshot(snap.clone(), cx)));
    frame(cx, window);
    assert!(drawn(cx, window, "work-card-meta-1"));
    assert!(drawn(cx, window, "work-card-2"));
    assert!(!drawn(cx, window, "work-card-meta-2"));

    let (window, panel) = open(cx, TaskPanel::new);
    for (number, merged) in [(1, true), (2, false)] {
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.set_task(snap.task(number).cloned(), Vec::new(), cx)
            })
        });
        frame(cx, window);
        assert_eq!(drawn(cx, window, "task-merged"), merged, "task {number}");
    }
}

/// A task that is done is done, whatever failed on its way there. Its file still names the failed
/// step, and the card said "failed" again after it said done.
#[test]
fn a_done_task_does_not_say_what_failed() {
    let project = Project::folder();
    let folder = project.json_task("001-one", "stage: in-progress", |_| {});
    let failure = Failure::new(
        Step::Clone,
        "local",
        "",
        "git clone",
        "It failed.",
        Some(128),
    );
    let failure = Box::new(failure);
    glint_tasks::json::change(&folder, &Change::StepFailed(failure.clone())).expect("the failure");
    let moved_to = |stage: &str| {
        let status = ["status".to_owned(), stage.to_owned()];
        glint_tasks::json::command(&folder, &status, "you").expect("moved");
        let mut snap = project.read();
        snap.fixes.insert(1, FixNote::Offered(failure.clone()));
        Turn::of(snap.task(1).expect("the task"), &[], &snap)
    };
    assert!(matches!(moved_to("in-progress"), Turn::FixFailed(..)));
    assert!(matches!(moved_to("done"), Turn::Done { .. }));
}

/// The chip, the line under it and the Next step card of a task that works in rounds, in every
/// state the host or the file can say.
#[test]
fn a_loop_in_every_state() {
    use glint_work_ui::LoopNote;
    use glint_work_ui::next_step::{StepMove, next_step};
    let project = Project::folder();
    let dir = project.json_task("070-x", "stage: in-progress", |_| {});
    let now = SystemTime::now();
    let ago = |minutes: i64| {
        (chrono::DateTime::<chrono::Local>::from(now) - chrono::TimeDelta::minutes(minutes))
            .to_rfc3339()
    };
    // Two rounds of 30 and 20 minutes and a third that has gone on for 10.
    let ended = |n: u32, from: i64, to: i64, last: &str| {
        serde_json::json!({
            "n": n, "started": ago(from), "ended": ago(to), "commits": 1, "exit": 1,
            "last": last, "progress": true
        })
    };
    let open_round = serde_json::json!({ "n": 3, "started": ago(10), "commits": 0 });
    let show = |state: &str,
                why: serde_json::Value,
                rounds: u32,
                log: Vec<serde_json::Value>,
                note: Option<LoopNote>| {
        glint_tasks::json::update(&dir, |v| {
            v["loop"] = serde_json::json!({
                "check": "make check", "rounds": rounds, "state": state, "why": why, "log": log
            });
            Ok(())
        })
        .expect("the loop");
        let mut snap = project.read();
        snap.loops.extend(note.map(|note| (70, note)));
        let cards = cards(&snap, &[], &ChatLinks::default());
        let card = card(&cards, 70);
        let step = next_step(
            snap.task(70).expect("the task"),
            &card.turn,
            None,
            None,
            now,
            En,
        );
        (
            card.turn.text(now, En),
            card.turn.group(),
            card.meta.first().cloned(),
            step,
        )
    };
    let none = serde_json::Value::Null;
    let two = || {
        vec![
            ended(1, 70, 40, "7 tests failed"),
            ended(2, 40, 20, "3 tests failed"),
        ]
    };
    let three = || {
        let mut log = two();
        log.push(open_round.clone());
        log
    };
    let last = Some("3 tests failed".to_owned());

    let (chip, group, line, step) = show(
        "running",
        none.clone(),
        20,
        three(),
        Some(LoopNote::Working),
    );
    assert_eq!(chip, "Round 3 of 20 · 1h");
    assert_eq!(group, TurnGroup::Working);
    assert_eq!(line, last);
    assert_eq!(step.moves, [StepMove::Stop]);
    assert!(step.sentence.contains("“make check”"), "{}", step.sentence);

    let (chip, ..) = show("running", none.clone(), 0, three(), Some(LoopNote::Working));
    assert_eq!(chip, "Round 3 · 1h", "no limit");

    let (chip, group, _, step) = show(
        "running",
        none.clone(),
        20,
        three(),
        Some(LoopNote::Checking),
    );
    assert_eq!(chip, "Checking · round 3");
    assert_eq!(group, TurnGroup::Working);
    assert_eq!(step.moves, [StepMove::Stop]);
    let (chip, _, line, _) = show(
        "running",
        none.clone(),
        20,
        Vec::new(),
        Some(LoopNote::Checking),
    );
    assert_eq!((chip.as_str(), line), ("Checking", None), "before round 1");

    let resets = now + Duration::from_secs(3600);
    let (chip, _, _, step) = show(
        "running",
        none.clone(),
        20,
        three(),
        Some(LoopNote::ResetsAt(resets)),
    );
    assert!(chip.starts_with("Resets "), "{chip}");
    assert!(
        step.sentence.contains("limit is used up"),
        "{}",
        step.sentence
    );
    assert_eq!(step.moves, [StepMove::Stop]);

    let (chip, _, _, step) = show(
        "running",
        none.clone(),
        20,
        three(),
        Some(LoopNote::TriesAgainAt(resets, "529 overloaded".into())),
    );
    assert_eq!(chip, "Round 3 of 20 · 1h");
    assert!(
        step.sentence.contains("529 overloaded"),
        "{}",
        step.sentence
    );

    let (chip, group, _, step) = show("running", none.clone(), 20, three(), Some(LoopNote::Paused));
    assert_eq!(chip, "Loop paused · round 3");
    assert_ne!(group, TurnGroup::Working, "nobody works on it");
    assert_eq!(step.moves, [StepMove::Continue]);

    let (chip, _, _, step) = show(
        "stopped",
        serde_json::json!({ "kind": "stopped" }),
        20,
        two(),
        None,
    );
    assert_eq!(chip, "Stopped");
    assert_eq!(step.moves, [StepMove::Continue]);

    // Stopped by itself: the person's turn, with why.
    for (why, chip_says, card_says) in [
        (
            serde_json::json!({ "kind": "rounds-used", "rounds": 20 }),
            "You: 20 rounds used",
            "20 rounds, the check still fails.",
        ),
        (
            serde_json::json!({ "kind": "no-progress", "rounds": 3 }),
            "You: no progress in 3 rounds",
            "No progress in 3 rounds.",
        ),
        (
            serde_json::json!({ "kind": "blocked", "words": "The key is missing" }),
            "You: the agent is stuck",
            "The key is missing.",
        ),
        (
            serde_json::json!({ "kind": "check-changed" }),
            "You: the check was changed",
            "The check was changed outside Glint.",
        ),
        (
            serde_json::json!({ "kind": "cannot-run", "reason": "no make" }),
            "You: the check cannot run",
            "The check cannot run: no make.",
        ),
        (
            serde_json::json!({ "kind": "limit-unknown" }),
            "You: the limit is used up",
            "The plan's limit is used up, and nobody knows when it resets.",
        ),
        (
            serde_json::json!({ "kind": "failed", "words": "529" }),
            "You: the agent keeps failing",
            "The agent failed again and again: 529.",
        ),
        (
            serde_json::json!({ "kind": "already-passes" }),
            "You: the check already passes",
            "The check already passes.",
        ),
    ] {
        let (chip, group, line, step) = show("stopped", why, 20, two(), None);
        assert_eq!(chip, chip_says);
        assert_eq!(group, TurnGroup::Waiting, "{chip_says}");
        assert_eq!(line, last, "{chip_says}");
        assert_eq!(step.sentence, card_says);
        // The changed command is on the card before Continue takes it.
        assert_eq!(
            step.also.is_some_and(|also| also.contains("make check")),
            chip_says == "You: the check was changed"
        );
        assert_eq!(step.moves, [StepMove::Continue], "{chip_says}");
    }

    // A record this Glint cannot read is said, and offers nothing.
    let (chip, group, _, step) = show("dancing", none, 20, two(), None);
    assert_eq!(chip, "You: the loop cannot be read");
    assert_eq!(group, TurnGroup::Waiting);
    assert_eq!(step.moves, []);
}
