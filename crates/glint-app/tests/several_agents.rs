//! One request to several agents, in Glint's window: each works in a worktree of its own, the
//! Compare tab puts them side by side, and after a merge the others can go. The runs line and the
//! strip over the field are tested in `glint-agent-ui`.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use glint_agent::fake::{self, Step, codex as server};
use glint_agent::{Agent, EntryKind};
use glint_agent_ui::agent::compare::CompareView;
use glint_agent_ui::agent::{CompareRow, Place, RunPick, RunState, WorktreeCardText};
use glint_tabs::items::compare::CompareItem;
use glint_tabs::items::tools::ChangesItem;
use gpui_kit::{Entity, TestAppContext};
use serde_json::{Value, json};

use crate::app::{App, Chat, RESULT, agent, git, past_chat, repository, writes};
use crate::common::{self, Project};

const MESSAGE: &str = "Fix the caret blink";

fn project() -> Project {
    repository(&[("README.md", "Glint\n")])
}

/// Settings in which every Claude Code is one stand-in that answers with `turn`, in a session of
/// its own each time.
fn one_agent(turn: &[Step], project: &Project) -> Value {
    let mut steps = vec![Step::Read, fake::initialized(), Step::Read];
    steps.push(fake::session_started("{uuid:1}"));
    steps.extend_from_slice(turn);
    steps.push(Step::Say(RESULT.into()));
    let program = fake::write(&agent(project, "runs"), &steps).expect("the stand-in");
    json!({ "glint.agent.claudePath": program })
}

/// The commit that the project is on, as Glint names it.
fn head(project: &Project) -> String {
    git(project.root(), &["rev-parse", "--short", "HEAD"])
}

fn read(folder: &Path, file: &str) -> String {
    std::fs::read_to_string(folder.join(file)).unwrap_or_default()
}

impl App<'_> {
    /// Asks Claude Code and `others` at once, in a new chat: the chats of the runs, in order.
    fn ask_several(&mut self, others: &[Agent], attached: Option<PathBuf>) -> Vec<Chat> {
        let first = self.blank_chat();
        self.with(&first, |chat, _, cx| chat.start_in(Place::Several, cx));
        self.until("where the runs start", |app| {
            first.read_with(app.cx, |chat, cx| chat.start_note_text(cx).is_some())
        });
        self.with(&first, |chat, _, cx| {
            for agent in others {
                let model = String::new();
                chat.add_run(
                    RunPick {
                        agent: *agent,
                        model,
                    },
                    cx,
                );
            }
            // The one that Glint offers goes.
            chat.drop_run(1, cx);
            chat.attach_paths(attached, cx);
            chat.send(MESSAGE, cx);
        });
        self.until("a chat for each run", |app| {
            app.chats().len() == others.len() + 1
        });
        let runs = self.chats();
        assert_eq!(runs[0], first);
        runs
    }

    fn states(&mut self, runs: &[Chat]) -> Vec<RunState> {
        let state = |chat: &Chat| chat.read_with(self.cx, |chat, _| chat.run_state());
        runs.iter().map(state).collect()
    }

    fn all_are(&mut self, state: RunState, runs: &[Chat]) {
        self.until("the runs", |app| {
            app.states(runs).iter().all(|it| *it == state)
        });
    }

    /// The Compare tabs that are open.
    fn compare_tabs(&mut self) -> Vec<Entity<CompareView>> {
        self.workspace.read_with(self.cx, |ws, cx| {
            let tabs = ws.items_of::<CompareItem>(cx);
            tabs.iter().map(|tab| tab.read(cx).view().clone()).collect()
        })
    }

    fn compare(&mut self) -> Entity<CompareView> {
        self.run("glint.agent.compareRuns");
        let mut tabs = self.compare_tabs();
        assert_eq!(tabs.len(), 1);
        tabs.remove(0)
    }

    fn compared_rows(&mut self, compare: &Entity<CompareView>) -> Vec<CompareRow> {
        compare.read_with(self.cx, |compare, cx| compare.rows(cx))
    }

    /// Merges the work of `chat` through its card.
    fn merges(&mut self, chat: &Chat) {
        self.bring_to_front(chat);
        self.merge_card(chat);
        self.press("Merge", chat);
    }

    /// The card over the field of each run once one of them is merged.
    fn others_card(&mut self, chat: &Chat) -> Option<WorktreeCardText> {
        chat.read_with(self.cx, |chat, cx| chat.runs_card(cx))
    }

    /// Glint starts again: it knows of no group, and the chats come back as they were saved, with
    /// what Claude Code kept of them.
    fn restarts(&mut self, runs: Vec<Chat>) -> Vec<Chat> {
        let count = runs.len();
        for chat in runs {
            chat.read_with(self.cx, |chat, _| {
                let session = chat.session();
                past_chat(
                    session.session_id().expect("its id"),
                    MESSAGE,
                    session.cwd(),
                );
            });
            let tab = self.tab(&chat);
            drop(chat);
            self.act(|ws, window, cx| ws.close_item(tab, window, cx));
        }
        self.cx
            .update(|_, cx| glint_agent_ui::agent::forget_run_groups(cx));
        // The one closed last comes back first.
        let back = |app: &mut Self| app.act(|ws, window, cx| ws.reopen_closed_item(window, cx));
        let mut runs: Vec<Chat> = (0..count).map(|_| self.new_by(back)).collect();
        runs.reverse();
        runs
    }

    /// The place of `chat` in its group, and what the strip over its field says of it.
    fn strip(&mut self, chat: &Chat) -> (Option<usize>, Option<String>) {
        chat.read_with(self.cx, |chat, cx| {
            let index = chat.run_member().map(|member| member.index);
            (index, chat.runs_strip(cx).map(|strip| strip.label))
        })
    }
}

/// Each run has a worktree of its own, made from one commit and named for its agent, and gets the
/// message with what is attached to it. The blank chat is the first run, the others' tabs follow
/// it. The runs are kept for the next time.
#[gpui_kit::test]
fn several_agents_get_the_message(cx: &mut TestAppContext) {
    let project = project();
    let settings = one_agent(&writes("caret.rs", "fixed"), &project);
    project.write("notes.md", "notes\n");
    let mut app = App::open(&project, settings, cx);
    let runs = app.ask_several(&[Agent::Claude; 2], Some(project.path("notes.md")));
    app.all_are(RunState::Done, &runs);
    let base = git(project.root(), &["rev-parse", "HEAD"]);
    let names = ["claude", "claude-2", "claude-3"];
    for (index, (chat, name)) in runs.iter().zip(names).enumerate() {
        let folder = app.worktree(chat);
        let name = format!("fix-the-caret-blink-{name}");
        assert_eq!(folder.file_name().and_then(|it| it.to_str()), Some(&*name));
        assert_eq!(read(&folder, "caret.rs"), "fixed\n", "{name}");
        let (from, place, sent) = chat.read_with(app.cx, |chat, _| {
            let mut entries = chat.session().thread().entries().iter();
            let sent = entries.find_map(|entry| match &entry.kind {
                EntryKind::User { text, attachments } => Some((text.clone(), attachments.len())),
                _ => None,
            });
            let from = chat.chat_worktree().map(|it| it.base.commit.clone());
            (from, chat.run_member().map(|member| member.index), sent)
        });
        assert_eq!(from.as_deref(), Some(&*base), "{name}");
        assert_eq!(place, Some(index), "{name}");
        assert_eq!(sent, Some((MESSAGE.to_owned(), 1)), "{name}");
    }
    let kept = app.settings()["glint.agent.runs"].as_array().map(Vec::len);
    assert_eq!(kept, Some(3));
}

/// A stand-in Codex that writes a file in its one turn.
fn codex(project: &Project) -> String {
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::turn(5, "turn-1"));
    steps.extend(writes("caret.rs", "codex"));
    steps.extend(server::says("msg-1", "Done."));
    steps.extend(server::turn_ended("turn-1"));
    steps.push(Step::Read);
    let program = fake::write(&agent(project, "codex"), &steps);
    program.expect("the stand-in").display().to_string()
}

/// Different agents, each in a worktree that is set up for it. One that is not installed says so in
/// its chat, and the others work. The Compare tab names each, and the cost of those that tell it.
#[gpui_kit::test]
fn each_agent_works_in_its_own_worktree(cx: &mut TestAppContext) {
    let project = project();
    let costs = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"total_cost_usd":0.42}"#;
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("claude"),
        Step::Read,
    ];
    steps.extend(writes("caret.rs", "claude"));
    steps.extend([Step::Say(costs.into()), Step::Read]);
    let claude = fake::write(&agent(&project, "claude"), &steps).expect("the stand-in");
    let settings = json!({
        "glint.agent.claudePath": claude,
        "glint.agent.codexPath": codex(&project),
        "glint.agent.cursorPath": "/nonexistent/cursor-agent",
        "glint.agent.worktreeSetup": ["echo ready > set-up.txt"],
    });
    let mut app = App::open(&project, settings, cx);
    let runs = app.ask_several(&[Agent::Codex, Agent::Cursor], None);
    let outcomes = [RunState::Done, RunState::Done, RunState::Failed];
    app.until("the outcomes", |app| app.states(&runs) == outcomes);
    for (chat, wrote) in runs.iter().zip(["claude\n", "codex\n", ""]) {
        let folder = app.worktree(chat);
        assert_eq!(read(&folder, "caret.rs"), wrote, "{folder:?}");
        assert_eq!(read(&folder, "set-up.txt"), "ready\n", "{folder:?}");
    }
    assert!(runs[2].read_with(app.cx, |chat, _| chat.offers_install()));
    let strip = runs[0].read_with(app.cx, |chat, cx| chat.runs_strip(cx));
    let chips: Vec<RunState> = strip
        .expect("the strip")
        .chips
        .iter()
        .map(|chip| chip.1)
        .collect();
    assert_eq!(chips, outcomes);
    let compare = app.compare();
    let rows = app.compared_rows(&compare);
    let rows: Vec<_> = rows.iter().map(|row| (&*row.agent, &*row.cost)).collect();
    assert_eq!(
        rows,
        [("Claude Code", "$0.42"), ("Codex", "—"), ("Cursor", "—")]
    );
}

/// One Compare tab a group, with where its runs started and how each is doing. Review opens that
/// run's changes, Merge… its merge card in its chat, once its turn has ended.
#[gpui_kit::test]
fn the_compare_tab(cx: &mut TestAppContext) {
    let mut turn = vec![Step::Wait("go".into())];
    turn.extend(writes("caret.rs", "fixed"));
    let project = project();
    let mut app = App::open(&project, one_agent(&turn, &project), cx);
    let runs = app.ask_several(&[Agent::Claude], None);
    app.all_are(RunState::Working, &runs);
    let compare = app.compare();
    let (title, header) = compare.read_with(app.cx, |compare, cx| {
        (compare.title(cx), compare.header(cx))
    });
    assert_eq!(title, "Compare · Fix the caret blink");
    let from = format!("2 runs from main at {}", head(&project));
    assert_eq!(header, Some(from));
    let waits = Some("Merge when Claude Code is done.");
    for row in app.compared_rows(&compare) {
        assert!(row.state_text.starts_with("Working · "), "{row:?}");
        assert_eq!(row.blocked.as_deref(), waits);
    }

    fake::open_gate(&agent(&project, "runs"), "go").expect("the gate");
    app.all_are(RunState::Done, &runs);
    app.until("the changes", |app| {
        let rows = app.compared_rows(&compare);
        rows.iter().all(|row| row.changes == "1 file +1 −0")
    });
    let done = CompareRow {
        agent: "Claude Code".into(),
        model: "Default".into(),
        state: RunState::Done,
        state_text: "Done in 1 min".into(),
        changes: "1 file +1 −0".into(),
        cost: "—".into(),
        blocked: None,
        merged: false,
    };
    assert_eq!(app.compared_rows(&compare), [done.clone(), done]);

    common::click(("agent-compare-review", 1_usize), app.cx);
    let bound = app.workspace.read_with(app.cx, |ws, cx| {
        let tabs = ws.items_of::<ChangesItem>(cx);
        let folder = |tab: &Entity<ChangesItem>| tab.read(cx).worktree().map(|it| it.path);
        tabs.iter().filter_map(folder).collect::<Vec<_>>()
    });
    assert_eq!(bound, [app.worktree(&runs[1])]);
    assert_eq!(app.compare(), compare, "another tab for the same group");
    common::click(("agent-compare-merge", 0_usize), app.cx);
    let card = app.card_with("Merge", &runs[0]);
    assert_eq!(
        card.title,
        "Merge glint/fix-the-caret-blink-claude into main"
    );
    assert_eq!(app.card(&runs[1]), None);
}

/// After a merge the worktrees of the other runs can go, once none of them is at work, and only
/// with what the card names: when one of them changed since, it asks again.
#[gpui_kit::test]
fn after_a_merge_the_others_can_go(cx: &mut TestAppContext) {
    // The third run waits for the file `go` in the project.
    let project = project();
    let go = project.path("go");
    let held = format!(
        r#"case "$PWD" in *-claude-3) while [ ! -f '{}' ]; do sleep 0.02; done ;; esac"#,
        go.display()
    );
    let mut turn = vec![Step::Shell(held)];
    turn.extend(writes("caret.rs", "fixed"));
    let mut app = App::open(&project, one_agent(&turn, &project), cx);
    let runs = app.ask_several(&[Agent::Claude; 2], None);
    app.until("two done and one at work", |app| {
        app.states(&runs) == [RunState::Done, RunState::Done, RunState::Working]
    });
    let folders: Vec<PathBuf> = runs.iter().map(|chat| app.worktree(chat)).collect();
    app.merges(&runs[0]);
    let waits = "Remove them when Claude Code is done.".to_owned();
    app.until("the others' card", |app| {
        let card = app.others_card(&runs[0]);
        card.is_some_and(|card| card.lines.contains(&waits))
    });
    assert_eq!(app.dimmed("agent-runs-remove").as_deref(), Some(""));
    // By its command, or a click that comes late.
    app.with(&runs[0], |chat, _, cx| chat.remove_other_runs(cx));

    std::fs::write(&go, "").expect("go");
    app.all_are(RunState::Done, &runs);
    let offered = |names: &[&str]| {
        let mut lines = vec!["2 worktrees, their branches and their chats' changes".to_owned()];
        lines.extend(names.iter().map(|name| {
            format!(
                "Claude Code's run on glint/fix-the-caret-blink-{name}: 1 changed file that is \
                 not committed"
            )
        }));
        Some(WorktreeCardText {
            title: "Remove the other runs' worktrees?".into(),
            lines,
            buttons: vec!["Remove Worktrees".into(), "Keep Them".into()],
        })
    };
    // As it was at the merge: the third had written nothing yet.
    app.shows(offered(&["claude-2"]), |app| app.others_card(&runs[1]));
    let (_, says) = app.strip(&runs[2]);
    assert_eq!(says.as_deref(), Some("Merged Claude Code's run"));

    app.bring_to_front(&runs[2]);
    common::click("agent-runs-remove", app.cx);
    let both = offered(&["claude-2", "claude-3"]);
    app.shows(both, |app| app.others_card(&runs[1]));
    assert!(folders.iter().all(|folder| folder.exists()));
    common::click("agent-runs-remove", app.cx);
    app.until("the others to go", |_| {
        !folders[1].exists() && !folders[2].exists()
    });
    assert!(folders[0].exists());
    assert_eq!(app.others_card(&runs[0]), None);
}

/// After a restart the runs are a group again, with their Compare tab. A card that was not answered
/// comes back, with what the other would lose. Keep Them keeps it, and is not asked again.
#[gpui_kit::test]
fn the_group_comes_back(cx: &mut TestAppContext) {
    let project = project();
    let settings = one_agent(&writes("caret.rs", "fixed"), &project);
    let mut app = App::open(&project, settings, cx);
    let runs = app.ask_several(&[Agent::Claude], None);
    app.all_are(RunState::Done, &runs);
    let folder = app.worktree(&runs[1]);

    let runs = app.restarts(runs);
    for (index, chat) in runs.iter().enumerate() {
        let says = format!("Run {} of 2", index + 1);
        assert_eq!(app.strip(chat), (Some(index), Some(says)));
    }
    let compare = app.compare();
    let (title, header, rows) = compare.read_with(app.cx, |compare, cx| {
        (
            compare.title(cx),
            compare.header(cx),
            compare.rows(cx).len(),
        )
    });
    let from = format!("2 runs from main at {}", head(&project));
    assert_eq!(
        (title.as_str(), header, rows),
        ("Compare · Fix the caret blink", Some(from), 2)
    );

    app.merges(&runs[0]);
    let asks = Some(WorktreeCardText {
        title: "Remove the other runs' worktrees?".into(),
        lines: vec![
            "1 worktree, its branch and its chat's changes".into(),
            "Claude Code's run on glint/fix-the-caret-blink-claude-2: 1 changed file that is not \
             committed"
                .into(),
        ],
        buttons: vec!["Remove Worktrees".into(), "Keep Them".into()],
    });
    app.shows(asks.clone(), |app| app.others_card(&runs[1]));
    let runs = app.restarts(runs);
    app.shows(asks, |app| app.others_card(&runs[1]));
    app.bring_to_front(&runs[1]);
    common::click("agent-runs-keep", app.cx);
    assert_eq!(app.others_card(&runs[1]), None);

    let runs = app.restarts(runs);
    let merged = Some("Merged Claude Code's run".to_owned());
    assert_eq!(app.strip(&runs[1]), (Some(1), merged));
    assert_eq!(app.others_card(&runs[1]), None);
    assert!(folder.exists());
}
