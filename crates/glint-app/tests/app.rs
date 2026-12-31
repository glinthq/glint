//! What the tests of chats in Glint's window share: a window on a project, and the chats in its
//! tabs. The agents are stand-in CLIs (`glint_agent::fake`), which note what they read. They are
//! shell scripts, so on Windows only the tests that need none of them use this.

#![cfg_attr(not(unix), allow(dead_code))]

use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::children::server::Request;
use glint_agent::children::tools::{Call, Start};
use glint_agent::fake::{self, Step};
use glint_agent::{Decision, EntryKind, Level, history};
use glint_agent_ui::agent::chats_list;
use glint_agent_ui::agent::{Activity, AgentView, Place, WorktreeCardText, children};
use glint_agent_ui::changes::ChangesTool;
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::item::{OpenMode, TabItem as _};
use glint_base::tools::ToolId;
use glint_platform::Platform;
use glint_platform::timing::HANG_GUARD;
use glint_tabs::chats::{ChatsList, RowActionKind};
use glint_tabs::items::tools::{AgentItem, ChangesItem};
use glint_tools::test_support;
use glint_ui::Tone;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, Entity, EntityId, Modifiers, MouseButton, Pixels, Point, SharedString, TestAppContext,
    VisualTestContext, Window,
};
use serde_json::{Value, json};

use crate::common::{self, Project};

/// A chat with an agent.
pub type Chat = Entity<AgentView>;

/// How a turn of a stand-in Claude Code ends.
pub const RESULT: &str =
    r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;

const FAILURE: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5,"result":"The model is overloaded."}"#;

/// How far a wait moves the test's clock with each look.
const PASS: Duration = Duration::from_millis(50);

/// Git for a stand-in agent, apart from the settings of whoever runs the tests.
pub const GIT: &str = "GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git";

/// The cards over a chat's field, by the ids of their buttons: a merge, a removal or a conflict, a
/// pull request, and its merge.
const CARDS: [&str; 3] = [
    "agent-worktree-card",
    "agent-pull-request-card",
    "agent-merge-pull-request-card",
];

/// A git repository with `files` in one commit on `main`. It has a person of its own, signs
/// nothing and runs no hooks, whatever the settings of whoever runs the tests say.
pub fn repository(files: &[(&str, &str)]) -> Project {
    let project = Project::new(files);
    test_support::init_repo(project.root()).expect("a repository");
    project.git(&["add", "-A"]);
    project.git(&["commit", "-q", "-m", "init"]);
    project
}

/// Runs git in a folder, apart from the settings of whoever runs the tests, and returns what it
/// prints, trimmed.
pub fn git(folder: &Path, args: &[&str]) -> String {
    let printed = test_support::git(folder, args).expect("git");
    printed.trim().to_owned()
}

/// The folder of the project's stand-in agent `name`, where no list of files shows it.
pub fn agent(project: &Project, name: &str) -> PathBuf {
    project.path(".git/agents").join(name)
}

/// What the stand-in Claude Code `name` was told so far, message by message.
pub fn told(project: &Project, name: &str) -> Vec<String> {
    told_in(&agent(project, name))
}

/// The same for the stand-in whose folder is `agent`.
pub fn told_in(agent: &Path) -> Vec<String> {
    let lines = fake::received(agent);
    let lines = lines
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok());
    let messages = lines.filter(|line: &Value| line["type"] == "user");
    let text = |message: Value| {
        let content = &message["message"]["content"];
        let text = content.as_str().or_else(|| content[0]["text"].as_str());
        text.map(str::to_owned)
    };
    messages.filter_map(text).collect()
}

/// The program of the stand-in Claude Code `name`: it answers each message with the next of
/// `turns`, which ends well unless it says itself how.
pub fn claude(project: &Project, name: &str, turns: &[Vec<Step>]) -> String {
    let program = fake::write(&agent(project, name), &script(name, turns));
    program.expect("the stand-in").display().to_string()
}

/// What that stand-in does, whose conversation is the session `session`.
pub fn script(session: &str, turns: &[Vec<Step>]) -> Vec<Step> {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(session),
    ];
    for turn in turns {
        steps.push(Step::Read);
        steps.extend_from_slice(turn);
        let ends =
            matches!(turn.last(), Some(Step::Say(line)) if line.contains(r#""type":"result""#));
        if !ends {
            steps.push(Step::Say(RESULT.into()));
        }
    }
    steps
}

/// A turn that writes a file where the agent works.
pub fn writes(path: &str, text: &str) -> Vec<Step> {
    vec![Step::Write {
        path: path.into(),
        text: text.into(),
    }]
}

/// A turn that says `text`.
pub fn replies(text: &str) -> Vec<Step> {
    let content = json!([{"type": "text", "text": text}]);
    let reply = json!({"type": "assistant", "message": {"id": "m", "content": content}});
    vec![Step::Say(reply.to_string())]
}

/// A turn that writes a file and commits it, as an agent does.
pub fn commits(path: &str, subject: &str) -> Vec<Step> {
    let mut turn = writes(path, subject);
    turn.push(Step::Shell(format!(
        "{GIT} add -A && {GIT} -c user.name=Agent -c user.email=agent@example.invalid \
         -c commit.gpgsign=false commit -qm '{subject}'"
    )));
    turn
}

/// A turn that asks whether it may run a command, and ends once it was told.
pub fn asks() -> Vec<Step> {
    let input = json!({"command": "cargo test"});
    let call = json!([{"type": "tool_use", "id": "t", "name": "Bash", "input": input}]);
    let call = json!({"type": "assistant", "message": {"id": "m", "content": call}});
    let asks = json!({
        "subtype": "can_use_tool",
        "tool_name": "Bash",
        "input": input,
        "tool_use_id": "t",
    });
    let asks = json!({"type": "control_request", "request_id": "p", "request": asks});
    let [call, asks] = [call, asks].map(|line| Step::Say(line.to_string()));
    vec![call, asks, Step::Read]
}

/// A turn that fails.
pub fn fails() -> Vec<Step> {
    vec![Step::Say(FAILURE.into())]
}

/// A conversation with Claude Code in `folder`, as Claude Code keeps it: the file of the session
/// `id`, in which the person asked `title`.
pub fn past_chat(id: &str, title: &str, folder: &Path) -> PathBuf {
    let kept = history::project_dir(folder).expect("Claude Code's folder");
    std::fs::create_dir_all(&kept).expect("the folder of its conversations");
    let message = json!({"role": "user", "content": title});
    let line = json!({"type": "user", "sessionId": id, "message": message});
    let path = kept.join(format!("{id}.jsonl"));
    std::fs::write(&path, format!("{line}\n")).expect("the conversation");
    path
}

/// An agent starts a chat with the message `text`.
pub fn starting(text: &str) -> Call {
    Call::Start(Start {
        prompt: text.into(),
        ..Start::default()
    })
}

/// Why Remove Worktree… waits, in the menu of the chat's row in Chats. `None` when it can act.
pub fn removal_waits(chat: &AgentView) -> Option<String> {
    let rows = chat.worktree_rows(Platform::Mac);
    let [.., remove] = rows.expect("a chat in a worktree");
    assert_eq!(remove.label, "Remove Worktree…");
    remove.dimmed
}

/// A window on the project.
pub struct App<'a> {
    pub project: &'a Project,
    pub workspace: Entity<Workspace>,
    pub cx: &'a mut VisualTestContext,
}

impl<'a> App<'a> {
    /// Opens a window on `project`, with the person's `settings`.
    pub fn open(project: &'a Project, settings: Value, cx: &'a mut TestAppContext) -> Self {
        Self::open_with(common::options(), project, settings, cx)
    }

    pub fn open_with(
        options: WorkspaceOptions,
        project: &'a Project,
        settings: Value,
        cx: &'a mut TestAppContext,
    ) -> Self {
        cx.executor().allow_parking();
        let (workspace, cx) = common::window(Some(project.root()), options, cx);
        common::settings(&settings.to_string(), cx);
        Self {
            project,
            workspace,
            cx,
        }
    }

    /// One more window, on the folder `root` or on none. This one stays as it is.
    pub fn window(&self, root: Option<&Path>) -> App<'a> {
        // GPUI keeps the context of a window until the test ends, and so is this one kept.
        let cx = Box::leak(Box::new((*self.cx).clone()));
        let (workspace, cx) = common::window(root, common::options(), cx);
        App {
            project: self.project,
            workspace,
            cx,
        }
    }

    pub fn act<R>(
        &mut self,
        act: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> R {
        let workspace = &self.workspace;
        let done = self
            .cx
            .update(|window, cx| workspace.update(cx, |ws, cx| act(ws, window, cx)));
        self.cx.run_until_parked();
        common::frame(self.cx);
        done
    }

    pub fn run(&mut self, command: &str) {
        common::run(command, &self.workspace, self.cx);
        common::frame(self.cx);
    }

    /// Whether the element `selector` is drawn.
    pub fn draws(&mut self, selector: &'static str) -> bool {
        common::frame(self.cx);
        self.cx.debug_bounds(selector).is_some()
    }

    /// Clicks the middle of that element.
    #[track_caller]
    pub fn click_drawn(&mut self, selector: &'static str) {
        assert!(self.draws(selector), "{selector} is not drawn");
        let drawn = self.cx.debug_bounds(selector).expect("its place");
        self.cx.simulate_click(drawn.center(), Modifiers::none());
        common::settle(self.cx);
        common::frame(self.cx);
    }

    /// Opens a file, and puts the keyboard into its text.
    pub fn open_file(&mut self, path: &Path) {
        common::open(path, OpenMode::Permanent, &self.workspace, self.cx);
        common::frame(self.cx);
    }

    /// Waits until `done`, while the chats take in what their agents say. Each pass moves the
    /// test's clock on, for the app's short timers. For a long one, such as a read once a minute,
    /// move the clock in the test and wait with [`Self::held`].
    #[track_caller]
    pub fn until(&mut self, what: &str, done: impl FnMut(&mut Self) -> bool) {
        self.wait(PASS, what, done);
    }

    /// The same with the test's clock held: no timer is due meanwhile.
    #[track_caller]
    pub fn held(&mut self, what: &str, done: impl FnMut(&mut Self) -> bool) {
        self.wait(Duration::ZERO, what, done);
    }

    /// Waits as [`Self::until`] does until `read` gives `expected`. What it gives after all goes
    /// with the failure.
    #[track_caller]
    pub fn shows<T: PartialEq + Debug>(&mut self, expected: T, read: impl Fn(&mut Self) -> T) {
        let started = Instant::now();
        loop {
            self.pass(PASS);
            let shown = read(self);
            if shown == expected {
                return;
            }
            if started.elapsed() > HANG_GUARD {
                assert_eq!(shown, expected, "after a long wait");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn wait(&mut self, step: Duration, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let started = Instant::now();
        loop {
            self.pass(step);
            if done(self) {
                return;
            }
            if started.elapsed() > HANG_GUARD {
                let chats: Vec<String> = self.live().iter().map(|it| self.state(it)).collect();
                panic!("waited too long for {what}: {chats:#?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Moves the test's clock on by `step`, and the chats take in what their agents said.
    fn pass(&mut self, step: Duration) {
        self.cx.executor().advance_clock(step);
        for chat in self.live() {
            chat.update(self.cx, |chat, cx| chat.pump(cx));
        }
        self.cx.run_until_parked();
    }

    /// What `chat` is at, for the message of a test that waited in vain.
    fn state(&mut self, chat: &Chat) -> String {
        let (runs, card) = (self.runs(chat), self.card(chat));
        let last = self.entries(chat, |entry| Some(format!("{entry:?}"))).pop();
        format!("runs: {runs}, last: {last:?}, card: {card:?}")
    }

    /// The person's settings.json, as Glint has written it.
    pub fn settings(&mut self) -> Value {
        let text = self
            .cx
            .update(|_, cx| glint_base::config::user_settings_text(cx));
        serde_json::from_str(&text.unwrap_or_default()).unwrap_or_default()
    }

    // ----- chats -----

    /// The chats in this window's tabs.
    pub fn chats(&mut self) -> Vec<Chat> {
        self.workspace.read_with(self.cx, |ws, cx| {
            let tabs = ws.items_of::<AgentItem>(cx);
            tabs.iter().map(|tab| tab.read(cx).tool().clone()).collect()
        })
    }

    /// Every chat that is open in the app, also one that no tab shows.
    pub fn live(&mut self) -> Vec<Chat> {
        self.cx
            .update(|_, cx| chats_list::chats(cx).read(cx).live())
    }

    /// The one chat that is open.
    #[track_caller]
    pub fn only_chat(&mut self) -> Chat {
        let mut chats = self.chats();
        assert_eq!(chats.len(), 1);
        chats.remove(0)
    }

    /// A new chat, in front: the first by ⌘L, any other by New Chat of the chat in sight.
    #[track_caller]
    pub fn blank_chat(&mut self) -> Chat {
        let chats = self.chats();
        let shown = chats.iter().find(|chat| self.in_sight(chat));
        let beside = shown.or(chats.last());
        self.new_by(|app| match beside {
            Some(chat) => app.with(chat, |chat, window, cx| chat.new_chat(window, cx)),
            None => app.run("workbench.action.chat.open"),
        })
    }

    /// The chat that `make` opens.
    #[track_caller]
    pub fn new_by(&mut self, make: impl FnOnce(&mut Self)) -> Chat {
        let before = self.chats();
        make(self);
        let mut chats = self.chats().into_iter();
        let chat = chats.rfind(|chat| !before.contains(chat));
        chat.expect("a new chat")
    }

    /// A new chat, in front, which talks to the stand-in `name`.
    #[track_caller]
    pub fn new_chat(&mut self, name: &str, turns: &[Vec<Step>]) -> Chat {
        let chat = self.blank_chat();
        self.talk_to(name, turns, &chat);
        chat
    }

    /// `chat` talks to the stand-in Claude Code `name` from now on.
    pub fn talk_to(&mut self, name: &str, turns: &[Vec<Step>], chat: &Chat) {
        let program = claude(self.project, name, turns);
        self.with(chat, |chat, window, cx| {
            chat.set_program(&program, window, cx)
        });
    }

    /// New chats talk to the stand-in Claude Code `name` from now on.
    pub fn new_chats_talk_to(&mut self, name: &str, turns: &[Vec<Step>]) {
        let program = json!(claude(self.project, name, turns));
        let path = "glint.agent.claudePath";
        self.cx
            .update(|_, cx| glint_base::config::write_user_setting(path, program, cx))
            .expect("the setting");
    }

    /// The chat that the agent of `parent` starts with the message `text`: its title, and with "-"
    /// for spaces the name of its stand-in, which has the message.
    #[track_caller]
    pub fn starts_chat(&mut self, text: &str, turns: &[Vec<Step>], parent: &Chat) -> Chat {
        let name = text.replace(' ', "-");
        self.new_chats_talk_to(&name, turns);
        let before = self.live();
        self.calls(starting(text), parent).expect("a new chat");
        let started = self.live().into_iter().find(|chat| !before.contains(chat));
        self.until("its first message", |app| {
            !told(app.project, &name).is_empty()
        });
        started.expect("the chat it started")
    }

    /// What Glint answers the agent of `chat`, which calls one of its tools; or why it does not do
    /// it.
    #[track_caller]
    pub fn calls(&mut self, tool: Call, chat: &Chat) -> Result<String, String> {
        let (request, answer) =
            chat.read_with(self.cx, |chat, _| Request::new(chat.chats_token(), tool));
        // Not from inside a window: the chat it starts opens in one.
        self.cx.cx.update(|cx| children::called(request, cx));
        let mut said = None;
        self.until("Glint's answer", |_| {
            said = answer.now();
            said.is_some()
        });
        let (text, refused) = said.unwrap_or_default();
        if refused { Err(text) } else { Ok(text) }
    }

    /// A chat in a worktree of its own, which its first message `text` made. The first of `turns`
    /// has ended there.
    #[track_caller]
    pub fn worktree_chat(&mut self, text: &str, turns: &[Vec<Step>]) -> Chat {
        let chat = self.new_chat(&text.replace(' ', "-"), turns);
        self.with(&chat, |chat, _, cx| chat.start_in(Place::Worktree, cx));
        self.say(text, &chat);
        assert!(self.worktree(&chat).exists());
        chat
    }

    pub fn with<R>(
        &mut self,
        chat: &Chat,
        act: impl FnOnce(&mut AgentView, &mut Window, &mut Context<AgentView>) -> R,
    ) -> R {
        self.act(|_, window, cx| chat.update(cx, |chat, cx| act(chat, window, cx)))
    }

    /// Sends `text` in `chat`, and waits for the end of the turn.
    #[track_caller]
    pub fn say(&mut self, text: &str, chat: &Chat) {
        let turns = self.turns(chat);
        self.with(chat, |chat, _, cx| chat.send(text, cx));
        self.until("the turn", |app| !app.runs(chat) && app.turns(chat) > turns);
    }

    pub fn runs(&mut self, chat: &Chat) -> bool {
        chat.read_with(self.cx, |chat, _| {
            chat.session().thread().is_running() || chat.messages_wait()
        })
    }

    /// The mark on the tab of `chat`.
    pub fn mark(&mut self, chat: &Chat) -> Option<(String, Tone)> {
        let tab = self.tab(chat);
        self.act(|ws, _, cx| {
            let tabs = ws.items_of::<AgentItem>(cx);
            let tab = tabs.iter().find(|it| it.entity_id() == tab);
            let tab = tab.expect("its tab").read(cx);
            let mark = tab.tab_badge(cx)?;
            Some((mark.to_string(), tab.tab_badge_tone(cx)))
        })
    }

    /// What the system was asked to show so far: a title, and the chat it is about.
    pub fn posted(&self) -> Vec<(String, String)> {
        let posted = self.cx.shown_system_notifications().into_iter();
        let texts = posted.map(|it| (it.title.to_string(), it.body.to_string()));
        texts.collect()
    }

    /// Whether the agent of `chat` waits for the person.
    pub fn waits(&mut self, chat: &Chat) -> bool {
        let activity = chat.read_with(self.cx, |chat, _| chat.activity());
        activity == Activity::Waiting
    }

    /// Lets the agent of `chat` do what it asks for.
    #[track_caller]
    pub fn allow(&mut self, chat: &Chat) {
        self.with(chat, |chat, _, cx| {
            let asked = chat.session().thread().pending_permissions();
            let asked = asked.first().expect("a question").clone();
            let allow = Decision::Allow {
                input: asked.request.input,
                permissions: Vec::new(),
            };
            chat.decide(&asked.request_id, allow, cx);
        });
    }

    /// How many turns ended in `chat`.
    pub fn turns(&mut self, chat: &Chat) -> usize {
        self.entries(chat, |entry| {
            matches!(entry, EntryKind::TurnEnd(_)).then_some(())
        })
        .len()
    }

    /// What the person said in `chat`.
    pub fn said(&mut self, chat: &Chat) -> Vec<String> {
        self.entries(chat, |entry| match entry {
            EntryKind::User { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    /// What the agent answered in `chat`.
    pub fn answers(&mut self, chat: &Chat) -> Vec<String> {
        self.entries(chat, |entry| match entry {
            EntryKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    /// What Glint says in `chat`: its notes and its errors.
    pub fn notes(&mut self, chat: &Chat) -> Vec<String> {
        self.entries(chat, |entry| match entry {
            EntryKind::Notice { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    /// The errors among them.
    pub fn errors(&mut self, chat: &Chat) -> Vec<String> {
        self.entries(chat, |entry| match entry {
            EntryKind::Notice {
                level: Level::Error,
                text,
            } => Some(text.clone()),
            _ => None,
        })
    }

    fn entries<R>(&mut self, chat: &Chat, of: impl Fn(&EntryKind) -> Option<R>) -> Vec<R> {
        chat.read_with(self.cx, |chat, _| {
            let entries = chat.session().thread().entries().iter();
            entries.filter_map(|entry| of(&entry.kind)).collect()
        })
    }

    #[track_caller]
    pub fn tab(&mut self, chat: &Chat) -> EntityId {
        self.workspace.read_with(self.cx, |ws, cx| {
            let tabs = ws.items_of::<AgentItem>(cx);
            let tab = tabs.iter().find(|tab| tab.read(cx).tool() == chat);
            tab.expect("the chat's tab").entity_id()
        })
    }

    pub fn in_sight(&mut self, chat: &Chat) -> bool {
        let tab = self.tab(chat);
        self.workspace
            .read_with(self.cx, |ws, cx| ws.is_in_sight(tab, cx))
    }

    pub fn bring_to_front(&mut self, chat: &Chat) {
        let tab = self.tab(chat);
        self.act(|ws, window, cx| ws.focus_item(tab, window, cx));
    }

    /// Closes the tab of `chat`, which ends: nothing may keep it.
    #[track_caller]
    pub fn close(&mut self, chat: Chat) {
        let tab = self.tab(&chat);
        let closed = chat.downgrade();
        drop(chat);
        self.act(|ws, window, cx| ws.close_item(tab, window, cx));
        common::frame(self.cx);
        assert!(closed.upgrade().is_none(), "the closed chat lives on");
    }

    /// Closes the tab of `chat` and opens it again (⇧⌘T): the chat that came back.
    #[track_caller]
    pub fn reopen(&mut self, chat: Chat) -> Chat {
        self.close(chat);
        self.new_by(|app| app.act(|ws, window, cx| ws.reopen_closed_item(window, cx)))
    }

    // ----- the list of chats -----

    /// The list of chats of this window, with the keyboard in it.
    pub fn chats_list(&mut self) -> Entity<ChatsList> {
        self.act(|ws, window, cx| ws.focus_tool(ToolId::Chats, window, cx));
        let mut lists = self
            .workspace
            .read_with(self.cx, |ws, cx| ws.chats_lists(cx));
        lists.pop().expect("Chats")
    }

    /// Where the list has the chat `title`, once it has it.
    #[track_caller]
    pub fn chats_row(&mut self, title: &str) -> usize {
        let list = self.chats_list();
        let row = |app: &mut Self| {
            let rows = list.update(app.cx, |list, cx| list.rows(cx));
            rows.iter().position(|row| row.title == title)
        };
        self.until(title, |app| row(app).is_some());
        row(self).expect("the row")
    }

    /// The middle of that row, as drawn.
    #[track_caller]
    pub fn chats_row_at(&mut self, title: &str) -> Point<Pixels> {
        let row = self.chats_row(title);
        common::frame(self.cx);
        let drawn = self.cx.debug_bounds(format!("agents-row-{row}").leak());
        drawn.expect("the row is drawn").center()
    }

    /// Clicks the chat `title` in the list.
    #[track_caller]
    pub fn choose_chat(&mut self, title: &str) {
        let row = self.chats_row_at(title);
        self.cx.simulate_click(row, Modifiers::none());
        common::settle(self.cx);
    }

    /// Opens the menu of the chat `title` in the list, and returns what it offers.
    #[track_caller]
    pub fn row_menu(&mut self, title: &str) -> Vec<RowActionKind> {
        let list = self.chats_list();
        let (index, row) = (self.chats_row(title), self.chats_row_at(title));
        self.cx
            .simulate_mouse_down(row, MouseButton::Right, Modifiers::none());
        common::frame(self.cx);
        let actions = list.update(self.cx, |list, cx| list.row_actions(index, cx));
        actions.iter().map(|action| action.kind).collect()
    }

    /// Chooses `kind` in that menu.
    #[track_caller]
    pub fn choose_in_row_menu(&mut self, kind: RowActionKind, title: &str) {
        let offered = self.row_menu(title);
        let item = offered.iter().position(|offered| *offered == kind);
        let item = item.unwrap_or_else(|| panic!("no {kind:?} in {offered:?}"));
        common::click(("agents-row-menu-item", item), self.cx);
    }

    // ----- worktrees -----

    /// The folder of the worktree `chat` works in.
    #[track_caller]
    pub fn worktree(&mut self, chat: &Chat) -> PathBuf {
        let folder = chat.read_with(self.cx, |chat, _| {
            chat.chat_worktree().map(|worktree| worktree.path.clone())
        });
        folder.expect("its worktree")
    }

    /// The bar over the field of `chat`: what its worktree has that the project lacks.
    pub fn bar(&mut self, chat: &Chat) -> Option<String> {
        chat.read_with(self.cx, |chat, _| chat.changes_bar())
    }

    /// The card over the field of `chat`.
    pub fn card(&mut self, chat: &Chat) -> Option<WorktreeCardText> {
        chat.read_with(self.cx, |chat, cx| chat.worktree_card(cx))
    }

    /// Waits for a card over the field of `chat` whose first button is `button`.
    #[track_caller]
    pub fn card_with(&mut self, button: &str, chat: &Chat) -> WorktreeCardText {
        let first = |card: &WorktreeCardText| card.buttons.first().is_some_and(|it| it == button);
        self.until(button, |app| app.card(chat).as_ref().is_some_and(first));
        self.card(chat).expect("the card")
    }

    /// Opens the merge card of `chat`, which is in sight, and waits until it can merge.
    #[track_caller]
    pub fn merge_card(&mut self, chat: &Chat) {
        self.until("the bar", |app| app.bar(chat).is_some());
        common::click("agent-worktree-merge", self.cx);
        self.card_with("Merge", chat);
    }

    /// Clicks the button `label` of that card.
    #[track_caller]
    pub fn press(&mut self, label: &str, chat: &Chat) {
        let buttons = self.card(chat).expect("a card").buttons;
        let index = buttons.iter().position(|button| button == label);
        let index = index.unwrap_or_else(|| panic!("no {label:?} in {buttons:?}"));
        common::frame(self.cx);
        let drawn = self.cx.update(|window, _| {
            let ids = CARDS.map(|card| SharedString::from(format!("{card}-{index}")));
            ids.into_iter()
                .find(|id| window.try_find(id.clone()).is_some())
        });
        common::click(drawn.expect("the button is drawn"), self.cx);
    }

    /// Why the button `id` cannot be pressed, as it says on hover. `None` when it can.
    #[track_caller]
    pub fn dimmed(&mut self, id: &'static str) -> Option<String> {
        common::frame(self.cx);
        self.cx.update(|window, _| {
            let button = window.find(id);
            let why = button.description().unwrap_or_default().to_owned();
            (button.disabled() == Some(true)).then_some(why)
        })
    }

    /// The Changes tab of `worktree`, or of the project, once it has compared.
    #[track_caller]
    pub fn compared(&mut self, worktree: Option<&Path>) -> Entity<ChangesTool> {
        let tool = self.workspace.read_with(self.cx, |ws, cx| {
            let tabs = ws.items_of::<ChangesItem>(cx);
            let tab = tabs.iter().find(|tab| {
                let of = tab.read(cx).worktree();
                of.as_ref().map(|of| of.path.as_path()) == worktree
            });
            tab.expect("the tab").read(cx).tool().clone()
        });
        self.until("the comparison", |app| {
            tool.read_with(app.cx, |tool, _| {
                let comparison = tool.comparison();
                comparison.is_some_and(|comparison| !comparison.files.is_empty())
            })
        });
        tool
    }
}
