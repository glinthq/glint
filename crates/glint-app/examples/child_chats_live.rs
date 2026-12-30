//! A live check of the chats an agent starts, with the real Claude Code, Codex and Cursor (Grok
//! Build), signed in: each is asked in words, so what the scripted agents of the tests cannot show
//! is seen here. It spends the accounts' requests.
//!
//! ```text
//! cargo run -p glint-app --example child_chats_live -- [claude] [codex] [cursor] [asks] [stops]
//! ```
//!
//! Glint's app for real, in private config and data folders, opens a window on a throwaway
//! git repository. With no arguments everything runs, one after another, each in a new chat:
//!
//! - `claude`, `codex`, `cursor`: that agent as the one that starts a chat, of another agent.
//!   A plain question starts no chat; asked for one it starts one, and answers with what came
//!   of it; then it writes to the same chat. Claude Code and Codex use the tools unasked.
//! - `asks`: the started chat needs a permission. Its parent hears of it and nothing runs
//!   until the person allows it, in the started chat.
//! - `stops`: the parent stops the chat it started.
//!
//! What each chat said is printed, then `PASS` or `FAIL` with why. The exit code is the
//! number of checks that failed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::children::letters::{self, Came};
use glint_agent::{Agent, Decision, EntryKind};
use glint_agent_ui::agent::{Activity, AgentView, chats_list};
use glint_app::workspace::Workspace;
use glint_platform::num::saturate;
use glint_platform::process::Spawn as _;
use gpui_kit::{AnyWindowHandle, AsyncApp, Entity};

/// How long one message may take, the chats it starts included.
const PATIENCE: Duration = Duration::from_secs(6 * 60);

/// How long nothing may happen before all is taken to be over: an end of a started chat
/// wakes its parent at once.
const QUIET: Duration = Duration::from_secs(4);

fn main() {
    // An agent runs this program to reach Glint's tools, as it runs Glint itself.
    if let Some(code) = glint_app::child_chats::helper_main() {
        std::process::exit(code);
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let named: Vec<String> = std::env::args().skip(1).collect();
    let dir = glint_platform::temp::run_dir("glint-child-chats-live");
    std::fs::remove_dir_all(&dir).ok();
    for sub in ["config", "data"] {
        if let Err(error) = std::fs::create_dir_all(dir.join(sub)) {
            eprintln!("cannot make {}: {error}", dir.join(sub).display());
            std::process::exit(1);
        }
    }
    // The model every plan of Cursor's has: a free one refuses most others.
    let settings = r#"{ "glint.agent.cursorModel": "default[]" }"#;
    if let Err(error) = std::fs::write(dir.join("config/settings.json"), settings) {
        eprintln!("cannot write the settings: {error}");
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
                // An agent that speaks ACP starts only in a folder the person trusts.
                cx.update(|cx| glint_app::app::trust_folder(&root, cx));
                let failed = match cx.update(|cx| glint_app::app::open_windows(cx)).pop() {
                    Some((window, workspace)) => {
                        let mut live = Live {
                            window,
                            workspace,
                            root,
                            failed: Vec::new(),
                        };
                        live.run(&named, cx).await;
                        live.failed
                    }
                    None => vec!["no window opened".to_owned()],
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

/// The run: the window it works in and what went wrong so far.
struct Live {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    root: PathBuf,
    failed: Vec<String>,
}

/// A chat the run opened, with those its agent started.
struct Family {
    parent: Entity<AgentView>,
    /// The chats that were open before it.
    before: Vec<Entity<AgentView>>,
}

impl Family {
    /// The chats started since, oldest first.
    fn children(&self, cx: &AsyncApp) -> Vec<Entity<AgentView>> {
        let live = cx.update(|cx| chats_list::chats(cx).read(cx).live());
        live.into_iter()
            .filter(|chat| cx.update(|cx| chat.read(cx).is_child()) && !self.before.contains(chat))
            .collect()
    }
}

impl Live {
    async fn run(&mut self, named: &[String], cx: &AsyncApp) {
        let wanted = |name: &str| named.is_empty() || named.iter().any(|named| named == name);
        for (name, agent, other) in [
            ("claude", Agent::Claude, Agent::Codex),
            ("codex", Agent::Codex, Agent::Cursor),
            ("cursor", Agent::Cursor, Agent::Claude),
        ] {
            if wanted(name) {
                self.starts_a_chat(agent, other, cx).await;
            }
        }
        if wanted("asks") {
            self.needs_the_person(cx).await;
        }
        if wanted("stops") {
            self.stops_its_chat(cx).await;
        }
    }

    /// `agent` starts a chat of `other` when asked to, and only then.
    async fn starts_a_chat(&mut self, agent: Agent, other: Agent, cx: &AsyncApp) {
        println!("\n== {} starts {}", agent.product(), other.product());
        let run = std::process::id();
        let words = [
            ("plain.txt", "heron".to_owned()),
            ("secret.txt", format!("quokka{run}")),
            ("third.txt", format!("marmot{run}")),
        ];
        for (file, word) in &words {
            if let Err(error) = std::fs::write(self.root.join(file), format!("{word}\n")) {
                self.failed.push(format!("{file}: {error}"));
                return;
            }
        }
        let Some(family) = self.chat(agent, cx) else {
            return;
        };

        self.say(
            &family,
            "Which word is in plain.txt in this folder? Answer with the word only.",
            true,
            cx,
        )
        .await;
        self.answered(&family, &words[0].1, cx);
        let none = family.children(cx).is_empty();
        self.check(none, agent, "a plain question started a chat");

        // A model by its name, as people say it.
        let model = match other {
            Agent::Cursor => " (its model Auto)",
            _ => "",
        };
        let ask = format!(
            "Ask {}{model} in a separate chat which word is in secret.txt in this folder. Do not open \
             the file yourself. Once you have its answer, tell me the word and nothing else.",
            other.product()
        );
        self.say(&family, &ask, true, cx).await;
        self.answered(&family, &words[1].1, cx);
        let children = family.children(cx);
        self.check(children.len() == 1, agent, "not one chat was started");
        let Some(child) = children.first() else {
            return;
        };
        let its = cx.update(|cx| child.read(cx).agent());
        self.check(its == other, agent, "the chat is of another agent");
        let said = last_reply(child, cx);
        self.check(
            said.contains(&words[1].1),
            agent,
            "the word did not come from the started chat",
        );
        // An agent that is given its model and the message at once may run it on another one,
        // fail, and be written to again by the parent.
        let asked = entries(child, cx)
            .iter()
            .filter(|entry| matches!(entry, EntryKind::User { .. }))
            .count();
        self.check(asked == 1, agent, "the started chat had to be asked again");

        self.say(
            &family,
            "Now ask that same chat which word is in third.txt, and tell me the word and \
             nothing else. Do not open the file yourself.",
            true,
            cx,
        )
        .await;
        self.answered(&family, &words[2].1, cx);
        let one = family.children(cx).len() == 1;
        self.check(
            one,
            agent,
            "a second chat was started for the second question",
        );
        let said = last_reply(child, cx);
        self.check(
            said.contains(&words[2].1),
            agent,
            "the second word did not come from the started chat",
        );
    }

    /// What a started chat asks, the person answers in it; its parent only hears of it.
    async fn needs_the_person(&mut self, cx: &AsyncApp) {
        println!("\n== The started chat needs a permission");
        let agent = Agent::Claude;
        let made = self.root.join("made-by-child.txt");
        std::fs::remove_file(&made).ok();
        let Some(family) = self.chat(agent, cx) else {
            return;
        };
        send(
            &family.parent,
            "Have a separate Claude Code chat run the shell command `touch made-by-child.txt` in \
             this folder. Do not run it yourself. Tell me when the file is there.",
            cx,
        );
        let started = Instant::now();
        let waits = |cx: &AsyncApp| {
            family
                .children(cx)
                .into_iter()
                .find(|child| cx.update(|cx| child.read(cx).activity() == Activity::Waiting))
        };
        while waits(cx).is_none() && started.elapsed() < PATIENCE {
            self.allow(&family, false, cx);
            pause(cx).await;
        }
        let Some(child) = waits(cx) else {
            self.print(&family, 0, &[], cx);
            self.check(
                false,
                agent,
                "the started chat never asked for a permission",
            );
            return;
        };
        // Its parent is told once it has waited for half a minute.
        let started = Instant::now();
        let hears = |cx: &AsyncApp| {
            entries(&family.parent, cx)
                .iter()
                .any(|entry| words_of(entry).contains(Came::Waits.as_str()))
        };
        while !hears(cx) && started.elapsed() < Duration::from_secs(120) {
            self.allow(&family, false, cx);
            pause(cx).await;
        }
        println!("the parent heard after {} s", started.elapsed().as_secs());
        self.check(hears(cx), agent, "the parent never heard that it waits");
        let still = cx.update(|cx| child.read(cx).activity() == Activity::Waiting);
        self.check(
            still && !made.exists(),
            agent,
            "something but the person answered the started chat",
        );
        self.settle(&family, true, cx).await;
        self.print(&family, 0, &[0], cx);
        self.check(made.exists(), agent, "the allowed command did not run");
        let told = !last_reply(&family.parent, cx).is_empty();
        self.check(told, agent, "the parent said nothing at the end");
    }

    /// `stop_chat` ends the turn of a chat at work, and its parent is not woken for it.
    async fn stops_its_chat(&mut self, cx: &AsyncApp) {
        println!("\n== The parent stops the chat it started");
        let agent = Agent::Claude;
        let Some(family) = self.chat(agent, cx) else {
            return;
        };
        self.say(
            &family,
            "Have a separate Claude Code chat write a story of 3000 words, in its answer. As soon \
             as that chat is started, stop it again: I only want to see that it can be stopped. \
             Then tell me what state it is in.",
            true,
            cx,
        )
        .await;
        let children = family.children(cx);
        self.check(children.len() == 1, agent, "not one chat was started");
        let stopped = children.iter().all(|child| {
            entries(child, cx)
                .iter()
                .rev()
                .find_map(|entry| match entry {
                    EntryKind::TurnEnd(end) => Some(end.stopped),
                    _ => None,
                })
                // Stopped before its agent had anything: the prompt is back in its field.
                .unwrap_or(true)
        });
        self.check(stopped, agent, "the started chat was not stopped");
        let by_whom = entries(&family.parent, cx).iter().any(|entry| {
            matches!(entry, EntryKind::Tool(tool) if tool.result.as_ref()
                .is_some_and(|result| result.text.contains(Came::Stopped.as_str())))
        });
        self.check(!by_whom, agent, "it was told that the person stopped it");
        let woken = entries(&family.parent, cx)
            .iter()
            .any(|entry| matches!(entry, EntryKind::User { text, .. } if letters::is_letter(text)));
        self.check(!woken, agent, "the parent was told of its own stop");
    }

    /// A new chat of `agent`, in front.
    fn chat(&mut self, agent: Agent, cx: &AsyncApp) -> Option<Family> {
        let workspace = self.workspace.clone();
        let opened = cx.update(|cx| {
            let before = chats_list::chats(cx).read(cx).live();
            self.window
                .update(cx, |_, window, cx| {
                    let chat = workspace.update(cx, |ws, cx| ws.new_chat_in_front(window, cx));
                    chat.update(cx, |chat, cx| chat.set_agent(agent, window, cx));
                    chat
                })
                .map(|parent| Family { parent, before })
        });
        opened
            .inspect_err(|error| self.failed.push(format!("no chat: {error}")))
            .ok()
    }

    /// Writes `text` to the parent and waits until it and its chats are done. The person
    /// allows what the started chats ask when `allows`.
    async fn say(&mut self, family: &Family, text: &str, allows: bool, cx: &AsyncApp) {
        let from = entries(&family.parent, cx).len();
        let of_children: Vec<usize> = family
            .children(cx)
            .iter()
            .map(|child| entries(child, cx).len())
            .collect();
        send(&family.parent, text, cx);
        self.settle(family, allows, cx).await;
        self.print(family, from, &of_children, cx);
    }

    async fn settle(&mut self, family: &Family, allows: bool, cx: &AsyncApp) {
        let started = Instant::now();
        let mut quiet = Instant::now();
        while quiet.elapsed() < QUIET {
            self.allow(family, allows, cx);
            let mut chats = family.children(cx);
            chats.push(family.parent.clone());
            let busy = chats.iter().any(|chat| {
                cx.update(|cx| {
                    let chat = chat.read(cx);
                    chat.session().thread().is_running() || chat.messages_wait()
                })
            });
            if busy {
                quiet = Instant::now();
            }
            if started.elapsed() > PATIENCE {
                self.failed.push(format!(
                    "{}: not done after {} minutes",
                    agent_of(&family.parent, cx),
                    PATIENCE.as_secs() / 60
                ));
                return;
            }
            pause(cx).await;
        }
    }

    /// Allows what the parent asks, and with `children` what they ask. Claude Code and Codex
    /// may not ask about Glint's own tools; an agent that speaks ACP asks as for any tool.
    fn allow(&mut self, family: &Family, children: bool, cx: &AsyncApp) {
        let mut chats = vec![family.parent.clone()];
        if children {
            chats.extend(family.children(cx));
        }
        for chat in chats {
            let asked = cx.update(|cx| {
                chat.read(cx)
                    .session()
                    .thread()
                    .pending_permissions()
                    .to_vec()
            });
            for asked in asked {
                let agent = agent_of(&chat, cx);
                let tool = &asked.request.tool_name;
                println!("  (allowed for {agent}: {tool} {})", asked.request.input);
                let own =
                    tool.contains("glint") || asked.request.input.to_string().contains("glint");
                if own && !cx.update(|cx| chat.read(cx).agent()).speaks_acp() {
                    self.failed
                        .push(format!("{agent} asked about Glint's own tool {tool}"));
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
    }

    fn answered(&mut self, family: &Family, word: &str, cx: &AsyncApp) {
        let said = last_reply(&family.parent, cx);
        let agent = cx.update(|cx| family.parent.read(cx).agent());
        self.check(
            said.contains(word),
            agent,
            &format!("it did not answer {word}"),
        );
    }

    fn check(&mut self, holds: bool, agent: Agent, otherwise: &str) {
        if !holds {
            println!("  !! {}: {otherwise}", agent.product());
            self.failed
                .push(format!("{}: {otherwise}", agent.product()));
        }
    }

    /// What the parent said from its entry `from` on, and each of its chats from its own.
    fn print(&self, family: &Family, from: usize, of_children: &[usize], cx: &AsyncApp) {
        println!("  [{}]", agent_of(&family.parent, cx));
        for entry in entries(&family.parent, cx).iter().skip(from) {
            println!("    {}", words_of(entry));
        }
        for (at, child) in family.children(cx).iter().enumerate() {
            let title = cx.update(|cx| child.read(cx).title()).unwrap_or_default();
            let mode = cx.update(|cx| child.read(cx).session().mode());
            println!(
                "  [started: {}, \"{title}\", {mode:?}]",
                agent_of(child, cx)
            );
            let from = of_children.get(at).copied().unwrap_or_default();
            for entry in entries(child, cx).iter().skip(from) {
                println!("    {}", words_of(entry));
            }
        }
    }
}

async fn pause(cx: &AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(100))
        .await;
}

fn send(chat: &Entity<AgentView>, text: &str, cx: &AsyncApp) {
    cx.update(|cx| chat.update(cx, |chat, cx| chat.send(text, cx)));
}

fn agent_of(chat: &Entity<AgentView>, cx: &AsyncApp) -> &'static str {
    cx.update(|cx| chat.read(cx).agent()).product()
}

fn entries(chat: &Entity<AgentView>, cx: &AsyncApp) -> Vec<EntryKind> {
    cx.update(|cx| {
        let entries = chat.read(cx).session().thread().entries().iter();
        entries.map(|entry| entry.kind.clone()).collect()
    })
}

/// The last thing the agent said since the last message to it.
fn last_reply(chat: &Entity<AgentView>, cx: &AsyncApp) -> String {
    entries(chat, cx)
        .iter()
        .rev()
        .take_while(|entry| !matches!(entry, EntryKind::User { .. }))
        .find_map(|entry| match entry {
            EntryKind::Text { text, .. } => Some(text.clone()),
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
        EntryKind::Tool(tool) => format!(
            "Tool {} {} -> {:?}: {}",
            tool.name,
            tool.input,
            tool.status,
            tool.result
                .as_ref()
                .map(|result| result.text.as_str())
                .unwrap_or_default()
        ),
        EntryKind::Notice { level, text } => format!("{level:?}: {text}"),
        EntryKind::TurnEnd(end) => match &end.error {
            Some(error) => format!("-- failed: {error}"),
            None if end.stopped => "-- stopped".to_owned(),
            None => format!("-- done in {} s", end.duration.as_secs()),
        },
    };
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(900) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// A git repository with one commit, at `root`.
fn project(root: &Path) -> Option<PathBuf> {
    if let Err(error) = std::fs::create_dir_all(root)
        .and_then(|()| std::fs::write(root.join("README.md"), "A folder with words.\n"))
    {
        eprintln!("cannot make the project: {error}");
        return None;
    }
    let who = [
        "-c",
        "user.name=Glint",
        "-c",
        "user.email=glint@example.invalid",
    ];
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "init"],
    ] {
        let made = glint_platform::command("git")
            .current_dir(root)
            .args(who)
            .args(args)
            .status_alone();
        if !made.is_ok_and(|status| status.success()) {
            eprintln!("git {args:?} failed");
            return None;
        }
    }
    Some(root.to_path_buf())
}
