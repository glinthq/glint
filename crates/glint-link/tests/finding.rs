//! Finding a host with no address typed.

use crate::common;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Clock, dir, host_in, paired};
use glint_link::find;
use glint_link::{Host, HostConfig};

/// What `tailscale status --json` says of a network with one peer online, `home-pc`, on this
/// computer.
const STATUS: &str = r#"{
    "Self": {"HostName": "mac", "TailscaleIPs": ["100.64.0.1"], "Online": true},
    "Peer": {
        "nodekey:a": {"HostName": "home-pc", "TailscaleIPs": ["::1", "127.0.0.1"], "Online": true, "OS": "windows"},
        "nodekey:b": {"HostName": "away", "TailscaleIPs": ["127.0.0.2"], "Online": false}
    }
}"#;

/// A stand-in `tailscale` that says [`STATUS`].
fn stand_in_tailscale(dir: &Path) -> PathBuf {
    std::fs::write(dir.join("status.json"), STATUS).expect("written");
    if cfg!(windows) {
        let path = dir.join("tailscale.cmd");
        std::fs::write(
            &path,
            format!("@type \"{}\"\r\n", dir.join("status.json").display()),
        )
        .expect("written");
        path
    } else {
        let path = dir.join("tailscale");
        std::fs::write(
            &path,
            format!("#!/bin/sh\ncat '{}'\n", dir.join("status.json").display()),
        )
        .expect("written");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("runnable");
        }
        path
    }
}

#[test]
fn tailscale_peers() {
    // The one online, by IPv4 first: it is what a network routes most surely.
    let ips = ["127.0.0.1", "::1"].map(|ip| ip.parse().expect("an address"));
    let online = vec![("home-pc".to_string(), ips.to_vec())];
    assert_eq!(find::parse_tailscale(STATUS), online);

    let clock = Clock::new();
    let host = common::host("tailscale", &clock);
    let folder = dir("tailscale-program");
    let program = stand_in_tailscale(&folder);
    let found = find::tailscale_peers(&program, host.port());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].name, "home-pc");
    assert_eq!(
        found[0].addresses,
        vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            host.port()
        )]
    );
    assert_eq!(found[0].via, find::Via::Tailscale);
    // A peer that does not answer on the port is left out.
    let closed = TcpListener::bind("127.0.0.1:0").expect("a port");
    let free = closed.local_addr().expect("address").port();
    drop(closed);
    assert!(find::tailscale_peers(&program, free).is_empty());
}

#[test]
fn a_moved_host() {
    let clock = Clock::new();
    let folder = dir("moved-host");
    let first = host_in(folder.clone(), "moved", glint_link::VERSION, &clock);
    let mac = paired(&first, "Mac");
    let key = first.key();
    let old = common::address(&first);
    drop(first);
    // The same host (its folder, so its key) comes back on another port.
    let moved = host_in(folder, "moved", glint_link::VERSION, &clock);
    assert_eq!(moved.key(), key);
    let program = stand_in_tailscale(&dir("moved-program"));
    let session = find::locate(&mac, key, &[old], moved.port(), Some(&program))
        .expect("found at its new address");
    assert_eq!(session.address(), common::address(&moved));
}

#[test]
// Quarantined on Windows: the CI machine never hears the announcement there, on every
// run since 2026-12-16, whatever the change. `.config/nextest.toml` cannot name a system.
#[cfg_attr(
    windows,
    ignore = "quarantine: the Windows CI machine never finds the host"
)]
fn mdns() {
    let clock = Clock::new();
    let mut config = HostConfig::new(dir("mdns"), "Home PC mdns", "~/GlintWork");
    config.port = 0;
    let wait = clock;
    config.clock = Arc::new(move || wait.now());
    let host = Host::start(config).expect("starts");
    // Announcing takes a moment on the wire: the search is asked again until the hang guard
    // runs out, each time for as long as Glint itself listens.
    let started = std::time::Instant::now();
    let mut found = Vec::new();
    while started.elapsed() < common::GUARD {
        found = find::browse_local(find::BROWSE);
        if found
            .iter()
            .any(|host_found| host_found.key == Some(host.key()))
        {
            break;
        }
    }
    let ours = found
        .iter()
        .find(|host_found| host_found.key == Some(host.key()))
        .unwrap_or_else(|| panic!("the host was not found on the local network: {found:?}"));
    assert_eq!(ours.name, "Home PC mdns");
    assert!(
        ours.addresses
            .iter()
            .all(|address| address.port() == host.port())
    );
    assert_eq!(ours.via, find::Via::Local);
}
