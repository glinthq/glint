//! What the link tests share: a host on loopback with a clock the test moves, and Glints
//! that pair with it.

#![allow(dead_code)]

pub mod relay;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use glint_link::{Event, Host, HostConfig, Identity, Me, Running};
use glint_platform::process::Spawn as _;

/// How long a test waits for an event before it calls it lost.
pub const GUARD: Duration = glint_platform::timing::HANG_GUARD;

/// A folder of this test run's own.
pub fn dir(name: &str) -> PathBuf {
    let dir = glint_platform::temp::run_dir("glint-link-test").join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("a test folder");
    dir
}

/// A clock the test moves forward.
#[derive(Clone)]
pub struct Clock {
    start: Instant,
    offset: Arc<AtomicU64>,
}

impl Clock {
    pub fn new() -> Clock {
        Clock {
            start: Instant::now(),
            offset: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn advance(&self, by: Duration) {
        self.offset.fetch_add(
            u64::try_from(by.as_millis()).unwrap_or(u64::MAX),
            Ordering::SeqCst,
        );
    }

    pub fn now(&self) -> Instant {
        self.start + Duration::from_millis(self.offset.load(Ordering::SeqCst))
    }
}

/// A host named `name` on loopback, on any free port, kept in `dir`.
pub fn host_in(dir: PathBuf, name: &str, version: &str, clock: &Clock) -> Host {
    host_with(dir, name, version, clock, |_| {})
}

/// A host as [`host_in`] starts it, with `change` made to its settings first. Its sessions'
/// logs go under its folder, and its load is a stand-in of 0 % with idle unknown.
pub fn host_with(
    dir: PathBuf,
    name: &str,
    version: &str,
    clock: &Clock,
    change: impl FnOnce(&mut HostConfig),
) -> Host {
    let clock = clock.clone();
    let mut config = HostConfig::new(dir.clone(), name, "~/GlintWork");
    config.session_log = dir.join("sessions");
    config.sensor = Arc::new(|| (glint_platform::load::Load::default(), None));
    config.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    config.port = 0;
    config.version = version.into();
    config.announce = false;
    config.clock = Arc::new(move || clock.now());
    change(&mut config);
    Host::start(config).expect("the host starts")
}

/// A host named `name`, with this Glint's version and its own folder.
pub fn host(name: &str, clock: &Clock) -> Host {
    host_in(
        dir(&format!("host-{name}")),
        name,
        glint_link::VERSION,
        clock,
    )
}

/// Where `host` answers.
pub fn address(host: &Host) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), host.port())
}

/// A Glint named `name` with a new key.
pub fn me(name: &str) -> Me {
    Me::new(Arc::new(Identity::generate().expect("a key")), name)
}

/// A Glint paired with `host`.
pub fn paired(host: &Host, name: &str) -> Me {
    let me = me(name);
    let (code, _) = host.new_code().expect("a code");
    let info = me.pair(address(host), &code).expect("pairs");
    assert_eq!(info.key, host.key());
    me
}

/// A program that echoes its stdin to stdout, writes `err` to stderr and ends with 7.
pub fn echo_program() -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "powershell".into(),
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                "$i = [Console]::In.ReadToEnd(); [Console]::Out.Write($i); [Console]::Error.WriteLine('err'); exit 7".into(),
            ],
        )
    } else {
        (
            "sh".into(),
            vec!["-c".into(), "cat; echo err >&2; exit 7".into()],
        )
    }
}

/// A program that writes what it reads until there is no more.
pub fn copying_program() -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "powershell".into(),
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                "[Console]::OpenStandardInput().CopyTo([Console]::OpenStandardOutput())".into(),
            ],
        )
    } else {
        ("cat".into(), Vec::new())
    }
}

/// A program that writes without a pause, more than a link carries, until it is killed. Its first
/// line is its process id.
pub fn busy_program() -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            "powershell".into(),
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                "$out = [Console]::Out; $out.WriteLine($PID); $line = 'y' * 16000; while ($true) { try { $out.WriteLine($line) } catch {} }".into(),
            ],
        )
    } else {
        shell("echo $$; exec yes")
    }
}

/// Programs that do not end by themselves, and what is special about each. The first line one
/// writes is the id of the process that has to be gone when it has ended.
pub fn endless_programs() -> Vec<(&'static str, (String, Vec<String>))> {
    let busy = ("writes without a pause", busy_program());
    if cfg!(windows) {
        let started = [
            "/D",
            "/C",
            "powershell",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::Out.WriteLine($PID); Start-Sleep -Seconds 300",
        ];
        vec![
            busy,
            (
                "waits for what it started",
                ("cmd".into(), started.map(String::from).to_vec()),
            ),
        ]
    } else {
        vec![
            busy,
            (
                "writes on when nobody reads it",
                shell("trap '' PIPE; echo $$; while :; do yes; done 2>/dev/null"),
            ),
            (
                "closes its output and goes on",
                shell("echo $$; exec sleep 300 >/dev/null 2>&1"),
            ),
            (
                "waits for what it started",
                shell("sleep 300 & echo $!; wait"),
            ),
        ]
    }
}

/// A shell script as a program.
pub fn shell(script: &str) -> (String, Vec<String>) {
    ("sh".into(), vec!["-c".into(), script.into()])
}

/// The first line a program writes.
pub fn first_line(running: &Running) -> String {
    let mut said = String::new();
    loop {
        match running.events().recv_timeout(GUARD).expect("output") {
            Event::Stdout(bytes) => said.push_str(&String::from_utf8_lossy(&bytes)),
            Event::Live | Event::Taken(_) => {}
            other => panic!("expected its first line, got {other:?}"),
        }
        if let Some((line, _)) = said.split_once('\n') {
            return line.trim().to_string();
        }
    }
}

/// Reads on until a program that was told to end has ended, and gives that event.
pub fn until_the_end(running: &Running) -> Event {
    /// More than can be on its way when the program is told to end.
    const TOO_MUCH: usize = 1 << 30;
    let deadline = Instant::now() + GUARD;
    let mut more = 0;
    loop {
        match running.events().recv_timeout(GUARD).expect("an event") {
            Event::Stdout(bytes) | Event::Stderr(bytes) => more += bytes.len(),
            Event::Live | Event::Taken(_) => {}
            end @ (Event::Exited(_) | Event::Lost(_)) => return end,
        }
        assert!(
            more < TOO_MUCH && Instant::now() < deadline,
            "it goes on: {more} bytes since it was told to end"
        );
    }
}

/// Waits until the process `pid` is gone.
pub fn until_gone(pid: &str) {
    let deadline = Instant::now() + GUARD;
    while alive(pid) {
        assert!(Instant::now() < deadline, "the program goes on");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the process `pid` is there (one not yet waited for counts).
pub fn alive(pid: &str) -> bool {
    let mut ask = if cfg!(windows) {
        let mut tasklist = glint_platform::command("tasklist");
        tasklist.args(["/NH", "/FI", &format!("PID eq {pid}")]);
        tasklist
    } else {
        let mut kill = glint_platform::command("kill");
        kill.args(["-0", pid]);
        kill
    };
    let answer = ask.output_alone().expect("asks the system");
    // `tasklist` ends well either way, and names the process when it is there.
    answer.status.success()
        && (!cfg!(windows) || String::from_utf8_lossy(&answer.stdout).contains(pid))
}
