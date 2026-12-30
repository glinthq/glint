//! Continuing a chat in another agent: a new chat beside the old one, with its title, its worktree
//! and its history. The agents are stand-in CLIs (`glint_agent::fake`), which note what they read.
#![cfg(unix)]

use std::time::Duration;

use glint_agent::fake::{self, Step, codex};
use glint_agent::{Agent, handoff};
use glint_base::tools::Dock;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Modifiers, Pixels, TestAppContext, point, px};
use serde_json::{Value, json};

use crate::app::{App, agent, replies, repository};
use crate::common::{self, Project};

/// Settings with a stand-in Codex that answers one message with `reply`, and with no Cursor.
fn agents(project: &Project, reply: &str) -> Value {
    let steps = [
        codex::handshake(true),
        codex::thread("new"),
        codex::next_turn("turn"),
        codex::says("reply", reply),
        codex::turn_ended("turn"),
    ];
    let program = fake::write(&agent(project, "codex"), &steps.concat());
    json!({
        "glint.agent.codexPath": program.expect("the stand-in"),
        "glint.agent.cursorPath": project.path("no-cursor"),
    })
}

/// A window with these agents. The right panel has room for the chat's agent menu.
fn window<'a>(project: &'a Project, reply: &str, cx: &'a mut TestAppContext) -> App<'a> {
    let mut app = App::open(project, agents(project, reply), cx);
    app.act(|ws, _, cx| ws.set_dock_size(Dock::Right, 700., cx));
    app
}

impl App<'_> {
    /// Opens the agent menu of the chat in sight, and points at its "Continue in…".
    #[track_caller]
    fn points_at_continue_in(&mut self) {
        let looks = |app: &mut Self| {
            let chats = app.chats();
            let mut chats = chats.iter();
            chats.any(|chat| chat.read_with(app.cx, |chat, _| chat.is_looking_for_clis()))
        };
        self.until("the look for the agents", |app| !looks(app));
        common::click("agent-agent", self.cx);
        self.cx.update(|window, cx| {
            let mut menu = window.within("popup-menu");
            let row = (0..20_usize).find(|row| {
                let found = menu.find_all(*row);
                found.iter().any(|row| row.label() == Some("Continue in…"))
            });
            menu.hover(row.expect("Continue in…"), cx);
            window.render_frame(cx);
        });
    }

    /// The agents it offers.
    #[track_caller]
    fn agents_to_continue_in(&mut self) -> Vec<String> {
        self.points_at_continue_in();
        self.cx.update(|window, _| {
            let submenu = window.within("submenu");
            let rows = (0..20_usize).map_while(|row| submenu.try_find(row));
            let labels = rows.map(|row| row.label().unwrap_or_default().to_owned());
            labels.collect()
        })
    }

    /// Clicks the words of a link, which begin `from` its left edge.
    #[track_caller]
    fn follows_link(&mut self, link: &'static str, from: Pixels) {
        common::frame(self.cx);
        let link = self.cx.debug_bounds(link).expect("the link");
        let words = link.origin + point(from + px(10.), link.size.height / 2.);
        self.cx.simulate_click(words, Modifiers::none());
        common::settle(self.cx);
    }
}

/// Codex picked in the agent menu: the chat goes on in a new one right after it, with its title and
/// its worktree, and its history goes with the person's first message, which the thread shows alone.
/// The old chat stays to read, and each has a link to the other.
#[gpui_kit::test]
fn continue_in_codex(cx: &mut TestAppContext) {
    let project = repository(&[("a.rs", "fn a() {}\n")]);
    let mut app = window(&project, "Carrying on.", cx);
    let old = app.worktree_chat("Fix the parser", &[replies("Looked at it.")]);
    let worktree = app.worktree(&old);
    let last = app.blank_chat();
    app.bring_to_front(&old);

    let new = app.new_by(|app| {
        assert_eq!(app.agents_to_continue_in(), ["Codex"]);
        app.cx
            .update(|window, cx| window.within("submenu").click(0_usize, cx));
        common::settle(app.cx);
    });
    let order = [old.clone(), new.clone(), last];
    assert_eq!((app.chats(), app.live()), (order.to_vec(), order.to_vec()));
    assert_eq!(app.worktree(&new), worktree);
    new.read_with(app.cx, |new, _| {
        assert_eq!(new.agent(), Agent::Codex);
        assert_eq!(new.title().as_deref(), Some("Fix the parser"));
        assert_eq!(new.session().cwd(), worktree);
        assert!(!new.is_blank(), "its agent is fixed");
        let from = new.continued_from().expect("where it came from");
        assert_eq!(
            (from.agent, from.carried, from.total),
            (Agent::Claude, 2, 2)
        );
    });

    // Its field is empty and has the keyboard.
    common::typed("Now write the test", app.cx);
    common::keys("enter", app.cx);
    app.until("the turn", |app| app.turns(&new) == 1 && !app.runs(&new));
    assert_eq!(app.said(&new), ["Now write the test"]);
    assert_eq!(app.answers(&new), ["Carrying on."]);
    let told = fake::received(&agent(&project, "codex")).join("\n");
    let parts = [
        "This is the history of a chat with Claude Code",
        "Fix the parser",
        "Looked at it.",
        "Now write the test",
    ];
    let at = parts.map(|part| {
        told.find(part)
            .unwrap_or_else(|| panic!("no {part}: {told}"))
    });
    assert!(at.is_sorted(), "{told}");
    let whole = handoff::file_in(&handoff::folder(), "Fix-the-parser");
    let whole = std::fs::read_to_string(whole).expect("the whole chat");
    assert!(whole.contains("Fix the parser") && whole.contains("Looked at it."));

    // The old one has a line in place of its field, and sends nothing more.
    app.follows_link("agent-continued-from-link", px(0.));
    assert!(app.in_sight(&old));
    common::frame(app.cx);
    assert!(app.cx.debug_bounds("agent-composer-row").is_none());
    old.read_with(app.cx, |old, cx| {
        assert!(old.chat_worktree().is_none());
        let blocked = old.continue_blocked(glint_ui::locale(cx));
        assert_eq!(blocked.as_deref(), Some("This chat continues in Codex."));
    });
    app.with(&old, |old, _, cx| old.send("One more thing", cx));
    assert_eq!(app.said(&old), ["Fix the parser"]);
    // After the line's icon.
    app.follows_link("agent-continued-in", px(18.));
    assert!(app.in_sight(&new) && !app.in_sight(&old));
}

/// Only between turns, and only in an agent that is installed. The command asks in the field, whose
/// list names the same agents.
#[gpui_kit::test]
fn dimmed_while_running(cx: &mut TestAppContext) {
    let project = repository(&[("a.rs", "fn a() {}\n")]);
    let mut app = window(&project, "", cx);
    let turn = [replies("Working."), vec![Step::Wait("end".into())]].concat();
    let chat = app.new_chat("held", &[turn]);
    app.with(&chat, |chat, _, cx| chat.send("Fix the parser", cx));
    app.until("the reply", |app| app.answers(&chat) == ["Working."]);
    app.points_at_continue_in();
    app.cx.executor().advance_clock(Duration::from_secs(2));
    app.cx.run_until_parked();
    common::frame(app.cx);
    let why = app.cx.debug_bounds("reason: Stop the agent first");
    assert!(why.is_some());
    common::keys("escape", app.cx);
    app.with(&chat, |chat, window, cx| {
        chat.continue_in(Agent::Codex, window, cx)
    });
    assert_eq!(app.only_chat(), chat);

    fake::open_gate(&agent(&project, "held"), "end").expect("the gate");
    app.until("the end of the turn", |app| !app.runs(&chat));
    assert_eq!(app.agents_to_continue_in(), ["Codex"]);
    common::keys("escape escape", app.cx);
    app.with(&chat, |chat, window, cx| {
        chat.continue_in(Agent::Cursor, window, cx)
    });
    assert_eq!(app.only_chat(), chat);
    app.run("glint.agent.continueIn");
    common::typed("co", app.cx);
    let field = chat.read_with(app.cx, |chat, cx| chat.draft(cx));
    assert_eq!(field, "/continue co");
}
