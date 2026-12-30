//! Going back in a chat and forking it: a message's Edit, Rewind and Fork, the card that asks about
//! the code, and each agent's way back.
//!
//! The agents are the stand-in CLIs of `glint_agent::fake` (shell scripts, so these tests run on
//! macOS and Linux). Claude Code's transcripts are written where it keeps them, in a folder of
//! these tests' own (`CLAUDE_CONFIG_DIR`); the projects are throwaway git repositories, with git
//! kept from the user's own configuration.

#![cfg(unix)]

use crate::common;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Once;

use common::{frame, open, press, record, type_text, until, with_window};
use glint_agent::acp::launch::ServerEntry;
use glint_agent::acp::prepare::Folders;
use glint_agent::fake::{self, Step, codex as server, workflow};
use glint_agent::{Agent, EntryId, EntryKind, Profile};
use glint_agent_ui::agent::rewind::{ActionState, MessageAction, RestoreChoice, RewindCard};
use glint_agent_ui::agent::{
    AgentEvent, AgentView, FolderChats, ForkChat, Place, RewindToMessage, WorktreeOptions,
};
use glint_agent_ui::agent::{chats_list, pins};
use glint_tools::agents::{self, AgentInfo, Agents, Pick};
use glint_tools::test_support::{TempDir, at_row, git, git_options, init_repo, write};
use gpui_kit::{
    Action, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, EntityId, Modifiers,
    Pixels, TestAppContext, VisualTestContext, Window, px, size,
};
use serde_json::{Value, json};

use ActionState::Ready;
use MessageAction::{Copy, Edit, Fork, Rewind};
use RestoreChoice::{Cancel, CodeAndConversation, ConversationOnly};

// ----- the project -----

/// `src/lib.rs` as committed on main.
const LIB: &str = "pub fn a() {}\n";

/// `src/main.rs` as committed on main.
const MAIN: &str = "fn main() {}\n";

/// A project, and beside it the folder of its chats' stand-in agent.
#[derive(Clone)]
struct Project(Rc<TempDir>);

impl Project {
    /// A repository with one commit on main: `src/lib.rs` and `src/main.rs`.
    fn new() -> Self {
        // Claude Code's folder, and Glint's in it, for every test here: the transcripts and the
        // pinned chats are written and read there.
        static WORLD: Once = Once::new();
        WORLD.call_once(|| {
            let dir = glint_platform::temp::run_dir("glint-tools-rewind-world");
            std::fs::create_dir_all(&dir).expect("Claude Code's folder");
            // SAFETY: every test makes its project before anything else, so the variables are
            // set while the other tests wait for them here, before any of them starts a program.
            unsafe {
                std::env::set_var("CLAUDE_CONFIG_DIR", &dir);
                std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
            }
        });
        let project = Self(Rc::new(TempDir::new("rewind").expect("a folder")));
        std::fs::create_dir_all(project.root()).expect("the project");
        init_repo(&project.root()).expect("a repository");
        project.commit(&[("src/lib.rs", LIB), ("src/main.rs", MAIN)]);
        project
    }

    fn commit(&self, files: &[(&str, &str)]) {
        for (path, text) in files {
            write(&self.root(), path, text).expect("a file");
        }
        git(&self.root(), &["add", "-A"]).expect("staged");
        git(&self.root(), &["commit", "-q", "-m", "work"]).expect("a commit");
    }

    fn root(&self) -> PathBuf {
        self.0.path().join("project")
    }

    fn agent(&self) -> PathBuf {
        self.0.path().join("agent")
    }

    /// The stand-in does `steps` from its next start on.
    fn script(&self, steps: &[Step]) {
        fake::write(&self.agent(), steps).expect("the stand-in");
    }

    /// The lines the stand-in read since it was written, in order.
    fn received(&self) -> Vec<Value> {
        let lines = fake::received(&self.agent()).into_iter();
        let lines = lines.filter_map(|line| serde_json::from_str(&line).ok());
        lines.collect()
    }

    /// The messages the stand-in Claude Code read since it was written.
    fn messages(&self) -> Vec<String> {
        let lines = self.received().into_iter();
        let messages = lines.filter(|line| line["type"] == "user");
        let texts = messages.map(|line| line["message"]["content"].as_str().map(str::to_owned));
        texts.flatten().collect()
    }

    /// Says that the stand-in started a session from the end of the first turn of `s1`.
    fn started_from_the_first_turn(&self) {
        let args = fake::args(&self.agent());
        let from = "--resume\ns1\n--fork-session\n--resume-session-at\na-1\n";
        assert!(args.contains(from), "{args}");
    }

    /// The snapshots Glint keeps of the worktrees' files.
    fn snapshots(&self) -> String {
        let refs = ["for-each-ref", "refs/glint/checkpoints/"];
        git(&self.root(), &refs).expect("the snapshots")
    }
}

// ----- the agents -----

/// Claude Code says `text`, a whole message (`id` names it).
fn says(id: &str, text: &str) -> Step {
    let content = json!([{"type": "text", "text": text}]);
    Step::Say(json!({"type": "assistant", "message": {"id": id, "content": content}}).to_string())
}

/// Claude Code's step `id` with the tool `name`, as the chat shows it, and what it `does`.
fn uses(id: &str, name: &str, input: Value, does: Step) -> [Step; 3] {
    let call = json!([{"type": "tool_use", "id": id, "name": name, "input": input}]);
    let done = json!([{"type": "tool_result", "tool_use_id": id, "content": "Done"}]);
    [
        Step::Say(
            json!({"type": "assistant", "message": {"id": format!("m-{id}"), "content": call}})
                .to_string(),
        ),
        does,
        Step::Say(
            json!({"type": "user", "message": {"role": "user", "content": done}}).to_string(),
        ),
    ]
}

/// Claude Code's Write of `text` to `file`.
fn writes(id: &str, file: &Path, text: &str) -> [Step; 3] {
    let path = file.display().to_string();
    let input = json!({"file_path": path, "content": text});
    let text = text.to_owned();
    uses(id, "Write", input, Step::Write { path, text })
}

/// Claude Code runs `command`.
fn runs(id: &str, command: &str) -> [Step; 3] {
    let input = json!({ "command": command });
    uses(id, "Bash", input, Step::Shell(command.into()))
}

/// Claude Code reads a request to put its files back, and answers that `src/lib.rs` went back, or
/// would (`dry_run`).
fn puts_back(dry_run: bool) -> [Step; 2] {
    let files = json!({
        "canRewind": true, "filesChanged": ["src/lib.rs"], "insertions": 1, "deletions": 1,
        "dryRun": dry_run
    });
    let response = json!({"subtype": "success", "request_id": "{request_id}", "response": files});
    let answer = json!({"type": "control_response", "response": response});
    [Step::Read, Step::Say(answer.to_string())]
}

/// Claude Code in the session `session`: answers each message with the next of `turns`.
fn claude(session: &str, turns: impl IntoIterator<Item = Vec<Step>>) -> Vec<Step> {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(session),
    ];
    let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
    for turn in turns {
        steps.push(Step::Read);
        steps.extend(turn);
        steps.push(Step::Say(end.into()));
    }
    steps
}

/// Codex's `n`-th turn, which says `text` after `steps`. The chat may ask Codex for its MCP
/// servers' state between the turns, at moments of its own: each turn is answered by its
/// request's number.
fn codex_turn(n: u32, steps: Vec<Step>, text: &str) -> Vec<Step> {
    let turn = format!("turn-{n}");
    let says = server::says(&format!("msg-{n}"), text);
    [
        server::next_turn(&turn),
        steps,
        says,
        server::turn_ended(&turn),
    ]
    .concat()
}

// ----- the chat -----

/// A chat in a window of its own.
struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    project: Project,
}

impl Chat {
    /// A blank chat of Claude Code's that works in `place`.
    fn open(cx: &mut TestAppContext, project: &Project, place: Place) -> Self {
        let chat = Self::made(cx, project, move |view, _, cx| {
            let options = WorktreeOptions {
                git: git_options(),
                ..WorktreeOptions::default()
            };
            view.set_worktree_options(options, place, cx);
        });
        chat.until(cx, "its place", |view, _| view.place() == place);
        chat
    }

    /// A new chat that `make` made what it is.
    fn made(
        cx: &mut TestAppContext,
        project: &Project,
        make: impl FnOnce(&mut AgentView, &mut Window, &mut Context<AgentView>) + 'static,
    ) -> Self {
        cx.executor().allow_parking();
        let root = project.root();
        let program = project.agent().join("fake-claude").display().to_string();
        let (window, view) = open(cx, move |window, cx| {
            let mut view = AgentView::new(Some(root), &program, window, cx);
            make(&mut view, window, cx);
            view
        });
        Self {
            window,
            view,
            project: project.clone(),
        }
    }

    /// A chat that took back `state`, what a tab kept, once it shows `said`.
    fn restored(&self, cx: &mut TestAppContext, state: &Value, said: &[&str]) -> Self {
        let chat = Self::open(cx, &self.project, Place::Local);
        chat.update(cx, |view, _, cx| view.restore_state(state, cx));
        chat.until(cx, "it read back", |view, _| self::said(view) == said);
        chat
    }

    /// The fork this chat makes from `entry`, in a chat as the host opens it.
    fn fork(&self, cx: &mut TestAppContext, entry: EntryId) -> Self {
        self.update(cx, |view, _, cx| view.fork_from(entry, cx));
        self.forked(cx)
    }

    /// The fork this chat is making, in a chat as the host opens it: with the profile that new
    /// chats start with.
    fn forked(&self, cx: &mut TestAppContext) -> Self {
        self.until(cx, "the fork", |view, _| view.has_fork());
        let fork = self.update(cx, |view, _, _| view.take_fork());
        let fork = fork.expect("the fork");
        let work = Profile {
            id: "work".into(),
            name: "Claude · work".into(),
            agent: Agent::Claude,
            folder: self.project.0.path().join("claude-work"),
            model: None,
        };
        Self::made(cx, &self.project, |view, window, cx| {
            let agent = work.agent;
            let profile = Some(work);
            view.set_default_pick(Pick { agent, profile }, cx);
            view.adopt_fork(fork, window, cx)
        })
    }

    /// The chat's agent is Codex, the stand-in of its project.
    fn use_codex(&self, cx: &mut TestAppContext) {
        let program = self.project.agent().join("fake-claude");
        self.update(cx, |view, window, cx| {
            view.set_codex_program(&program.display().to_string(), window, cx);
            view.set_agent(Agent::Codex, window, cx);
        });
    }

    /// The chat's agent is an ACP agent the person added, "Stand-in", which `program` runs.
    fn use_added(&self, cx: &mut TestAppContext, program: &Path) {
        let added = Agent::added("stand-in", "Stand-in");
        let entry = ServerEntry {
            name: Some("Stand-in".into()),
            command: Some(program.display().to_string()),
            ..ServerEntry::default()
        };
        let folder = self.project.0.path();
        let agents = Agents {
            added: vec![AgentInfo::added(
                added,
                None,
                agents::monogram("Stand-in"),
                entry,
            )],
            folders: Some(Folders {
                cache: folder.join("cache"),
                state: folder.join("state"),
            }),
            registry: "http://127.0.0.1:9/registry.json".into(),
            profiles: Vec::new(),
        };
        self.update(cx, |view, window, cx| {
            agents::set_agents(agents, cx);
            view.set_agent(added, window, cx);
        });
    }

    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        update: impl FnOnce(&mut AgentView, &mut Window, &mut Context<AgentView>) -> R,
    ) -> R {
        let updated = with_window(cx, self.window, &self.view, update);
        frame(cx, self.window);
        updated
    }

    fn read<R>(&self, cx: &TestAppContext, read: impl FnOnce(&AgentView, &App) -> R) -> R {
        cx.read(|cx| read(self.view.read(cx), cx))
    }

    fn until(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl FnMut(&AgentView, &App) -> bool,
    ) {
        until(cx, self.window, &self.view, what, done);
    }

    /// Waits for the end of the chat's `turns`-th turn.
    fn until_turns(&self, cx: &mut TestAppContext, turns: usize) {
        self.until(cx, "the turn's end", |view, _| {
            ends(view).len() == turns && !view.session().thread().is_running()
        });
    }

    /// Sends `text` from the chat's field, in place of what the field holds.
    fn send(&self, cx: &mut TestAppContext, text: &str) {
        self.update(cx, |view, window, cx| {
            view.set_draft(text, window, cx);
            view.submit(window, cx);
        });
    }

    /// Sends `texts`, each once the turn before ended; returns the person's messages.
    fn talk(&self, cx: &mut TestAppContext, texts: &[&str]) -> Vec<EntryId> {
        for text in texts {
            let turns = self.ends(cx).len();
            self.send(cx, text);
            self.until_turns(cx, turns + 1);
        }
        self.messages(cx)
    }

    fn said(&self, cx: &TestAppContext) -> Vec<String> {
        self.read(cx, |view, _| said(view))
    }

    /// The person's messages.
    fn messages(&self, cx: &TestAppContext) -> Vec<EntryId> {
        self.read(cx, |view, _| {
            entries(view, |kind| matches!(kind, EntryKind::User { .. }))
        })
    }

    /// The ends of the chat's turns.
    fn ends(&self, cx: &TestAppContext) -> Vec<EntryId> {
        self.read(cx, |view, _| ends(view))
    }

    /// What `actions` of `entry` offer now.
    fn offers<const N: usize>(
        &self,
        cx: &TestAppContext,
        entry: EntryId,
        actions: [MessageAction; N],
    ) -> [ActionState; N] {
        self.read(cx, |view, _| {
            actions.map(|action| view.message_action(entry, action))
        })
    }

    /// The draft in the chat's field.
    fn field(&self, cx: &TestAppContext) -> String {
        self.read(cx, |view, cx| view.draft(cx))
    }

    fn session(&self, cx: &TestAppContext) -> Option<String> {
        self.read(cx, |view, _| view.known_session().map(str::to_owned))
    }

    /// The text of `file`, in the folder the chat works in.
    fn file(&self, cx: &TestAppContext, file: &str) -> Option<String> {
        let folder = self.read(cx, |view, _| view.session().cwd().to_path_buf());
        std::fs::read_to_string(folder.join(file)).ok()
    }

    /// Goes back to `entry`, as the message's Rewind does, up to the card's question. `None`:
    /// nothing was asked, the chat went back or stays as it was.
    fn rewind(&self, cx: &mut TestAppContext, entry: EntryId) -> Option<RewindCard> {
        self.update(cx, |view, _, cx| view.rewind_to(entry, cx));
        self.asked(cx)
    }

    /// The question of the going back that is under way, or `None` once it ended without one.
    fn asked(&self, cx: &mut TestAppContext) -> Option<RewindCard> {
        self.until(cx, "the question", |view, _| match view.rewind_card() {
            Some(card) => !card.busy,
            None => !view.going_back(),
        });
        self.read(cx, |view, _| view.rewind_card())
    }

    /// Clicks the card's button `name`, and waits for the end of the going back.
    fn answer(&self, cx: &mut TestAppContext, name: &str) {
        self.click(cx, &format!("agent-rewind-card-{name}"));
        self.until(cx, "the going back", |view, _| !view.going_back());
        assert!(!self.drawn(cx, "agent-rewind-card"));
    }

    /// Writes the transcript Claude Code keeps of the chat's conversation, as session
    /// `session`: each message under the uuid the chat sent it with, each entry after the one
    /// before it. Replies are `a-1`, `a-2`… Returns the file.
    fn record(&self, cx: &TestAppContext, session: &str) -> PathBuf {
        let (folder, lines) = self.read(cx, |view, _| {
            let thread = view.session().thread();
            let folder = view.session().cwd().to_path_buf();
            let mut lines = String::new();
            let mut parent: Option<String> = None;
            let mut replies = 0;
            for entry in thread.entries() {
                let (uuid, kind, message) = match &entry.kind {
                    EntryKind::User { text, .. } => {
                        let uuid = thread.message_uuid(entry.id);
                        let uuid = uuid.expect("the message went with a uuid").to_string();
                        (uuid, "user", json!({"role": "user", "content": text}))
                    }
                    EntryKind::Text { text, .. } => {
                        replies += 1;
                        let content = json!([{"type": "text", "text": text}]);
                        let id = format!("m{replies}");
                        let message = json!({"id": id, "role": "assistant", "content": content});
                        (format!("a-{replies}"), "assistant", message)
                    }
                    _ => continue,
                };
                let line = json!({
                    "type": kind, "message": message, "uuid": uuid, "parentUuid": parent,
                    "sessionId": session, "cwd": folder
                });
                lines.push_str(&format!("{line}\n"));
                parent = Some(uuid);
            }
            (folder, lines)
        });
        let dir = glint_agent::history::project_dir(&folder).expect("Claude Code's folder");
        let name = format!("{session}.jsonl");
        write(&dir, &name, &lines).expect("the transcript");
        dir.join(name)
    }

    /// Where the element drawn as `selector` is, if it is drawn.
    fn bounds(&self, cx: &mut TestAppContext, selector: &str) -> Option<Bounds<Pixels>> {
        // The selectors are made as the test goes; a test is short.
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        VisualTestContext::from_window(self.window, cx).debug_bounds(selector)
    }

    fn drawn(&self, cx: &mut TestAppContext, selector: &str) -> bool {
        self.bounds(cx, selector).is_some()
    }

    /// Clicks the element drawn as `selector`.
    fn click(&self, cx: &mut TestAppContext, selector: &str) {
        let at = self.bounds(cx, selector);
        let at = at.unwrap_or_else(|| panic!("{selector} is drawn")).center();
        VisualTestContext::from_window(self.window, cx).simulate_click(at, Modifiers::none());
        frame(cx, self.window);
    }

    /// Clicks the button `button` of `row`, which shows it under the mouse.
    fn click_in(&self, cx: &mut TestAppContext, row: &str, button: &str) {
        let at = self.bounds(cx, row).expect("the row is drawn").center();
        let mut visual = VisualTestContext::from_window(self.window, cx);
        visual.simulate_mouse_move(at, None, Modifiers::none());
        frame(cx, self.window);
        self.click(cx, button);
    }

    fn dispatch(&self, cx: &mut TestAppContext, action: impl Action) {
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_action(Box::new(action), cx)
        })
        .expect("the window");
        frame(cx, self.window);
    }

    /// Says that the chat is a fork of the chat "first", and returns the chat that the link of
    /// its first line brings to the front.
    fn is_a_fork(&self, cx: &mut TestAppContext) -> Option<EntityId> {
        let (title, from) = self.read(cx, |view, _| {
            (view.title(), view.forked_from().map(str::to_owned))
        });
        assert_eq!(title.as_deref(), Some("first (fork)"));
        assert_eq!(from.as_deref(), Some("first"));
        let events = record::<AgentView, AgentEvent>(cx, &self.view);
        self.click(cx, "agent-forked-from-link");
        let events = events.borrow();
        let shown = events.iter().find_map(|event| match event {
            AgentEvent::ShowChat { chat, .. } => Some(*chat),
            _ => None,
        });
        shown.expect("a chat to show")
    }
}

/// What was said in the chat: the person's messages and the agent's replies, in order.
fn said(view: &AgentView) -> Vec<String> {
    let entries = view.session().thread().entries().iter();
    let words = entries.filter_map(|entry| match &entry.kind {
        EntryKind::User { text, .. } | EntryKind::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    words.collect()
}

fn entries(view: &AgentView, of: impl Fn(&EntryKind) -> bool) -> Vec<EntryId> {
    let entries = view.session().thread().entries().iter();
    let entries = entries.filter(|entry| of(&entry.kind));
    entries.map(|entry| entry.id).collect()
}

fn ends(view: &AgentView) -> Vec<EntryId> {
    entries(view, |kind| matches!(kind, EntryKind::TurnEnd(_)))
}

fn dimmed(why: &str) -> ActionState {
    ActionState::Dimmed(why.to_string())
}

/// A chat that said "first" and "second", answered "One." and "Two.", in Claude Code's session
/// `s1`, whose transcript is where it keeps it; and the second message. Its next session, `s2`,
/// answers with `reply`.
fn talked(cx: &mut TestAppContext, reply: &str) -> (Chat, EntryId) {
    let project = Project::new();
    let turns = [vec![says("m1", "One.")], vec![says("m2", "Two.")]];
    project.script(&claude("s1", turns));
    let chat = Chat::open(cx, &project, Place::Local);
    let messages = chat.talk(cx, &["first", "second"]);
    chat.record(cx, "s1");
    // Written now: the old session is let go as the chat goes back, and the next message starts
    // this one.
    project.script(&claude("s2", [vec![says("m3", reply)]]));
    (chat, messages[1])
}

/// Claude Code: Rewind on the second message (its button, on hover) goes back to just before it,
/// with no card (nothing changed); its text waits in the field; the next message starts Claude
/// Code from the old session at the entry before it. The old session stays as it was, listed
/// with the past chats. With no message that has the keyboard, the commands act on the person's
/// last one: Fork Chat from Here forks after its turn, Rewind to Message goes back to it (review
/// round 2).
#[gpui_kit::test]
fn rewind_claude_code(cx: &mut TestAppContext) {
    let (chat, second) = talked(cx, "Two, again.");
    let old = chat.record(cx, "s1");
    let before = std::fs::read(&old).expect("the transcript");
    assert_eq!(chat.offers(cx, second, [Rewind]), [Ready]);
    let row = format!("agent-message-{}", second.0);
    chat.click_in(cx, &row, &format!("agent-message-rewind-{}", second.0));
    assert_eq!(chat.asked(cx), None, "nothing changed: no card");
    assert_eq!(chat.said(cx), ["first", "One."]);
    assert_eq!(chat.field(cx), "second");
    assert_eq!(chat.session(cx), None, "a session of its own comes next");

    chat.talk(cx, &["second, better"]);
    let after = ["first", "One.", "second, better", "Two, again."];
    assert_eq!(chat.said(cx), after);
    assert_eq!(chat.session(cx).as_deref(), Some("s2"));
    chat.project.started_from_the_first_turn();
    assert_eq!(chat.project.messages(), ["second, better"]);

    assert_eq!(std::fs::read(&old).expect("the transcript"), before);
    let folder = chat.project.root();
    let past = cx.new(|cx| FolderChats::new(folder, None, None, cx));
    chat.until(cx, "the past chats", |_, cx| {
        past.read(cx).reading().is_empty()
    });
    let titles = past.read_with(cx, |past, _| {
        let sessions = past.sessions().iter();
        sessions.map(|chat| chat.title.clone()).collect::<Vec<_>>()
    });
    assert_eq!(titles, ["first"]);

    chat.record(cx, "s2");
    chat.dispatch(cx, ForkChat);
    assert_eq!(chat.forked(cx).said(cx), after);
    chat.dispatch(cx, RewindToMessage);
    assert_eq!(chat.asked(cx), None);
    assert_eq!(chat.said(cx), ["first", "One."]);
    assert_eq!(chat.field(cx), "second, better");
}

/// A chat that went back keeps where its next session starts across a restart: it comes
/// back with the conversation up to there, and its next message starts the new session
/// there (the owner, 2026-12-14: finish it now). It finds the place by the name its last message
/// went to the agent with, not by how many it had: its record may hold messages it does not (one
/// whose start failed, a slash command; review round 3).
#[gpui_kit::test]
fn a_chat_that_went_back_keeps_its_point_across_a_restart(cx: &mut TestAppContext) {
    let (chat, second) = talked(cx, "Two, again.");
    assert_eq!(chat.rewind(cx, second), None);
    let mut state = chat.read(cx, |view, _| view.saved_state());
    // As if the chat counted a message fewer than its record has.
    assert_eq!(state["startsAt"]["kept"], 1);
    state["startsAt"]["kept"] = json!(0);

    let again = chat.restored(cx, &state, &["first", "One."]);
    assert!(again.read(cx, |view, _| view.session().starts_anew()));
    again.talk(cx, &["second, better"]);
    let after = ["first", "One.", "second, better", "Two, again."];
    assert_eq!(again.said(cx), after);
    chat.project.started_from_the_first_turn();
}

/// A pinned chat that goes back in its conversation stays pinned (the owner, 2026-12-29: only
/// the hand moves a pinned chat): between the going back and the next message, and in the new
/// session. Starting over leaves the pin with the conversation it was given to.
#[gpui_kit::test]
fn a_pinned_chat_that_goes_back_stays_pinned(cx: &mut TestAppContext) {
    let (chat, second) = talked(cx, "Two, again.");
    let summary = chat.read(cx, |view, _| view.summary());
    let summary = summary.expect("a conversation");
    let project = chat.project.root();
    cx.update(|cx| pins::pin(&summary, &project, None, cx));
    let is_pinned = |cx: &TestAppContext| {
        cx.read(|cx| {
            let chats = chats_list::chats_read(cx).expect("the app's chats");
            let snapshot = chats.snapshot(&chat.view).expect("a live chat");
            let row = chats.row(&chat.view, snapshot);
            let id = row.session.as_deref();
            id.is_some_and(|id| chats.pins().place(row.agent, id).is_some())
        })
    };
    assert!(is_pinned(cx));
    assert_eq!(chat.rewind(cx, second), None);
    assert_eq!(chat.session(cx), None);
    assert!(is_pinned(cx), "gone back, nothing sent yet");
    chat.talk(cx, &["second, better"]);
    assert_eq!(chat.session(cx).as_deref(), Some("s2"));
    assert!(is_pinned(cx), "in the new session");
    chat.update(cx, |view, window, cx| view.start_over(window, cx));
    assert!(!is_pinned(cx), "another conversation");
    let kept = cx.read(|cx| {
        let chats = chats_list::chats_read(cx).expect("the app's chats");
        chats.pins().place(Agent::Claude, "s2")
    });
    assert_eq!(kept, Some(0));
}

/// Codex: Rewind forks the thread through the turn before (`thread/fork` with
/// `lastTurnId`), and the chat goes on in the new thread.
#[gpui_kit::test]
fn rewind_codex(cx: &mut TestAppContext) {
    let project = Project::new();
    let (hands, thread) = (server::handshake(true), server::thread("th-1"));
    let turns = [codex_turn(1, vec![], "One."), codex_turn(2, vec![], "Two.")];
    project.script(&[hands.clone(), thread, turns.concat()].concat());
    let chat = Chat::open(cx, &project, Place::Local);
    chat.use_codex(cx);
    let messages = chat.talk(cx, &["first", "second"]);

    let forks = vec![
        server::request_of("thread/fork"),
        server::answer_last(
            r#"{"thread":{"id":"th-2","forkedFromId":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
        ),
        server::notify(
            "thread/started",
            r#"{"thread":{"id":"th-2","forkedFromId":"th-1"}}"#,
        ),
    ];
    project.script(&[hands, forks, codex_turn(3, vec![], "Two, again.")].concat());
    assert_eq!(chat.offers(cx, messages[1], [Rewind]), [Ready]);
    assert_eq!(chat.rewind(cx, messages[1]), None);
    assert_eq!(chat.said(cx), ["first", "One."]);
    assert_eq!(chat.field(cx), "second");

    chat.talk(cx, &["second, better"]);
    let after = ["first", "One.", "second, better", "Two, again."];
    assert_eq!(chat.said(cx), after);
    assert_eq!(chat.session(cx).as_deref(), Some("th-2"));
    let received = project.received();
    let asked = |method: &str| {
        let line = received.iter().find(|line| line["method"] == method);
        line.unwrap_or_else(|| panic!("no {method} in {received:?}"))["params"].clone()
    };
    let fork = asked("thread/fork");
    assert_eq!(
        (&fork["threadId"], &fork["lastTurnId"]),
        (&json!("th-1"), &json!("turn-1"))
    );
    assert_eq!(asked("turn/start")["threadId"], "th-2");
}

/// An ACP agent that names no point before a message to go back to, or that cannot open a chat
/// again (the new session is forked in a new process, which would not find this one): Rewind and
/// Edit are dimmed with why, but for the first message, which keeps nothing of the agent's. A
/// dimmed Rewind does nothing.
#[gpui_kit::test]
fn rewind_acp(cx: &mut TestAppContext) {
    for (names_points, reopens, back, fork) in [
        (
            false,
            true,
            "Stand-in gives no point to go back to here",
            "Stand-in gives no point to fork from here",
        ),
        (
            true,
            false,
            "Stand-in cannot open a chat again to go back in it",
            "Stand-in cannot open a chat again to fork it",
        ),
    ] {
        let _row = at_row(back);
        let project = Project::new();
        let point = |id: &str, anchor: &str| {
            format!(
                r#"{{"sessionUpdate":"cursor_update","cursorId":"{id}","capabilities":{{"fork":{{}}}},"anchor":{anchor}}}"#
            )
        };
        let before = point("before", r#"{"type":"user_message","position":"before"}"#);
        let after = r#"{"type":"agent_message","messageId":"m","position":"after"}"#;
        let after = point("after", after);
        let reply = r#"{"sessionUpdate":"agent_message_chunk","messageId":"m","content":{"type":"text","text":"Reply."}}"#;
        let turn: &[&str] = if names_points {
            &[&before, reply, &after]
        } else {
            &[reply]
        };
        let init = format!(
            r#"{{"protocolVersion":1,"agentCapabilities":{{"loadSession":{reopens},"promptCapabilities":{{}},"sessionCapabilities":{{"fork":{{}}}}}},"authMethods":[]}}"#
        );
        let answers = [
            ("session/new", &[][..], r#"{"sessionId":"s"}"#),
            ("session/prompt", turn, r#"{"stopReason":"end_turn"}"#),
        ];
        let program = fake::acp::responder(&project.agent(), &init, &answers);
        let chat = Chat::open(cx, &project, Place::Local);
        chat.use_added(cx, &program.expect("the stand-in"));

        let messages = chat.talk(cx, &["first", "second"]);
        let stays = [dimmed(back), dimmed(back)];
        assert_eq!(chat.offers(cx, messages[1], [Rewind, Edit]), stays);
        assert_eq!(chat.offers(cx, messages[0], [Rewind, Edit]), [Ready, Ready]);
        let end = chat.ends(cx)[0];
        assert_eq!(chat.offers(cx, end, [Fork]), [dimmed(fork)]);
        assert_eq!(chat.rewind(cx, messages[1]), None);
        assert_eq!(chat.said(cx), ["first", "Reply.", "second", "Reply."]);
        let forks = project.received().into_iter();
        assert_eq!(
            forks
                .filter(|line| line["method"] == "session/fork")
                .count(),
            0
        );
    }
}

/// Edit (its button, on hover) turns the bubble into a field holding the message, with the
/// keyboard; Esc leaves everything as it was; Shift+Enter breaks the line and Enter goes
/// back and sends the new text.
#[gpui_kit::test]
fn edit_a_message(cx: &mut TestAppContext) {
    let (chat, second) = talked(cx, "Edited.");
    let row = format!("agent-message-{}", second.0);
    let button = format!("agent-message-edit-{}", second.0);
    let field = format!("agent-message-editor-{}", second.0);
    let edited = |cx: &TestAppContext| chat.read(cx, |view, cx| view.edit_text(cx));

    chat.click_in(cx, &row, &button);
    assert_eq!(chat.read(cx, |view, _| view.editing()), Some(second));
    assert!(chat.drawn(cx, &field), "in place of the bubble");
    assert_eq!(edited(cx).as_deref(), Some("second"));

    // Esc: nothing changed, nothing sent.
    press(cx, chat.window, "escape");
    frame(cx, chat.window);
    assert!(!chat.drawn(cx, &field));
    assert!(!chat.read(cx, |view, _| view.going_back()));
    assert_eq!(chat.said(cx), ["first", "One.", "second", "Two."]);
    assert_eq!(chat.session(cx).as_deref(), Some("s1"));

    // Again, changed: Shift+Enter breaks the line, Enter sends.
    chat.click_in(cx, &row, &button);
    press(cx, chat.window, select_all());
    type_text(cx, chat.window, "second, edited");
    press(cx, chat.window, "shift-enter");
    type_text(cx, chat.window, "on two lines");
    let text = "second, edited\non two lines";
    assert_eq!(edited(cx).as_deref(), Some(text));
    assert_eq!(chat.said(cx), ["first", "One.", "second", "Two."]);
    assert!(chat.project.received().is_empty(), "nothing started");
    press(cx, chat.window, "enter");
    chat.until(cx, "the edited message's turn", |view, _| {
        said(view) == ["first", "One.", text, "Edited."]
    });
    chat.until_turns(cx, 2);
    assert_eq!(chat.read(cx, |view, _| view.editing()), None);
    assert_eq!(chat.project.messages(), [text]);
    chat.project.started_from_the_first_turn();
    assert_eq!(chat.field(cx), "", "the field is the person's own");
}

/// The key that selects all of a field's text on the system the tests run on (the kit's
/// own key, whatever keys the app's commands take).
fn select_all() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    }
}

/// A worktree chat: going back to a message the files changed after asks first, naming
/// them, with the three choices; Cancel leaves everything; Restore Code and Conversation
/// puts the files back as they were when the message went. Going back to a message
/// nothing changed after does not ask. In a narrow chat (a dock 240 points wide) the buttons
/// stay inside the card: a long one is cut (review round 1).
#[gpui_kit::test]
fn the_card_asks_about_the_code(cx: &mut TestAppContext) {
    let project = Project::new();
    let work = vec![
        Step::Write {
            path: "src/lib.rs".into(),
            text: "pub fn b() {}".into(),
        },
        Step::Write {
            path: "src/new.rs".into(),
            text: "pub fn new() {}".into(),
        },
        Step::Shell("rm src/main.rs".into()),
        says("m1", "Changed three files."),
    ];
    project.script(&claude(
        "s1",
        [work, vec![says("m2", "Nothing to change.")]],
    ));
    let chat = Chat::open(cx, &project, Place::Worktree);
    let messages = chat.talk(cx, &["first", "second"]);
    chat.record(cx, "s1");
    let files = |cx: &TestAppContext| {
        let [lib, main, new] = ["src/lib.rs", "src/main.rs", "src/new.rs"];
        [lib, main, new].map(|file| chat.file(cx, file).unwrap_or_default())
    };
    let changed = ["pub fn b() {}\n", "", "pub fn new() {}\n"];
    assert_eq!(files(cx), changed);

    // Nothing changed after the second message: no card.
    assert_eq!(chat.rewind(cx, messages[1]), None);
    assert_eq!(chat.said(cx), ["first", "Changed three files."]);
    assert_eq!(chat.field(cx), "second");
    chat.update(cx, |view, window, cx| view.set_draft("", window, cx));

    // Three files changed after the first: the card names them, with the three choices.
    let card = RewindCard {
        title: "3 files changed since this message".into(),
        files: vec![
            "src/lib.rs".into(),
            "src/main.rs".into(),
            "src/new.rs".into(),
        ],
        choices: vec![CodeAndConversation, ConversationOnly, Cancel],
        busy: false,
        note: None,
    };
    assert_eq!(chat.rewind(cx, messages[0]).as_ref(), Some(&card));
    cx.simulate_window_resize(chat.window, size(px(240.), px(700.)));
    frame(cx, chat.window);
    let inside = chat.bounds(cx, "agent-rewind-card").expect("the card");
    for name in ["code", "conversation", "cancel"] {
        let button = chat.bounds(cx, &format!("agent-rewind-card-{name}"));
        let button = button.expect(name);
        let fits = button.left() >= inside.left() && button.right() <= inside.right();
        assert!(
            fits,
            "{name}: {button:?} is not inside the card, {inside:?}"
        );
    }

    // Cancel: as it was.
    chat.answer(cx, "cancel");
    assert_eq!(chat.said(cx), ["first", "Changed three files."]);
    assert_eq!(files(cx), changed);
    assert_eq!(chat.field(cx), "");

    // Restore Code and Conversation: the files as they were, the message in the field.
    assert_eq!(chat.rewind(cx, messages[0]), Some(card));
    chat.answer(cx, "code");
    assert_eq!(files(cx), [LIB, MAIN, ""]);
    assert!(chat.said(cx).is_empty());
    assert_eq!(chat.field(cx), "first");
}

/// A fork works in its chat's worktree. While it runs a turn there, the worktree is not removed,
/// and the files are not put back, which would undo its work: the chat says which one works there,
/// and the card offers the conversation only. Once that turn ends the card offers the files again,
/// and the worktree can go: both chats say so, and its snapshots go with it (from the app's side).
#[gpui_kit::test]
fn a_fork_at_work_keeps_its_worktree(cx: &mut TestAppContext) {
    let project = Project::new();
    let lib = Path::new("src/lib.rs");
    let work = [
        &writes("t1", lib, "pub fn b() {}")[..],
        &[says("m1", "Changed it.")],
    ];
    project.script(&claude("s1", [work.concat()]));
    let chat = Chat::open(cx, &project, Place::Worktree);
    let first = chat.talk(cx, &["first"])[0];
    let worktree = chat.read(cx, |view, _| view.session().cwd().to_path_buf());
    assert!(!project.snapshots().is_empty(), "one of the message");

    // The fork's turn waits at a gate.
    let turn = vec![Step::Wait("fork".into()), says("f1", "Worked.")];
    project.script(&claude("s2", [turn]));
    let fork = chat.fork(cx, chat.ends(cx)[0]);
    fork.send(cx, "second");
    fork.until(cx, "the fork's turn", |view, _| {
        view.session().thread().is_running() && project.messages() == ["second"]
    });

    chat.update(cx, |view, _, cx| view.ask_remove_worktree(cx));
    let why = "'first (fork)' is working in this worktree: stop it to remove the worktree";
    chat.read(cx, |view, cx| {
        let entries = view.session().thread().entries().iter();
        let mut notices = entries.filter_map(|entry| match &entry.kind {
            EntryKind::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        });
        assert!(notices.any(|notice| notice == why));
        assert!(view.worktree_card(cx).is_none(), "nothing asked");
    });
    assert!(worktree.exists(), "the worktree stays");
    let mut card = RewindCard {
        title: "'first (fork)' is working in this worktree: stop it to restore the files".into(),
        files: vec!["src/lib.rs".into()],
        choices: vec![ConversationOnly, Cancel],
        busy: false,
        note: None,
    };
    assert_eq!(chat.rewind(cx, first).as_ref(), Some(&card));
    assert!(!chat.drawn(cx, "agent-rewind-card-code"));

    // Its turn ends: the files can be put back, and the worktree can go, for both chats.
    fake::open_gate(&project.agent(), "fork").expect("the gate");
    fork.until_turns(cx, 2);
    card.title = "1 file changed since this message".into();
    card.choices.insert(0, CodeAndConversation);
    chat.until(cx, "the card again", |view, _| {
        view.rewind_card().as_ref() == Some(&card)
    });
    chat.answer(cx, "cancel");
    chat.update(cx, |view, _, cx| view.ask_remove_worktree(cx));
    chat.until(cx, "the question", |view, cx| {
        view.worktree_card(cx).is_some()
    });
    chat.update(cx, |view, _, cx| view.remove_worktree(cx));
    for chat in [&chat, &fork] {
        chat.until(cx, "the removal", |view, _| view.worktree_ended().is_some());
    }
    assert!(!worktree.exists(), "the worktree is gone");
    assert_eq!(project.snapshots(), "", "its snapshots went with it");
}

/// A worktree chat's message waits for the snapshot before it. One sent meanwhile goes after it, as
/// if typed during its turn: going back is to the message that started the turn. The skill it calls
/// goes as its file is then, though the message that started the wait called none. Stop takes back
/// a message that waits: it leaves the chat, its text returns to the field (review round 2).
#[gpui_kit::test]
fn messages_that_wait_for_the_snapshot(cx: &mut TestAppContext) {
    let project = Project::new();
    let skill = ".agents/skills/build/SKILL.md";
    project.commit(&[(skill, "Compile it.")]);
    let turns = ["m1", "m2", "m3", "m4"].map(|id| vec![says(id, "Done.")]);
    project.script(&claude("s1", turns));
    let chat = Chat::open(cx, &project, Place::Worktree);
    // The first waits for its worktree too.
    chat.send(cx, "first");
    chat.send(cx, "second");
    chat.until_turns(cx, 2);
    let messages = chat.messages(cx);
    assert_eq!(chat.offers(cx, messages[0], [Rewind, Edit]), [Ready, Ready]);
    let joined =
        dimmed("Sent while the agent was working: go back to the message that started its turn");
    let offers = chat.offers(cx, messages[1], [Rewind, Edit]);
    assert_eq!(offers, [joined.clone(), joined]);

    chat.update(cx, |view, _, cx| {
        write(view.session().cwd(), skill, "Compile it twice.").expect("the skill");
        view.send("third", cx);
        assert!(view.messages_wait(), "the message waits");
        view.send("/build", cx);
    });
    chat.until_turns(cx, 4);
    let sent = project.messages();
    assert_eq!(sent[..3], ["first", "second", "third"]);
    assert!(sent[3].contains("Compile it twice."), "{sent:?}");

    chat.update(cx, |view, window, cx| {
        view.set_draft("fifth", window, cx);
        view.submit(window, cx);
        assert!(view.messages_wait(), "the message waits");
        view.stop(cx);
    });
    // The snapshot is taken all the same.
    cx.run_until_parked();
    chat.until_turns(cx, 4);
    assert_eq!(chat.field(cx), "fifth");
    // Each message under the one sent before it, as those typed during a turn.
    let words = [
        "first", "second", "Done.", "Done.", "third", "/build", "Done.", "Done.",
    ];
    assert_eq!(chat.said(cx), words);
    assert_eq!(project.messages().len(), 4, "nothing more went");
}

/// What going back does not put back is said on the card, which offers the conversation alone
/// then: files Glint kept no snapshot of (`glint.agent.worktreeSnapshots` off); in the project's
/// folder, what the agent's commands changed (the owner's choice of 2026-12-14: Claude Code's
/// checkpoints keep what its Edit and Write tools changed), said under the files that do go back;
/// what Claude Code changed when the chat already went back and has no session to ask (review
/// round 2); and what Codex changed.
#[gpui_kit::test]
fn the_card_says_what_is_not_restored(cx: &mut TestAppContext) {
    let commands = "Changes made by commands are not restored: undo them in Git";
    let lib = vec!["src/lib.rs".to_owned()];
    let only = vec![ConversationOnly, Cancel];
    let card = |title: &str, files: &[String], choices: &[RestoreChoice], note: Option<&str>| {
        Some(RewindCard {
            title: title.into(),
            files: files.to_vec(),
            choices: choices.to_vec(),
            busy: false,
            note: note.map(str::to_owned),
        })
    };
    let done = || vec![says("m1", "Done.")];

    // No snapshot kept, in a worktree.
    let project = Project::new();
    let wrote = writes("t1", Path::new("src/lib.rs"), "pub fn b() {}").to_vec();
    project.script(&claude("s1", [[wrote, done()].concat()]));
    cx.update(|cx| glint_agent_ui::agent::rewind::set_worktree_snapshots(false, cx));
    let chat = Chat::open(cx, &project, Place::Worktree);
    let first = chat.talk(cx, &["first"])[0];
    assert_eq!(project.snapshots(), "");
    chat.record(cx, "s1");
    let title = "Glint kept no snapshot of the files at this message: they are not restored";
    assert_eq!(chat.rewind(cx, first), card(title, &lib, &only, None));

    // A command alone: nothing that Claude Code would put back, but the card asks.
    let project = Project::new();
    let ran = runs("t1", "rm src/main.rs").to_vec();
    project.script(&claude("s1", [[ran, done()].concat()]));
    let chat = Chat::open(cx, &project, Place::Local);
    let first = chat.talk(cx, &["first"])[0];
    chat.record(cx, "s1");
    assert_eq!(chat.rewind(cx, first), card(commands, &[], &only, None));
    chat.answer(cx, "conversation");
    assert!(chat.said(cx).is_empty());
    assert_eq!(chat.file(cx, "src/main.rs"), None, "left as it is");

    // A file written and a command run; then, gone back once, no session to ask about the rest.
    let project = Project::new();
    let file = project.root().join("src/lib.rs");
    let wrote = writes("t1", &file, "pub fn b() {}").to_vec();
    let more = writes("t2", &file, "pub fn c() {}").to_vec();
    let ran = runs("t3", "touch notes.txt").to_vec();
    let turns = [[wrote, done()].concat(), [more, ran, done()].concat()];
    let mut steps = claude("s1", turns);
    steps.extend(puts_back(true));
    project.script(&steps);
    let chat = Chat::open(cx, &project, Place::Local);
    let messages = chat.talk(cx, &["first", "second"]);
    chat.record(cx, "s1");
    let all = [CodeAndConversation, ConversationOnly, Cancel];
    let title = "1 file changed since this message";
    let asks = card(title, &lib, &all, Some(commands));
    assert_eq!(chat.rewind(cx, messages[1]), asks);
    assert!(chat.drawn(cx, "agent-rewind-card-note"));
    chat.answer(cx, "conversation");
    let title = "Claude Code cannot restore the files here";
    assert_eq!(chat.rewind(cx, messages[0]), card(title, &lib, &only, None));

    // Codex keeps no files of the project's folder.
    let project = Project::new();
    let change = |status: &str| {
        let diff = "@@ -1 +1 @@\n-pub fn a() {}\n+pub fn b() {}\n";
        let file = project.root().join("src/lib.rs");
        let changes = json!([{"path": file, "kind": {"type": "update"}, "diff": diff}]);
        json!({"type": "fileChange", "id": "p", "changes": changes, "status": status}).to_string()
    };
    let work = vec![
        server::item("started", &change("inProgress")),
        server::item("completed", &change("completed")),
    ];
    let (hands, thread) = (server::handshake(true), server::thread("th-1"));
    project.script(&[hands, thread, codex_turn(1, work, "Done.")].concat());
    let chat = Chat::open(cx, &project, Place::Local);
    chat.use_codex(cx);
    let first = chat.talk(cx, &["first"])[0];
    let title = "Codex's changes in this folder are not restored: undo them in Git";
    assert_eq!(chat.rewind(cx, first), card(title, &lib, &only, None));
}

/// A chat in the project's folder: Claude Code is asked what putting its files back would
/// change (a dry run), the card names that, and Restore Code and Conversation asks it to put
/// them back.
#[gpui_kit::test]
fn restoring_code_in_a_project_folder(cx: &mut TestAppContext) {
    let project = Project::new();
    let wrote = writes("t1", &project.root().join("src/lib.rs"), "pub fn b() {}").to_vec();
    let mut steps = claude("s1", [[wrote, vec![says("m1", "Changed it.")]].concat()]);
    // The dry run, then the rewind itself.
    steps.extend(puts_back(true));
    steps.extend(puts_back(false));
    project.script(&steps);
    let chat = Chat::open(cx, &project, Place::Local);
    let first = chat.talk(cx, &["first"])[0];
    let uuid = chat.read(cx, |view, _| {
        let uuid = view.session().thread().message_uuid(first);
        uuid.expect("the message went with a uuid").to_owned()
    });
    // The messages Claude Code was asked to go back to, and whether as a dry run.
    let asked = || {
        let requests = project.received().into_iter();
        let requests = requests.map(|line| line["request"].clone());
        let requests = requests.filter(|request| request["subtype"] == "rewind_files");
        let what = requests
            .map(|request| [&request["user_message_id"], &request["dry_run"]].map(Value::clone));
        what.collect::<Vec<_>>()
    };

    let card = RewindCard {
        title: "1 file changed since this message".into(),
        files: vec!["src/lib.rs".into()],
        choices: vec![CodeAndConversation, ConversationOnly, Cancel],
        busy: false,
        note: None,
    };
    assert_eq!(chat.rewind(cx, first), Some(card));
    let dry = [json!(uuid), json!(true)];
    assert_eq!(asked(), std::slice::from_ref(&dry));
    chat.answer(cx, "code");
    assert_eq!(asked(), [dry, [json!(uuid), json!(false)]]);
    assert!(chat.said(cx).is_empty());
    assert_eq!(chat.field(cx), "first");
}

/// Fork on a turn's last line: a new chat (the host opens it beside this one) with the
/// conversation up to there, named "<title> (fork)", whose first line says where it came
/// from and brings that chat to the front; its first message starts a session of its own
/// from the old one. This chat is unchanged.
#[gpui_kit::test]
fn fork(cx: &mut TestAppContext) {
    let (chat, _) = talked(cx, "Forked reply.");
    let events = record::<AgentView, AgentEvent>(cx, &chat.view);
    let end = chat.ends(cx)[0];
    assert_eq!(chat.offers(cx, end, [Fork]), [Ready]);
    let row = format!("agent-turn-end-{}", end.0);
    chat.click_in(cx, &row, &format!("agent-turn-fork-{}", end.0));
    let fork = chat.forked(cx);
    assert!(events.borrow().contains(&AgentEvent::Forked));
    assert_eq!(fork.said(cx), ["first", "One."]);
    assert_eq!(fork.is_a_fork(cx), Some(chat.view.entity_id()));
    let account = fork.read(cx, |view, _| view.pick().id().to_owned());
    assert_eq!(account, "claude", "the chat's, not the one of new chats");

    fork.talk(cx, &["third"]);
    chat.project.started_from_the_first_turn();
    assert_eq!(fork.said(cx), ["first", "One.", "third", "Forked reply."]);
    assert_eq!(chat.said(cx), ["first", "One.", "second", "Two."]);
    assert_eq!(chat.session(cx).as_deref(), Some("s1"));
}

/// A fork that comes back is still one, with its title and the line that names the chat it came
/// from: after a restart before it sent anything, with the conversation up to where it was forked
/// (review round 3), and from Past Chats (the owner, 2026-12-14).
#[gpui_kit::test]
fn a_fork_comes_back_as_a_fork(cx: &mut TestAppContext) {
    let (chat, _) = talked(cx, "Forked.");
    let fork = chat.fork(cx, chat.ends(cx)[0]);
    let state = fork.read(cx, |view, _| view.saved_state());
    let restored = chat.restored(cx, &state, &["first", "One."]);
    assert!(restored.read(cx, |view, _| view.session().starts_anew()));

    fork.talk(cx, &["third"]);
    fork.record(cx, "s2");
    let session = fork
        .read(cx, |view, _| view.summary())
        .expect("its session");
    assert_eq!(session.id, "s2");
    let reopened = Chat::open(cx, &chat.project, Place::Local);
    reopened.update(cx, |view, _, cx| view.open_session(&session, cx));
    reopened.until(cx, "it read back", |view, _| {
        said(view) == ["first", "One.", "third", "Forked."]
    });
    for (from, again) in [("a restart", restored), ("Past Chats", reopened)] {
        let parent = again.is_a_fork(cx);
        assert_eq!(parent, Some(chat.view.entity_id()), "back from {from}");
    }
}

/// While the agent works, Edit and Rewind are dimmed with what to stop first, and their buttons do
/// nothing: a workflow past its turn, whose agents may be writing the files that would go back
/// (Continue in… waits for it too), or a turn. Fork works from a finished turn. Once nothing runs,
/// all of them do.
#[gpui_kit::test]
fn not_while_the_agent_works(cx: &mut TestAppContext) {
    let project = Project::new();
    let mut launched = workflow::launched("w1", "greet");
    launched.push(says("m1", "Launched."));
    let next = vec![
        workflow::ended("w1", "stopped"),
        Step::Wait("turn".into()),
        says("m2", "Two."),
    ];
    project.script(&claude("s1", [launched, next]));
    let chat = Chat::open(cx, &project, Place::Local);
    let first = chat.talk(cx, &["first"])[0];
    let all = [Edit, Rewind, Fork, Copy];
    let stop = || dimmed("Stop the workflow first");
    assert_eq!(chat.offers(cx, first, all), [stop(), stop(), Ready, Ready]);
    let blocked = chat.read(cx, |view, cx| view.continue_blocked(glint_ui::locale(cx)));
    assert_eq!(blocked.as_deref(), Some("Stop the workflow first"));

    chat.send(cx, "second");
    chat.until(cx, "the second turn", |view, _| {
        project.messages().len() == 2 && !view.runs_workflow()
    });
    let second = chat.messages(cx)[1];
    let (stop, wait) = (
        || dimmed("Stop the agent first"),
        dimmed("Wait for this turn to end"),
    );
    assert_eq!(chat.offers(cx, first, all), [stop(), stop(), Ready, Ready]);
    assert_eq!(chat.offers(cx, second, all), [stop(), stop(), wait, Ready]);
    let row = format!("agent-message-{}", first.0);
    for button in ["rewind", "edit"] {
        chat.click_in(cx, &row, &format!("agent-message-{button}-{}", first.0));
        chat.read(cx, |view, _| {
            assert!(!view.going_back());
            assert_eq!(view.editing(), None);
        });
    }

    // Fork from the finished turn: its conversation, while the other runs on.
    chat.record(cx, "s1");
    let fork = chat.fork(cx, first);
    assert_eq!(fork.said(cx), ["first", "Launched."]);
    assert_eq!(chat.said(cx), ["first", "Launched.", "second"]);

    fake::open_gate(&project.agent(), "turn").expect("the gate");
    chat.until_turns(cx, 2);
    assert_eq!(chat.offers(cx, second, all), [Ready, Ready, Ready, Ready]);
}
