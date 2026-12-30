//! A program a paired Glint runs in a session goes on when the connection goes, its output is kept,
//! and a new connection takes it up from where the other side stopped, every byte once, in order.
#![cfg(unix)]

use crate::common;

use std::path::{Path, PathBuf};
use std::time::Instant;

use common::{Clock, GUARD, address, dir, host_with, paired};
use glint_link::wire::SessionInfo;
use glint_link::{Attach, Event, Host, Me, Run, Running};
use glint_platform::process::Spawn as _;

/// A host whose session logs pass `limit` bytes at most.
fn host_limited(name: &str, limit: u64) -> (Host, PathBuf) {
    let folder = dir(&format!("sessions-{name}"));
    let host = host_with(
        folder.clone(),
        name,
        glint_link::VERSION,
        &Clock::new(),
        |config| config.log_limit = limit,
    );
    (host, folder.join("sessions"))
}

/// A shell script as a program run there.
fn script(text: &str) -> Run {
    Run {
        program: "sh".into(),
        args: vec!["-c".into(), text.into()],
        ..Run::default()
    }
}

fn attach(mac: &Me, host: &Host, id: &str, from: u64, start: bool, run: &Run) -> Option<Running> {
    glint_link::client::connect(mac, address(host), host.key())
        .expect("connects")
        .attach(Attach {
            session: id.into(),
            from,
            start,
            max: 0,
            run: run.clone(),
        })
        .expect("attaches")
}

/// What came until `until` says it is enough: output (both streams, in order), whether it
/// went live, and its exit.
#[derive(Default, Debug)]
struct Got {
    output: Vec<u8>,
    stderr: Vec<u8>,
    live: bool,
    exited: Option<Option<i32>>,
}

fn read(running: &Running, until: impl Fn(&Got) -> bool) -> Got {
    let mut got = Got::default();
    while !until(&got) {
        match running.events().recv_timeout(GUARD).expect("an event") {
            Event::Stdout(bytes) => got.output.extend(bytes),
            Event::Stderr(bytes) => {
                got.output.extend(&bytes);
                got.stderr.extend(bytes);
            }
            Event::Live => got.live = true,
            Event::Exited(code) => {
                got.exited = Some(code);
                break;
            }
            Event::Lost(why) => panic!("the link broke: {why}"),
        }
    }
    got
}

/// Waits until the host's sessions of `mac` meet `done`.
fn until_sessions(
    host: &Host,
    mac: &Me,
    done: impl Fn(&[SessionInfo]) -> bool,
) -> Vec<SessionInfo> {
    let deadline = Instant::now() + GUARD;
    loop {
        let sessions = host.sessions(mac.identity.public());
        if done(&sessions) {
            return sessions;
        }
        assert!(Instant::now() < deadline, "sessions stayed {sessions:?}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn logs(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().is_dir() {
            found.extend(logs(&entry.path()));
        } else {
            found.push(entry.path());
        }
    }
    found
}

/// A script that prints `one`, waits for `gate` to be there, prints `two` and ends with 4.
fn gated(gate: &Path) -> Run {
    script(&format!(
        "echo one; while [ ! -e '{}' ]; do sleep 0.05; done; echo two; exit 4",
        gate.display()
    ))
}

#[test]
fn a_session_outlives_its_connection_and_goes_when_all_is_had() {
    let (host, folder) = host_limited("outlives", glint_link::sessions::LOG_LIMIT);
    let mac = paired(&host, "Mac");
    let gate = dir("outlives-gate").join("open");
    let run = gated(&gate);
    let running = attach(&mac, &host, "chat-1", 0, true, &run).expect("starts");
    read(&running, |got| got.output == b"one\n" && got.live);
    // The Mac goes away.
    drop(running);
    let sessions = until_sessions(&host, &mac, |sessions| sessions.len() == 1);
    assert_eq!(sessions[0].exited, None, "it goes on without the Mac");
    std::fs::write(&gate, "").expect("the gate opens");
    let sessions = until_sessions(&host, &mac, |sessions| sessions[0].exited.is_some());
    assert_eq!(sessions[0].exited, Some(Some(4)));
    let kept = logs(&folder);
    assert_eq!(kept.len(), 1, "one log: {kept:?}");
    let log = std::fs::read(&kept[0]).expect("the log");
    assert!(
        log.windows(4).any(|w| w == b"two\n"),
        "its output is logged"
    );
    // The Mac is back: only what it did not have, then the end.
    let running = attach(&mac, &host, "chat-1", 4, false, &run).expect("takes it up");
    let rest = read(&running, |_| false);
    assert_eq!(rest.output, b"two\n");
    assert!(rest.live);
    assert_eq!(rest.exited, Some(Some(4)));
    // It stays until the Mac says that it has it all, and then nothing is left to take up.
    assert_eq!(logs(&folder), kept);
    running.confirm_end();
    until_sessions(&host, &mac, <[SessionInfo]>::is_empty);
    assert!(logs(&folder).is_empty(), "the log is gone");
    assert!(attach(&mac, &host, "chat-1", 0, false, &run).is_none());
}

#[test]
fn replays_once_in_order() {
    let (host, _) = host_limited("replays", glint_link::sessions::LOG_LIMIT);
    let mac = paired(&host, "Mac");
    let gate = dir("replays-gate").join("open");
    let run = script(&format!(
        "i=0; while [ $i -lt 300 ]; do echo \"line $i\"; i=$((i+1)); done; \
         while [ ! -e '{}' ]; do sleep 0.05; done; \
         while [ $i -lt 600 ]; do echo \"line $i\"; i=$((i+1)); done",
        gate.display()
    ));
    let expected: Vec<u8> = (0..600)
        .flat_map(|i| format!("line {i}\n").into_bytes())
        .collect();
    let running = attach(&mac, &host, "chat-2", 0, true, &run).expect("starts");
    let first = read(&running, |got| got.output.len() >= 2000);
    drop(running);
    std::fs::write(&gate, "").expect("the gate opens");
    let mut all = first.output;
    let running = attach(&mac, &host, "chat-2", all.len() as u64, false, &run).expect("back");
    let rest = read(&running, |_| false);
    assert!(rest.live, "it goes live after the replay");
    all.extend(rest.output);
    assert_eq!(
        String::from_utf8_lossy(&all),
        String::from_utf8_lossy(&expected)
    );
    assert_eq!(rest.exited, Some(Some(0)));
    // From inside an entry: the bytes from there on, and no others.
    let middle = attach(&mac, &host, "chat-2", 7, false, &run).expect("again");
    let tail = read(&middle, |_| false);
    assert_eq!(tail.output, expected[7..].to_vec());
}

#[test]
fn log_limit() {
    let (host, _) = host_limited("log-limit", 2000);
    let mac = paired(&host, "Mac");
    let run =
        script("i=0; while [ $i -lt 400 ]; do echo \"line $i\"; i=$((i+1)); done; exec sleep 60");
    let running = attach(&mac, &host, "chat-6", 0, true, &run).expect("starts");
    let got = read(&running, |_| false);
    assert!(got.exited.is_some(), "the session ended");
    assert!(
        String::from_utf8_lossy(&got.stderr)
            .contains("Stopped on log-limit: the log passed 2000 bytes while you were away."),
        "{}",
        String::from_utf8_lossy(&got.stderr)
    );
    assert_eq!(
        glint_link::sessions::size_text(glint_link::sessions::LOG_LIMIT),
        "200 MB"
    );
}

#[test]
fn at_most_max_sessions() {
    let (host, _) = host_limited("max", glint_link::sessions::LOG_LIMIT);
    let mac = paired(&host, "Mac");
    let run = script("echo up; exec sleep 60");
    let first = glint_link::client::connect(&mac, address(&host), host.key())
        .expect("connects")
        .attach(Attach {
            session: "a".into(),
            from: 0,
            start: true,
            max: 1,
            run: run.clone(),
        })
        .expect("starts")
        .expect("a session");
    read(&first, |got| got.output == b"up\n");
    let second = glint_link::client::connect(&mac, address(&host), host.key())
        .expect("connects")
        .attach(Attach {
            session: "b".into(),
            from: 0,
            start: true,
            max: 1,
            run,
        });
    assert!(
        matches!(&second, Err(glint_link::Error::Failed(why)) if why.contains("already runs 1")),
        "{second:?}"
    );
    first.kill();
}

/// At the link's end: a helper ended (Glint quit) and started again with the same session takes it
/// up where the first one stopped.
#[test]
fn the_helper_takes_it_up_again() {
    use std::io::Read as _;
    let (host, _) = host_limited("helper", glint_link::sessions::LOG_LIMIT);
    let state = dir("helper-state");
    let identity =
        std::sync::Arc::new(glint_link::Identity::load_or_create(&state).expect("a key"));
    let mac = Me::new(identity, "Mac");
    let (code, _) = host.new_code().expect("a code");
    mac.pair(address(&host), &code).expect("pairs");
    let gate = dir("helper-gate").join("open");
    let request = glint_link::cli::Request::Session {
        id: "chat-7".into(),
        max: 2,
        run: gated(&gate),
    };
    let args = glint_link::cli::args(
        &state,
        &host.key().to_hex(),
        &[address(&host).to_string()],
        &request,
    );
    let helper = || {
        glint_platform::command(env!("CARGO_BIN_EXE_glint-link"))
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn_alone()
            .expect("the helper starts")
    };
    let mut first = helper();
    let mut out = first.stdout.take().expect("stdout");
    let mut line = [0u8; 4];
    out.read_exact(&mut line).expect("its first line");
    assert_eq!(&line, b"one\n");
    let deadline = Instant::now() + GUARD;
    while glint_link::cli::read_session(&state, "chat-7").map(|kept| kept.from) != Some(4) {
        assert!(Instant::now() < deadline, "the helper keeps where it was");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    first.kill().expect("Glint quits");
    first.wait().ok();
    std::fs::write(&gate, "").expect("the gate opens");
    let second = helper();
    let output = second.wait_with_output().expect("it ends");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "two\n");
    assert_eq!(output.status.code(), Some(4));
    assert!(
        glint_link::cli::read_session(&state, "chat-7").is_none(),
        "nothing kept"
    );
    until_sessions(&host, &mac, <[SessionInfo]>::is_empty);
}
