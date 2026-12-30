//! Codex's thread goes on under another account by its rollout file's path. (Claude Code's
//! transcript is copied: `switch_copy.rs`, and the chat view's own test.)
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use glint_agent::fake::{self, Step, codex as server};
use glint_agent::{Agent, Profile, Session};
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};

/// Pumps `session` until `done` holds.
fn pump_until(session: &mut Session, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done(session) {
        session.pump(Instant::now());
        let entries = session.thread().entries();
        assert!(Instant::now() < deadline, "{entries:#?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Codex's server starts again with the new `CODEX_HOME`, and `thread/resume` names the thread and
/// its rollout file's `path`.
#[test]
fn codex_thread_is_resumed_by_path() {
    let dir = glint_platform::temp::run_dir("glint-agent-switch");
    std::fs::create_dir_all(&dir).expect("dir");
    let [personal, work] = ["personal", "work"].map(|id| Profile {
        id: id.into(),
        name: format!("Codex · {id}"),
        agent: Agent::Codex,
        folder: dir.join(id),
        model: None,
    });
    // Notes the account it is started for, and is the first account's server until there is
    // a second one's.
    let program = dir.join("codex");
    let script = "#!/bin/sh\ncd \"$(dirname \"$0\")\"\necho \"$CODEX_HOME\" >> homes\n\
                  [ -e fake-codex ] && exec ./fake-codex \"$@\"\nexec ./fake-claude \"$@\"\n";
    std::fs::write(&program, script).expect("a wrapper");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    // The first account: a thread with its rollout file, one turn.
    let rollout = personal.folder.join("sessions/rollout-th-1.jsonl");
    let thread = json!({
        "thread": { "id": "th-1", "path": rollout }, "model": "gpt-6-luna", "modelProvider": "openai"
    });
    let mut steps = server::handshake(true);
    steps.extend([Step::Read, server::answer(4, &thread.to_string())]);
    steps.extend(server::turn(5, "turn-1"));
    steps.extend(server::turn_ended("turn-1"));
    fake::write(&dir, &steps).expect("script");
    let mut session = Session::with_agent(Agent::Codex, &dir, &program.display().to_string());
    session.set_profile(Some(personal.clone()));
    session.send("hi", &[], Instant::now());
    pump_until(&mut session, |session| {
        !session.thread().is_running() && session.rollout_path().is_some()
    });
    assert_eq!(session.rollout_path(), Some(rollout.as_path()));

    // The second account answers by method.
    let resumed =
        json!({ "thread": { "id": "th-1" }, "model": "gpt-6-luna", "modelProvider": "openai" });
    server::responder(&dir, &[("thread/resume", &resumed.to_string())]).expect("responder");
    assert!(session.move_to_profile(Some(work.clone()), None));
    session.send("go on", &[], Instant::now());
    let resume = || {
        let lines = fake::received(&dir).into_iter();
        let mut lines = lines.filter_map(|line| serde_json::from_str::<Value>(&line).ok());
        lines.find(|line| line["method"] == "thread/resume")
    };
    pump_until(&mut session, |_| resume().is_some());
    let resume = resume().expect("asked");
    assert_eq!(resume["params"]["threadId"], "th-1");
    assert_eq!(resume["params"]["path"], json!(rollout));
    let homes = std::fs::read_to_string(dir.join("homes")).expect("the accounts");
    let homes: Vec<&str> = homes.lines().collect();
    assert_eq!(
        homes,
        [personal.folder, work.folder].map(|home| home.display().to_string())
    );
    drop(session);
    std::fs::remove_dir_all(dir).ok();
}
