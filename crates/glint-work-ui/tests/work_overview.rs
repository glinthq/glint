//! The open task's Overview: the Next step card first for every turn, roles that say what each did,
//! a finding only the owner can close moved to a task of its own, lessons with Keep and Skip, the
//! plan's steps, and what happened to the task.

extern crate gpui_kit as gpui;

use crate::common;

use std::time::{Duration, SystemTime};

use chrono::TimeZone as _;
use common::*;
use glint_agent::Agent::{self, Claude, Codex};
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_l10n::Locale::{En, Ru};
use glint_project::git::CommitFileKind;
use glint_tasks::activity::{Event, Kind};
use glint_tasks::fix::{Failure, Step};
use glint_tasks::roles::{FindingState, RoleDefaults, findings};
use glint_tasks::runner::Wait;
use glint_tasks::{Config, Place, Role, Stage};
use glint_work_ui::activity::{StepState, activity_lines, steps_part};
use glint_work_ui::gates::{ReviewerRounds, review_part};
use glint_work_ui::next_step::{StepMove, lesson_text, next_step};
use glint_work_ui::panel::{roles_part, tabs};
use glint_work_ui::{
    BranchInfo, ChangedFile, Doing, MachineCount, MergeProgress, ReviewData, RoleChats,
    RolesConfig, RunNote, TaskEntry, TaskPanel, Turn, Waits, WorkEvent, You,
};
use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size};

/// A finding only the owner can close.
const OWNERS: &str = "Checks 3–11 on the staging server need a token or QA.";

/// The reviewer stands in this round, and has sent the task back so many times of three.
fn reviewer(round: u32, sent_back: u32) -> ReviewData {
    let reviewer = ReviewerRounds {
        round,
        sent_back,
        limit: 3,
        ..ReviewerRounds::default()
    };
    ReviewData {
        reviewer: Some(reviewer),
        ..ReviewData::default()
    }
}

fn show(panel: &Entity<TaskPanel>, entry: &TaskEntry, chats: Vec<Row>, cx: &mut TestAppContext) {
    let entry = Some(entry.clone());
    cx.update(|cx| panel.update(cx, |panel, cx| panel.set_task(entry, chats, cx)));
}

/// Every turn has a card that says whose turn it is and why, with the moves that change it. The
/// card comes before Roles, and its moves are buttons.
#[gpui_kit::test]
fn next_step_first(cx: &mut TestAppContext) {
    let project = Project::folder();
    let review = format!("# Review\n\n## Review\n\n- owner: {OWNERS}\n- fixed: The branch's base.");
    project.task("001-review", "stage: review", &review);
    project.task("002-plan", "stage: plan\nready: true", "# Plan");
    project.task("003-build", "stage: in-progress", "# Build");
    project.task("004-inbox", "stage: inbox", "# Inbox");
    let two = "# Two\n\n## Review\n\n- open: C.\n- owner: A.\n- owner: B.";
    project.task("005-two", "stage: review", two);
    project.json_task("006-said", "stage: in-progress", |task| {
        task["chats"] = serde_json::json!([
            {"agent": "codex", "stopped_at": "in-progress", "last_sentence": "The build is red."}
        ]);
    });
    let snap = project.read();
    let of = |number: u32| snap.task(number).expect("the task").clone();
    let [review, plan, build, inbox, two, said] = [1, 2, 3, 4, 5, 6].map(of);
    let mut changed = build.clone();
    changed.branch = Some(BranchInfo {
        worktree: Some(project.root().to_path_buf()),
        files: vec![ChangedFile {
            path: "a.rs".into(),
            kind: CommitFileKind::Modified,
            lines: None,
        }],
        ..BranchInfo::default()
    });
    let mut elsewhere = inbox.clone();
    elsewhere.task.live = Place::Branch {
        name: "origin/glint/004".into(),
        remote: true,
    };

    let now = SystemTime::now();
    let quiet = ReviewData::default();
    let used_up = reviewer(3, 3);
    let merges = |merge| ReviewData {
        merge,
        ..used_up.clone()
    };
    let (merging, when_ready) = (
        merges(MergeProgress::Merging),
        merges(MergeProgress::WhenReady),
    );
    let without_approving = reviewer(1, 0);
    let works = |doing, minutes: u64| Turn::Agent {
        agent: Claude,
        doing,
        since: (minutes > 0).then(|| now - Duration::from_secs(minutes * 60)),
    };
    let failure = || {
        let output: Vec<String> = (1..=12).map(|line| format!("line {line}")).collect();
        let (command, output) = ("git clone", output.join("\n"));
        let failure = Failure::new(Step::Clone, "pc", "/work", command, &output, Some(128));
        Box::new(failure.named("Home PC"))
    };
    let pc = || "Home PC".to_owned();
    let stop = "Open Chat, Stop";
    let merge = "Merge into main, Send Back…";
    let merge_or_move = "Merge into main, Send Back…, Move to a QA Task";
    let only_you = "1 finding is open that the agent can't close, because only you can: Checks 3–11 on the staging server need a token or QA. Everything else is fixed.";
    let more = "2 findings are open that the agent can't close, because only you can. The first: A. 1 more finding is open for the builder.";
    // The task, what is known of its review, whose turn it is; the title, a part of the sentence, the buttons.
    type Case<'a> = (
        &'a TaskEntry,
        &'a ReviewData,
        Turn,
        &'a str,
        &'a str,
        &'a str,
    );
    #[rustfmt::skip]
    let cases: Vec<Case> = vec![
        (&build, &quiet, Turn::You(You::Answer("Claude".into())),
            "Your turn: Claude asks you", "waits for an answer or a permission", "Open Chat"),
        (&plan, &quiet, Turn::You(You::ApprovePlan),
            "Your turn: approve the plan", "Once you approve, the task joins the queue in In Progress and Claude Code",
            "Approve, Open Spec, Back to Research"),
        (&build, &quiet, Turn::You(You::Stopped("Codex".into())),
            "Codex stopped", "The task is still in In Progress.", ""),
        (&said, &quiet, Turn::You(You::Stopped("Codex".into())), "Codex stopped", "The build is red.", ""),
        (&review, &used_up, Turn::You(You::Decide(3)),
            "Your turn: the reviewer stopped after 3 rounds", only_you, merge_or_move),
        (&two, &used_up, Turn::You(You::Decide(1)),
            "Your turn: the reviewer stopped after 1 round", more, merge_or_move),
        (&review, &merging, Turn::You(You::Decide(3)),
            "Your turn: the reviewer stopped after 3 rounds", only_you, "Merging"),
        (&review, &when_ready, Turn::You(You::Decide(3)),
            "Your turn: the reviewer stopped after 3 rounds", only_you, "Merges when checks pass"),
        (&review, &without_approving, Turn::You(You::Review),
            "Your turn: the reviewer stopped without approving", only_you, merge_or_move),
        (&review, &quiet, Turn::You(You::Review), "Your turn: review", "Nothing is open", merge),
        (&review, &quiet, Turn::You(You::Merge), "Your turn: merge", "Nothing is open", merge),

        (&plan, &quiet, works(Doing::Research, 5), "Claude is planning · 5m", "Its chat works on the task", stop),
        (&build, &quiet, works(Doing::Building, 14), "Claude is building · 14m", "Its chat works on the task", stop),
        (&changed, &quiet, works(Doing::Building, 0),
            "Claude is building", "Its chat works on the task", "Open Chat, Stop, Diff"),
        (&review, &quiet, works(Doing::Reviewing(Some(2)), 3),
            "Claude is reviewing · 3m", "Round 2: it checks the work in a chat of its own", stop),

        (&build, &quiet, Turn::Queued(Waits::Slots(3)),
            "Queued · slots 3/3", "Every agent slot is taken (3).", "Start Now"),
        (&build, &quiet, Turn::Queued(Waits::After(4)),
            "Waits for 004", "It starts once task 004 is done.", "Start Now"),
        (&build, &quiet, Turn::Queued(Waits::Owns(12, "src".into())),
            "Waits for 012", "Task 012 works on src too.", "Start Now"),
        (&build, &quiet, Turn::Queued(Waits::Stopped), "Stopped", "You stopped it.", "Start Now"),
        (&build, &quiet, Turn::Queued(Waits::Machine(pc())),
            "Waiting for Home PC", "Home PC does not answer. Glint tries again every minute.", ""),
        (&build, &quiet, Turn::Queued(Waits::Unread { machine: pc(), why: "disk full".into() }),
            "Waiting for Home PC", "What happened on Home PC cannot be read: disk full", ""),
        (&build, &quiet, Turn::Queued(Waits::Busy(pc())),
            "Home PC busy", "Home PC is busy or someone is using it", "Start Now"),
        (&review, &quiet, Turn::Queued(Waits::Merging), "Merging", "Glint merges the branch now.", "Merging"),
        (&review, &quiet, Turn::Queued(Waits::WhenReady),
            "Merges when checks pass", "Checks are still running", "Merges when checks pass"),

        (&build, &quiet, Turn::Fixing(failure()),
            "Fixing: clone on Home PC", "Folder: /work\nCommand: git clone\n… 2 lines before\nline 3\nline 4",
            "Open Fixer Chat, Retry"),
        (&build, &quiet, Turn::FixFailed(failure(), false),
            "It failed: clone on Home PC", "\nline 11\nline 12", "Fix…, Retry"),
        (&build, &quiet, Turn::FixFailed(failure(), true),
            "Couldn't fix: clone on Home PC", "\nline 11\nline 12", "Retry, Open Fixer Chat"),
        (&build, &quiet, Turn::Failed("no worktree".into()), "It failed", "no worktree", "Retry"),
        (&review, &quiet, Turn::Failed("a conflict".into()), "It failed", "a conflict", merge),

        (&build, &quiet, Turn::Template { every: "day 09:00".into(), paused: false, note: None },
            "every day 09:00", "Its runs show as tasks of their own.", ""),
        (&build, &quiet, Turn::Done { when: Some(now), merged: false },
            "Done · today", "Nothing is left to do.", ""),
        (&inbox, &quiet, Turn::NotStarted, "Not started", "It waits in Inbox", "Start Now"),
        (&build, &quiet, Turn::NotStarted, "Not started", "No agent has taken it yet.", "Start Now"),
        (&build, &quiet, Turn::Idle, "Nothing works on it", "No agent works on it", "Start Now"),
        (&changed, &quiet, Turn::Idle, "Nothing works on it", "No agent works on it", "Start Now, Diff"),
    ];
    for (entry, data, turn, title, says, moves) in cases {
        let part = review_part(entry, Some(data), En);
        let step = next_step(entry, &turn, part.as_ref(), Some(Claude), now, En);
        assert_eq!(step.title, title);
        assert!(step.sentence.contains(says), "{title}: {}", step.sentence);
        let labels = step.moves.iter().map(|step| step.label("main", En));
        assert_eq!(labels.collect::<Vec<_>>().join(", "), moves, "{title}");
        let works = matches!(turn, Turn::Agent { .. }).then_some(Claude);
        assert_eq!(step.agent, works, "{title}: whose mark it shows");
        assert_eq!(step.read_only, None, "{title}");
    }
    let part = review_part(&two, Some(&used_up), En);
    let turn = Turn::You(You::Decide(1));
    let step = next_step(&two, &turn, part.as_ref(), None, now, En);
    let named = StepMove::MoveFinding("A.".into());
    assert_eq!(step.moves.last(), Some(&named), "its tooltip says which");
    let step = next_step(&elsewhere, &Turn::NotStarted, None, None, now, En);
    let why = "On origin/glint/004, which has no worktree. Open its worktree to change it.";
    assert_eq!(
        (step.moves.len(), step.read_only.as_deref()),
        (0, Some(why))
    );

    let (window, panel) = open(cx, TaskPanel::new);
    let events = record::<_, WorkEvent>(cx, &panel);
    show(&panel, &review, Vec::new(), cx);
    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            panel.set_review(Some(used_up.clone()), cx);
            panel.set_run(Some(RunNote::OutOfRounds(3)), cx);
        })
    });
    frame(cx, window);
    let parts = ["task-header", "task-next-step", "task-roles"];
    let [header, card, roles] = parts.map(|part| bounds(cx, window, part).expect(part));
    assert!(header.bottom() <= card.top() && card.bottom() <= roles.top());
    click(cx, window, "task-merge");
    click(cx, window, "task-move-finding");
    show(&panel, &build, Vec::new(), cx);
    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            panel.set_review(None, cx);
            panel.set_run(Some(RunNote::Queued(Wait::Limit(2))), cx);
        })
    });
    frame(cx, window);
    click(cx, window, "task-step-start");
    let events: Vec<String> = events.borrow().iter().map(|e| format!("{e:?}")).collect();
    let moved = format!("FindingToTask(1, {OWNERS:?})");
    assert_eq!(events, ["MergeTask(1)", moved.as_str(), "StartTask(3)"]);
}

/// A role shows its agent, by the task's keys or the project's choice, and what it did: a reviewer
/// that stopped is not "working", whatever its chat last said. A click on that opens the role's
/// chat; the agent's list writes the task's key, or takes it away.
#[gpui_kit::test]
fn roles_tell_the_truth(cx: &mut TestAppContext) {
    let project = Project::folder();
    for (name, front) in [
        ("001-plans", "stage: plan"),
        ("002-builds", "stage: in-progress"),
        ("003-in-review", "stage: review"),
        ("004-approved", "stage: review\nreviewed: true"),
        (
            "005-named",
            "stage: in-progress\nagent: claude\nreviewer: codex",
        ),
    ] {
        project.task(name, front, "# A task");
    }
    let snap = project.read();
    let of = |number: u32| snap.task(number).expect("the task");
    let config = RolesConfig {
        agents: vec![
            ("claude".into(), "Claude Code".into()),
            ("codex".into(), "Codex".into()),
            ("gemini".into(), "Gemini".into()),
        ],
        defaults: RoleDefaults {
            plan: "gemini".into(),
            default: "claude".into(),
            ..RoleDefaults::default()
        },
        reviewer: true,
        machines: Vec::new(),
        only_here: Vec::new(),
    };
    let time = |hour, minute| -> SystemTime {
        let time = chrono::Local.with_ymd_and_hms(2026, 1, 5, hour, minute, 0);
        time.single().expect("a time").into()
    };
    let now = time(12, 0);
    let chat = |id: &str, state, minutes: Option<u64>| {
        let mut chat = project.chat(Claude, id, state);
        chat.modified = Some(time(11, 2));
        chat.working_since = minutes.map(|minutes| now - Duration::from_secs(minutes * 60));
        chat
    };
    let plan = chat("plan", None, None);
    let build = chat("build", None, None);
    let builds = chat("build", Some(State::Working), Some(14));
    let asks = chat("build", Some(State::NeedsYou), None);
    let reviews = chat("review", Some(State::Working), None);
    let ended = chat("review", None, None);
    let waits = chat("review", Some(State::NeedsYou), None);
    let known = |chats: &[(Role, &Row)], sent_back| {
        let mut known = RoleChats::default();
        for (role, chat) in chats {
            known.set(*role, key(chat));
        }
        known.sent_back = sent_back;
        known
    };
    use Role::{Build, Plan, Review};
    // The task, its chats by role, how often it was sent back, its reviewer; what each role's row says.
    type Case<'a> = (
        u32,
        &'a [(Role, &'a Row)],
        u32,
        Option<ReviewData>,
        [&'a str; 3],
    );
    #[rustfmt::skip]
    let cases: [Case; 10] = [
        (1, &[], 0, None, ["not started", "next · after plan", "next · after build"]),
        (1, &[(Plan, &plan)], 0, None, ["agent stopped", "next · after plan", "next · after build"]),
        (2, &[(Plan, &plan), (Build, &builds)], 0, None, ["done 11:02", "working 14m", "next · after build"]),
        (2, &[(Build, &asks)], 1, None, ["not started", "waiting for you", "sent back 1"]),
        (3, &[(Plan, &plan), (Build, &build), (Review, &reviews)], 3, Some(reviewer(3, 3)),
            ["done 11:02", "done, sent back 3×", "stopped · round 3 of 3"]),
        (3, &[(Build, &build), (Review, &ended)], 0, Some(reviewer(1, 0)),
            ["not started", "done 11:02", "stopped · round 1 of 3"]),
        (3, &[(Build, &build), (Review, &reviews)], 1, Some(reviewer(2, 1)),
            ["not started", "done, sent back 1×", "working"]),
        (3, &[(Build, &build), (Review, &waits)], 0, Some(reviewer(1, 0)),
            ["not started", "done 11:02", "waiting for you"]),
        (3, &[(Review, &ended)], 0, None, ["not started", "not started", "agent stopped"]),
        (4, &[(Build, &build), (Review, &ended)], 0, Some(reviewer(1, 0)),
            ["not started", "done 11:02", "done 11:02"]),
    ];
    for (number, chats, sent_back, review, says) in cases {
        let rows: Vec<&Row> = chats.iter().map(|(_, chat)| *chat).collect();
        let known = known(chats, sent_back);
        let rows = roles_part(of(number), &rows, Some(&known), &config, review.as_ref());
        let labels = rows.iter().map(|row| row.label(now, En));
        assert_eq!(labels.collect::<Vec<_>>(), says, "task {number}");
    }
    // Nobody knows whose chats they are: the latest is of the role whose stage it is.
    let rows = roles_part(of(2), &[&builds], None, &config, None);
    assert_eq!(rows[1].label(now, En), "working 14m");
    let agents = |number| {
        let rows = roles_part(of(number), &[], None, &config, None);
        rows.into_iter()
            .map(|row| (row.agent_name, row.named))
            .collect::<Vec<_>>()
    };
    let named = |agents: [(&str, bool); 3]| agents.map(|(name, named)| (name.to_owned(), named));
    let by_the_project = [
        ("Gemini", false),
        ("Claude Code", false),
        ("Claude Code", false),
    ];
    assert_eq!(agents(2), named(by_the_project));
    let by_the_task = [
        ("Claude Code", true),
        ("Claude Code", true),
        ("Codex", true),
    ];
    assert_eq!(agents(5), named(by_the_task));

    let (window, panel) = open(cx, TaskPanel::new);
    let events = record::<_, WorkEvent>(cx, &panel);
    let known = known(&[(Plan, &plan), (Build, &builds)], 0);
    show(&panel, of(5), vec![plan.clone(), builds.clone()], cx);
    cx.update(|cx| panel.update(cx, |panel, cx| panel.set_roles(Some(known), config, cx)));
    frame(cx, window);
    // In a narrow panel the name of who runs gives way last, beside the longer Russian words too.
    cx.update(|cx| glint_ui::set_locale(Ru, cx));
    let names = |width| {
        let mut visual = VisualTestContext::from_window(window, cx);
        visual.simulate_resize(size(px(width), px(700.)));
        [
            "task-role-plan-agent",
            "task-role-build-agent",
            "task-role-review-agent",
        ]
        .map(|agent| {
            let place = visual.debug_bounds(agent);
            place.expect("the agent of the role").size.width
        })
    };
    assert_eq!(names(340.), names(900.));
    cx.update(|cx| glint_ui::set_locale(En, cx));
    click(cx, window, "task-role-build-state");
    // Nobody reviews yet: there is no chat to open.
    click(cx, window, "task-role-review-state");
    pick(cx, window, "task-role-review", "Gemini");
    pick(cx, window, "task-role-plan", "Project's choice (Gemini)");
    let events: Vec<String> = events.borrow().iter().map(|e| format!("{e:?}")).collect();
    assert_eq!(
        events,
        [
            "OpenChat(\"build\")",
            "SetRole(5, Review, Some(\"gemini\"))",
            "SetRole(5, Plan, None)",
        ]
    );
}

/// Plan, Build, Review and Where stand in one column of one width in a panel of its usual width, and a
/// role's state is whole beside a long account name. The list of machines stays inside the panel; its
/// pick is what the old menu's was.
#[gpui_kit::test]
fn the_pickers_are_one_column(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-new", "stage: plan", "# A task");
    let snap = project.read();
    let entry = snap.task(1).expect("the task");
    let account = "Claude · someone.with.a.long.address@example.com";
    let config = RolesConfig {
        agents: vec![("claude".into(), account.into())],
        defaults: RoleDefaults {
            default: "claude".into(),
            ..RoleDefaults::default()
        },
        reviewer: true,
        machines: vec![("pc".into(), "Home PC".into())],
        only_here: Vec::new(),
    };
    let count = |id: &str, name: &str, has_glint| MachineCount {
        id: id.into(),
        name: name.into(),
        running: 0,
        limit: 4,
        in_use: false,
        has_glint,
    };
    let machines = vec![
        count("local", "This Mac", true),
        count("pc", "Home PC", true),
    ];
    let (window, panel) = open(cx, TaskPanel::new);
    let events = record::<_, WorkEvent>(cx, &panel);
    show(&panel, entry, Vec::new(), cx);
    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            panel.set_roles(None, config, cx);
            panel.set_place(machines, None, None, None, cx);
        })
    });
    let resize = |cx: &mut TestAppContext, width| {
        VisualTestContext::from_window(window, cx).simulate_resize(size(px(width), px(700.)));
        frame(cx, window);
    };
    for locale in [En, Ru] {
        cx.update(|cx| glint_ui::set_locale(locale, cx));
        resize(cx, 900.);
        let state = |cx: &mut TestAppContext| {
            bounds(cx, window, "task-role-plan-state")
                .expect("the state")
                .size
        };
        let whole = state(cx);
        resize(cx, 340.);
        assert_eq!(state(cx), whole, "{locale:?}: not cut");
        let pickers = [
            "task-role-plan-agent",
            "task-role-build-agent",
            "task-role-review-agent",
            "task-where",
        ]
        .map(|picker| bounds(cx, window, picker).expect(picker));
        for picker in &pickers {
            assert_eq!(picker.left(), pickers[0].left(), "{locale:?}");
            assert_eq!(picker.size, pickers[0].size, "{locale:?}");
        }
        click_id(cx, window, "task-where");
        let list = bounds(cx, window, "select-content").expect("the list");
        assert!(
            list.left() >= px(0.) && list.right() <= px(340.),
            "{list:?}"
        );
        press(cx, window, "escape");
    }
    cx.update(|cx| glint_ui::set_locale(En, cx));
    // What a narrow panel cuts is whole in a tooltip.
    for cut in ["task-role-plan-agent", "task-role-plan-state"] {
        assert!(has_tooltip(cx, window, cut), "{cut}");
    }
    assert!(!has_tooltip(cx, window, "task-where"));
    pick(cx, window, "task-where", "Home PC · 0/4");
    let events: Vec<String> = events.borrow().iter().map(|e| format!("{e:?}")).collect();
    assert_eq!(events, ["SetMachine(1, \"pc\")"]);
}

/// The lines a branch adds and removes stand once, in the header's line of the branch and not on the
/// Changes tab too. All four tabs fit a panel of its usual width, and in a narrower one the first tab
/// stays where it was instead of sticking out of the bar.
#[gpui_kit::test]
fn the_tabs_stay_in_the_bar(cx: &mut TestAppContext) {
    let project = Project::folder();
    project.task("001-tabs", "stage: in-progress", "# A task");
    project.write("tasks/001-tabs/research.md", "# R\n");
    project.write("tasks/001-tabs/spec.md", "# S\n");
    let mut entry = project.read().task(1).expect("the task").clone();
    entry.branch = Some(BranchInfo {
        files: vec![ChangedFile {
            path: "a.rs".into(),
            kind: CommitFileKind::Modified,
            lines: Some((1234, 567)),
        }],
        ..BranchInfo::default()
    });
    let names = |locale| tabs(&entry).into_iter().map(move |tab| tab.label(locale));
    let english: Vec<_> = names(En).collect();
    assert_eq!(english, ["Overview", "Research", "Spec", "Changes"]);
    let russian: Vec<_> = names(Ru).collect();
    assert_eq!(russian, ["Обзор", "Исследование", "Спека", "Изменения"]);

    let (window, panel) = open(cx, TaskPanel::new);
    show(&panel, &entry, Vec::new(), cx);
    for locale in [En, Ru] {
        cx.update(|cx| glint_ui::set_locale(locale, cx));
        let mut tabs_at = |width| {
            VisualTestContext::from_window(window, cx).simulate_resize(size(px(width), px(700.)));
            frame(cx, window);
            ["segment-0", "segment-3"].map(|tab| bounds(cx, window, tab).expect(tab))
        };
        let [first, _] = tabs_at(900.);
        let [usual, last] = tabs_at(340.);
        assert_eq!(usual.left(), first.left(), "{locale:?}");
        assert!(last.right() <= px(340. - 8.), "{locale:?}: {last:?}");
        let [narrow, _] = tabs_at(220.);
        assert_eq!(narrow.left(), first.left(), "{locale:?}");
    }
}

/// "Move to a QA Task" makes an Inbox task that holds the finding and marks it moved, once; this
/// task stays in review and offers the move no more. So in both formats of a task.
#[test]
fn finding_to_new_task() {
    let long = "Checks 3–11 on the staging server need a token that only the owner of the server has, and QA.";
    let markdown = Project::folder();
    let text = format!("# Notebook\n\n## Review\n\n- owner: {long}\n- fixed: The branch's base.");
    markdown.task("001-review", "stage: review", &text);
    let json = Project::folder();
    json.json_task("001-review", "stage: review", |task| {
        task["review"] = serde_json::json!([
            {"state": "owner", "text": long}, {"state": "fixed", "text": "The branch's base."}
        ]);
    });
    for project in [markdown, json] {
        let config = Config::legacy();
        let to_task =
            || glint_work_ui::disk::finding_to_task(project.root(), &config, 1, "Notebook", long);
        assert_eq!(to_task().expect("a task"), 2);
        to_task().expect_err("it was moved already");
        let snap = project.read();
        assert_eq!(snap.tasks.len(), 2);
        let made = &snap.task(2).expect("the new task").task;
        let title = "QA: Checks 3–11 on the staging server need a token that only the…";
        assert_eq!(made.title, title);
        assert_eq!(made.file.fields.stage, Stage::Inbox);
        assert!(!made.file.fields.autostart);
        let from = format!("From the review of task 001 (Notebook): {long}");
        assert!(
            made.file.description.contains(&from),
            "{}",
            made.file.description
        );

        let review = snap.task(1).expect("the task");
        assert_eq!(review.stage(), Stage::Review);
        let states = findings(&review.task.file)
            .into_iter()
            .map(|finding| finding.state);
        let states: Vec<FindingState> = states.collect();
        assert_eq!(states, [FindingState::Moved, FindingState::Fixed]);
        let part = review_part(review, Some(&reviewer(3, 3)), En);
        let turn = Turn::You(You::Decide(3));
        let step = next_step(review, &turn, part.as_ref(), None, SystemTime::now(), En);
        let labels: Vec<String> = step
            .moves
            .iter()
            .map(|step| step.label("main", En))
            .collect();
        assert_eq!(labels, ["Merge into main", "Send Back…"]);
    }
}

/// The lessons a task's branch adds, without their list marks, each with Keep and Skip; Keep All
/// keeps those that wait.
#[gpui_kit::test]
fn lessons_keep_skip(cx: &mut TestAppContext) {
    let project = Project::repository();
    let old = "- An old rule. (070)\n";
    project.write("tasks/LESSONS.md", old);
    project.commit("lessons");
    let tree = project.root().join(".glint/worktrees/080-review");
    let path = tree.to_string_lossy();
    project.git(&["worktree", "add", "-q", "-b", "glint/080-review", &path]);
    let front = "---\nstage: review\nbranch: glint/080-review\n---\n# Reviewed\n";
    project.write(
        ".glint/worktrees/080-review/tasks/080-review/task.md",
        front,
    );
    let lessons = ["- First. (080)", "- Second. (080)", "- Third. (080)"];
    let text = format!("{old}{}\n", lessons.join("\n"));
    project.write(".glint/worktrees/080-review/tasks/LESSONS.md", &text);
    let snap = project.read();
    let entry = snap.task(80).expect("the task");
    let added = entry
        .branch
        .as_ref()
        .map(|branch| branch.lessons.as_slice());
    assert_eq!(added, Some(&lessons.map(str::to_owned)[..]));
    assert_eq!(lesson_text(lessons[0]), "First. (080)");

    let (window, panel) = open(cx, TaskPanel::new);
    let events = record::<_, WorkEvent>(cx, &panel);
    show(&panel, entry, Vec::new(), cx);
    cx.update(|cx| panel.update(cx, |panel, cx| panel.set_review(Some(reviewer(1, 0)), cx)));
    frame(cx, window);
    assert!(drawn(cx, window, "task-new-lessons"));
    click(cx, window, "task-keep-lesson-0");
    click(cx, window, "task-skip-lesson-1");
    assert!(!drawn(cx, window, "task-keep-lesson-0"), "it stays kept");
    let mut seen: Vec<String> = events.borrow().iter().map(|e| format!("{e:?}")).collect();
    let expected = [
        "KeepLesson(80, \"- First. (080)\")",
        "SkipLesson(80, \"- Second. (080)\")",
    ];
    assert_eq!(seen, expected);
    click(cx, window, "task-keep-all-lessons");
    seen = events.borrow()[2..]
        .iter()
        .map(|e| format!("{e:?}"))
        .collect();
    let rest = [
        "KeepLesson(80, \"- Second. (080)\")",
        "KeepLesson(80, \"- Third. (080)\")",
    ];
    assert_eq!(seen, rest);
    assert!(!drawn(cx, window, "task-keep-all-lessons"), "none waits");
}

/// While the task is built, and while its plan waits for the owner, the plan's steps stand after
/// Roles; the agent's card names the step it is on.
#[gpui_kit::test]
fn plan_steps_while_building(cx: &mut TestAppContext) {
    let steps = "# Steps\n\n## Steps\n\n- [x] Read the setting.\n- [ ] Draw the list.\n- [ ] Russian for the new strings.";
    let project = Project::folder();
    for (name, front) in [
        ("001-builds", "stage: in-progress"),
        ("002-waits", "stage: plan\nready: true"),
        ("003-plans", "stage: plan"),
        ("004-in-review", "stage: review"),
    ] {
        project.task(name, front, steps);
    }
    project.task(
        "005-ticked",
        "stage: in-progress",
        &steps.replace("[ ]", "[x]"),
    );
    let snap = project.read();
    let (window, panel) = open(cx, TaskPanel::new);
    for (number, shown) in [(1, true), (2, true), (3, false), (4, false)] {
        show(&panel, snap.task(number).expect("the task"), Vec::new(), cx);
        frame(cx, window);
        let roles = bounds(cx, window, "task-roles").expect("the roles");
        let steps = bounds(cx, window, "task-steps");
        assert_eq!(steps.is_some(), shown, "task {number}");
        assert!(steps.is_none_or(|steps| steps.top() >= roles.bottom()));
    }
    let part = steps_part(snap.task(1).expect("the task")).expect("its steps");
    let states: Vec<StepState> = part.steps.iter().map(|(state, _)| *state).collect();
    use StepState::{Done, Next, Now};
    assert_eq!((part.done, &states[..]), (1, &[Done, Now, Next][..]));
    let builds = Turn::Agent {
        agent: Claude,
        doing: Doing::Building,
        since: None,
    };
    for (number, says) in [
        (1, "Step 2 of 3: Draw the list."),
        (
            5,
            "Every step of the plan is ticked: it runs the checks and hands the task to review.",
        ),
    ] {
        let entry = snap.task(number).expect("the task");
        let step = next_step(entry, &builds, None, None, SystemTime::now(), En);
        assert_eq!(step.sentence, says);
    }
}

/// What happened to a task, newest first, with who did it and when: the time of day, or how long
/// ago. Six lines are drawn, and the rest after a click.
#[gpui_kit::test]
fn activity_newest_first(cx: &mut TestAppContext) {
    let now = chrono::Local.with_ymd_and_hms(2026, 1, 5, 12, 0, 0);
    let now: SystemTime = now.single().expect("a time").into();
    let event = |hours: u64, actor: Option<&str>, kind| {
        let at = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after 1970");
        Event {
            task: 1,
            actor: actor.map(str::to_owned),
            at: at.as_secs() - hours * 60 * 60,
            kind,
        }
    };
    let started = |role: &str, agent: Agent| Kind::Started {
        role: role.into(),
        agent: agent.as_str().into(),
    };
    let stage = |stage: Stage| Kind::Stage {
        stage: stage.as_str().into(),
    };
    let events = [
        event(72, Some("you"), stage(Stage::Plan)),
        event(71, None, started("planner", Claude)),
        event(50, Some("claude planner"), Kind::PlanReady),
        event(49, Some("you"), started("manual", Codex)),
        event(48, None, started("builder", Codex)),
        event(10, Some("codex builder"), stage(Stage::Review)),
        event(9, None, started("reviewer", Claude)),
        event(8, None, Kind::SentBack { round: 1 }),
        event(
            7,
            None,
            Kind::Failed {
                why: "no room".into(),
            },
        ),
        event(6, None, started("fixer", Codex)),
        event(5, Some("codex fixer"), Kind::Retry),
        event(4, None, Kind::Retried),
        event(3, Some("claude reviewer"), Kind::Reviewed),
        event(2, Some("cron"), Kind::Updated),
        event(1, Some("you"), Kind::Stopped),
        event(0, None, Kind::LoopStarted),
        event(0, None, Kind::LoopPassed { rounds: 1 }),
    ];
    let lines = activity_lines(&events, now, En);
    let lines: Vec<String> = lines
        .iter()
        .map(|(when, what)| format!("{when} {what}"))
        .collect();
    assert_eq!(
        lines,
        [
            "12:00 The check passed after 1 round",
            "12:00 The loop started",
            "11:00 You · Stopped",
            "10:00 cron · Task updated",
            "09:00 Claude (Reviewer) · The reviewer found nothing open",
            "08:00 Ran the failed step again",
            "07:00 Codex (Fixer) · Asked to run the failed step again",
            "06:00 Codex started fixing a failed step",
            "05:00 Failed: no room",
            "04:00 The reviewer sent it back · round 1",
            "03:00 Claude started reviewing",
            "02:00 Codex (Builder) · Moved to Review",
            "2d Codex started building",
            "2d You · Codex started a chat",
            "2d Claude (Planner) · The plan is ready for you",
            "2d Claude started planning",
            "3d You · Moved to Plan",
        ]
    );

    let project = Project::folder();
    project.task("001-act", "stage: review", "# Act");
    let (window, panel) = open(cx, TaskPanel::new);
    show(
        &panel,
        project.read().task(1).expect("the task"),
        Vec::new(),
        cx,
    );
    let height = |events: &[Event], cx: &mut TestAppContext| {
        let events = events.to_vec();
        cx.update(|cx| panel.update(cx, |panel, cx| panel.set_activity(events, cx)));
        frame(cx, window);
        bounds(cx, window, "task-activity").map(|part| part.size.height)
    };
    assert_eq!(height(&[], cx), None);
    let six = height(&events[..6], cx).expect("the part");
    assert!(!drawn(cx, window, "task-activity-all"));
    height(&events, cx);
    click(cx, window, "task-activity-all");
    assert!(!drawn(cx, window, "task-activity-all"));
    let all = bounds(cx, window, "task-activity").expect("the part");
    assert!(all.size.height > six * 2., "every line is drawn");
}

/// A versioned spec is the one on the task's branch, in its worktree; once the branch is merged and its worktree
/// gone, the one in the main checkout.
#[test]
fn versioned_spec_follows_the_task_branch_then_main() {
    let project = Project::repository();
    let tree = project.root().join(".glint/worktrees/080-task");
    let path = tree.to_string_lossy();
    project.git(&["worktree", "add", "-q", "-b", "glint/080-task", &path]);
    let spec = "docs/specs/120-example.md";
    let front = format!("stage: plan\nbranch: glint/080-task\nspec: {spec}");
    project.json_task("080-task", &front, |_| {});
    let written = project.write(&format!(".glint/worktrees/080-task/{spec}"), "# Plan");
    let spec_of = || {
        let snap = project.read();
        let entry = snap.task(80).expect("the task");
        assert!(entry.task.problems.is_empty(), "{:?}", entry.task.problems);
        entry.spec()
    };
    assert_eq!(spec_of(), Some(written.canonicalize().expect("the spec")));
    let git = |args: &[&str]| {
        glint_tools::test_support::git(&tree, args).expect("git");
    };
    git(&["add", spec]);
    git(&["commit", "-q", "-m", "Plan"]);
    project.git(&["merge", "-q", "--ff-only", "glint/080-task"]);
    project.git(&["worktree", "remove", &path]);
    let merged = project.root().join(spec).canonicalize().expect("the spec");
    assert_eq!(spec_of(), Some(merged));
}
