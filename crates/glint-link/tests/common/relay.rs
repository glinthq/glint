//! A wire between a Glint and its host that a test can hold up, or that is slow.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use glint_link::Host;

/// How much goes on at a time.
const PIECE: usize = 16 * 1024;

/// How many bytes a slow wire carries in a second.
const SLOW: f64 = 4e6;

/// Passes on what a Glint and its host send each other, at an address of its own.
pub struct Relay {
    address: SocketAddr,
    down: Arc<Down>,
}

/// What the host sends.
struct Down {
    /// How many bytes went on.
    passed: AtomicU64,
    /// After how many the rest stays with the host.
    limit: AtomicU64,
}

impl Down {
    fn is_held(&self) -> bool {
        self.passed.load(Ordering::SeqCst) >= self.limit.load(Ordering::SeqCst)
    }
}

impl Relay {
    /// A wire to `host`.
    pub fn to(host: &Host) -> Relay {
        Relay::with(host, f64::INFINITY)
    }

    /// A wire on which what the Glint sends takes its time: 4 MB go on in a second.
    pub fn slow(host: &Host) -> Relay {
        Relay::with(host, SLOW)
    }

    fn with(host: &Host, speed: f64) -> Relay {
        let there = super::address(host);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listens");
        let address = listener.local_addr().expect("a port");
        let down = Arc::new(Down {
            passed: AtomicU64::new(0),
            limit: AtomicU64::new(u64::MAX),
        });
        let wire = Arc::clone(&down);
        std::thread::spawn(move || {
            for glint in listener.incoming() {
                let glint = glint.expect("a connection");
                let host = TcpStream::connect(there).expect("the host answers");
                let ends = (
                    glint.try_clone().expect("a socket"),
                    host.try_clone().expect("a socket"),
                );
                std::thread::spawn(move || {
                    let started = Instant::now();
                    let mut sent = 0.0;
                    carry(glint, host, |read| {
                        sent += read as f64;
                        let due = started + Duration::from_secs_f64(sent / speed);
                        std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    });
                });
                let wire = Arc::clone(&wire);
                std::thread::spawn(move || {
                    carry(ends.1, ends.0, |read| {
                        wire.passed.fetch_add(read as u64, Ordering::SeqCst);
                        while wire.is_held() {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    });
                });
            }
        });
        Relay { address, down }
    }

    /// Where it answers.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Leaves with the host what it sends after `more` bytes.
    pub fn hold_after(&self, more: u64) {
        let passed = self.down.passed.load(Ordering::SeqCst);
        self.down.limit.store(passed + more, Ordering::SeqCst);
    }

    /// Waits until it holds the host's words back.
    pub fn until_held(&self) {
        let deadline = Instant::now() + super::GUARD;
        while !self.down.is_held() {
            assert!(Instant::now() < deadline, "the host sends too little");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Lets what the host sends go on again.
    pub fn let_go(&self) {
        self.down.limit.store(u64::MAX, Ordering::SeqCst);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// Copies what one side sends to the other until either is gone, with `after` run after each piece.
fn carry(mut from: TcpStream, mut to: TcpStream, mut after: impl FnMut(usize)) {
    let mut buffer = [0u8; PIECE];
    loop {
        match from.read(&mut buffer) {
            // This side is done, and hears the other one out.
            Ok(0) => {
                to.shutdown(Shutdown::Write).ok();
                break;
            }
            Ok(read) if to.write_all(&buffer[..read]).is_ok() => after(read),
            _ => {
                to.shutdown(Shutdown::Both).ok();
                from.shutdown(Shutdown::Both).ok();
                break;
            }
        }
    }
}
