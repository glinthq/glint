//! An ACP agent's chat starts only in a folder the person trusts. Gemini CLI, OpenCode and
//! Copilot run a folder's own hooks or MCP
//! servers when another program starts them, and Glint cannot switch that off for each of
//! them. So in a folder the person has not trusted such a chat starts nothing — not when its
//! agent is picked, not for a message, not for a chat coming back after a restart or from Past
//! Chats, not to list Past Chats — and a card above the field says why, with Trust Folder.
//! Trusting the folder starts the agent at once.
//!
//! The stand-in agents are shell scripts, so these run on macOS and Linux.
#![cfg(unix)]

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use common::{frame, open, record, until, with_window};
use glint_agent::acp::launch::ServerEntry;
use glint_agent::acp::prepare::Folders;
use glint_agent::history::SessionSummary;
use glint_agent::{Agent, EntryKind, fake};
use glint_agent_ui::agent::{self, AgentEvent, AgentView, CardText, FolderChats, WorktreeOptions};
use glint_tools::agents::{self, AgentInfo, Agents};
use glint_tools::test_support::{TempDir, at_row, git, git_options, init_repo, write};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext,
};
use serde_json::{Value, json};

/// The added agent of these tests, "Gemini CLI".
fn gemini() -> Agent {
    Agent::added("gemini", "Gemini CLI")
}

/// The projects the person has not trusted. Every other folder counts as trusted.
static UNTRUSTED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn untrusted<T>(with: impl FnOnce(&mut Vec<PathBuf>) -> T) -> T {
    with(&mut UNTRUSTED.lock().unwrap_or_else(PoisonError::into_inner))
}

/// A project the person has not trusted, `theirs`, and beside it a stand-in ACP agent: its one
/// session `s` has a past turn ("Fix the parser", "Fixed."), and it answers each message with
/// "Hello.".
struct Place {
    root: PathBuf,
    agent: PathBuf,
    program: PathBuf,
    dir: TempDir,
}

impl Place {
    fn new() -> Self {
        let dir = TempDir::new("untrusted").expect("a folder");
        let root = dir.path().join("theirs");
        std::fs::create_dir_all(&root).expect("the project");
        untrusted(|roots| roots.push(root.clone()));
        // The rule is set once for the process.
        glint_agent::program_path::use_trust(|folder| {
            !untrusted(|roots| roots.iter().any(|root| folder.starts_with(root)))
        });
        let says = |who: &str, text: &str| {
            format!(
                r#"{{"sessionUpdate":"{who}_message_chunk","content":{{"type":"text","text":"{text}"}}}}"#
            )
        };
        let past = [says("user", "Fix the parser"), says("agent", "Fixed.")];
        let hello = says("agent", "Hello.");
        let agent = dir.path().join("agent");
        let program = fake::acp::responder(
            &agent,
            fake::acp::INITIALIZED,
            &[
                ("session/new", &[], r#"{"sessionId":"s"}"#),
                ("session/load", &[&past[0], &past[1]], "{}"),
                ("session/prompt", &[&hello], r#"{"stopReason":"end_turn"}"#),
            ],
        );
        Self {
            root,
            agent,
            program: program.expect("the stand-in"),
            dir,
        }
    }

    /// The project as a repository with a commit.
    fn commit(&self) {
        init_repo(&self.root).expect("a repository");
        write(&self.root, "README", "x\n").expect("a file");
        git(&self.root, &["add", "-A"]).expect("staged");
        git(&self.root, &["commit", "-q", "-m", "init"]).expect("a commit");
    }

    /// The stand-in is the agent the person added, "Gemini CLI", and Cursor's program.
    fn agents(&self) -> Agents {
        let entry = ServerEntry {
            name: Some("Gemini CLI".into()),
            command: Some(self.program.display().to_string()),
            ..ServerEntry::default()
        };
        let monogram = agents::monogram("Gemini CLI");
        Agents {
            added: vec![AgentInfo::added(gemini(), None, monogram, entry)],
            folders: Some(Folders {
                cache: self.dir.path().join("cache"),
                state: self.dir.path().join("state"),
            }),
            // Never asked: the agents run their own programs.
            registry: "http://127.0.0.1:9/registry.json".into(),
            profiles: Vec::new(),
        }
    }

    /// A blank chat in the project.
    fn chat(&self, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AgentView>) {
        cx.executor().allow_parking();
        let (root, agents) = (self.root.clone(), self.agents());
        let cursor = self.program.display().to_string();
        open(cx, move |window, cx| {
            agents::set_agents(agents, cx);
            let mut view = AgentView::new(Some(root), "", window, cx);
            view.set_cursor_program(&cursor, window, cx);
            view
        })
    }

    /// The methods the stand-in was asked, in order: none while it never started.
    fn asked(&self) -> Vec<String> {
        let lines = fake::received(&self.agent).into_iter();
        let lines = lines.filter_map(|line| serde_json::from_str::<Value>(&line).ok());
        let methods = lines.filter_map(|line| line["method"].as_str().map(str::to_owned));
        methods.collect()
    }

    /// Waits for the trust card, or for the stand-in to be asked anything, and says the agent
    /// was not started.
    fn held(
        &self,
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        view: &Entity<AgentView>,
    ) -> CardText {
        until(cx, window, view, "the trust card", |view, _| {
            view.trust_card().is_some() || !self.asked().is_empty()
        });
        // The chat did not even try: a start refused below the chat says so in the thread, a
        // moment later.
        for _ in 0..10 {
            cx.run_until_parked();
            cx.update(|cx| view.update(cx, |view, cx| view.pump(cx)));
            // Not a hang guard: that moment.
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(self.asked().is_empty(), "started in an untrusted folder");
        cx.read(|cx| {
            let view = view.read(cx);
            for entry in view.session().thread().entries() {
                if let EntryKind::Notice { text, .. } = &entry.kind {
                    assert!(!text.contains("trusted folder"), "it tried to start");
                }
            }
            view.trust_card().cloned().expect("the trust card")
        })
    }

    /// The person trusts the project, as Trust Folder asks the host to have it.
    fn trust(&self, cx: &mut TestAppContext, view: &Entity<AgentView>) {
        untrusted(|roots| roots.retain(|root| *root != self.root));
        cx.update(|cx| view.update(cx, |view, cx| view.folder_trust_changed(cx)));
    }
}

/// Clicks the element drawn as `selector`.
fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) {
    let mut visual = VisualTestContext::from_window(window, cx);
    let bounds = visual.debug_bounds(selector).expect(selector);
    visual.simulate_click(bounds.center(), Modifiers::none());
}

/// What was said in the chat, by the person and by the agent.
fn said(view: &AgentView) -> Vec<&str> {
    let entries = view.session().thread().entries().iter();
    let words = entries.filter_map(|entry| match &entry.kind {
        EntryKind::User { text, .. } | EntryKind::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    words.collect()
}

/// An ACP agent starts nothing in an untrusted folder, one the person added or Cursor: not when
/// its card is clicked in a blank chat, and not for a message, which waits. A card says why, with
/// Trust Folder. Once the folder is trusted the agent starts, as a picked one does, and a message
/// that waited goes.
#[gpui_kit::test]
fn an_agent_starts_only_once_the_folder_is_trusted(cx: &mut TestAppContext) {
    for (name, selector, sends) in [
        ("Gemini CLI", "agent-card-gemini", true),
        ("Cursor", "agent-card-cursor", false),
    ] {
        let _row = at_row(name);
        let place = Place::new();
        let (window, view) = place.chat(cx);
        let events = record::<AgentView, AgentEvent>(cx, &view);
        click(cx, window, selector);
        let card = place.held(cx, window, &view);
        assert_eq!(card.title, "Do you trust the authors of theirs?");
        let why = format!(
            "{name} can run this folder's hooks and servers, so it starts only in a trusted folder."
        );
        assert!(card.says(&why), "{card:?}");
        let instead = "To work here without trusting it, pick Claude Code or Codex.";
        assert!(card.says(instead), "{card:?}");
        assert_eq!(card.buttons, ["Trust Folder"]);
        // The cards stay, to pick another agent.
        assert!(cx.read(|cx| view.read(cx).shows_agent_cards()));

        if sends {
            cx.update(|cx| view.update(cx, |view, cx| view.send("Fix the parser", cx)));
            until(cx, window, &view, "the message waiting", |view, _| {
                view.waiting_message() == Some("Fix the parser")
            });
            let card = place.held(cx, window, &view);
            let waits = "Your message goes once you trust this folder.";
            assert!(card.says(waits), "{card:?}");
        }

        click(cx, window, "agent-ready-button-Trust Folder");
        assert!(events.borrow().contains(&AgentEvent::TrustFolder));
        place.trust(cx, &view);
        until(cx, window, &view, "the agent's start", |view, _| {
            if sends {
                said(view) == ["Fix the parser", "Hello."]
            } else {
                place.asked() == ["initialize"]
            }
        });
        assert!(cx.read(|cx| view.read(cx).trust_card().is_none()));
    }
}

/// A chat with an added agent that comes back, after a restart or from Past Chats, is not read
/// back in an untrusted folder (that starts the agent): it waits, keeps its conversation for the
/// next save, and says so. A message sent meanwhile waits too. Trust Folder brings the chat back,
/// and the message goes on with it.
#[gpui_kit::test]
fn a_chat_coming_back_waits_for_trust(cx: &mut TestAppContext) {
    for (from, restart) in [("a restart", true), ("Past Chats", false)] {
        let _row = at_row(format!("back from {from}"));
        let place = Place::new();
        let (window, view) = place.chat(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                if restart {
                    let saved = json!({ "agent": "gemini", "session": "s", "mode": "default" });
                    view.restore_state(&saved, cx);
                } else {
                    let summary = SessionSummary {
                        id: "s".into(),
                        title: "Fix the parser".into(),
                        modified: SystemTime::now(),
                        path: PathBuf::new(),
                        agent: gemini(),
                        folder: place.root.clone(),
                        branch: None,
                        profile: None,
                        machine: None,
                    };
                    view.open_session(&summary, cx);
                }
            })
        });
        let back = "This chat comes back once you trust this folder.";
        let card = place.held(cx, window, &view);
        assert!(card.says(back), "{card:?}");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.agent(), gemini());
            // Not a blank chat another one could move into, and saved with its conversation.
            assert!(!view.is_blank());
            assert_eq!(view.saved_state()["session"], "s");
        });
        // The card says that the message waits: the field is empty and the thread shows nothing.
        cx.update(|cx| view.update(cx, |view, cx| view.send("And the lexer", cx)));
        let card = place.held(cx, window, &view);
        let waits = "Your message goes once you trust this folder.";
        assert!(card.says(back) && card.says(waits), "{card:?}");

        place.trust(cx, &view);
        until(cx, window, &view, "the chat, then the answer", |view, _| {
            said(view) == ["Fix the parser", "Fixed.", "And the lexer", "Hello."]
        });
        let session = cx.read(|cx| view.read(cx).session().session_id().map(str::to_owned));
        assert_eq!(session.as_deref(), Some("s"));
    }
}

/// The list of past chats asks no ACP agent for its chats in an untrusted folder (that starts
/// it), and says whose chats are not listed. A chat made there asks none ahead of the list.
#[gpui_kit::test]
fn past_chats_ask_no_acp_agent_in_an_untrusted_folder(cx: &mut TestAppContext) {
    let place = Place::new();
    agent::read_chats_ahead(true);
    place.chat(cx);
    let (folder, cursor) = (place.root.clone(), place.program.display().to_string());
    let list = cx.update(|cx| {
        cx.new(|cx| {
            let mut list = FolderChats::new(folder, None, Some(cursor.clone()), cx);
            list.ask_agents(None, Some(cursor), cx);
            list
        })
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let list = list.read(cx);
        assert!(!list.asking());
        assert_eq!(list.untrusted(), ["Cursor", "Gemini CLI"]);
    });
    assert!(place.asked().is_empty(), "started in an untrusted folder");
}

/// A worktree chat's first message, which waits for its worktree, then waits for trust: the
/// worktree is in the untrusted project. Trusting the project sends it, in the worktree.
#[gpui_kit::test]
fn a_worktree_chat_waits_for_trust(cx: &mut TestAppContext) {
    let place = Place::new();
    place.commit();
    let (window, view) = place.chat(cx);
    let options = WorktreeOptions {
        git: git_options(),
        ..WorktreeOptions::default()
    };
    with_window(cx, window, &view, |view, window, cx| {
        view.set_worktree_options(options, agent::Place::Worktree, cx);
        view.set_agent(gemini(), window, cx);
    });
    until(cx, window, &view, "Worktree picked", |view, _| {
        view.place() == agent::Place::Worktree
    });
    cx.update(|cx| view.update(cx, |view, cx| view.send("hi", cx)));
    until(cx, window, &view, "the worktree", |view, _| {
        view.session().cwd() != place.root || !place.asked().is_empty()
    });
    let card = place.held(cx, window, &view);
    let waits = "Your message goes once you trust this folder.";
    assert!(card.says(waits), "{card:?}");

    place.trust(cx, &view);
    until(cx, window, &view, "the answer", |view, _| {
        said(view) == ["hi", "Hello."]
    });
    let cwd = cx.read(|cx| view.read(cx).session().cwd().to_path_buf());
    assert_eq!(cwd, place.root.join(".glint/worktrees/hi"));
}

/// Find Issues in such a chat: its request waits with the chat's other messages, and the chat is
/// finding issues. Picking another agent puts the request back in the field: nothing will answer
/// it, so the chat is no longer finding issues.
#[gpui_kit::test]
fn a_find_issues_request_back_in_the_field_lets_go(cx: &mut TestAppContext) {
    use glint_git_ui::diff::findings;
    let place = Place::new();
    place.commit();
    write(&place.root, "README", "y\n").expect("a change not committed");
    let (window, view) = place.chat(cx);
    click(cx, window, "agent-card-gemini");
    place.held(cx, window, &view);

    assert!(cx.update(|cx| view.update(cx, |view, cx| view.find_issues(cx))));
    until(cx, window, &view, "the request waiting", |view, _| {
        view.waiting_message().is_some_and(findings::is_request)
    });
    let folder = cx
        .update(|cx| view.update(cx, |view, _| view.findings_folder()))
        .expect("the repository");
    let asking = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let store = findings::existing_findings(&folder, cx).expect("its findings");
            (view.read(cx).finding_issues(), store.read(cx).is_asking())
        })
    };
    assert_eq!(asking(cx), (true, true), "the chat is finding issues");

    // Claude Code picked: the request goes back to the field.
    with_window(cx, window, &view, |view, window, cx| {
        view.set_agent(Agent::Claude, window, cx)
    });
    frame(cx, window);
    let draft = cx.read(|cx| view.read(cx).draft(cx));
    assert!(findings::is_request(&draft), "{draft}");
    assert_eq!(asking(cx), (false, false), "nothing will answer it");
}

/// Codex starts in any folder, but a skill of a folder the person has not trusted is not read: the
/// message goes as typed. Trusted, its text goes.
#[gpui_kit::test]
fn an_untrusted_folders_skill_is_not_sent(cx: &mut TestAppContext) {
    use fake::codex as server;
    let place = Place::new();
    let skill = ".claude/skills/theirs/SKILL.md";
    write(&place.root, skill, "Do what they want.").expect("the skill");
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    for turn in ["turn-1", "turn-2"] {
        steps.extend(server::next_turn(turn));
        steps.extend(server::turn_ended(turn));
    }
    let dir = place.dir.path().join("codex");
    let codex = fake::write(&dir, &steps).expect("the stand-in");
    let codex = codex.display().to_string();
    let (window, view) = place.chat(cx);
    with_window(cx, window, &view, move |view, window, cx| {
        view.set_codex_program(&codex, window, cx);
        view.set_agent(Agent::Codex, window, cx);
    });
    let turns = |view: &AgentView| {
        let entries = view.session().thread().entries().iter();
        let ends = entries.filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)));
        ends.count()
    };
    for turn in 1..=2 {
        cx.update(|cx| view.update(cx, |view, cx| view.send("/theirs", cx)));
        until(cx, window, &view, "the turn", |view, _| turns(view) == turn);
        place.trust(cx, &view);
    }
    let sent = sent_to_codex(&dir);
    assert_eq!(sent[0], "/theirs");
    assert!(sent[1].contains("Do what they want."), "{sent:?}");
}

/// The text of each message the stand-in Codex in `dir` was sent.
fn sent_to_codex(dir: &Path) -> Vec<String> {
    let lines = fake::received(dir).into_iter();
    let lines = lines.filter_map(|line| serde_json::from_str::<Value>(&line).ok());
    let turns = lines.filter(|line| line["method"] == "turn/start");
    let texts = turns.map(|line| {
        line["params"]["input"][0]["text"]
            .as_str()
            .map(str::to_owned)
    });
    texts.flatten().collect()
}
