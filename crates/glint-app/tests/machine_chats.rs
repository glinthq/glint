//! An ordinary chat on a paired PC, whole: a window of the app, the link, and a second Glint which
//! hosts this one ([`Pc`]). The agents are stand-ins there, and GitHub is a bare repository.
//!
//! The menu that sends a chat there, the line under the field and a start that fails are tested in
//! `glint-agent-ui/tests/machine_chats.rs`; the places that chats and tasks share in
//! `send_to_machine.rs`.

#![cfg(unix)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_agent::fake::{self, Step};
use glint_agent::remote_chat::{self, IDLE_FOR};
use glint_agent_ui::agent::preview::setup_message;
use glint_agent_ui::agent::{AwayLine, Place, places};
use glint_app::machine_chats;
use glint_base::item::TabItem as _;
use glint_github::fake::answers;
use glint_l10n::Locale;
use glint_link::Host;
use glint_platform::Platform;
use glint_platform::timing::HANG_GUARD;
use glint_tabs::chats::RowActionKind;
use glint_tabs::items::tools::ChangesItem;
use gpui_kit::{TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::app::{
    App, Chat, GIT, asks, commits, git, replies, repository, script, told_in, writes,
};
use crate::common::{self, Project};
use crate::pull_requests::{self, Hub, ORIGIN};
use crate::send_to_machine::{host_config, pair};
use crate::work_runner::Fakes;
use crate::worktrees::main_moves_on;

/// The wire between the two, which a test can cut.
#[path = "../../glint-link/tests/common/relay.rs"]
#[allow(dead_code)]
mod relay;

use relay::Relay;

/// How long the relay waits for anything.
const GUARD: Duration = HANG_GUARD;

fn address(host: &Host) -> SocketAddr {
    (std::net::Ipv4Addr::LOCALHOST, host.port()).into()
}

/// What most of the chats here are asked first, and the name their worktree has from it.
const ASK: &str = "Fix the caret blink";
const NAME: &str = "fix-the-caret-blink";
const BRANCH: &str = "glint/fix-the-caret-blink";

/// A project with `src/lib.rs`, whose `main` is on GitHub once a [`Pc`] is there. Nothing here may
/// go to the real one.
fn project() -> Project {
    let project = repository(&[("src/lib.rs", "pub fn a() {}\n")]);
    project.git(&["config", "http.proxy", "http://127.0.0.1:9"]);
    project
}

/// Another computer with a Glint of its own, "Home PC", paired with this one. Its git is a program
/// of its own with its own settings, to which GitHub is the bare repository of [`Hub`].
struct Pc {
    host: Host,
    wire: Relay,
    agents: Fakes,
    files: Project,
    /// It, in `glint.machines`.
    entry: Value,
    hub: Hub,
}

impl Pc {
    fn new(project: &Project) -> Self {
        let hub = Hub::new(project);
        let files = Project::new(&[]);
        let github = hub.repository();
        files.write(
            "gitconfig",
            format!(
                "[user]\n\tname = Home PC\n\temail = pc@example.invalid\n[commit]\n\tgpgsign = false\n\
                 [url \"{}\"]\n\tinsteadOf = {ORIGIN}\n",
                github.display()
            ),
        );
        let git = glint_platform::find_executable("git").expect("git");
        let wrapper = format!(
            "#!/bin/sh\nGIT_CONFIG_GLOBAL='{}' GIT_CONFIG_NOSYSTEM=1 exec '{}' \"$@\"\n",
            files.path("gitconfig").display(),
            git.display()
        );
        files.program("bin/git", &wrapper);
        let own = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(files.path("bin")).chain(std::env::split_paths(&own));

        let mut config = host_config(files.root(), &files.path("work"));
        config.path = Some(std::env::join_paths(path).expect("the PATH there"));
        let host = Host::start(config).expect("the host starts");
        let wire = Relay::to(&host);
        let agents = Fakes::new(&files.path("agents"));
        let data = common::isolate().join("data");
        let entry = pair(&data, &host, wire.address(), &agents.program(), 2);
        Self {
            host,
            wire,
            agents,
            files,
            entry,
            hub,
        }
    }

    /// A window on `project`, with the person's other `settings`.
    fn open<'a>(
        &self,
        project: &'a Project,
        mut settings: Value,
        cx: &'a mut TestAppContext,
    ) -> App<'a> {
        settings["glint.machines"] = json!([self.entry]);
        self.hub.open(project, settings, cx)
    }

    /// The `n`-th agent that is started in the worktree `name` there answers with `turns`. Its
    /// conversation is `<name>-<n>`.
    fn agent(&self, name: &str, n: usize, turns: &[Vec<Step>]) {
        self.agents
            .script(name, n, &script(&format!("{name}-{n}"), turns));
    }

    /// The folder of that agent's stand-in.
    fn stand_in(&self, name: &str, n: usize) -> PathBuf {
        self.agents.dir.join(name).join(format!("s{n}"))
    }

    /// What that agent was told so far.
    fn told(&self, name: &str, n: usize) -> Vec<String> {
        told_in(&self.stand_in(name, n))
    }

    /// Lets that agent past its gate `gate`.
    fn lets(&self, gate: &str, name: &str, n: usize) {
        fake::open_gate(&self.stand_in(name, n), gate).expect("the gate");
    }

    /// How many agents were started in the worktree `name`.
    fn starts(&self, name: &str) -> usize {
        let count = std::fs::read_to_string(self.agents.dir.join(name).join("count"));
        count.map_or(0, |count| count.trim().parse().expect("a number"))
    }

    /// The project's clone there, and the worktree `name` of it.
    fn clone(&self) -> PathBuf {
        self.files.path("work/glint")
    }

    fn worktree(&self, name: &str) -> PathBuf {
        self.clone().join(".glint/worktrees").join(name)
    }

    /// How many agents run there now.
    fn runs(&self) -> usize {
        self.host.running().len()
    }

    /// It is out of reach from now on: its network is off, or it sleeps.
    fn goes_away(&self) {
        self.wire.away(true);
        self.wire.cut();
    }

    fn comes_back(&self) {
        self.wire.away(false);
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        // What still runs of this Glint finds nobody.
        self.wire.away(true);
    }
}

/// Waits for what happens on the PC, which the window hears nothing of.
#[track_caller]
fn until_there(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < HANG_GUARD, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A turn step: the agent says `text`, in a message of its own.
fn says(id: &str, text: &str) -> Step {
    let message = json!({"id": id, "content": [{"type": "text", "text": text}]});
    Step::Say(json!({"type": "assistant", "message": message}).to_string())
}

impl App<'_> {
    /// A new chat that goes to the PC with its first message `text`, whose turn has ended there.
    #[track_caller]
    fn chat_there(&mut self, text: &str) -> Chat {
        let chat = self.blank_chat();
        self.goes_there(&chat);
        self.say(text, &chat);
        assert_eq!(self.errors(&chat), Vec::<String>::new());
        chat
    }

    /// The chat that shows an answer, once one does.
    #[track_caller]
    fn with_an_answer(&mut self) -> Chat {
        let answers = |app: &mut Self| {
            let mut chats = app.chats().into_iter();
            chats.find(|chat| !app.answers(chat).is_empty())
        };
        self.until("a conversation", |app| answers(app).is_some());
        answers(self).expect("a conversation")
    }

    /// The blank `chat` is sent to the PC with its first message.
    fn goes_there(&mut self, chat: &Chat) {
        self.with(chat, |chat, _, cx| chat.pick_machine("pc", cx));
    }

    /// What it says while the PC does not answer.
    fn away(&mut self, chat: &Chat) -> Option<AwayLine> {
        chat.read_with(self.cx, |chat, cx| chat.away_line(cx))
    }

    /// How many places of the PC the chats take.
    fn places_taken(&mut self) -> usize {
        self.cx.update(|_, cx| places::taken_on("pc", None, cx))
    }

    /// Glint closes with `chat` open, and after `meanwhile` it starts again: the chat that came
    /// back.
    #[track_caller]
    fn closes_and_starts(&mut self, chat: Chat, meanwhile: impl FnOnce()) -> Chat {
        drop(chat);
        let layout = self.act(|ws, _, cx| ws.serialize_layout(cx));
        self.cx.update(|_, cx| machine_chats::keep_all(cx));
        self.goes_to_window(None);
        // What waits for a timer holds a chat until then.
        common::settle(self.cx);
        assert!(self.live().is_empty(), "Glint is closed");
        meanwhile();
        let root = self.project.root();
        self.goes_to_window(Some(root));
        self.act(|ws, window, cx| ws.apply_layout(&layout, root, window, cx));
        self.only_chat()
    }

    /// A new chat is at work on `pc` when Glint quits, and the window that comes after does not
    /// have it.
    fn leaves_at_work(&mut self, pc: &Pc) {
        let chat = self.blank_chat();
        self.goes_there(&chat);
        self.with(&chat, |chat, _, cx| chat.send(ASK, cx));
        self.until("its turn", |_| pc.told(NAME, 1) == [ASK]);
        drop(chat);
        self.cx.update(|_, cx| machine_chats::keep_all(cx));
        self.goes_to_window(None);
        common::settle(self.cx);
        self.goes_to_window(Some(self.project.root()));
        assert_eq!(pc.runs(), 1);
    }

    /// This window closes, and the test goes on in one on `root`.
    fn goes_to_window(&mut self, root: Option<&Path>) {
        let next = self.window(root);
        let left = std::mem::replace(self, next);
        left.cx.update(|window, _| window.remove_window());
        drop(left);
        self.cx.run_until_parked();
    }
}

// ----- there -----

/// The first message makes a worktree there on a branch of its own, from what GitHub has, and the
/// agent works in it. The clone's own folder stays as it was cloned, and nothing at all is made
/// here. The chat's row says the machine.
#[gpui_kit::test]
fn a_chat_runs_on_the_pc(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    // Neither is on GitHub: they stay here.
    project.write("two.rs", "two\n");
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "Not pushed"]);
    project.write("three.rs", "three\n");
    let github = pc.hub.tip("main");
    let before = git(project.root(), &["status", "--porcelain", "--branch"]);

    let mut turn = commits("src/caret.rs", "Keep the caret solid");
    turn.extend(replies("Solid."));
    pc.agent(NAME, 1, &[turn]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);

    assert_eq!(app.answers(&chat), ["Solid."]);
    let short = &github[..7];
    let made = format!("Created {BRANCH} on Home PC from main at {short}");
    assert!(app.notes(&chat).contains(&made), "{:?}", app.notes(&chat));
    let there = pc.worktree(NAME);
    assert_eq!(git(&there, &["branch", "--show-current"]), BRANCH);
    assert_eq!(git(&there, &["rev-parse", "HEAD~1"]), github);
    assert!(there.join("src/caret.rs").exists());
    assert!(!there.join("two.rs").exists() && !there.join("three.rs").exists());
    let clone = pc.clone();
    assert_eq!(git(&clone, &["status", "--porcelain"]), "");
    assert_eq!(git(&clone, &["branch", "--show-current"]), "main");
    assert!(!clone.join("src/caret.rs").exists());

    let after = git(project.root(), &["status", "--porcelain", "--branch"]);
    assert_eq!(after, before);
    let branches = ["for-each-ref", "--format=%(refname)", "refs/heads"];
    assert_eq!(git(project.root(), &branches), "refs/heads/main");
    assert!(!project.path(".glint/worktrees").exists());

    let row = app.chats_row(ASK);
    let list = app.chats_list();
    let row = list.update(app.cx, |list, cx| list.rows(cx).remove(row));
    assert_eq!(row.machine.as_deref(), Some("Home PC"));
    // The next chat goes there too, and so does the palette's.
    let next = app.blank_chat();
    assert!(next.read_with(app.cx, |chat, _| chat.runs_elsewhere()));
    assert_eq!(app.settings()["glint.agent.machine"], "pc");
    app.with(&next, |chat, _, cx| chat.start_in(Place::Local, cx));
    let named = app.new_by(|app| app.run("glint.agent.newMachineChat"));
    let place = named.read_with(app.cx, |chat, _| chat.where_label());
    assert_eq!(place, "Home PC");

    // With no folder open there is no project to take there.
    app.goes_to_window(None);
    let chats = app.chats().len();
    app.run("glint.agent.newMachineChat");
    common::notification("Open a folder first", &app.workspace, app.cx);
    assert_eq!(app.chats().len(), chats);
}

/// A permission is given, a turn is steered, and stopped, and what is written meanwhile waits its
/// turn, all from here.
#[gpui_kit::test]
fn is_steered_from_here(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    let steered = vec![Step::ReadFor("Faster.".into()), says("m2", "Faster now.")];
    let stopped = vec![
        Step::ReadFor(r#""subtype":"interrupt""#.into()),
        Step::Say(
            json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
                "duration_ms": 5})
            .to_string(),
        ),
    ];
    pc.agent(NAME, 1, &[asks(), steered, stopped, replies("Tested.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.blank_chat();
    app.goes_there(&chat);
    app.with(&chat, |chat, _, cx| chat.send(ASK, cx));
    app.until("its question", |app| app.waits(&chat));
    app.allow(&chat);
    app.until("the first turn", |app| app.turns(&chat) == 1);
    let answers = fake::received(&pc.stand_in(NAME, 1));
    assert!(answers.iter().any(|line| line.contains(r#""allow""#)));

    app.enters("Go on.", "enter", &chat);
    app.enters("Faster.", "cmd-enter", &chat);
    app.until("the steered turn", |app| app.turns(&chat) == 2);
    assert_eq!(app.answers(&chat), ["Faster now."]);

    app.enters("Once more.", "enter", &chat);
    app.enters("Then test it.", "enter", &chat);
    assert_eq!(
        app.said(&chat).last().map(String::as_str),
        Some("Once more.")
    );
    until_there("the third message", || pc.told(NAME, 1).len() == 4);
    app.with(&chat, |chat, _, cx| chat.stop(cx));
    app.until("the stop", |app| app.turns(&chat) == 3);
    // A stop by hand leaves what waits where it is, as in any chat.
    app.with(&chat, |chat, _, cx| chat.send_first_queued_now(cx));
    app.until("the queue", |app| app.turns(&chat) == 4 && !app.runs(&chat));
    let said = [ASK, "Go on.", "Faster.", "Once more.", "Then test it."];
    assert_eq!(app.said(&chat), said);
    assert_eq!(pc.told(NAME, 1), said);
}

// ----- away and back -----

/// The connection breaks in a turn, and then Glint closes: the agent goes on. What it did comes
/// whole, and once.
#[gpui_kit::test]
fn what_it_did_while_away_arrives_once(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    let marks = pc.files.path("marks");
    let mark = |name: &str| Step::Shell(format!("mkdir -p '{0}/{name}'", marks.display()));
    let turn = vec![
        says("m1", "One."),
        Step::Wait("cut".into()),
        says("m2", "Two."),
        mark("two"),
        Step::Wait("closed".into()),
        says("m3", "Three."),
        mark("three"),
    ];
    pc.agent(NAME, 1, &[turn, replies("Four.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.blank_chat();
    app.goes_there(&chat);
    app.with(&chat, |chat, _, cx| chat.send(ASK, cx));
    app.until("the beginning", |app| app.answers(&chat) == ["One."]);

    pc.goes_away();
    app.until("no answer", |app| app.away(&chat).is_some());
    let line = app.away(&chat).expect("the line");
    let said = "Home PC does not answer · as of ";
    assert!(line.title.starts_with(said), "{}", line.title);
    pc.lets("cut", NAME, 1);
    until_there("the second part", || marks.join("two").exists());
    assert_eq!(app.answers(&chat), ["One."]);
    assert!(app.runs(&chat), "the turn goes on there");
    pc.comes_back();
    app.until("the second part", |app| {
        app.answers(&chat) == ["One.", "Two."]
    });
    assert_eq!(app.away(&chat), None);

    let chat = app.closes_and_starts(chat, || {
        pc.lets("closed", NAME, 1);
        until_there("the rest", || marks.join("three").exists());
    });
    app.until("the rest", |app| app.turns(&chat) == 1 && !app.runs(&chat));
    assert_eq!(app.answers(&chat), ["One.", "Two.", "Three."]);
    assert_eq!(app.said(&chat), [ASK]);
    let back = "Taken up on Home PC: it went on while Glint was closed.";
    let notes = app.notes(&chat);
    let times = notes.iter().filter(|note| *note == back).count();
    assert_eq!(times, 1, "{notes:?}");
    // The same agent goes on.
    app.say("And then?", &chat);
    assert_eq!(app.answers(&chat).last().map(String::as_str), Some("Four."));
    assert_eq!(pc.starts(NAME), 1);
    assert_eq!(pc.told(NAME, 1), [ASK, "And then?"]);
}

/// A message written while the PC is away waits here, and goes once when it is back. So does one
/// that went into a connection which carried nothing any more.
#[gpui_kit::test]
fn a_waiting_message_goes_once(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[vec![], replies("Tested."), replies("Pushed.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);

    pc.goes_away();
    app.until("no answer", |app| app.away(&chat).is_some());
    app.with(&chat, |chat, _, cx| chat.send("Test it", cx));
    common::settle(app.cx);
    let line = app.away(&chat).expect("still away");
    assert!(line.title.starts_with("Home PC does not answer"));
    assert_eq!(pc.told(NAME, 1), [ASK]);
    pc.comes_back();
    app.until("the message", |app| {
        app.turns(&chat) == 2 && !app.runs(&chat)
    });

    pc.wire.swallow();
    app.with(&chat, |chat, _, cx| chat.send("Push it", cx));
    pc.wire.until_swallowed();
    pc.wire.cut();
    app.until("that message", |app| {
        app.turns(&chat) == 3 && !app.runs(&chat)
    });
    let said = [ASK, "Test it", "Push it"];
    assert_eq!(pc.told(NAME, 1), said);
    assert_eq!(app.said(&chat), said);
    assert_eq!(app.answers(&chat), ["Tested.", "Pushed."]);
    assert_eq!(app.away(&chat), None);
}

/// A chat that was closed is listed, found by what was said in it, and opens whole with the PC off.
#[gpui_kit::test]
fn a_past_chat_needs_no_pc(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[replies("The caret stays solid while you type.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);
    app.close(chat);
    until_there("its agent's end", || pc.runs() == 0);
    pc.goes_away();
    pc.host.stop();

    app.blank_chat();
    app.chats_list();
    app.searches("solid while");
    app.until("the chat that says it", |app| app.listed() == [ASK]);
    app.searches("");
    app.choose_chat(ASK);
    let chat = app.with_an_answer();
    assert_eq!(app.said(&chat), [ASK]);
    assert_eq!(
        app.answers(&chat),
        ["The caret stays solid while you type."]
    );
    assert_eq!(app.errors(&chat), Vec::<String>::new());
    assert!(!app.runs(&chat));

    // Nor does it need Glint to know the PC still; only its worktree cannot be removed then.
    app.close(chat);
    app.cx
        .update(|_, cx| glint_base::config::write_user_setting("glint.machines", json!([]), cx))
        .expect("the setting");
    app.choose_chat(ASK);
    let chat = app.with_an_answer();
    let rows = chat.read_with(app.cx, |chat, _| chat.worktree_rows(Platform::Mac));
    let [.., remove] = rows.expect("its worktree");
    let why = "Its machine is no longer among Glint's machines.";
    assert_eq!(remove.dimmed.as_deref(), Some(why));
}

/// A chat with nothing to do for half an hour gives its place on the PC back. The next message
/// starts its agent there again, in the same conversation.
#[gpui_kit::test]
fn an_idle_chat_gives_its_place_back(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[replies("Done.")]);
    pc.agent(NAME, 2, &[replies("Done again.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);
    assert_eq!((pc.runs(), app.places_taken()), (1, 1));

    app.cx
        .executor()
        .advance_clock(IDLE_FOR - Duration::from_secs(60));
    common::settle(app.cx);
    assert_eq!((pc.runs(), app.places_taken()), (1, 1));
    app.cx.executor().advance_clock(Duration::from_secs(60));
    app.until("the place", |app| app.places_taken() == 0);
    until_there("its agent's end", || pc.runs() == 0);
    assert_eq!(app.errors(&chat), Vec::<String>::new());
    assert_eq!(app.away(&chat), None);

    app.say("Go on", &chat);
    assert_eq!(app.answers(&chat), ["Done.", "Done again."]);
    assert_eq!(app.said(&chat), [ASK, "Go on"]);
    assert_eq!(pc.told(NAME, 2), ["Go on"]);
    let args = fake::args(&pc.stand_in(NAME, 2));
    let resumes = args.lines().skip_while(|arg| *arg != "--resume").nth(1);
    assert_eq!(resumes, Some(format!("{NAME}-1").as_str()), "{args}");
    assert_eq!((pc.runs(), app.places_taken()), (1, 1));
}

// ----- its work -----

/// The bar counts what the agent committed there and what it did not, in a turn too, and Review
/// opens the same Changes tab, read from there.
#[gpui_kit::test]
fn the_bar_counts_what_is_there(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    let mut first = commits("src/lib.rs", "Solid");
    first.extend(writes("two.rs", "two"));
    let mut second = writes("three.rs", "three");
    second.push(Step::Wait("end".into()));
    pc.agent(NAME, 1, &[first, second]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);
    app.until("the bar", |app| app.bar(&chat).is_some());
    let bar = app.bar(&chat);
    assert_eq!(bar.as_deref(), Some("2 files changed +2 −1"));

    common::click("agent-worktree-review", app.cx);
    let (title, tool) = app.workspace.read_with(app.cx, |ws, cx| {
        let tabs = ws.items_of::<ChangesItem>(cx);
        let tab = tabs.first().expect("its Changes").read(cx);
        (tab.tab_title(cx).to_string(), tab.tool().clone())
    });
    assert_eq!(title, "Changes · fix-the-caret-blink");
    let files = |app: &mut App| {
        tool.read_with(app.cx, |tool, _| {
            let files = tool.comparison().map(|comparison| &comparison.files);
            let paths = files.into_iter().flatten();
            paths
                .map(|file| file.path.display().to_string())
                .collect::<Vec<_>>()
        })
    };
    app.until("its files", |app| files(app) == ["src/lib.rs", "two.rs"]);
    let heading = tool.read_with(app.cx, |tool, _| tool.heading());
    assert_eq!(heading, ("main".into(), BRANCH.into()));

    app.with(&chat, |chat, _, cx| chat.send("More", cx));
    app.until("a third file, in the turn", |app| {
        app.bar(&chat).as_deref() == Some("3 files changed +3 −1")
    });
    assert!(app.runs(&chat));
    app.until("a third file in the tab", |app| {
        files(app) == ["src/lib.rs", "three.rs", "two.rs"]
    });
    pc.lets("end", NAME, 1);
    app.until("the turn's end", |app| !app.runs(&chat));

    // Opened again with the PC off, the chat has its bar once the PC is back.
    drop(tool);
    let chat = app.closes_and_starts(chat, || pc.goes_away());
    app.until("no bar", |app| app.bar(&chat).is_none());
    pc.comes_back();
    app.until("the bar again", |app| {
        app.cx.executor().advance_clock(Duration::from_secs(30));
        app.bar(&chat).as_deref() == Some("3 files changed +3 −1")
    });
}

/// Merge commits what is left there, pushes the branch and merges it here, with the card, the
/// obstacles and the note of a chat in a worktree here. The chat goes on, and can merge again.
#[gpui_kit::test]
fn merges_here(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    let mut first = commits("src/lib.rs", "Solid");
    first.extend(writes("two.rs", "two"));
    pc.agent(NAME, 1, &[first, writes("three.rs", "three")]);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);

    project.git(&["switch", "-q", "-c", "feature-x"]);
    app.until("the bar", |app| app.bar(&chat).is_some());
    common::click("agent-worktree-merge", app.cx);
    let card = app.card_with("Switch to main", &chat);
    let elsewhere = "The project is on feature-x. Merge goes into main.";
    assert_eq!(card.lines.last().map(String::as_str), Some(elsewhere));
    app.press("Switch to main", &chat);
    let card = app.card_with("Merge", &chat);
    assert_eq!(card.title, format!("Merge {BRANCH} into main"));
    let lines = [
        "2 files changed +2 −1 · 1 commit · from Home PC".to_owned(),
        format!("Commit message: {ASK}"),
    ];
    assert_eq!(card.lines, lines);
    app.press("Merge", &chat);
    app.until("the merge", |app| {
        app.bar(&chat).is_none() && app.card(&chat).is_none()
    });
    let head = git(project.root(), &["rev-parse", "--short=7", "HEAD"]);
    let note = format!("Merged {BRANCH} into main · {head}");
    assert_eq!(app.notes(&chat).last(), Some(&note));
    assert_eq!(app.errors(&chat), Vec::<String>::new());
    assert_eq!(project.read("src/lib.rs"), "Solid\n");
    assert_eq!(project.read("two.rs"), "two\n");
    assert_eq!(git(project.root(), &["status", "--porcelain"]), "");
    let subject = git(project.root(), &["log", "-1", "--format=%s"]);
    assert_eq!(subject, format!("Merge branch '{BRANCH}'"));
    let there = pc.worktree(NAME);
    assert_eq!(git(&there, &["status", "--porcelain"]), "");
    assert_eq!(pc.hub.tip(BRANCH), git(&there, &["rev-parse", "HEAD"]));

    app.say("More", &chat);
    app.merge_card(&chat);
    // The card follows the project's own branch too.
    for (branch, button) in [("feature-x", "Switch to main"), ("main", "Merge")] {
        project.git(&["switch", "-q", branch]);
        app.with(&chat, |chat, _, cx| chat.git_changed(cx));
        app.card_with(button, &chat);
    }
    app.press("Merge", &chat);
    app.until("the second merge", |app| app.card(&chat).is_none());
    assert_eq!(project.read("three.rs"), "three\n");
}

/// A merge with conflicts leaves the project as it is. Resolve in Chat gives the PC the branch as
/// it is here, which GitHub does not have, and asks the agent there to merge it.
#[gpui_kit::test]
fn a_conflict_is_resolved_there(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    // The agent merges the commit it was told.
    let resolve = Step::Shell(format!(
        "to=$(sed -n 's/.*Merge main (\\([0-9a-f]*\\)).*/\\1/p' \"$RECEIVED\"); \
         {GIT} merge \"$to\"; echo 'pub fn both() {{}}' > src/lib.rs; {GIT} commit -qam resolved"
    ));
    pc.agent(
        NAME,
        1,
        &[writes("src/lib.rs", "pub fn chat() {}"), vec![resolve]],
    );
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);
    main_moves_on(&project);
    let moved = git(project.root(), &["rev-parse", "HEAD"]);

    app.merge_card(&chat);
    app.press("Merge", &chat);
    let card = app.card_with("Resolve in Chat", &chat);
    let line = format!(
        "main changed these files too: src/lib.rs. The chat's work is committed on {BRANCH}."
    );
    assert_eq!(card.lines, [line]);
    assert_eq!(git(project.root(), &["rev-parse", "HEAD"]), moved);
    assert_eq!(git(project.root(), &["status", "--porcelain"]), "");

    app.press("Resolve in Chat", &chat);
    app.card_with("Merge", &chat);
    let request = format!(
        "Merge main ({}) into this branch and resolve the conflicts in src/lib.rs, then commit the \
         result.",
        &moved[..7]
    );
    assert_eq!(app.said(&chat), [ASK.to_owned(), request]);
    assert_eq!(git(project.root(), &["rev-parse", "HEAD"]), moved);
    app.press("Merge", &chat);
    app.until("the merge", |app| app.card(&chat).is_none());
    assert_eq!(app.errors(&chat), Vec::<String>::new());
    assert_eq!(project.read("src/lib.rs"), "pub fn both() {}\n");
}

/// Pull Request commits what is left there, pushes the branch from there and opens it. This
/// computer's git does not go to GitHub for it.
#[gpui_kit::test]
fn opens_a_pull_request(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    let turns = [
        writes("src/lib.rs", "pub fn solid() {}"),
        replies("Keep the caret solid\n\nIt blinks after a pause."),
    ];
    pc.agent(NAME, 1, &turns);
    let mut app = pc.open(&project, json!({}), cx);
    let chat = app.chat_there(ASK);
    app.until("Pull Request", |app| {
        app.pull_place(&chat) == Some(pull_requests::OPEN)
    });
    app.run("glint.agent.openPullRequest");
    app.until("the agent's title", |app| {
        app.pull_fields(&chat).title == pull_requests::TITLE
    });
    app.card_with("Create Pull Request", &chat);
    let pull = answers::pull_at(42, BRANCH, pull_requests::TITLE, "open", pull_requests::SHA);
    pc.hub.opens_with(201, &pull);
    app.press("Create Pull Request", &chat);
    let opened = "Opened pull request #42 · Keep the caret solid".to_owned();
    app.held("the pull request", |app| app.notes(&chat).contains(&opened));
    assert_eq!(app.errors(&chat), Vec::<String>::new());

    let there = pc.worktree(NAME);
    assert_eq!(git(&there, &["status", "--porcelain"]), "");
    let head = git(&there, &["rev-parse", "HEAD"]);
    assert_eq!(pc.hub.tip(BRANCH), head);
    let known = format!("refs/remotes/origin/{BRANCH}");
    assert_eq!(git(project.root(), &["rev-parse", &known]), head);
    let asked = pc.hub.opened().remove(0);
    assert_eq!(
        (&asked["head"], &asked["base"]),
        (&json!(BRANCH), &json!("main"))
    );
    app.held("its state", |app| {
        app.pull_place(&chat) == Some(pull_requests::VIEW)
    });
}

/// Remove Worktree… says what would be lost there, ends the agent and removes both. When the PC
/// does not answer the chat goes all the same, and names the folder that stays.
#[gpui_kit::test]
fn removes_there_or_says_what_is_left(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[writes("scratch.rs", "s")]);
    pc.agent("the-other-one", 1, &[vec![Step::Wait("never".into())]]);
    pc.agent("the-gone-one", 1, &[replies("Done.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let ended = |chat: &Chat, cx: &mut VisualTestContext| {
        chat.read_with(cx, |chat, _| chat.worktree_ended().map(|it| it.text()))
    };
    let chat = app.chat_there(ASK);
    app.run("glint.agent.removeWorktree");
    let card = app.card_with("Remove", &chat);
    assert_eq!(card.title, format!("Remove the worktree {BRANCH}?"));
    let line = "1 changed file that is not committed will be lost.";
    assert_eq!(card.lines, [line]);
    // What is there cannot be read any more: nothing goes that nobody knows of.
    let worktree = pc.worktree(NAME);
    let dir = git(&worktree, &["rev-parse", "--absolute-git-dir"]);
    let index = Path::new(&dir).join("index");
    let kept = std::fs::read(&index).expect("git's index");
    std::fs::write(&index, "no index").expect("a broken one");
    app.press("Remove", &chat);
    app.until("why not", |app| !app.errors(&chat).is_empty());
    let why = app.errors(&chat).concat();
    assert!(why.contains("Could not remove the worktree"), "{why}");
    assert!(worktree.join("scratch.rs").exists());
    std::fs::write(&index, kept).expect("git's index");
    app.run("glint.agent.removeWorktree");
    app.card_with("Remove", &chat);
    app.press("Remove", &chat);
    app.until("the removal", |app| ended(&chat, app.cx).is_some());
    let text = "This chat's worktree was removed.";
    assert_eq!(ended(&chat, app.cx).as_deref(), Some(text));
    assert!(!pc.worktree(NAME).exists());
    let branches = ["for-each-ref", "--format=%(refname)", "refs/heads"];
    assert_eq!(git(&pc.clone(), &branches), "refs/heads/main");
    until_there("its agent's end", || pc.runs() == 0);
    app.close(chat);

    // Somebody removed it there: its agent has nothing to work in.
    let gone = app.chat_there("The gone one");
    assert_eq!(pc.runs(), 1);
    std::fs::remove_dir_all(pc.worktree("the-gone-one")).expect("the worktree");
    app.run("glint.agent.removeWorktree");
    app.until("its end", |app| ended(&gone, app.cx).is_some());
    until_there("its agent's end", || pc.runs() == 0);
    app.close(gone);

    // In a turn too: with the PC silent nobody knows when that ends.
    let other = app.blank_chat();
    app.goes_there(&other);
    app.with(&other, |chat, _, cx| chat.send("The other one", cx));
    app.until("its turn", |_| {
        pc.told("the-other-one", 1) == ["The other one"]
    });
    pc.goes_away();
    app.until("no answer", |app| app.away(&other).is_some());
    assert!(app.runs(&other));
    let kept = other.read_with(app.cx, |chat, _| chat.trash_blocked());
    assert_eq!(kept, None);
    app.run("glint.agent.removeWorktree");
    let card = app.card_with("Remove", &other);
    let folder = pc.worktree("the-other-one");
    let stays = format!(
        "Home PC does not answer: the folder {} stays there.",
        folder.display()
    );
    assert_eq!(card.lines, [stays]);
    app.press("Remove", &other);
    app.until("the removal", |app| ended(&other, app.cx).is_some());
    let left = format!(
        "This chat's worktree was left on Home PC: {}",
        folder.display()
    );
    assert_eq!(ended(&other, app.cx).as_ref(), Some(&left));
    assert!(folder.exists());

    // The chat was given up for good: the PC that is back does not change that.
    let other = app.closes_and_starts(other, || pc.comes_back());
    app.until("the chat", |app| !app.said(&other).is_empty());
    assert_eq!(ended(&other, app.cx), Some(left));
}

/// A past chat may be at work there: the Trash asks, though nothing would be lost as far as it is
/// known. What its agent commits while that question stands is asked about too, and stays there on
/// its branch.
#[gpui_kit::test]
fn a_past_chat_at_work_is_not_removed_unasked(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[vec![Step::Wait("never".into())]]);
    let mut app = pc.open(&project, json!({}), cx);
    app.leaves_at_work(&pc);

    app.chats_row(ASK);
    app.choose_in_row_menu(RowActionKind::Trash, ASK);
    let asked = |app: &mut App| {
        let mut chats = app.chats().into_iter();
        chats.find(|chat| app.card(chat).is_some())
    };
    app.until("the question", |app| asked(app).is_some());
    let asks = asked(&mut app).expect("the question");
    let card = app.card_with("Remove", &asks);
    assert_eq!(card.title, format!("Remove the worktree {BRANCH}?"));
    assert_eq!(card.lines, ["Its agent may still be working there."]);

    let worktree = pc.worktree(NAME);
    std::fs::write(worktree.join("late.rs"), "late").expect("the agent's file");
    git(&worktree, &["add", "-A"]);
    git(&worktree, &["commit", "-q", "-m", "Late"]);
    app.press("Remove", &asks);
    let line = format!("1 commit not merged into main stays on the branch {BRANCH}.");
    app.until("the new question", |app| {
        app.card(&asks)
            .is_some_and(|card| card.lines == [line.clone()])
    });
    assert!(worktree.exists());
    app.press("Remove", &asks);
    app.until("the chat gone", |app| {
        !app.listed().contains(&ASK.to_owned())
    });
    assert!(!worktree.exists());
    assert_eq!(pc.runs(), 0);
    let branches = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
    assert_eq!(git(&pc.clone(), &branches), format!("{BRANCH}\nmain"));
}

/// A chat that Glint left at work there, and that no window has any more, keeps its place for a
/// day: its turn may still go on, or wait for an answer. Then it is given back.
#[gpui_kit::test]
fn a_chat_left_at_work_gives_its_place_back(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[vec![Step::Wait("never".into())]]);
    let mut app = pc.open(&project, json!({}), cx);
    app.leaves_at_work(&pc);
    let records = glint_pickers::machines::chats::records().expect("a folder for its data");
    let (record, _) = remote_chat::list(&records).remove(0);
    let head = records.join(format!("{}.json", record.id()));
    let text = std::fs::read_to_string(&head).expect("its record");
    // One that cannot be read says nothing of its agent, which goes on.
    std::fs::write(&head, "{").expect("a broken record");
    let swept = app.cx.update(|_, cx| machine_chats::sweep(cx));
    app.until("the look at the PC", |_| swept.is_ready());
    assert_eq!(pc.runs(), 1);
    for (hours, runs) in [(23, 1), (25, 0)] {
        let mut kept: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(kept["busy"], true);
        let ago = Duration::from_secs(hours * 60 * 60);
        let since = SystemTime::now() - ago;
        let since = since.duration_since(UNIX_EPOCH).expect("after 1970");
        kept["modified"] = json!(since.as_secs() * 1000);
        std::fs::write(&head, kept.to_string()).expect("its record");
        let swept = app.cx.update(|_, cx| machine_chats::sweep(cx));
        app.until("the look at the PC", |_| swept.is_ready());
        assert_eq!(pc.runs(), runs, "after {hours} hours");
    }
}

/// What is about the project's folder here is done here, though the next chat goes to the PC:
/// comments on lines the PC does not have, and Set Up Preview, each in a new chat beside the one
/// that works there. That one says why it finds no issues.
#[gpui_kit::test]
fn what_is_about_this_folder_stays_here(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    pc.agent(NAME, 1, &[replies("Done.")]);
    let mut app = pc.open(&project, json!({}), cx);
    let there = app.chat_there(ASK);
    app.run("glint.review.findIssues");
    let title = "This chat cannot find issues";
    let toast = common::notification(title, &app.workspace, app.cx);
    let why = toast.message.as_ref().map(ToString::to_string);
    assert_eq!(why.as_deref(), Some("It works on another machine."));

    app.new_chats_talk_to("here", &[vec![]]);
    // Nor does what is about this folder move a chat that is only to go there.
    let aimed = app.blank_chat();
    app.goes_there(&aimed);
    for command in ["glint.review.findIssues", "glint.preview.setUp"] {
        app.bring_to_front(&aimed);
        let here = app.new_by(|app| app.run(command));
        assert_eq!(app.said(&here).len(), 1, "{command}");
        let place = |chat: &Chat, cx: &mut VisualTestContext| {
            chat.read_with(cx, |chat, _| chat.where_label())
        };
        assert_eq!(place(&here, app.cx), "Local", "{command}");
        assert_eq!(place(&aimed, app.cx), "Home PC", "{command}");
        assert!(app.said(&aimed).is_empty(), "{command}");
    }

    project.write("src/lib.rs", "pub fn a() { b() }\n");
    let tool = app.changes();
    let line = "pub fn a() { b() }";
    app.comment(project.root(), ("src/lib.rs", 1, line, "Why b?"));
    app.bring_to_front(&there);
    let comments = app.new_by(|app| app.sends_comments(&tool));
    let sent = format!("Comments on the changes:\n\nsrc/lib.rs:1\n> {line}\nWhy b?");
    assert_eq!(app.said(&comments), [sent]);

    app.bring_to_front(&there);
    let preview = app.new_by(|app| app.run("glint.preview.setUp"));
    assert_eq!(app.said(&preview), [setup_message(Locale::En)]);
    for chat in [&comments, &preview] {
        let place = chat.read_with(app.cx, |chat, _| chat.where_label());
        assert_eq!(place, "Local");
    }
    assert_eq!(app.said(&there), [ASK]);
    assert_eq!(app.settings()["glint.agent.machine"], "pc");
}

/// Nothing of this computer goes there but the message: no file that git ignores, listed in
/// `.worktreeinclude` or not, no MCP server, and nothing that is not on GitHub.
#[gpui_kit::test]
fn nothing_secret_is_sent(cx: &mut TestAppContext) {
    let project = project();
    let pc = Pc::new(&project);
    project.write(".gitignore", ".env\n.mcp.json\n.glint/\n");
    project.write(".worktreeinclude", ".env\n");
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "What stays here"]);
    project.git(&["push", "-q", "origin", "main"]);
    project.write(".env", "TOKEN=hunter2-ignored\n");
    let server = json!({"command": "sh", "env": {"TOKEN": "hunter2-server"}});
    let servers = json!({"mcpServers": {"db": &server}});
    project.write(".mcp.json", servers.to_string());
    project.write("notes.txt", "hunter2-uncommitted\n");

    pc.agent(NAME, 1, &[replies("Done.")]);
    // The person's own, which every chat here has.
    let settings = json!({"glint.mcp.servers": {"mine": server}});
    let mut app = pc.open(&project, settings, cx);
    let here = app.new_chat("here", &[vec![]]);
    app.say("Stay here", &here);
    let chat = app.chat_there(ASK);
    assert_eq!(app.answers(&chat), ["Done."]);
    let heard = fake::received(&crate::app::agent(&project, "here")).concat();
    assert!(heard.contains("hunter2-server"), "{heard}");
    assert!(pc.worktree(NAME).join(".worktreeinclude").exists());
    assert!(!pc.worktree(NAME).join(".env").exists());

    let mut folders = vec![pc.files.root().to_owned()];
    let mut read = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder there") {
            let path = entry.expect("an entry").path();
            if path.is_symlink() {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).expect("a file there");
            let secret = b"hunter2";
            let has = bytes.windows(secret.len()).any(|part| part == secret);
            assert!(!has, "{} has a secret", path.display());
            read += 1;
        }
    }
    assert!(read > 10, "only {read} files there");
    // git keeps what it has packed: every version of every file, whatever branch it is on.
    let all = ["cat-file", "--batch", "--batch-all-objects", "--unordered"];
    let kept = git(&pc.clone(), &all);
    assert!(kept.contains("pub fn a()"), "{kept}");
    assert!(!kept.contains("hunter2"), "{kept}");
}
