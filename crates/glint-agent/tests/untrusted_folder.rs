//! A chat in a folder the person has not trusted runs none of the folder's own code. Claude Code
//! started by another program shows no trust prompt, so in such a folder it ran the folder's
//! `.claude/settings.json` hooks, `env` and `apiKeyHelper` and its `.mcp.json` servers (checked
//! against 2.1.332): it is told to load only the person's own settings. Codex leaves such a
//! folder's configuration out by its own trust. Gemini CLI, OpenCode and Copilot run a folder's
//! hooks or MCP servers, Qwen Code's opt-out is not checked in its ACP mode, and nothing is known
//! of Cursor's agent: Glint cannot switch that off for each of them, so it starts none of them
//! there.
//!
//! Each stand-in CLI notes the arguments it was started with.
#![cfg(unix)]

use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, Instant};

use glint_agent::acp::launch::{Launch, Via};
use glint_agent::acp::{AcpAgent, Start, history};
use glint_agent::history::ChatFolder;
use glint_agent::{Agent, EntryKind, Session};

/// Makes a folder `name` for one row, trusted or not, with a stand-in CLI that notes its
/// arguments, one a line, and ends.
fn folder(name: &str, trusted: bool) -> PathBuf {
    static SET_UP: Once = Once::new();
    let of = |trust: &str| glint_platform::temp::run_dir(&format!("glint-agent-{trust}"));
    let (trusted_ones, untrusted) = (of("trusted"), of("untrusted"));
    let folder = if trusted { &trusted_ones } else { &untrusted }.join(name);
    std::fs::create_dir_all(&folder).expect("a folder");
    SET_UP.call_once(|| {
        // As the app's Trust Folder would say.
        glint_agent::program_path::use_trust(move |folder| !folder.starts_with(&untrusted));
        // The person's own Claude Code settings are not read.
        // SAFETY: set once, before this test starts a program, and each test is a process.
        unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", trusted_ones) };
    });
    let script = "#!/bin/sh\ncd \"$(dirname \"$0\")\"\n\
                  printf '%s\\n' \"$@\" > args.tmp && mv args.tmp args\n";
    let cli = folder.join("cli");
    std::fs::write(&cli, script).expect("a CLI");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    folder
}

/// The arguments the stand-in in `folder` was started with, once it was.
fn args(folder: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(folder.join("args")).ok()?;
    Some(text.lines().map(str::to_owned).collect())
}

/// How an agent of `glint.agent.servers`, or of the registry, starts.
fn launch(folder: &Path) -> Launch {
    Launch {
        program: folder.join("cli"),
        launcher_args: Vec::new(),
        args: vec!["--experimental-acp".into()],
        env: Vec::new(),
        via: Via::Command,
    }
}

/// What each agent's chat does once the agent is picked, or for Claude Code at the first message:
/// the CLI's arguments (for Claude Code those that say which settings it loads), or the words that
/// refuse.
#[test]
fn an_agent_starts_by_the_folders_trust() {
    let refusal = |name: &str| {
        format!(
            "{name} can run this folder's hooks and servers, so it starts only in a trusted folder."
        )
    };
    let gemini = Agent::added("gemini", "Gemini CLI");
    for (agent, trusted, expected) in [
        (Agent::Claude, false, Ok("--setting-sources user")),
        (Agent::Claude, true, Ok("")),
        (Agent::Codex, false, Ok("app-server")),
        (gemini, false, Err(refusal("Gemini CLI"))),
        (gemini, true, Ok("--experimental-acp")),
        (Agent::Cursor, false, Err(refusal("Cursor"))),
    ] {
        let folder = folder(agent.label(), trusted);
        let program = folder.join("cli").display().to_string();
        let mut session = Session::with_agent(agent, &folder, &program);
        if agent == gemini {
            session.set_launch(launch(&folder));
        }
        if agent == Agent::Claude {
            session.send("Hello", &[], Instant::now());
        } else {
            session.prepare();
        }
        let deadline = Instant::now() + glint_platform::timing::HANG_GUARD;
        let came = loop {
            session.pump(Instant::now());
            let notice = session
                .thread()
                .entries()
                .iter()
                .find_map(|entry| match &entry.kind {
                    EntryKind::Notice { text, .. } => Some(text.clone()),
                    _ => None,
                });
            match (args(&folder), notice) {
                (Some(args), _) => break Ok(args),
                (None, Some(said)) => break Err(said),
                (None, None) => {}
            }
            assert!(Instant::now() < deadline, "{agent:?} did nothing");
            std::thread::sleep(Duration::from_millis(1));
        };
        let came = came.map(|args| {
            let settings = args.iter().position(|arg| arg == "--setting-sources");
            match (agent, settings) {
                (Agent::Claude, Some(at)) => args[at..at + 2].join(" "),
                (Agent::Claude, None) => String::new(),
                _ => args.join(" "),
            }
        });
        assert_eq!(
            came,
            expected.map(str::to_owned),
            "{agent:?}, trusted: {trusted}"
        );
        assert_eq!(args(&folder).is_some(), came.is_ok(), "{agent:?}");
    }
}

/// Past Chats asks an ACP agent for its chats, and a past chat is read back, by starting the
/// agent in the folder: neither happens in an untrusted one, and the list says that the agent
/// is held back. One that is not installed has nothing to hold back.
#[test]
fn past_chats_ask_an_acp_agent_only_in_a_trusted_folder() {
    let added = |folder: &Path| AcpAgent {
        id: "gemini".into(),
        name: "Gemini CLI".into(),
        start: Start::Launch(launch(folder)),
    };
    let missing = |folder: &Path| AcpAgent::cursor(&folder.join("none").display().to_string());
    for (name, trusted, started, held_back) in [
        ("added", false, false, true),
        ("missing", false, false, false),
        ("added", true, true, false),
    ] {
        let folder = folder(name, trusted);
        let agent = if name == "added" {
            added(&folder)
        } else {
            missing(&folder)
        };
        let listed = history::list_offered_in(&agent, &[ChatFolder::project(&folder)], 10);
        assert!(listed.sessions.is_empty(), "{name}, trusted: {trusted}");
        assert_eq!(listed.untrusted, held_back, "{name}, trusted: {trusted}");
        if held_back {
            let error = history::load_for(&agent, "s-1", &folder).err();
            let kind = error.map(|error| error.kind());
            assert_eq!(kind, Some(ErrorKind::PermissionDenied), "not read back");
        }
        let started = started.then(|| vec!["--experimental-acp".to_owned()]);
        assert_eq!(args(&folder), started, "{name}, trusted: {trusted}");
    }
}
