//! Pairing by a one-time code.

use crate::common;

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Clock, address, host, me};
use glint_link::{Error, HostEvent};

#[test]
fn a_code_pairs_one_glint_within_ten_minutes() {
    let clock = Clock::new();
    let host = host("pairs", &clock);
    let events = host.subscribe();
    let mac = me("Anna's MacBook Pro");
    let (late, _) = host.new_code().expect("a code");
    clock.advance(Duration::from_secs(10 * 60 + 1));
    assert!(host.code().is_none(), "ten minutes on, the code is gone");
    assert_eq!(mac.pair(address(&host), &late), Err(Error::NoCode));

    let (code, _) = host.new_code().expect("a new code");
    clock.advance(Duration::from_secs(9 * 60));
    let info = mac
        .pair(address(&host), &code)
        .expect("nine minutes on, it still works");
    assert_eq!(info.key, host.key(), "the Mac has the host's key");
    assert_eq!(info.name, "pairs");
    assert_eq!(info.folder, "~/GlintWork");
    let paired = events.recv_timeout(common::GUARD).expect("an event");
    let key = mac.identity.public();
    assert!(matches!(paired, HostEvent::Paired(ref client) if client.key == key));

    assert!(host.code().is_none(), "a code works once");
    let second = me("Laptop").pair(address(&host), &code);
    assert_eq!(second, Err(Error::NoCode));
    let clients = host.clients();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].key, key, "the host has the Mac's key");
    assert_eq!(clients[0].name, "Anna's MacBook Pro");
}

/// Every byte one side of a connection sent.
type Recorded = Arc<Mutex<Vec<u8>>>;

/// Copies one connection between a client and `to`, keeping every byte each side sent.
fn recording_proxy(to: SocketAddr) -> (SocketAddr, Recorded, Recorded) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    let up = Arc::new(Mutex::new(Vec::new()));
    let down = Arc::new(Mutex::new(Vec::new()));
    let (up_seen, down_seen) = (Arc::clone(&up), Arc::clone(&down));
    std::thread::spawn(move || {
        let Ok((client, _)) = listener.accept() else {
            return;
        };
        let Ok(server) = TcpStream::connect(to) else {
            return;
        };
        let copy = |mut from: TcpStream, mut into: TcpStream, seen: Arc<Mutex<Vec<u8>>>| {
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                loop {
                    match from.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            seen.lock()
                                .expect("lock")
                                .extend_from_slice(&buffer[..read]);
                            if into.write_all(&buffer[..read]).is_err() {
                                break;
                            }
                        }
                    }
                }
                into.shutdown(std::net::Shutdown::Both).ok();
            })
        };
        let a = copy(
            client.try_clone().expect("clone"),
            server.try_clone().expect("clone"),
            up_seen,
        );
        let b = copy(server, client, down_seen);
        a.join().ok();
        b.join().ok();
    });
    (address, up, down)
}

#[test]
fn the_code_never_travels() {
    let clock = Clock::new();
    let host = host("never-travels", &clock);
    let mac = me("Mac");
    let (code, _) = host.new_code().expect("a code");
    let (proxy, up, down) = recording_proxy(address(&host));
    mac.pair(proxy, &code).expect("pairs through the proxy");
    let number: u32 = code.parse().expect("digits");
    let forms: Vec<Vec<u8>> = vec![
        code.as_bytes().to_vec(),
        number.to_be_bytes().to_vec(),
        number.to_le_bytes().to_vec(),
    ];
    for (side, bytes) in [("the Mac", up), ("the host", down)] {
        let bytes = bytes.lock().expect("lock").clone();
        assert!(!bytes.is_empty(), "{side} sent something");
        for form in &forms {
            assert!(
                !bytes
                    .windows(form.len())
                    .any(|window| window == form.as_slice()),
                "{side} sent the code ({form:?})"
            );
        }
    }
}

#[test]
fn wrong_codes() {
    let clock = Clock::new();
    let host = host("wrong-codes", &clock);
    let events = host.subscribe();
    let mac = me("Mac");
    let (code, _) = host.new_code().expect("a code");
    let wrong = if code == "000000" { "111111" } else { "000000" };
    assert_eq!(mac.pair(address(&host), wrong), Err(Error::WrongCode(2)));
    assert_eq!(mac.pair(address(&host), wrong), Err(Error::WrongCode(1)));
    assert_eq!(mac.pair(address(&host), wrong), Err(Error::WrongCode(0)));
    assert!(
        host.code().is_none(),
        "the third wrong try throws the code away"
    );
    assert_eq!(
        mac.pair(address(&host), &code),
        Err(Error::NoCode),
        "the code is gone"
    );
    assert!(host.clients().is_empty());
    let mut lefts = Vec::new();
    while lefts.len() < 3 {
        if let HostEvent::WrongCode { left } = events.recv_timeout(common::GUARD).expect("an event")
        {
            lefts.push(left);
        }
    }
    assert_eq!(lefts, vec![2, 1, 0], "the host's page hears each wrong try");
}

/// An address where nothing answers says nothing about a code, so the host's next one is asked.
#[test]
fn an_address_that_does_not_answer_says_nothing_of_a_code() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let nobody = free.local_addr().expect("its address");
    drop(free);
    assert_eq!(
        glint_link::pairing::shows_code(nobody, glint_link::VERSION),
        None
    );
}

/// Asking whether a host shows a code uses up none of its tries, however often it is asked.
#[test]
fn a_host_that_shows_a_code_says_so() {
    let clock = Clock::new();
    let host = host("shows-a-code", &clock);
    let events = host.subscribe();
    let shows = || glint_link::pairing::shows_code(address(&host), glint_link::VERSION);
    assert_eq!(shows(), Some(false), "none was asked for");
    let (code, _) = host.new_code().expect("a code");
    for _ in 0..5 {
        assert_eq!(shows(), Some(true));
    }
    me("Mac")
        .pair(address(&host), &code)
        .expect("the code pairs still");
    assert_eq!(shows(), Some(false), "it is used");
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, HostEvent::WrongCode { .. }), "{event:?}");
    }
}
