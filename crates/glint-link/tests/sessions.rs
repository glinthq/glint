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
            silent: None,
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
            Event::Taken(_) => {}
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
            silent: None,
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
            silent: None,
        });
    assert!(
        matches!(&second, Err(glint_link::Error::Failed(why)) if why.contains("already runs 1")),
        "{second:?}"
    );
    first.kill();
}

/// The link helper of a paired Mac, as Glint starts it.
struct Helper {
    state: PathBuf,
    mac: Me,
    args: Vec<std::ffi::OsString>,
}

impl Helper {
    /// The helper of a Mac that pairs with `host` now, for `run` in the session `id`; it reaches the
    /// host at `at`.
    fn new(host: &Host, at: std::net::SocketAddr, id: &str, run: Run) -> Helper {
        let state = dir(&format!("{id}-state"));
        let identity =
            std::sync::Arc::new(glint_link::Identity::load_or_create(&state).expect("a key"));
        let mac = Me::new(identity, "Mac");
        let (code, _) = host.new_code().expect("a code");
        mac.pair(address(host), &code).expect("pairs");
        let request = glint_link::cli::Request::Session {
            id: id.into(),
            max: 2,
            run,
        };
        let args = glint_link::cli::args(&state, &host.key().to_hex(), &[at.to_string()], &request);
        Helper { state, mac, args }
    }

    /// Starts it with `env`.
    fn start(&self, env: &[(&str, &str)]) -> std::process::Child {
        glint_platform::command(env!("CARGO_BIN_EXE_glint-link"))
            .args(&self.args)
            .envs(env.iter().copied())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn_alone()
            .expect("the helper starts")
    }
}

/// The lines a helper writes, as they come.
fn lines_of(helper: &mut std::process::Child) -> std::sync::mpsc::Receiver<String> {
    use std::io::BufRead as _;
    let out = std::io::BufReader::new(helper.stdout.take().expect("stdout"));
    let (send, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in out.lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

/// What the Mac writes into a link that is dead, without a word of it, arrives once the link is back:
/// all of it, once and in order, after what came before.
#[test]
fn what_went_nowhere_is_sent_again() {
    use std::io::Write as _;
    let (host, _) = host_limited("nowhere", glint_link::sessions::LOG_LIMIT);
    let wire = common::relay::Relay::to(&host);
    let echo = script("while read -r line; do echo \"got $line\"; done");
    let mac = Helper::new(&host, wire.address(), "chat-nowhere", echo);
    let mut helper = mac.start(&[]);
    let mut to = helper.stdin.take().expect("stdin");
    let lines = lines_of(&mut helper);
    let next = || lines.recv_timeout(GUARD).expect("a line");
    to.write_all(b"one\n").expect("writes");
    assert_eq!(next(), "got one");
    wire.swallow();
    to.write_all(b"two\n").expect("writes");
    wire.until_swallowed();
    wire.cut();
    to.write_all(b"three\n").expect("writes");
    assert_eq!([next(), next()], ["got two", "got three"]);
    drop(to);
    let output = helper.wait().expect("it ends");
    assert!(output.success(), "{output}");
    assert!(lines.recv_timeout(GUARD).is_err(), "each once");
}

/// A link whose other side fell silent without a goodbye is lost, however long its socket stays.
#[test]
fn a_silent_link_is_lost() {
    let (host, _) = host_limited("silent", glint_link::sessions::LOG_LIMIT);
    let mac = paired(&host, "Mac");
    let wire = common::relay::Relay::to(&host);
    let running = glint_link::client::connect(&mac, wire.address(), host.key())
        .expect("connects")
        .attach(Attach {
            session: "chat-silent".into(),
            from: 0,
            start: true,
            max: 0,
            run: script("echo up; exec sleep 60"),
            silent: Some(std::time::Duration::from_millis(400)),
        })
        .expect("starts")
        .expect("a session");
    read(&running, |got| got.output == b"up\n" && got.live);
    // Answered, a quiet program's link stays.
    std::thread::sleep(std::time::Duration::from_millis(1200));
    while let Ok(event) = running.events().try_recv() {
        assert!(!matches!(event, Event::Lost(_)), "{event:?}");
    }
    wire.hold_after(0);
    assert!(
        matches!(common::until_the_end(&running), Event::Lost(_)),
        "nobody answers"
    );
    running.kill();
}

/// Asked to, the helper says beside the output when the link is there, when it is not, and how far
/// the output goes at each line's end; a helper started later goes on from the place it is given,
/// whatever the first one had written out.
#[test]
fn the_helper_says_where_it_is() {
    use std::io::Write as _;

    use glint_platform::remote::{LINK_NOTES, LINK_RESUME_AT, LinkNote};
    let (host, _) = host_limited("notes", glint_link::sessions::LOG_LIMIT);
    let wire = common::relay::Relay::to(&host);
    let gates = dir("notes-gate");
    let waits = |gate: &str| {
        format!(
            "while [ ! -e '{}' ]; do sleep 0.05; done;",
            gates.join(gate).display()
        )
    };
    let run = script(&format!(
        "echo one; {} echo two; echo aside >&2; echo three; {} exit 4",
        waits("more"),
        waits("end")
    ));
    let mac = Helper::new(&host, wire.address(), "chat-notes", run);
    let notes = [(LINK_NOTES, "1")];
    let mut first = mac.start(&notes);
    let lines = lines_of(&mut first);
    // The lines up to `end`, each output line with how far the output goes after it.
    let until = |lines: &std::sync::mpsc::Receiver<String>, end: LinkNote| {
        let mut said = Vec::new();
        loop {
            let line = lines.recv_timeout(GUARD).expect("a line");
            match LinkNote::parse(&line) {
                Some(note) if note == end => return said,
                // Nothing was written to it yet.
                Some(LinkNote::Took(0)) => {}
                Some(note) => said.push(format!("{note:?}")),
                None => said.push(line),
            }
        }
    };
    assert_eq!(until(&lines, LinkNote::At(4)), ["On", "one"]);
    let input = first.stdin.as_mut().expect("piped");
    input.write_all(b"hi\n").expect("the helper reads it");
    assert_eq!(until(&lines, LinkNote::Took(3)), [""; 0]);
    wire.cut();
    assert_eq!(until(&lines, LinkNote::On), ["Away"]);
    std::fs::write(gates.join("more"), "").expect("the gate opens");
    // "two", "aside" and "three" are 4, 6 and 6 bytes, whichever stream is read first.
    let said = until(&lines, LinkNote::At(20));
    assert!(
        said.contains(&"two".to_string()) && said.contains(&"three".to_string()),
        "{said:?}"
    );
    first.kill().expect("Glint quits");
    first.wait().ok();

    // Glint had only taken in the first line: the next helper gives the rest again.
    let taken_up = [(LINK_NOTES, "1"), (LINK_RESUME_AT, "4")];
    let mut second = mac.start(&taken_up);
    let again = lines_of(&mut second);
    let said = until(&again, LinkNote::At(20));
    assert_eq!(said[..2], ["On", "Took(3)"]);
    assert!(!said.contains(&"one".to_string()), "{said:?}");
    assert!(said.contains(&"three".to_string()), "{said:?}");
    drop(second.stdin.take());
    assert_eq!(
        second.wait().expect("Glint crashes").code(),
        Some(glint_link::cli::UNREACHABLE)
    );

    // The next one finds the machine away, and waits for it. The agent did not take Glint's end for
    // the end of its input.
    wire.away(true);
    let mut third = mac.start(&[(LINK_NOTES, "1"), (LINK_RESUME_AT, "20")]);
    let last = lines_of(&mut third);
    // Waiting for its end would end its input, which would be Glint's end.
    let input = third.stdin.take();
    assert_eq!(until(&last, LinkNote::Away), [""; 0]);
    wire.away(false);
    assert_eq!(until(&last, LinkNote::On), [""; 0]);
    std::fs::write(gates.join("end"), "").expect("the gate opens");
    assert_eq!(third.wait().expect("it ends").code(), Some(4));
    drop(input);

    // The session is over and gone: a helper that only takes up starts nothing.
    until_sessions(&host, &mac.mac, <[SessionInfo]>::is_empty);
    let mut late = mac.start(&taken_up);
    assert_eq!(until(&lines_of(&mut late), LinkNote::Gone), [""; 0]);
    assert_eq!(
        late.wait().expect("it ends").code(),
        Some(glint_link::cli::UNREACHABLE)
    );
    assert!(host.sessions(mac.mac.identity.public()).is_empty());
}

/// The session of an agent that no later Glint can take up ends when Glint does, however that went.
#[test]
fn a_session_can_end_with_glint() {
    use glint_platform::remote::{LINK_ENDS, LINK_NOTES};
    let (host, _) = host_limited("with-glint", glint_link::sessions::LOG_LIMIT);
    let run = script("echo up; exec sleep 60");
    let mac = Helper::new(&host, address(&host), "chat-with-glint", run);
    let mut helper = mac.start(&[(LINK_NOTES, "1"), (LINK_ENDS, "1")]);
    let lines = lines_of(&mut helper);
    while lines.recv_timeout(GUARD).expect("a line") != "up" {}
    drop(helper.stdin.take());
    helper.wait().expect("the helper ends");
    until_sessions(&host, &mac.mac, <[SessionInfo]>::is_empty);
}

/// Ending a session forgets what the helper kept of it, so its id can be used again.
#[test]
fn an_ended_session_is_forgotten_here_too() {
    let (host, _) = host_limited("ended", glint_link::sessions::LOG_LIMIT);
    let run = script("echo up; exec sleep 60");
    let mac = Helper::new(&host, address(&host), "chat-ended", run);
    let mut helper = mac.start(&[]);
    let lines = lines_of(&mut helper);
    assert_eq!(lines.recv_timeout(GUARD).expect("a line"), "up");
    let kept = || glint_link::cli::read_session(&mac.state, "chat-ended");
    let deadline = Instant::now() + GUARD;
    while kept().is_none() {
        assert!(Instant::now() < deadline, "the helper keeps where it was");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    helper.kill().expect("Glint lets go of it");
    helper.wait().ok();
    let end = glint_link::cli::args(
        &mac.state,
        &host.key().to_hex(),
        &[address(&host).to_string()],
        &glint_link::cli::Request::EndSession("chat-ended".into()),
    );
    let ended = glint_platform::command(env!("CARGO_BIN_EXE_glint-link"))
        .args(end)
        .output_alone()
        .expect("runs");
    assert!(ended.status.success(), "{ended:?}");
    assert_eq!(kept(), None);
    until_sessions(&host, &mac.mac, <[SessionInfo]>::is_empty);
}

/// At the link's end: a helper ended (Glint quit) and started again with the same session takes it
/// up where the first one stopped.
#[test]
fn the_helper_takes_it_up_again() {
    use std::io::Read as _;
    let (host, _) = host_limited("helper", glint_link::sessions::LOG_LIMIT);
    let gate = dir("helper-gate").join("open");
    let mac = Helper::new(&host, address(&host), "chat-7", gated(&gate));
    let state = &mac.state;
    let helper = || mac.start(&[]);
    let mut first = helper();
    let mut out = first.stdout.take().expect("stdout");
    let mut line = [0u8; 4];
    out.read_exact(&mut line).expect("its first line");
    assert_eq!(&line, b"one\n");
    let deadline = Instant::now() + GUARD;
    while glint_link::cli::read_session(state, "chat-7").map(|kept| kept.from) != Some(4) {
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
        glint_link::cli::read_session(state, "chat-7").is_none(),
        "nothing kept"
    );
    until_sessions(&host, &mac.mac, <[SessionInfo]>::is_empty);
}
