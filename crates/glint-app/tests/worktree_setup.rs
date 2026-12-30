//! A new worktree is set up before its agent starts, and cleaned up before it goes, in Glint's
//! window. Where the commands come from is tested in `glint-settings`, how they run in
//! `glint-agent`, both beside their code.

#![cfg(unix)]

use std::path::Path;

use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::{Place, SetupStepText};
use glint_platform::process::group_alive;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Modifiers, SharedString, TestAppContext};
use serde_json::json;

use crate::app::{App, Chat, agent, removal_waits, repository, told, writes};
use crate::common::{self, Project};
use crate::worktrees::past_chat;

/// A command that ends once the test has written `go` into the project's folder.
const HOLD: &str = r#"while [ ! -f "$ROOT_WORKTREE_PATH/go" ]; do sleep 0.02; done"#;

/// A project that the person trusts, by the rule of the real app.
fn trusted(files: &[(&str, &str)]) -> Project {
    let project = repository(files);
    glint_base::project::use_agent_trust();
    glint_base::persistence::trust_folder(project.root()).expect("trusted");
    project
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

impl App<'_> {
    /// A new chat whose first message `text` makes its worktree. It is sent, and nothing more.
    fn starts(&mut self, text: &str, turns: &[Vec<Step>]) -> Chat {
        let chat = self.new_chat(&text.replace(' ', "-"), turns);
        self.with(&chat, |chat, _, cx| {
            chat.start_in(Place::Worktree, cx);
            chat.send(text, cx);
        });
        chat
    }

    /// What `chat` says of the last setup of its worktree.
    fn setup(&mut self, chat: &Chat) -> SetupStepText {
        chat.read_with(self.cx, |chat, cx| chat.setup_step(cx).unwrap_or_default())
    }

    fn setup_is(&mut self, title: &str, chat: &Chat) -> SetupStepText {
        self.until(title, |app| app.setup(chat).title == title);
        self.setup(chat)
    }

    /// The number of the thread's entry that says it, the last one of its title.
    fn setup_entry(&mut self, chat: &Chat) -> u64 {
        let title = self.setup(chat).title;
        chat.read_with(self.cx, |chat, _| {
            let mut entries = chat.session().thread().entries().iter();
            let says = |entry: &&glint_agent::Entry| match &entry.kind {
                glint_agent::EntryKind::Notice { text, .. } => *text == title,
                _ => false,
            };
            entries.rfind(says).expect("its entry").id.0
        })
    }

    /// The id of the button `label` there.
    fn setup_button(&mut self, label: &str, chat: &Chat) -> SharedString {
        let buttons = self.setup(chat).buttons;
        let index = buttons.iter().position(|button| button == label);
        let index = index.unwrap_or_else(|| panic!("no {label:?} in {buttons:?}"));
        format!("agent-setup-{}-{index}", self.setup_entry(chat)).into()
    }

    fn press_setup(&mut self, label: &str, chat: &Chat) {
        let button = self.setup_button(label, chat);
        common::click(button, self.cx);
    }

    /// Whether the agent of `chat` has been told anything yet.
    fn agent_works(&mut self, chat: &Chat) -> bool {
        self.turns(chat) > 0
            || chat.read_with(self.cx, |chat, _| chat.session().thread().is_running())
    }
}

/// The setup runs in the new worktree, where the files that `.worktreeinclude` names are, before
/// the agent starts. Meanwhile further messages, Merge and Remove wait. A line in the thread says
/// what runs, and in the end what it printed and where its commands are from. `orca.yaml`, read for
/// its shared folders alone, is broken: that is said once.
#[gpui_kit::test]
fn the_agent_starts_after_the_setup(cx: &mut TestAppContext) {
    let first = format!("cat .env > seen.txt; echo one; {HOLD}");
    let commands = json!({ "setup-worktree": [first, "mv seen.txt ready.txt; echo two"] });
    let project = trusted(&[
        (".cursor/worktrees.json", &commands.to_string()),
        (".gitignore", ".env\ngo\n"),
        (".worktreeinclude", ".env\n"),
        ("orca.yaml", "worktree: [unclosed\n"),
    ]);
    project.write(".env", "SECRET=1\n");
    let mut app = App::open(&project, json!({}), cx);
    let looks = vec![Step::Shell("cat ready.txt > agent-saw.txt".into())];
    let chat = app.starts("Fix it", &[looks, vec![]]);
    app.until("the first command's output", |app| {
        app.setup(&chat).lines == ["one"]
    });
    let running = SetupStepText {
        title: "Setting up the worktree".into(),
        detail: first,
        open: true,
        lines: vec!["one".into()],
        ..Default::default()
    };
    assert_eq!(app.setup(&chat), running);
    app.with(&chat, |chat, _, cx| chat.send("And test it", cx));
    assert!(!app.agent_works(&chat));
    let waits = Some("The worktree is being set up.");
    app.with(&chat, |chat, _, cx| chat.git_changed(cx));
    app.until("the bar over the field", |app| {
        app.cx.debug_bounds("agent-worktree-bar").is_some()
    });
    assert_eq!(app.dimmed("agent-worktree-merge").as_deref(), waits);
    let removes = |app: &mut App| chat.read_with(app.cx, |chat, _| removal_waits(chat));
    assert_eq!(removes(&mut app).as_deref(), waits);

    project.write("go", "");
    app.until("both turns", |app| {
        app.turns(&chat) == 2 && !app.runs(&chat)
    });
    let worktree = app.worktree(&chat);
    assert_eq!(text(&worktree.join("agent-saw.txt")), "SECRET=1\n");
    assert_eq!(told(&project, "Fix-it"), ["Fix it", "And test it"]);
    assert_eq!(app.dimmed("agent-worktree-merge"), None);
    assert_eq!(removes(&mut app), None);
    let done = app.setup(&chat);
    assert_eq!(done.title, "Set up the worktree");
    let took = done.detail.strip_prefix("2 commands · ");
    assert!(
        took.is_some_and(|took| took.ends_with('s')),
        "{}",
        done.detail
    );
    assert!(!done.open && done.buttons.is_empty());
    let line = format!("agent-line-{}", app.setup_entry(&chat));
    common::frame(app.cx);
    let line = app.cx.debug_bounds(line.leak()).expect("its line");
    app.cx.simulate_click(line.center(), Modifiers::none());
    let opened = app.setup(&chat);
    assert!(opened.open);
    assert_eq!(opened.from.as_deref(), Some("From .cursor/worktrees.json"));
    assert_eq!(opened.lines, ["one", "two"]);
    let mut notes = app.notes(&chat);
    notes.retain(|note| note.starts_with("Could not read orca.yaml: "));
    assert_eq!(notes.len(), 1, "{notes:?}");
}

/// A setup that failed, or that the person stopped, leaves the agent and the message waiting. Retry
/// runs it again from its first command, Start Anyway goes on without it. Stop right after Retry,
/// while the commands are read again, ends it too. So does closing the chat, which leaves the
/// worktree.
#[gpui_kit::test]
fn a_failed_or_stopped_setup_waits_for_the_person(cx: &mut TestAppContext) {
    let project = trusted(&[("README.md", "Glint\n")]);
    let fails = r#"test -f "$ROOT_WORKTREE_PATH/fixed" || { echo broken; exit 3; }"#;
    let holds = format!(r#"echo $$ > "$ROOT_WORKTREE_PATH/setup.pid"; {HOLD}"#);
    let settings = json!({ "glint.agent.worktreeSetup": [fails, holds, "echo ran > ran.txt"] });
    let mut app = App::open(&project, settings, cx);
    let pid = || text(&project.path("setup.pid")).trim().parse::<u32>().ok();

    let chat = app.starts("Fix it", &[writes("fixed.txt", "fixed")]);
    let failed = app.setup_is("Worktree setup failed", &chat);
    let offers = ["Retry", "Start Anyway"];
    let expected = SetupStepText {
        title: "Worktree setup failed".into(),
        detail: format!("{fails} exited with code 3"),
        error: true,
        open: true,
        from: Some("From glint.agent.worktreeSetup".into()),
        lines: vec!["broken".into()],
        buttons: offers.map(String::from).to_vec(),
        ..Default::default()
    };
    assert_eq!(failed, expected);
    assert!(!app.agent_works(&chat));

    project.write("fixed", "");
    app.press_setup("Retry", &chat);
    app.until("the second command", |_| pid().is_some());
    let runs = app.setup_is("Setting up the worktree", &chat);
    assert_eq!((runs.detail, runs.lines), (holds, vec![]));
    let running = pid().expect("its process");
    assert!(group_alive(running));
    common::click("agent-send", app.cx);
    let stopped = app.setup_is("Worktree setup stopped", &chat);
    assert_eq!(stopped.buttons, offers);
    app.until("its process to end", |_| !group_alive(running));

    // Nothing would hold it now.
    project.write("go", "");
    let retry = app.setup_button("Retry", &chat);
    common::frame(app.cx);
    app.cx.update(|window, cx| {
        window.click(retry, cx);
        window.render_frame(cx);
        window.click("agent-send", cx);
    });
    app.setup_is("Worktree setup stopped", &chat);
    assert!(!app.agent_works(&chat));

    app.press_setup("Start Anyway", &chat);
    app.until("the turn", |app| app.turns(&chat) == 1);
    let worktree = app.worktree(&chat);
    assert_eq!(text(&worktree.join("fixed.txt")).trim(), "fixed");
    assert!(app.setup(&chat).buttons.is_empty());

    std::fs::remove_file(project.path("go")).expect("go");
    std::fs::remove_file(project.path("setup.pid")).expect("setup.pid");
    let closed = app.starts("Close it", &[vec![]]);
    app.until("its second command", |_| pid().is_some());
    let running = pid().expect("its process");
    let kept = app.worktree(&closed);
    let tab = app.tab(&closed);
    drop(closed);
    app.act(|ws, window, cx| ws.close_item(tab, window, cx));
    app.until("its process to end", |_| !group_alive(running));
    assert!(kept.exists());
    // Whatever was stopped has had the time to go on.
    assert!(!worktree.join("ran.txt").exists() && !kept.join("ran.txt").exists());
}

/// The commands of a folder that the person does not trust never run, neither for a new worktree
/// nor before one goes. Trust Folder runs the setup that waits; from then on the clean-up runs too,
/// in the worktree, once the person has agreed to the removal.
#[gpui_kit::test]
fn an_untrusted_folder_runs_no_setup_and_no_cleanup(cx: &mut TestAppContext) {
    let project = repository(&[("README.md", "Glint\n")]);
    glint_base::project::use_agent_trust();
    let cleanup = r#"test -d "$ORCA_WORKTREE_PATH" && echo "$CONDUCTOR_WORKSPACE_NAME" > "$ROOT_WORKTREE_PATH/cleaned.txt""#;
    let settings = json!({
        "glint.agent.worktreeSetup": ["echo ran > ran.txt"],
        "glint.agent.worktreeCleanup": [cleanup],
    });
    let mut app = App::open(&project, settings, cx);
    let not_run = "Worktree setup not run: this folder is not trusted.";

    let without = app.starts("Go without", &[vec![]]);
    let waits = app.setup_is(not_run, &without);
    assert_eq!(waits.buttons, ["Trust Folder", "Start Without Setup"]);
    assert!(!app.agent_works(&without));
    app.press_setup("Start Without Setup", &without);
    app.until("the turn", |app| app.turns(&without) == 1);
    let worktree = app.worktree(&without);
    assert!(!worktree.join("ran.txt").exists());
    app.run("glint.agent.removeWorktree");
    app.until("the removal", |_| !worktree.exists());
    assert!(!project.path("cleaned.txt").exists());

    let trusts = app.starts("Trust it", &[vec![]]);
    app.setup_is(not_run, &trusts);
    app.press_setup("Trust Folder", &trusts);
    app.until("the turn", |app| app.turns(&trusts) == 1);
    let worktree = app.worktree(&trusts);
    assert_eq!(app.setup(&trusts).title, "Set up the worktree");
    assert!(worktree.join("ran.txt").exists());
    app.run("glint.agent.removeWorktree");
    app.card_with("Remove", &trusts);
    assert!(!project.path("cleaned.txt").exists());
    app.press("Remove", &trusts);
    app.until("the removal", |_| !worktree.exists());
    assert_eq!(text(&project.path("cleaned.txt")), "trust-it\n");
}

/// Run Worktree Setup runs it again at the end of the thread. It is offered in a worktree chat of a
/// project with a setup, while no turn runs there.
#[gpui_kit::test]
fn run_worktree_setup_again(cx: &mut TestAppContext) {
    let project = trusted(&[("README.md", "Glint\n")]);
    let settings = json!({ "glint.agent.worktreeSetup": ["echo ran >> count.txt"] });
    let mut app = App::open(&project, settings, cx);
    let command = "glint.agent.runWorktreeSetup";
    let offered = |app: &mut App| {
        let commands = app.act(|ws, _, cx| ws.palette_commands(cx));
        commands.iter().any(|offered| offered == command)
    };
    let local = app.new_chat("local", &[vec![]]);
    app.say("Stay here", &local);
    assert_eq!(app.setup(&local), SetupStepText::default());
    assert!(!offered(&mut app));

    let turns = [vec![], vec![Step::Wait("busy".into())]];
    let chat = app.worktree_chat("Run it", &turns);
    let ran = app.worktree(&chat).join("count.txt");
    assert_eq!(text(&ran), "ran\n");
    assert!(offered(&mut app));
    let first = app.setup_entry(&chat);
    app.run(command);
    app.until("the setup again", |app| {
        app.setup_entry(&chat) > first && app.setup(&chat).title == "Set up the worktree"
    });
    assert_eq!(text(&ran), "ran\nran\n");
    let notes = app.notes(&chat);
    assert_eq!(
        notes.last().map(String::as_str),
        Some("Set up the worktree")
    );

    app.with(&chat, |chat, _, cx| chat.send("Work on it", cx));
    assert!(app.agent_works(&chat) && !offered(&mut app));
    fake::open_gate(&agent(&project, "Run-it"), "busy").expect("the gate");
    app.until("the turn", |app| app.turns(&chat) == 2);
    assert!(offered(&mut app));

    common::settings("{}", app.cx);
    app.worktree_chat("Nothing to set up", &[vec![]]);
    assert!(!offered(&mut app), "no setup");
}

/// A clean-up that fails keeps the worktree until the person decides. It is not begun anew when
/// another chat of the worktree goes to the Trash meanwhile.
#[gpui_kit::test]
fn a_failed_cleanup_asks(cx: &mut TestAppContext) {
    let project = trusted(&[("README.md", "Glint\n")]);
    let ran = project.path("ran");
    let runs = r#"echo ran >> "$ROOT_WORKTREE_PATH/ran""#;
    let settings = json!({ "glint.agent.worktreeCleanup": [runs, HOLD, "echo cannot; exit 1"] });
    let mut app = App::open(&project, settings, cx);
    let chat = app.worktree_chat("Keep it", &[vec![]]);
    let worktree = app.worktree(&chat);
    app.run("glint.agent.removeWorktree");
    app.until("the clean-up", |_| text(&ran) == "ran\n");
    let other = past_chat(&project, "keep-it", "other");
    app.with(&chat, |chat, _, cx| chat.trash_with_worktree(other, cx));
    project.write("go", "");
    let failed = app.card_with("Remove Anyway", &chat);
    assert_eq!(text(&ran), "ran\n");
    let why = "Cleanup failed: echo cannot; exit 1 exited with code 1";
    assert_eq!(failed.title, why);
    assert_eq!(failed.lines, ["cannot"]);
    assert_eq!(failed.buttons, ["Remove Anyway", "Keep Worktree"]);
    common::click("agent-cleanup-keep", app.cx);
    assert_eq!(app.card(&chat), None);
    assert!(worktree.exists());
    app.run("glint.agent.removeWorktree");
    app.card_with("Remove Anyway", &chat);
    common::click("agent-cleanup-remove", app.cx);
    app.until("the removal", |_| !worktree.exists());
}
