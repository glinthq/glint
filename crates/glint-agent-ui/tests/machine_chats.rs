//! An ordinary chat that goes to another machine: the machines in the menu that says where a chat
//! works, the line under the field, and the start there. The machines are stand-ins ([`Pc`]); the
//! real way to one is tested in the app (`glint-app/tests/machine_chats.rs`).

use crate::common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use common::{frame, open, record, with_window};
use glint_agent::Agent;
use glint_agent::remote::Remote;
use glint_agent::remote_chat::There;
use glint_agent_ui::agent::paired::{self, Machines, MadeThere, Making, Refused, TakeThere};
use glint_agent_ui::agent::places;
use glint_agent_ui::agent::{AgentEvent, AgentView, Place, WhereLine, WorktreeOptions};
use glint_platform::Platform;
use glint_platform::remote::{Carrier, Machine, Shell};
use glint_platform::timing::HANG_GUARD;
use glint_settings::settings::{MachineKind, MachineSettings};
use glint_tools::test_support::{TempDir, git, git_options, init_repo, write};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ElementId, Entity, Modifiers, TestAppContext,
    VisualTestContext, Window,
};

/// The other machine, as the app's way to it would tell.
struct Pc {
    /// What it says when it is asked for the chats that run there: how many.
    running: Mutex<Result<usize, Refused>>,
    /// What it says to each start, the last first; none: the worktree is made.
    refusals: Mutex<Vec<Refused>>,
    /// Each start it was asked for.
    taken: Mutex<Vec<TakeThere>>,
    /// The worktrees removed again.
    dropped: Mutex<Vec<String>>,
    folder: PathBuf,
}

fn held<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().expect("no test thread panicked")
}

impl Machines for Pc {
    fn records(&self) -> Option<PathBuf> {
        Some(self.folder.join("records"))
    }

    fn remote(&self, _: &MachineSettings) -> Result<Remote, Refused> {
        Ok(self.remote_there())
    }

    fn chats_there(&self, _: &MachineSettings) -> Result<Vec<String>, Refused> {
        let running = held(&self.running).clone()?;
        Ok((0..running).map(|n| format!("record {n}")).collect())
    }

    fn take(&self, take: &TakeThere, say: &dyn Fn(Making)) -> Result<MadeThere, Refused> {
        held(&self.taken).push(take.clone());
        say(Making::Project);
        let refused = held(&self.refusals).pop();
        if let Some(refused) = refused {
            return Err(refused);
        }
        Ok(MadeThere {
            there: There {
                machine: take.machine.id.clone(),
                name: take.machine.name.clone(),
                project: "C:/work/caret".into(),
                worktree: "C:/work/caret/.glint/worktrees/fix-the-caret".into(),
                cwd: "C:/work/caret/.glint/worktrees/fix-the-caret".into(),
                branch: "glint/fix-the-caret".into(),
                base: take.from.clone(),
                start: "4496b66c1d2e".into(),
                over: None,
            },
            remote: self.remote_there(),
            setup_left_out: false,
        })
    }

    fn drop_worktree(&self, _: &MachineSettings, there: &There) {
        held(&self.dropped).push(there.branch.clone());
    }

    fn end_chat(&self, _: &MachineSettings, _: &str) -> Result<(), Refused> {
        Ok(())
    }
}

impl Pc {
    fn new(cx: &mut TestAppContext, folder: &Path) -> Arc<Self> {
        let pc = Arc::new(Self {
            running: Mutex::new(Ok(0)),
            refusals: Mutex::default(),
            taken: Mutex::default(),
            dropped: Mutex::default(),
            folder: folder.to_path_buf(),
        });
        let machines = pc.clone();
        cx.update(|cx| paired::set_machines(machines, cx));
        pc
    }

    /// Has the machine answer so from now on: what it said before is out of date.
    fn says(&self, cx: &mut TestAppContext, answer: Result<usize, Refused>) {
        *held(&self.running) = answer;
        cx.update(|cx| {
            let watch = paired::watch(cx).expect("the watch");
            watch.update(cx, |watch, cx| {
                watch.changed("pc");
                watch.ask(&[home_pc()], cx);
            });
        });
        cx.run_until_parked();
    }

    /// Its helper cannot be started: these tests end where the agent begins.
    fn remote_there(&self) -> Remote {
        Remote {
            machine: Machine {
                ssh: self.folder.join("no-helper"),
                target: "a1".into(),
                platform: Platform::Windows,
                shell: Shell::Cmd,
                carrier: Carrier::Link {
                    state: self.folder.clone(),
                    addresses: Vec::new(),
                },
            },
            id: "pc".into(),
            name: "Home PC".into(),
            cwd: String::new(),
            folder: "C:/work".into(),
            claude: String::new(),
            codex: String::new(),
            session: None,
            max: 4,
            chat: true,
        }
    }
}

fn home_pc() -> MachineSettings {
    MachineSettings {
        id: "pc".into(),
        name: "Home PC".into(),
        kind: MachineKind::Link,
        max_agents: 4,
        ..Default::default()
    }
}

/// A project whose `main` is on GitHub. Nothing here goes there: only the name of the last fetch
/// says so.
fn project() -> TempDir {
    let dir = TempDir::new("machine-chat").expect("temp dir");
    init_repo(dir.path()).expect("a repository");
    write(dir.path(), "src/lib.rs", "pub fn a() {}\n").expect("a file");
    commit(&dir);
    run(
        &dir,
        &["remote", "add", "origin", "git@github.com:acme/caret.git"],
    );
    run(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    dir
}

fn run(dir: &TempDir, args: &[&str]) {
    git(dir.path(), args).expect("git");
}

fn commit(dir: &TempDir) {
    run(dir, &["add", "-A"]);
    run(dir, &["commit", "-q", "-m", "more"]);
}

/// A chat with nothing in it yet.
/// What the settings say: `machines` to go to, and the one the last chat went to.
fn options(machines: &[MachineSettings], kept: &str) -> WorktreeOptions {
    WorktreeOptions {
        git: git_options(),
        machines: machines.to_vec(),
        machine: kept.into(),
        ..Default::default()
    }
}

struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    events: Rc<RefCell<Vec<AgentEvent>>>,
}

impl Chat {
    /// In `project`, with `machines` to go to; `kept` is the one the last chat went to.
    fn open(
        cx: &mut TestAppContext,
        project: &TempDir,
        machines: &[MachineSettings],
        kept: &str,
    ) -> Self {
        cx.executor().allow_parking();
        let root = project.path().to_path_buf();
        let options = options(machines, kept);
        let (window, view) = open(cx, move |window, cx| {
            let mut view = AgentView::new(Some(root), "/nonexistent/claude", window, cx);
            view.set_worktree_options(options, Place::Local, cx);
            view
        });
        let events = record(cx, &view);
        let chat = Self {
            window,
            view,
            events,
        };
        chat.settle(cx);
        chat
    }

    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            self.view.update(cx, |view, cx| view.pump(cx));
            frame(cx, self.window);
        }
    }

    fn until(&self, cx: &mut TestAppContext, what: &str, done: impl Fn(&AgentView) -> bool) {
        let deadline = Instant::now() + HANG_GUARD;
        loop {
            self.settle(cx);
            if self.read(cx, |view, _| done(view)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&AgentView, &App) -> R) -> R {
        cx.update(|cx| f(self.view.read(cx), cx))
    }

    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| f(window, cx))
            .expect("window");
        self.settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        self.act(cx, |window, cx| window.click(id, cx));
    }

    /// Clicks what is drawn as `selector`: a link has no id a test can ask for.
    fn press(&self, cx: &mut TestAppContext, selector: &'static str) {
        let mut window = VisualTestContext::from_window(self.window, cx);
        let bounds = window.debug_bounds(selector).expect(selector);
        window.simulate_click(bounds.center(), Modifiers::none());
        self.settle(cx);
    }

    /// Picks the row `at` of the open menu, counted with its headings and lines.
    fn pick(&self, cx: &mut TestAppContext, at: usize) {
        self.click(cx, "agent-where");
        self.act(cx, |window, cx| window.within("popup-menu").click(at, cx));
    }

    /// The project's git changed: what the chat says of it is read again.
    fn look(&self, cx: &mut TestAppContext) {
        self.view.update(cx, |view, cx| view.git_changed(cx));
        self.settle(cx);
    }

    /// What the machines' rows say, the picked one ticked, one that cannot be picked in brackets.
    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.read(cx, |view, cx| {
            let rows = view.machine_rows(cx).into_iter().map(|row| {
                let tick = if row.ticked { "✓ " } else { "" };
                match row.dimmed {
                    Some(why) => format!("{tick}[{}] {why}", row.label),
                    None => format!("{tick}{} {}", row.label, row.description),
                }
            });
            rows.collect()
        })
    }

    fn place(&self, cx: &mut TestAppContext) -> (Place, String) {
        self.read(cx, |view, _| (view.place(), view.where_label()))
    }

    fn line(&self, cx: &mut TestAppContext) -> Option<WhereLine> {
        self.read(cx, AgentView::where_line)
    }

    fn send(&self, cx: &mut TestAppContext, text: &'static str) {
        self.submit(cx, text);
        self.settle(cx);
    }

    /// Sends `text`; what that starts has not run yet.
    fn submit(&self, cx: &mut TestAppContext, text: &'static str) {
        with_window(cx, self.window, &self.view, move |view, window, cx| {
            view.insert_into_prompt(text, window, cx);
            view.submit(window, cx);
        });
    }

    fn draft(&self, cx: &mut TestAppContext) -> String {
        self.read(cx, AgentView::draft)
    }

    /// What the thread's notes about the worktree say.
    fn notes(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.read(cx, |view, _| view.worktree_notes())
    }

    /// What the chat asked of the app since it was asked last.
    fn events(&self) -> Vec<AgentEvent> {
        let mut events = self.events.take();
        events.retain(|event| *event != AgentEvent::TitleChanged);
        events
    }
}

fn says(text: &str) -> Option<WhereLine> {
    Some(WhereLine {
        text: text.into(),
        refused: false,
        goes_here: false,
    })
}

fn refuses(text: &str) -> Option<WhereLine> {
    Some(WhereLine {
        text: text.into(),
        refused: true,
        goes_here: true,
    })
}

/// With no machine the menu is as it was. With one, each reason a chat cannot go there stands in its
/// row, which cannot be picked.
#[gpui_kit::test]
fn the_menu_says_why_not(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let pc = Pc::new(cx, data.path());
    let project = project();
    let alone = Chat::open(cx, &project, &[], "");
    assert_eq!(alone.rows(cx), Vec::<String>::new());

    let over_ssh = MachineSettings {
        id: "nas".into(),
        name: "Nas".into(),
        kind: MachineKind::Ssh,
        ..Default::default()
    };
    let chat = Chat::open(cx, &project, &[home_pc(), over_ssh], "");
    let nas = "[Nas] No Glint there: connect it by code".to_owned();
    let goes = "Home PC On its own branch, there. Works while this Mac sleeps.";
    assert_eq!(chat.rows(cx), [goes, nas.as_str()]);
    // Local, Worktree, Several Agents, the heading, then the machines.
    chat.pick(cx, 5);
    assert_eq!(chat.place(cx).0, Place::Local);
    chat.act(cx, |window, cx| window.press("escape", cx));

    for (answer, says) in [
        (Err(Refused::Away), "Home PC does not answer"),
        (Ok(4), "Runs 4 of 4 agents"),
        (
            Err(Refused::OtherVersion("0.11.2".into())),
            "Home PC runs Glint 0.11.2, not the version here",
        ),
    ] {
        pc.says(cx, answer);
        chat.pick(cx, 4);
        assert_eq!(chat.rows(cx)[0], format!("[Home PC] {says}"));
        assert_eq!(chat.place(cx).0, Place::Local);
        chat.act(cx, |window, cx| window.press("escape", cx));
    }
    pc.says(cx, Ok(3));
    chat.settle(cx);
    assert_eq!(chat.rows(cx)[0], goes);

    // What the project lacks.
    run(&project, &["checkout", "-q", "-b", "caret"]);
    chat.look(cx);
    assert_eq!(
        chat.rows(cx)[0],
        "[Home PC] caret is not on GitHub yet. Push it first"
    );
    run(&project, &["checkout", "-q", "--detach"]);
    chat.look(cx);
    assert_eq!(
        chat.rows(cx)[0],
        "[Home PC] The project has no branch checked out"
    );
    run(&project, &["checkout", "-q", "main"]);
    run(&project, &["remote", "remove", "origin"]);
    chat.look(cx);
    assert_eq!(
        chat.rows(cx),
        [
            "[Home PC] This project has no address both machines reach".to_owned(),
            nas
        ]
    );
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.set_agent(Agent::Cursor, window, cx);
    });
    assert_eq!(chat.rows(cx)[0], "[Home PC] Cursor runs only on this Mac");
}

/// The machine picked in one chat is where the next one goes, until Local or Worktree is picked.
/// The app writes each pick down (`glint.agent.machine`).
#[gpui_kit::test]
fn the_pick_is_kept(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let _pc = Pc::new(cx, data.path());
    let project = project();
    let machines = [home_pc()];
    let chat = Chat::open(cx, &project, &machines, "");
    assert_eq!(chat.place(cx), (Place::Local, "Local".into()));
    chat.pick(cx, 4);
    assert_eq!(chat.place(cx), (Place::Machine, "Home PC".into()));
    assert_eq!(
        chat.rows(cx),
        ["✓ Home PC On its own branch, there. Works while this Mac sleeps."]
    );
    let picked = AgentEvent::MachinePicked { id: "pc".into() };
    assert_eq!(chat.events(), [picked]);

    let next = Chat::open(cx, &project, &machines, "pc");
    assert_eq!(next.place(cx), (Place::Machine, "Home PC".into()));
    // The page of the machines is the menu's last row.
    next.pick(cx, 6);
    assert_eq!(next.events(), [AgentEvent::ShowMachines]);
    next.pick(cx, 1);
    assert_eq!(next.place(cx), (Place::Worktree, "Worktree".into()));
    assert_eq!(next.events(), [AgentEvent::PlacePicked { worktree: true }]);

    // The command names no machine: with none kept, the first that can take the chat.
    let named = Chat::open(cx, &project, &machines, "");
    named
        .view
        .update(cx, |chat, cx| chat.start_in(Place::Machine, cx));
    assert_eq!(named.place(cx), (Place::Machine, "Home PC".into()));
    assert!(named.events().is_empty());

    // A machine taken out of Glint is none to go to.
    let last = Chat::open(cx, &project, &[], "pc");
    assert_eq!(last.place(cx), (Place::Local, "Local".into()));
}

/// The machine the last chat went to cannot take this one: the chat stays where it was sent, says
/// why, and starts here only when the person says so.
#[gpui_kit::test]
fn never_moves_by_itself(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let pc = Pc::new(cx, data.path());
    *held(&pc.running) = Err(Refused::Away);
    let project = project();
    let chat = Chat::open(cx, &project, &[home_pc()], "pc");
    assert_eq!(chat.place(cx), (Place::Machine, "Home PC".into()));
    assert_eq!(chat.line(cx), refuses("Home PC does not answer"));

    // It is asked anew when a message goes: it may have come back since.
    chat.send(cx, "Fix the caret");
    chat.until(cx, "the answer", |view| !view.messages_wait());
    assert_eq!(chat.notes(cx), ["Home PC does not answer"]);
    assert_eq!(chat.draft(cx), "Fix the caret");
    assert_eq!(chat.place(cx), (Place::Machine, "Home PC".into()));
    assert!(held(&pc.taken).is_empty());

    pc.says(cx, Ok(4));
    assert_eq!(chat.line(cx), refuses("Home PC: runs 4 of 4 agents"));
    // Tasks there and chats there are counted together.
    pc.says(cx, Ok(1));
    assert!(chat.line(cx).is_some_and(|line| !line.refused));
    let tasks = |running| HashMap::from([("pc".to_owned(), running), ("other".to_owned(), 9)]);
    cx.update(|cx| places::set_task_places(1, tasks(3), cx));
    chat.look(cx);
    assert_eq!(chat.line(cx), refuses("Home PC: runs 4 of 4 agents"));
    cx.update(|cx| places::set_task_places(1, tasks(2), cx));
    chat.look(cx);
    assert!(chat.line(cx).is_some_and(|line| !line.refused));
    pc.says(cx, Ok(4));

    // What only this computer can change keeps the message in the field.
    run(&project, &["checkout", "-q", "-b", "caret"]);
    chat.look(cx);
    let push = "caret is not on GitHub yet. Push it first";
    assert_eq!(chat.line(cx), refuses(push));
    with_window(cx, chat.window, &chat.view, |view, window, cx| {
        view.submit(window, cx);
    });
    chat.settle(cx);
    assert_eq!(chat.draft(cx), "Fix the caret");
    assert!(chat.read(cx, |view, _| view.is_blank()));

    chat.press(cx, "agent-use-here");
    assert_eq!(chat.place(cx), (Place::Local, "Local".into()));
    assert_eq!(chat.line(cx), None);
    // This chat only: the machine stays the one picked for the next.
    assert!(chat.events().is_empty());
}

/// Under the field: the branch on GitHub the chat starts from, and what of this computer's does not
/// go along.
#[gpui_kit::test]
fn says_what_it_starts_from(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let _pc = Pc::new(cx, data.path());
    let project = project();
    let chat = Chat::open(cx, &project, &[home_pc()], "pc");
    assert_eq!(chat.line(cx), says("Starts from main on GitHub"));
    write(project.path(), "src/lib.rs", "pub fn b() {}\n").expect("a file");
    chat.look(cx);
    let one = "Starts from main on GitHub · 1 uncommitted change stays on this Mac";
    assert_eq!(chat.line(cx), says(one));
    write(project.path(), "src/caret.rs", "// ahead\n").expect("a file");
    chat.look(cx);
    let two = "Starts from main on GitHub · 2 uncommitted changes stay on this Mac";
    assert_eq!(chat.line(cx), says(two));
    commit(&project);
    chat.look(cx);
    let one = "Starts from main on GitHub · 1 commit is not pushed";
    assert_eq!(chat.line(cx), says(one));
    let hub = "git@gitlab.com:acme/caret.git";
    run(&project, &["remote", "set-url", "origin", hub]);
    chat.look(cx);
    let host = "Starts from main on gitlab.com · 1 commit is not pushed";
    assert_eq!(chat.line(cx), says(host));
}

/// A file goes with a message only when the project there has it; a picture goes by itself.
#[gpui_kit::test]
fn a_file_that_is_not_there_does_not_go(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let pc = Pc::new(cx, data.path());
    let project = project();
    let root = project.path().to_path_buf();
    write(&root, "notes.txt", "of this computer").expect("a file");
    write(&root, "shot.png", "a picture").expect("a file");
    let chat = Chat::open(cx, &project, &[home_pc()], "pc");
    let attach = |cx: &mut TestAppContext, names: &[&str]| {
        let paths: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
        chat.view
            .update(cx, |view, cx| view.attach_paths(paths, cx));
        chat.settle(cx);
    };
    attach(cx, &["src/lib.rs", "src", "shot.png"]);
    let stay = "Starts from main on GitHub · 2 uncommitted changes stay on this Mac";
    assert_eq!(chat.line(cx), says(stay));

    let lacks = |text: &str| {
        Some(WhereLine {
            text: text.into(),
            refused: true,
            goes_here: false,
        })
    };
    attach(cx, &["notes.txt"]);
    assert_eq!(chat.line(cx), lacks("notes.txt is not on Home PC"));
    attach(cx, &["../elsewhere.txt"]);
    let two = "notes.txt, elsewhere.txt are not on Home PC";
    assert_eq!(chat.line(cx), lacks(two));
    chat.submit(cx, "Read them");
    chat.settle(cx);
    assert_eq!(chat.draft(cx), "Read them");
    assert!(held(&pc.taken).is_empty());

    // Here it is an ordinary file.
    chat.pick(cx, 0);
    assert_eq!(chat.line(cx), None);
}

/// A start that fails there gives the message back and says why; Retry sends it again. The chat then
/// works there, and goes nowhere else.
#[gpui_kit::test]
fn a_failed_start_loses_nothing(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let pc = Pc::new(cx, data.path());
    let project = project();
    let chat = Chat::open(cx, &project, &[home_pc()], "pc");
    let why = "npm ci in the worktree: exit 1";
    held(&pc.refusals).push(Refused::Step(why.into()));
    chat.submit(cx, "Fix the caret");
    // The next chat is to work here, as the person picked in another one meanwhile.
    chat.view.update(cx, |view, cx| {
        view.set_worktree_options(options(&[home_pc()], ""), Place::Local, cx);
    });
    chat.until(cx, "the refusal", |view| !view.messages_wait());
    assert_eq!(chat.place(cx), (Place::Machine, "Home PC".into()));
    assert_eq!(
        chat.notes(cx),
        [format!("Could not start on Home PC: {why}")]
    );
    assert_eq!(chat.draft(cx), "Fix the caret");
    assert!(chat.read(cx, |view, _| view.is_blank()));

    chat.click(cx, "agent-start-again");
    chat.until(cx, "the start", |view| {
        !view.messages_wait() && !view.is_blank()
    });
    let created = "Created glint/fix-the-caret on Home PC from main at 4496b66";
    assert_eq!(chat.notes(cx), [created]);
    assert_eq!(chat.draft(cx), "");
    let taken = held(&pc.taken).clone();
    assert_eq!(taken.len(), 2);
    assert_eq!(
        (taken[1].message.as_str(), taken[1].from.as_str()),
        ("Fix the caret", "main")
    );
    assert_eq!(chat.place(cx), (Place::Machine, "Home PC".into()));
    let there = "Works on glint/fix-the-caret in C:/work/caret/.glint/worktrees/fix-the-caret.";
    assert_eq!(chat.rows(cx), [format!("✓ Home PC {there}")]);
    assert!(held(&pc.dropped).is_empty());
}

/// Stop while the worktree is made there, or closing the chat: the message is not lost, and what
/// was made for nobody is removed there.
#[gpui_kit::test]
fn a_stopped_start_leaves_nothing_there(cx: &mut TestAppContext) {
    let data = TempDir::new("machine-data").expect("temp dir");
    let pc = Pc::new(cx, data.path());
    let project = project();
    let chat = Chat::open(cx, &project, &[home_pc()], "pc");
    chat.submit(cx, "Fix the caret");
    // One more message waits with the first.
    chat.submit(cx, "And the blink");
    assert_eq!(chat.notes(cx), ["Connecting to Home PC…"]);
    chat.view.update(cx, |view, cx| view.stop(cx));
    assert_eq!(chat.draft(cx), "Fix the caret\n\nAnd the blink");
    assert_eq!(chat.notes(cx), Vec::<String>::new());
    chat.until(cx, "the removal", |_| !held(&pc.dropped).is_empty());
    assert!(chat.read(cx, |view, _| view.is_blank()));
    // The chat may go elsewhere now.
    chat.pick(cx, 0);
    assert_eq!(chat.place(cx), (Place::Local, "Local".into()));
}
