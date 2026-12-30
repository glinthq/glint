//! A task whose builder finished: when it counts as finished, and what its build chat says.

extern crate gpui_kit as gpui;

use crate::common;

use common::*;
use glint_agent::Agent::Claude;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::chats_list::{Row, State};
use glint_tasks::Role;
use glint_work_ui::{Need, RoleChats, agent_finished, need_of};
use gpui_kit::TestAppContext;

/// A task is finished when it is In Progress, its builder's chat ended its turn, and no chat of it
/// works or waits; the builder is the runner's build chat, else the task's latest chat.
#[test]
fn when_a_builder_has_finished() {
    let project = Project::folder();
    for (name, stage) in [
        ("001-one", "in-progress"),
        ("002-two", "review"),
        ("003-three", "plan"),
        ("004-four", "done"),
    ] {
        project.task(name, &format!("stage: {stage}"), "# A task");
    }
    let snap = project.read();
    let chat = |id: &str, state| project.chat(Claude, id, state);
    let plan = chat("plan", Some(State::Idle));
    let built = chat("built", Some(State::Unseen));
    let idle = chat("idle", Some(State::Idle));
    let works = chat("works", Some(State::Working));
    let asks = chat("asks", Some(State::NeedsYou));
    let past = chat("past", None);
    let roles = |chats: &[(Role, &Row)]| {
        let mut known = RoleChats::default();
        for (role, chat) in chats {
            known.set(*role, key(chat));
        }
        Some(known)
    };
    use Role::{Build, Plan};
    let planned = roles(&[(Plan, &plan)]);
    let building = roles(&[(Plan, &plan), (Build, &works)]);
    let finished = roles(&[(Plan, &plan), (Build, &built)]);
    let stopped = Some(Need::Finished);
    #[rustfmt::skip]
    let cases: [(u32, _, &[&Row], _, _); 11] = [
        (1, &finished, &[&plan, &built], stopped, "its builder ended its turn"),
        (1, &planned, &[&plan], None, "its builder has not started"),
        (1, &building, &[&plan, &works], None, "its builder works"),
        (1, &finished, &[&built, &works], None, "another chat of it works"),
        (1, &None, &[&idle], stopped, "its latest chat ended its turn"),
        (1, &None, &[&idle, &works], None, "its latest chat works"),
        (1, &None, &[&past], None, "nobody knows whether a past chat ended its turn"),
        (1, &None, &[&asks, &idle], Some(Need::NeedsYou), "a chat of it waits for the person"),
        (2, &None, &[&idle], Some(Need::Review), "it is in review"),
        (3, &None, &[&idle], None, "a plan is not built"),
        (4, &None, &[&asks], None, "a done task needs nothing"),
    ];
    for (number, known, chats, need, why) in cases {
        let entry = snap.task(number).expect("the task");
        assert_eq!(need_of(entry, chats, known.as_ref()), need, "{why}");
        let finished = agent_finished(entry, chats, known.as_ref());
        assert_eq!(finished, need == stopped, "{why}");
    }
}

/// The build chat says that its agent stopped for as long as the window says so.
#[gpui_kit::test]
fn the_build_chat_says_its_agent_stopped(cx: &mut TestAppContext) {
    let project = Project::folder();
    // The chat looks for its agents on threads of their own; on Windows that search is slow
    // enough to wake the chat while the test runs.
    cx.executor().allow_parking();
    let root = project.root().to_path_buf();
    let (window, view) = open(cx, |window, cx| AgentView::new(Some(root), "", window, cx));
    for finished in [false, true, false] {
        cx.update(|cx| view.update(cx, |view, cx| view.set_task_finished(finished, cx)));
        frame(cx, window);
        assert_eq!(drawn(cx, window, "agent-task-finished"), finished);
    }
}
