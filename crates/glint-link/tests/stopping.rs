//! A program the host runs ends when it is told to, with what it started, whatever it does and
//! however its link is.

use crate::common;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::relay::Relay;
use common::{
    Clock, GUARD, address, dir, endless_programs, first_line, host, host_with, paired, until_gone,
    until_the_end,
};
use glint_link::client::connect;
use glint_link::{Attach, Error, Event, Host, HostEvent, Me, Run, Running};

/// Not a hang guard: the time a program gets to fill the wire that is held up. In less, a test
/// would pass without what it is about.
const FILLS: Duration = Duration::from_millis(300);

/// A program and its arguments.
type Program = (String, Vec<String>);

/// A host whose sessions are not ended by the size of their logs in these tests, which fail long
/// before that.
fn patient_host(name: &str) -> Host {
    patient_host_in(dir(&format!("host-{name}")), name)
}

/// The same, with its files in `folder`.
fn patient_host_in(folder: PathBuf, name: &str) -> Host {
    let clock = Clock::new();
    host_with(folder, name, glint_link::VERSION, &clock, |config| {
        config.log_limit = 4 << 30
    })
}

/// Starts `program` at the host, reached at `at`: as its connection's own, or in a session.
fn start(mac: &Me, host: &Host, at: SocketAddr, program: Program, session: bool) -> Running {
    let link = connect(mac, at, host.key()).expect("connects");
    let (program, args) = program;
    let run = Run {
        program,
        args,
        ..Run::default()
    };
    if session {
        let attach = Attach {
            session: "chat".into(),
            start: true,
            run,
            ..Attach::default()
        };
        link.attach(attach).expect("attaches").expect("a session")
    } else {
        link.run(run).expect("starts")
    }
}

/// Runs each program that does not end by itself on a host of its own, as its connection's own and
/// in a session, ends it with `end`, and waits until its process is gone. `lost`: the other side
/// hears that the link is over, not that the program ended.
fn each_ends(name: &str, lost: bool, end: impl Fn(&Host, &Me, &Running)) {
    for (index, (what, program)) in endless_programs().into_iter().enumerate() {
        for session in [false, true] {
            let host = patient_host(&format!("{name}-{index}-{session}"));
            let mac = paired(&host, "Mac");
            let running = start(&mac, &host, address(&host), program.clone(), session);
            let pid = first_line(&running);
            eprintln!("process {pid}: a program that {what} (session: {session})");
            end(&host, &mac, &running);
            let last = until_the_end(&running);
            assert_eq!(matches!(last, Event::Lost(_)), lost, "{last:?}");
            until_gone(&pid);
        }
    }
}

#[test]
fn stop_ends_every_program() {
    each_ends("stop", false, |_, _, running| running.kill());
}

#[test]
fn disconnect_ends_every_program_and_forgets_the_glint() {
    each_ends("disconnect", true, |host, mac, _| {
        let key = mac.identity.public();
        assert_eq!(host.running().len(), 1);
        host.disconnect(key);
        assert!(host.sessions(key).is_empty());
        assert!(host.clients().is_empty(), "it is forgotten");
        let again = connect(mac, address(host), host.key());
        assert!(matches!(again, Err(Error::Refused(_))), "{again:?}");
    });

    // A session ends too when its Glint is not connected, and its log goes.
    let folder = dir("disconnect-away");
    let host = patient_host_in(folder.clone(), "away");
    let mac = paired(&host, "Mac");
    let program = common::busy_program();
    let running = start(&mac, &host, address(&host), program, true);
    let pid = first_line(&running);
    let events = host.subscribe();
    drop(running);
    let gone = events.recv_timeout(GUARD);
    assert_eq!(gone, Ok(HostEvent::Running), "its connection is over");
    assert!(common::alive(&pid));
    host.disconnect(mac.identity.public());
    until_gone(&pid);
    let logs = folder.join("sessions");
    let deadline = Instant::now() + GUARD;
    while std::fs::read_dir(&logs).is_ok_and(|mut logs| logs.next().is_some()) {
        assert!(Instant::now() < deadline, "the log stays");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_host_that_stops_ends_every_program_first() {
    each_ends("host-stops", true, |host, _, _| host.stop());

    // Glint can be gone right after its host has stopped, and could not end a program then.
    for session in [false, true] {
        let host = patient_host(&format!("waits-{session}"));
        let mac = paired(&host, "Mac");
        let running = start(&mac, &host, address(&host), common::busy_program(), session);
        let pid = first_line(&running);
        let stopping = Instant::now();
        host.stop();
        // Ending a program can take a busy machine longer than a host waits at most.
        let at_most = stopping.elapsed() >= Duration::from_secs(2);
        assert!(at_most || !common::alive(&pid), "its program goes on");
    }
}

#[test]
fn every_program_ends_with_its_connection() {
    let host = host("connection-ends", &Clock::new());
    let mac = paired(&host, "Mac");
    for (what, program) in endless_programs() {
        let running = start(&mac, &host, address(&host), program, false);
        let pid = first_line(&running);
        eprintln!("process {pid}: a program that {what}");
        drop(running);
        until_gone(&pid);
    }
}

/// What a program started can leave its group, as a daemon does, and hold its output open. The
/// program that is stopped has ended all the same.
#[cfg(unix)]
#[test]
fn stop_does_not_wait_for_a_daemon() {
    use glint_platform::process::Spawn as _;
    // macOS has no `setsid`, but its shell gives a job a group of its own. The shell and the job
    // both ask for that group, and when the job comes second the shell says "child setpgid:
    // Operation not permitted", ahead of the line the test waits for. The group is there all the
    // same, so what the shell says goes nowhere.
    let script = "daemon='echo $$; exec sleep 120'; \
         if command -v setsid >/dev/null; then setsid sh -c \"$daemon\" & \
         else exec 2>/dev/null; set -m; sh -c \"$daemon\" & fi; wait";
    let host = patient_host("daemon");
    let mac = paired(&host, "Mac");
    let program = common::shell(script);
    let running = start(&mac, &host, address(&host), program, true);
    let pid = first_line(&running);
    running.kill();
    let end = until_the_end(&running);
    let goes_on = common::alive(&pid);
    glint_platform::command("kill")
        .arg(&pid)
        .status_alone()
        .expect("ends the daemon");
    assert!(matches!(end, Event::Exited(None)), "{end:?}");
    assert!(goes_on, "the program's end waited for the daemon's");
}

/// Disconnect does not wait for the other side to take what it is sent.
#[test]
fn disconnect_does_not_wait_for_a_wire_that_is_held_up() {
    // What a program writes, its connection's own and in a session.
    for session in [false, true] {
        let host = patient_host(&format!("held-up-{session}"));
        let mac = paired(&host, "Mac");
        let relay = Relay::to(&host);
        let program = common::busy_program();
        let running = start(&mac, &host, relay.address(), program, session);
        let pid = first_line(&running);
        relay.hold_after(0);
        std::thread::sleep(FILLS);
        host.disconnect(mac.identity.public());
        if cfg!(windows) {
            // A write that waits is not given up there before the other side reads or is gone.
            relay.let_go();
        }
        until_gone(&pid);
    }

    // A file, larger than what the systems on the way hold by themselves.
    let host = host("cuts-off", &Clock::new());
    let mac = paired(&host, "Mac");
    let file = dir("cuts-off").join("large");
    std::fs::write(&file, vec![7; 48 << 20]).expect("the file");
    let relay = Relay::to(&host);
    let mut link = connect(&mac, relay.address(), host.key()).expect("connects");
    relay.hold_after(1 << 20);
    let path = file.display().to_string();
    let reading = std::thread::spawn(move || link.read_file(&path));
    relay.until_held();
    host.disconnect(mac.identity.public());
    relay.let_go();
    let read = reading.join().expect("the reader");
    std::fs::remove_file(&file).ok();
    match read {
        Err(Error::Unreachable(_)) => {}
        Err(other) => panic!("unexpected: {other:?}"),
        Ok(read) => panic!("{:?} bytes came", read.map(|bytes| bytes.len())),
    }
}

/// A program can end before it has read what it is given. The other side, which still sends it,
/// hears of the end before it has sent all of it, and not that the link is lost.
#[test]
fn a_program_can_end_before_its_input_does() {
    let host = host("unread", &Clock::new());
    let mac = paired(&host, "Mac");
    let relay = Relay::slow(&host);
    let program: Program = if cfg!(windows) {
        (
            "cmd".into(),
            ["/D", "/C", "exit 7"].map(String::from).into(),
        )
    } else {
        common::shell("exit 7")
    };
    let running = start(&mac, &host, relay.address(), program, false);
    // Each part is more than the systems on the way hold by themselves, and takes the wire 2 seconds.
    // The host hears the other side out for 10.
    for _ in 0..8 {
        running.write(&vec![7; 8 << 20]);
    }
    let end = running.events().recv_timeout(GUARD).expect("its end");
    assert_eq!(end, Event::Exited(Some(7)));
}
