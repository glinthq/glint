//! A chat whose agent runs on another machine streams, asks for permission, takes a steer and stops
//! as a local one does.
//!
//! "The other machine" is a temporary folder that a stand-in `ssh`
//! ([`glint_platform::remote::stand_in_ssh`]) runs each command line in with `/bin/sh`; its
//! `claude` is the scripted stand-in CLI.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::fake::{self, Step};
use glint_agent::mcp::McpServer;
use glint_agent::mcp::handover::{self, AgentKind};
use glint_agent::remote::Remote;
use glint_agent::thread::EntryKind;
use glint_agent::{Agent, Decision, FollowUp, Profile, Session, Went};
use glint_platform::Platform;
use glint_platform::remote::{Machine, Shell};
use glint_platform::timing::HANG_GUARD;

struct World {
    root: PathBuf,
    /// The folder that plays the other machine.
    machine: PathBuf,
    /// The chat's local folder.
    local: PathBuf,
    /// Where the stand-in CLI keeps its lines.
    cli: PathBuf,
}

fn world(name: &str) -> World {
    let root = glint_platform::temp::run_dir("glint-agent-remote").join(name);
    std::fs::remove_dir_all(&root).ok();
    let machine = root.join("pc");
    let local = root.join("local");
    let cli = root.join("cli");
    for dir in [&machine, &local, &cli] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::create_dir_all(machine.join("work/glint")).expect("worktree there");
    World {
        root,
        machine,
        local,
        cli,
    }
}

fn remote(world: &World, claude: &Path) -> Remote {
    let ssh = glint_platform::remote::stand_in_ssh(&world.root.join("bin"), &world.machine)
        .expect("stand-in ssh");
    Remote {
        machine: Machine {
            ssh,
            target: "anna@pc".into(),
            platform: Platform::Linux,
            shell: Shell::Posix,
            carrier: glint_platform::remote::Carrier::Ssh,
        },
        id: "pc".into(),
        name: "Home PC".into(),
        cwd: "work/glint".into(),
        folder: "work".into(),
        claude: claude.display().to_string(),
        codex: String::new(),
        session: None,
        max: 0,
        chat: false,
    }
}

fn pump(session: &mut Session, what: &str, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done(session) && Instant::now() < deadline {
        session.pump(Instant::now());
        session.send_due(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(done(session), "{what}: the stand-in did not get there");
}

/// A resumable helper accepting a line here cannot confirm that the other
/// machine took it. The chat owns replay and must keep the question.
#[test]
fn a_resumable_link_keeps_answers_in_the_chat() {
    let world = world("panel-link");
    let steps = [
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("linked"),
        Step::Say(
            serde_json::json!({"type":"control_request","request_id":"field",
            "request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
            "tool_use_id":"ask","input":{"questions":[{"question":"Which field?"}]}}})
            .to_string(),
        ),
        Step::ReadFor("field".into()),
        Step::Read,
    ];
    let helper = fake::write(&world.cli, &steps).expect("stand-in link helper");
    let mut pc = remote(&world, &helper);
    pc.machine.ssh = helper;
    pc.machine.carrier = glint_platform::remote::Carrier::Link {
        state: world.root.join("link"),
        addresses: Vec::new(),
    };
    pc.session = Some("resumable".into());
    let mut session = Session::new(&world.local, "unused");
    session.set_remote(Some(pc));
    session.send("Choose", &[], Instant::now());
    pump(&mut session, "a question", |s| {
        !s.thread().pending_permissions().is_empty()
    });
    let pending = &session.thread().pending_permissions()[0];
    assert!(pending.is_question());
    let ticket = pending.ticket();
    assert!(!session.accepts_question("field", ticket));
    let answer = Decision::Allow {
        input: serde_json::json!({"answers":{"Which field?":"Title"}}),
        permissions: Vec::new(),
    };
    assert!(
        session
            .answer_question("field", ticket, answer.clone())
            .is_none()
    );
    assert_eq!(session.thread().pending_permissions()[0].ticket(), ticket);
    session.decide("field", answer);
    pump(&mut session, "the chat's own response", |_| {
        fake::received(&world.cli)
            .iter()
            .any(|s| s.contains("Title"))
    });
    assert_eq!(
        fake::received(&world.cli)
            .iter()
            .filter(|s| s.contains("Title"))
            .count(),
        1
    );
    drop(session);
    std::fs::remove_dir_all(&world.root).ok();
}

fn turns_ended(session: &Session) -> usize {
    session
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
        .count()
}

fn said(session: &Session) -> Vec<String> {
    session
        .thread()
        .entries()
        .iter()
        .filter_map(|entry| match &entry.kind {
            EntryKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A chat there goes as one here: the reply streams back, a question waits for its answer, a
/// message sent meanwhile goes in at once, and Stop stops. The CLI runs in the worktree there,
/// under the profile's folder of that machine; nobody has trusted the clone, so it loads
/// neither the project's settings nor an MCP server.
#[test]
fn a_chat_runs_there_as_here() {
    let world = world("chat");
    let steps = [
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("q-remote"),
        Step::Shell(format!("pwd -P > '{}'", world.cli.join("where").display())),
        Step::Say(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"hello from the PC"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]},"uuid":"a1"}"#.into()),
        Step::Say(r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test"},"tool_use_id":"t1"}}"#.into()),
        Step::ReadFor(r#""behavior":"allow""#.into()),
        Step::ReadFor("use nextest".into()),
        Step::ReadFor("interrupt".into()),
        Step::Say(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5}"#.into()),
        Step::Read,
    ];
    let script = fake::write(&world.cli, &steps).expect("stand-in CLI");
    let mut session = Session::new(&world.local, "claude-here-is-not-used");
    session.set_profile(Some(Profile {
        id: "work".into(),
        name: "Claude · work".into(),
        agent: Agent::Claude,
        folder: world.local.join("profile-here"),
        model: None,
    }));
    session.set_remote(Some(remote(&world, &script)));
    session.send("say hello", &[], Instant::now());
    pump(&mut session, "the question", |s| {
        !s.thread().pending_permissions().is_empty()
    });
    assert_eq!(said(&session), ["hello from the PC"]);
    let allow = Decision::Allow {
        input: serde_json::json!({ "command": "cargo test" }),
        permissions: Vec::new(),
    };
    session.decide("p1", allow);
    let went = session.follow_up("use nextest", &[], FollowUp::Steer, Instant::now());
    assert!(!matches!(went, Went::Queued(_)), "{went:?}");
    let received = |words: &str| {
        let lines = fake::received(&world.cli);
        lines.iter().any(|line| line.contains(words))
    };
    pump(&mut session, "the steer", |_| received("use nextest"));
    session.interrupt();
    pump(&mut session, "the stop", |s| {
        turns_ended(s) == 1 && !s.thread().is_running()
    });
    assert!(received("say hello"));

    let ran = std::fs::read_to_string(world.cli.join("where")).expect("where it ran");
    assert!(ran.trim().ends_with("pc/work/glint"), "{ran}");
    let log = glint_platform::remote::stand_in_log(&world.machine);
    let line = log.last().expect("one line ran there");
    assert!(line.starts_with("cd work/glint && exec "), "{line}");
    for part in [
        "CLAUDE_CONFIG_DIR=work/.glint-profiles/work",
        "stream-json",
        "--setting-sources user",
        "--strict-mcp-config",
    ] {
        assert!(line.contains(part), "{part} in {line}");
    }
    drop(session);
    std::fs::remove_dir_all(&world.root).ok();
}

/// Claude Code there is started without the project's skills, so the project's `/implement` goes as
/// its text, and as its text once more after a sign-in. The chat shows the person's words. Here it
/// knows its own skills, and none of another agent's.
#[test]
fn a_skill_goes_there_as_text() {
    let world = world("skill");
    for skill in [".claude/skills/implement", ".agents/skills/tidy"] {
        let skill = world.local.join(skill);
        std::fs::create_dir_all(&skill).expect("the skill's folder");
        std::fs::write(skill.join("SKILL.md"), "Build $ARGUMENTS well.").expect("SKILL.md");
    }
    let steps = [
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("q-remote"),
        Step::Say(
            r#"{"type":"result","subtype":"success","is_error":true,"duration_ms":5}"#.into(),
        ),
        Step::Read,
    ];
    let script = fake::write(&world.cli, &steps).expect("stand-in CLI");
    let mut session = Session::new(&world.local, "claude-here-is-not-used");
    session.set_skills(glint_agent::skills::read(&world.local, None, true));
    let unknown: Vec<_> = session.skills().map(|skill| skill.name.as_str()).collect();
    assert_eq!(unknown, ["tidy"]);
    session.set_remote(Some(remote(&world, &script)));
    session.send("/implement 12", &[], Instant::now());
    pump(&mut session, "the turn", |s| turns_ended(s) == 1);
    let carried = || {
        let received = fake::received(&world.cli).into_iter();
        received
            .filter(|line| line.contains("Build 12 well."))
            .count()
    };
    assert_eq!(carried(), 1);
    assert_eq!(session.thread().title(), Some("/implement 12"));
    assert!(session.retry_after_sign_in(Instant::now()));
    pump(&mut session, "the message again", |_| carried() == 2);
    drop(session);
    std::fs::remove_dir_all(&world.root).ok();
}

/// No MCP server of this machine reaches a remote chat: they name programs here. Its thread
/// works in the worktree there, not in this machine's mirror of it.
#[test]
fn a_remote_codex_runs_there() {
    let world = world("codex");
    let mut steps = fake::codex::handshake(true);
    // `thread/start`.
    steps.push(Step::Read);
    steps.push(Step::Read);
    let script = fake::write(&world.cli, &steps).expect("stand-in Codex");
    let mut remote = remote(&world, Path::new("unused"));
    remote.codex = script.display().to_string();
    let mut session = Session::with_agent(Agent::Codex, &world.local, "codex-here-is-not-used");
    session.set_remote(Some(remote));
    let echo = McpServer::local("echo", "/usr/local/bin/echo-server", &[]);
    session.set_mcp(handover::hand_over(
        &[echo],
        &AgentKind::Codex,
        &|command| Some(PathBuf::from(command)),
    ));
    session.prepare();
    session.send("hello", &[], Instant::now());
    let deadline = Instant::now() + HANG_GUARD;
    while glint_platform::remote::stand_in_log(&world.machine).is_empty()
        && Instant::now() < deadline
    {
        session.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    let log = glint_platform::remote::stand_in_log(&world.machine);
    let line = log.first().expect("codex started there");
    assert!(line.contains("app-server"), "{line}");
    assert!(line.starts_with("cd work/glint && exec "), "{line}");
    let deadline = Instant::now() + HANG_GUARD;
    let start = loop {
        session.pump(Instant::now());
        if let Some(line) = fake::received(&world.cli)
            .into_iter()
            .find(|line| line.contains("thread/start"))
        {
            break line;
        }
        assert!(Instant::now() < deadline, "no thread/start");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(start.contains(r#""cwd":"work/glint""#), "{start}");
    assert!(!start.contains("mcp_servers"), "{start}");
    drop(session);
    std::fs::remove_dir_all(&world.root).ok();
}

/// A connection that cannot be made or that drops says which machine was lost, and the chat knows
/// it until its own next message. A question asked beside the chat leaves it at that: the chat's
/// task is still cut off.
#[test]
fn a_lost_connection_says_so() {
    let world = world("lost");
    let greets = [Step::Read, fake::initialized()];
    let mut steps = greets.to_vec();
    steps.extend([Step::Read, fake::session_started("q-lost")]);
    let script = fake::write(&world.cli, &steps).expect("stand-in CLI");
    // The connection drops once the session has begun.
    let text = std::fs::read_to_string(&script).expect("the script");
    let end = "while IFS= read -r _line; do aside || :; done\n";
    assert!(text.ends_with(end));
    std::fs::write(&script, text.replace(end, "exit 255\n")).expect("the script");
    let away = world.machine.join(".unreachable");
    std::fs::write(&away, "").expect("away");

    let mut session = Session::new(&world.local, "claude-here-is-not-used");
    session.set_remote(Some(remote(&world, &script)));
    let losses = |session: &Session| {
        let entries = session.thread().entries().iter();
        let lost = entries.filter(|entry| {
            matches!(&entry.kind, EntryKind::Notice { text, .. } if text.starts_with("Lost Home PC."))
        });
        lost.count()
    };
    session.send("go on", &[], Instant::now());
    pump(&mut session, "it cannot be reached", Session::lost_machine);
    assert_eq!(losses(&session), 1);

    std::fs::remove_file(&away).expect("back");
    session.send("go on", &[], Instant::now());
    assert!(!session.lost_machine());
    pump(&mut session, "it drops", Session::lost_machine);
    assert_eq!(losses(&session), 2);

    let mut steps = greets.to_vec();
    steps.extend([
        fake::asked_beside(),
        fake::answers_beside("The build.", false),
    ]);
    fake::write(&world.cli, &steps).expect("stand-in CLI");
    assert!(session.ask_beside("What happened?"));
    pump(&mut session, "the answer", |s| s.side().waiting().is_none());
    assert_eq!(session.side().items()[0].answer, "The build.");
    assert!(session.lost_machine(), "the chat is as it was");
    drop(session);
    std::fs::remove_dir_all(&world.root).ok();
}

/// A profile signs in on the machine: `claude auth login` runs there with the profile's folder
/// there, its page's address comes back here, and a code typed here goes there; `auth status` there
/// reads that account.
#[test]
fn sign_in_runs_there() {
    use glint_agent::auth::{self, Login, LoginEvent, LoginMethod};
    use glint_agent::process::Signal;
    let world = world("sign-in");
    // A stand-in `claude`: `auth login` prints the page and waits for the code; `auth
    // status` says who is signed in, in the folder it was given.
    let claude = world.cli.join("claude");
    std::fs::write(
        &claude,
        "#!/bin/sh\n\
         echo \"$* dir=$CLAUDE_CONFIG_DIR\" >> \"$HOME_LOG\"\n\
         case \"$1 $2\" in\n\
         'auth login') echo 'If the browser did not open, visit: https://claude.ai/oauth?x=1'; read code; echo \"$code\" > \"$CLAUDE_CONFIG_DIR/account\"; exit 0 ;;\n\
         'auth status') printf '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"email\":\"%s\"}\\n' \"$(cat \"$CLAUDE_CONFIG_DIR/account\")\" ;;\n\
         esac\n",
    )
    .expect("the stand-in");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).expect("runs");
    let log = world.root.join("claude.log");
    // SAFETY: this test alone reads it, through the stand-in `ssh` it starts.
    unsafe { std::env::set_var("HOME_LOG", &log) };
    let mut remote = remote(&world, &claude);
    remote.cwd = String::new();
    remote.folder = world.machine.join("work").display().to_string();
    let profile = Profile {
        id: "work".into(),
        name: "Claude · work".into(),
        agent: Agent::Claude,
        folder: world.local.join("profiles/work"),
        model: None,
    };
    let there = world.machine.join("work/.glint-profiles/work");
    std::fs::create_dir_all(&there).expect("the profile's folder there");
    let login = Login::start_there(
        Agent::Claude,
        &remote,
        LoginMethod::Claude,
        Some(&profile),
        Signal::new(),
    );
    let deadline = Instant::now() + HANG_GUARD;
    let mut events = Vec::new();
    while !events.iter().any(|e| matches!(e, LoginEvent::Url(_))) && Instant::now() < deadline {
        events.extend(login.drain());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        events.contains(&LoginEvent::Url("https://claude.ai/oauth?x=1".into())),
        "{events:?}"
    );
    login.submit_code("anna@example.com");
    while !events.contains(&LoginEvent::Succeeded) && Instant::now() < deadline {
        events.extend(login.drain());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(events.contains(&LoginEvent::Succeeded), "{events:?}");
    let ran = std::fs::read_to_string(&log).expect("the log");
    assert!(
        ran.contains(&format!("auth login --claudeai dir={}", there.display())),
        "{ran}"
    );
    let status = auth::status_there(&remote, Some(&profile)).expect("status there");
    assert!(status.logged_in);
    assert_eq!(status.email.as_deref(), Some("anna@example.com"));
    std::fs::remove_dir_all(&world.root).ok();
}

/// Codex signs in there with a code: its ordinary sign-in would wait for a browser on an address
/// of the other machine. The page and the code come here.
#[test]
fn codex_signs_in_there_with_a_code() {
    use glint_agent::auth::{Login, LoginEvent, LoginMethod};
    use glint_agent::process::Signal;
    let world = world("codex-sign-in");
    let codex = world.cli.join("codex");
    std::fs::write(
        &codex,
        "#!/bin/sh\n\
         [ \"$*\" = 'login --device-auth' ] || exit 9\n\
         printf '1. Open this link\\n   \\033[94mhttps://auth.openai.com/codex/device\\033[0m\\n'\n\
         printf '2. Enter this one-time code\\n   \\033[94mABCD-12345\\033[0m\\n'\n",
    )
    .expect("the stand-in");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).expect("runs");
    let mut remote = remote(&world, &codex);
    remote.cwd = String::new();
    remote.codex = codex.display().to_string();
    let login = Login::start_there(
        Agent::Codex,
        &remote,
        LoginMethod::Claude,
        None,
        Signal::new(),
    );
    let deadline = Instant::now() + HANG_GUARD;
    let mut events = Vec::new();
    while events.len() < 3 && Instant::now() < deadline {
        events.extend(login.drain());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        events,
        [
            LoginEvent::Url("https://auth.openai.com/codex/device".into()),
            LoginEvent::Code("ABCD-12345".into()),
            LoginEvent::Succeeded,
        ]
    );
    std::fs::remove_dir_all(&world.root).ok();
}
