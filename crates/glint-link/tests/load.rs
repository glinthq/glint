//! A host tells a watching Glint how busy it is and how long since someone used it, every 10
//! seconds; with `glint.host.onlyWhenIdle` it says "in use" until nobody has touched it for 10
//! minutes.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use common::{Clock, GUARD, address, dir, host_with, paired};
use glint_link::host::{IDLE_AFTER, LOAD_EVERY};
use glint_link::wire::Msg;
use glint_link::{Host, HostConfig};

/// A stand-in for the PC's idle time: `u64::MAX` means unknown.
fn host(idle: &Arc<AtomicU64>, every: Duration) -> Host {
    let idle = Arc::clone(idle);
    host_with(
        dir("load-host"),
        "Home PC",
        glint_link::VERSION,
        &Clock::new(),
        move |config| {
            config.load_every = every;
            config.sensor = Arc::new(move || {
                let seconds = idle.load(Ordering::SeqCst);
                (
                    glint_platform::load::Load {
                        cpu: 40,
                        memory: 55,
                    },
                    (seconds != u64::MAX).then_some(seconds),
                )
            });
        },
    )
}

fn in_use(reading: &Msg) -> bool {
    matches!(reading, Msg::Load { in_use: true, .. })
}

#[test]
fn load_and_idle() {
    let defaults = HostConfig::new(dir("load-defaults"), "PC", "~/GlintWork");
    assert_eq!(defaults.load_every, Duration::from_secs(10));
    assert_eq!(LOAD_EVERY, Duration::from_secs(10));
    assert_eq!(IDLE_AFTER, Duration::from_secs(600));
    assert!(!defaults.only_when_idle, "off unless the owner sets it");

    let idle = Arc::new(AtomicU64::new(30));
    let host = host(&idle, Duration::from_millis(50));
    let mac = paired(&host, "Mac");
    let readings = glint_link::client::connect(&mac, address(&host), host.key())
        .expect("connects")
        .watch()
        .expect("watches");
    let first = readings.recv_timeout(GUARD).expect("a reading at once");
    assert_eq!(
        first,
        Msg::Load {
            cpu: 40,
            memory: 55,
            idle: Some(30),
            in_use: false,
        }
    );
    // Then one each time it comes round.
    let second = readings.recv_timeout(GUARD).expect("a later reading");
    assert!(matches!(second, Msg::Load { cpu: 40, .. }));

    host.set_only_when_idle(true);
    assert!(in_use(&host.reading()), "touched 30 s ago: in use");
    idle.store(599, Ordering::SeqCst);
    assert!(in_use(&host.reading()));
    // What the Mac reads says it too.
    let deadline = std::time::Instant::now() + GUARD;
    while !in_use(&readings.recv_timeout(GUARD).expect("a reading")) {
        assert!(std::time::Instant::now() < deadline);
    }
    idle.store(600, Ordering::SeqCst);
    assert!(!in_use(&host.reading()), "10 minutes without input: free");
    idle.store(u64::MAX, Ordering::SeqCst);
    assert!(!in_use(&host.reading()), "unknown idle time is not in use");
    host.set_only_when_idle(false);
    idle.store(1, Ordering::SeqCst);
    assert!(
        !in_use(&host.reading()),
        "without the option nothing is in use"
    );
}
