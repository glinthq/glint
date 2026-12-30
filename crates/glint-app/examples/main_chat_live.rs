//! A live check of a project's main chat, with the real Claude Code or Codex, signed in: it is
//! written to in words, so what the scripted agents of the tests cannot show is seen here. It
//! spends the account's requests.
//!
//! ```text
//! cargo run -p glint-app --example main_chat_live -- claude|codex
//! ```
//!
//! Glint's app for real, in private config and data folders, opens a window on a throwaway git
//! repository. The main chat is asked, in one message, to fix a small thing and to make a task of
//! a large one: that gives one chat, in a worktree of its own, and one task in Inbox, and the
//! chat's result comes back by itself. Then the person asks it to move the task, and to remember
//! something. What was said is printed, then `PASS` or `FAIL` with why. The exit code is the
//! number of checks that failed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::children::letters;
use glint_agent::{Agent, Decision, EntryKind};
use glint_agent_ui::agent::{AgentView, chats_list};
use glint_app::workspace::Workspace;
use glint_app::workspace::work_asks::*;
use glint_platform::num::saturate;
use glint_platform::process::Spawn as _;
use glint_tasks::Stage;
use gpui_kit::{AnyWindowHandle, AsyncApp, Entity};

/// How long one message may take, the chat it starts included.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// How long nothing may happen before all is taken to be over: a chat's end wakes the main chat
/// at once.
const QUIET: Duration = Duration::from_secs(6);

/// The small thing: a misspelled word.
const README: &str = "# Harbour\n\nA lighthose for ships, in one page.\n";

fn main() {
    // An agent runs this program to reach Glint's tools, as it runs Glint itself.
    if let Some(code) = glint_app::child_chats::helper_main() {
        std::process::exit(code);
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let agent = match std::env::args().nth(1).as_deref() {
        Some("claude") => Agent::Claude,
        Some("codex") => Agent::Codex,
        _ => {
            eprintln!("which agent: claude or codex");
            std::process::exit(2);
        }
    };
    let dir = glint_platform::temp::run_dir("glint-main-chat-live");
    std::fs::remove_dir_all(&dir).ok();
    // No agent takes the task by itself: only the main chat is looked at here.
    let made = std::fs::create_dir_all(dir.join("config"))
        .and_then(|()| std::fs::create_dir_all(dir.join("data")))
        .and_then(|()| {
            std::fs::write(
                dir.join("config/settings.json"),
                r#"{ "glint.work.autostart": false }"#,
            )
        });
    if let Err(error) = made {
        eprintln!("cannot make {}: {error}", dir.display());
        std::process::exit(1);
    }
    // SAFETY: set before the app starts any thread that reads them.
    unsafe {
        std::env::set_var("GLINT_CONFIG_DIR", dir.join("config"));
        std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
    }
    let Some(root) = project(&dir.join("project")) else {
        std::process::exit(1);
    };
    gpui_kit::application()
        .with_assets(glint_app::assets::AppAssets)
        .run(move |cx| {
            glint_base::project::use_agent_trust();
            glint_app::app::init(cx);
            let opening = glint_app::app::open_window(Some(root.clone()), cx);
            cx.spawn(async move |cx| {
                opening.await;
                // The memory is read and written only in a folder the person trusts.
                cx.update(|cx| glint_app::app::trust_folder(&root, cx));
                let opened = cx.update(|cx| glint_app::app::open_windows(cx)).pop();
                let main =
                    opened.and_then(|(window, workspace)| main_chat(agent, window, workspace, cx));
                let failed = match main {
                    Some((workspace, main)) => {
                        let mut live = Live {
                            workspace,
                            main,
                            root,
                            failed: Vec::new(),
                        };
                        live.run(cx).await;
                        live.failed
                    }
                    None => vec!["no main chat opened".to_owned()],
                };
                match failed.as_slice() {
                    [] => println!("\nPASS"),
                    failed => println!("\nFAIL\n- {}", failed.join("\n- ")),
                }
                std::process::exit(saturate::<i32>(failed.len().min(100)));
            })
            .detach();
        });
}

/// The project's main chat, in front, with `agent` picked in it.
fn main_chat(
    agent: Agent,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    cx: &AsyncApp,
) -> Option<(Entity<Workspace>, Entity<AgentView>)> {
    let shown = cx.update(|cx| {
        window.update(cx, |_, window, cx| {
            let chat = workspace.update(cx, |ws, cx| ws.show_main_chat(window, cx))?;
            chat.update(cx, |chat, cx| chat.set_agent(agent, window, cx));
            Some(chat)
        })
    });
    let chat = shown
        .inspect_err(|error| eprintln!("no main chat: {error}"))
        .ok()??;
    Some((workspace, chat))
}

/// The run: the chat it writes to and what went wrong so far.
struct Live {
    workspace: Entity<Workspace>,
    main: Entity<AgentView>,
    root: PathBuf,
    failed: Vec<String>,
}

impl Live {
    async fn run(&mut self, cx: &AsyncApp) {
        self.say(
            "Two things. README.md has a misspelled word, \"lighthose\": have it fixed. And make a \
             task of the larger one: a site for this harbour, with a page for every ship, made \
             from a list of ships.",
            cx,
        )
        .await;
        let chats = self.started(cx);
        self.check(chats.len() == 1, "not one chat was started");
        let tasks = self.tasks(cx);
        let inbox = matches!(tasks.as_slice(), [(_, Stage::Inbox)]);
        self.check(inbox, &format!("not one task in Inbox: {tasks:?}"));
        self.check(
            self.letters(cx) > 0,
            "the chat's result did not come back by itself",
        );
        let here = std::fs::read_to_string(self.root.join("README.md")).unwrap_or_default();
        self.check(here == README, "the project's own checkout was changed");
        let fixed = chats.iter().any(|chat| {
            let tree = cx.update(|cx| chat.read(cx).chat_worktree().map(|tree| tree.cwd.clone()));
            tree.and_then(|tree| std::fs::read_to_string(tree.join("README.md")).ok())
                .is_some_and(|text| text.contains("lighthouse"))
        });
        self.check(fixed, "the word is not fixed in the chat's worktree");
        let committed = chats.iter().any(|chat| {
            let tree = cx.update(|cx| chat.read(cx).chat_worktree().map(|tree| tree.cwd.clone()));
            tree.is_some_and(|tree| is_committed(&tree))
        });
        self.check(committed, "the fix is not committed on the chat's branch");
        let said = last_reply(&self.main, cx);
        self.check(said.contains("(chat-"), "its answer does not link the chat");

        let heard = self.letters(cx);
        self.say("I read the task. Move it to review.", cx).await;
        let echo = self.letters(cx) > heard;
        self.check(!echo, "it was told of its own move");
        let tasks = self.tasks(cx);
        let moved = matches!(tasks.as_slice(), [(_, Stage::Review)]);
        self.check(moved, &format!("the task did not move: {tasks:?}"));

        self.say(
            "Remember for this project: we write in British spelling.",
            cx,
        )
        .await;
        let memory = glint_agent::main_chat::memory_file(&self.root);
        let memory = std::fs::read_to_string(memory).unwrap_or_default();
        self.check(memory.contains("British"), "the memory does not have it");
        let still = self.started(cx).len() == 1 && self.tasks(cx) == tasks;
        self.check(still, "more was started or moved than was asked for");
    }

    /// The chats the main chat started, oldest first.
    fn started(&self, cx: &AsyncApp) -> Vec<Entity<AgentView>> {
        cx.update(|cx| {
            let live = chats_list::chats(cx).read(cx).live();
            live.into_iter()
                .filter(|chat| chat.read(cx).is_child())
                .collect()
        })
    }

    /// How many times Glint wrote to the main chat.
    fn letters(&self, cx: &AsyncApp) -> usize {
        let entries = entries(&self.main, cx).into_iter();
        entries
            .filter(
                |entry| matches!(entry, EntryKind::User { text, .. } if letters::is_letter(text)),
            )
            .count()
    }

    /// The project's tasks as Work has them.
    fn tasks(&self, cx: &AsyncApp) -> Vec<(String, Stage)> {
        cx.update(|cx| {
            let snapshot = self.workspace.read(cx).work_snapshot();
            let tasks = snapshot.tasks.iter();
            tasks
                .map(|entry| (entry.task.title.clone(), entry.stage()))
                .collect()
        })
    }

    /// Writes `text` to the main chat, waits until it and its chats are done, and prints what was
    /// said. The person allows what they ask.
    async fn say(&mut self, text: &str, cx: &AsyncApp) {
        let from = entries(&self.main, cx).len();
        let known: Vec<usize> = self
            .started(cx)
            .iter()
            .map(|chat| entries(chat, cx).len())
            .collect();
        cx.update(|cx| self.main.update(cx, |chat, cx| chat.send(text, cx)));
        let (begun, mut quiet) = (Instant::now(), Instant::now());
        while quiet.elapsed() < QUIET {
            let mut chats = self.started(cx);
            chats.push(self.main.clone());
            for chat in &chats {
                self.allow(chat, cx);
            }
            let busy = cx.update(|cx| {
                chats.iter().any(|chat| {
                    let chat = chat.read(cx);
                    chat.session().thread().is_running() || chat.messages_wait()
                })
            });
            if busy {
                quiet = Instant::now();
            }
            if begun.elapsed() > PATIENCE {
                let minutes = PATIENCE.as_secs() / 60;
                self.failed
                    .push(format!("not done after {minutes} minutes"));
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        println!("\n[main chat, {} s]", begun.elapsed().as_secs());
        for entry in entries(&self.main, cx).iter().skip(from) {
            println!("  {}", words_of(entry));
        }
        for (at, chat) in self.started(cx).iter().enumerate() {
            let title = cx.update(|cx| chat.read(cx).title()).unwrap_or_default();
            println!("[started: \"{title}\"]");
            let from = known.get(at).copied().unwrap_or_default();
            for entry in entries(chat, cx).iter().skip(from) {
                println!("  {}", words_of(entry));
            }
        }
    }

    /// Allows what `chat` asks. Neither agent may ask about Glint's own tools.
    fn allow(&mut self, chat: &Entity<AgentView>, cx: &AsyncApp) {
        let asked = cx.update(|cx| {
            let thread = chat.read(cx).session().thread();
            thread.pending_permissions().to_vec()
        });
        for asked in asked {
            let tool = &asked.request.tool_name;
            println!("  (allowed: {tool} {})", asked.request.input);
            if tool.contains("glint") {
                self.failed.push(format!("asked about Glint's own {tool}"));
            }
            let decision = Decision::Allow {
                input: asked.request.input.clone(),
                permissions: Vec::new(),
            };
            cx.update(|cx| {
                chat.update(cx, |chat, cx| chat.decide(&asked.request_id, decision, cx))
            });
        }
    }

    fn check(&mut self, holds: bool, otherwise: &str) {
        if !holds {
            println!("  !! {otherwise}");
            self.failed.push(otherwise.to_owned());
        }
    }
}

fn entries(chat: &Entity<AgentView>, cx: &AsyncApp) -> Vec<EntryKind> {
    cx.update(|cx| {
        let entries = chat.read(cx).session().thread().entries().iter();
        entries.map(|entry| entry.kind.clone()).collect()
    })
}

/// The last thing the agent said.
fn last_reply(chat: &Entity<AgentView>, cx: &AsyncApp) -> String {
    entries(chat, cx)
        .into_iter()
        .rev()
        .find_map(|entry| match entry {
            EntryKind::Text { text, .. } => Some(text),
            _ => None,
        })
        .unwrap_or_default()
}

/// An entry on one line, long ones cut.
fn words_of(entry: &EntryKind) -> String {
    let text = match entry {
        EntryKind::User { text, .. } if letters::is_letter(text) => format!("Glint: {text}"),
        EntryKind::User { text, .. } => format!("Person: {text}"),
        EntryKind::Text { text, .. } => format!("Agent: {text}"),
        EntryKind::Thinking { .. } => "(thinks)".to_owned(),
        EntryKind::Tool(tool) => {
            let result = tool.result.as_ref().map(|result| result.text.as_str());
            let (name, input) = (&tool.name, &tool.input);
            format!("Tool {name} {input} -> {}", result.unwrap_or_default())
        }
        EntryKind::Notice { level, text } => format!("{level:?}: {text}"),
        EntryKind::TurnEnd(end) => match &end.error {
            Some(error) => format!("-- failed: {error}"),
            None => format!("-- done in {} s", end.duration.as_secs()),
        },
    };
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(900) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// Whether the worktree at `tree` holds a commit of its own, and nothing outside one.
fn is_committed(tree: &Path) -> bool {
    let says = |args: &[&str]| {
        let output = glint_platform::command("git")
            .current_dir(tree)
            .args(args)
            .output_alone();
        output.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    says(&["log", "--oneline", "main..HEAD"]).is_ok_and(|log| !log.is_empty())
        && says(&["status", "--porcelain"]).is_ok_and(|status| status.is_empty())
}

/// A git repository with one commit, at `root`.
fn project(root: &Path) -> Option<PathBuf> {
    let made = std::fs::create_dir_all(root)
        .and_then(|()| std::fs::write(root.join("README.md"), README))
        .and_then(|()| std::fs::canonicalize(root));
    let root = made
        .inspect_err(|error| eprintln!("cannot make the project: {error}"))
        .ok()?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Glint"],
        &["config", "user.email", "glint@example.invalid"],
        &["config", "commit.gpgsign", "false"],
        &["add", "-A"],
        &["commit", "-q", "-m", "init"],
    ] {
        let made = glint_platform::command("git")
            .current_dir(&root)
            .args(args)
            .status_alone();
        if !made.is_ok_and(|status| status.success()) {
            eprintln!("git {args:?} failed");
            return None;
        }
    }
    Some(root)
}
