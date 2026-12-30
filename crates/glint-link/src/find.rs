//! Finding a host with no address typed: on the local network by mDNS, and among the
//! machines of the person's Tailscale network.
//!
//! A host announces itself as `_glint._tcp` with its name, its key and its version. The
//! other Glint looks for a paired host at the addresses it was last reached at first, then
//! by mDNS (the announcement with its key), then at each Tailscale peer that answers on the
//! port; the first that proves its key in the handshake wins.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use glint_platform::process::Spawn as _;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::Deserialize;

use crate::client::{Me, Session};
use crate::keys::PublicKey;
use crate::{Error, SERVICE};

/// How long a search on the local network listens for answers.
pub const BROWSE: Duration = Duration::from_millis(1500);

/// How long a Tailscale peer may take to accept a connection on the port.
const PROBE: Duration = Duration::from_millis(1500);

/// A host found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Its name ("Home PC").
    pub name: String,
    /// Where it answers.
    pub addresses: Vec<SocketAddr>,
    /// Its key, when it said it (mDNS); a Tailscale peer's is known only after pairing.
    pub key: Option<PublicKey>,
    /// How it was found.
    pub via: Via,
}

/// How a host was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// On the local network.
    Local,
    /// Among the Tailscale peers.
    Tailscale,
}

/// A host's announcement on the local network; it is withdrawn when this is dropped.
pub struct Announcement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Announcement {
    fn drop(&mut self) {
        self.daemon.unregister(&self.fullname).ok();
        self.daemon.shutdown().ok();
    }
}

/// The instance name of an announcement: the host's name with a little of its key, so that
/// two machines named alike stay apart.
fn instance(name: &str, key: PublicKey) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '.')
        .take(40)
        .collect();
    format!("{} ({})", name.trim(), &key.to_hex()[..6])
}

/// Why a host is not announced on the local network.
#[derive(Debug, thiserror::Error)]
pub enum AnnounceError {
    /// mDNS does not start on this computer.
    #[error("{0}")]
    Daemon(#[source] mdns_sd::Error),
    /// The announcement was not taken.
    #[error("{source}")]
    Service {
        /// The announcement's instance name.
        service: String,
        /// Why.
        #[source]
        source: mdns_sd::Error,
    },
}

/// Announces a host named `name` with `key` on `port` on the local network.
pub fn announce(
    name: &str,
    key: PublicKey,
    port: u16,
    version: &str,
) -> Result<Announcement, AnnounceError> {
    let daemon = ServiceDaemon::new().map_err(AnnounceError::Daemon)?;
    let service = instance(name, key);
    let cannot = |source| AnnounceError::Service {
        service: service.clone(),
        source,
    };
    let host = format!("glint-{}.local.", &key.to_hex()[..12]);
    let properties = [
        ("key", key.to_hex()),
        ("name", name.to_string()),
        ("v", version.to_string()),
    ];
    let info = ServiceInfo::new(SERVICE, &service, &host, "", port, &properties[..])
        .map_err(cannot)?
        .enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info).map_err(cannot)?;
    Ok(Announcement { daemon, fullname })
}

/// The hosts that answer on the local network within `wait`.
pub fn browse_local(wait: Duration) -> Vec<Found> {
    let daemon = match ServiceDaemon::new() {
        Ok(daemon) => daemon,
        Err(error) => {
            log::debug!("link: no mDNS here: {error}");
            return Vec::new();
        }
    };
    let receiver = match daemon.browse(SERVICE) {
        Ok(receiver) => receiver,
        Err(error) => {
            log::debug!("link: could not search the local network: {error}");
            daemon.shutdown().ok();
            return Vec::new();
        }
    };
    let deadline = Instant::now() + wait;
    let mut found: HashMap<String, Found> = HashMap::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let Ok(event) = receiver.recv_timeout(left) else {
            break;
        };
        if let ServiceEvent::ServiceResolved(service) = event {
            let key = service
                .get_property_val_str("key")
                .and_then(PublicKey::from_hex);
            let name = service
                .get_property_val_str("name")
                .map(str::to_string)
                .unwrap_or_else(|| service.fullname.clone());
            let mut addresses: Vec<SocketAddr> = service
                .get_addresses()
                .iter()
                .map(|ip| SocketAddr::new(ip.to_ip_addr(), service.port))
                .collect();
            // IPv4 first: it is what a home network routes most surely.
            addresses.sort_by_key(|address| (address.is_ipv6(), *address));
            found.insert(
                service.fullname.clone(),
                Found {
                    name,
                    addresses,
                    key,
                    via: Via::Local,
                },
            );
        }
    }
    daemon.stop_browse(SERVICE).ok();
    daemon.shutdown().ok();
    let mut found: Vec<Found> = found.into_values().collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    #[serde(default)]
    peer: HashMap<String, Peer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Peer {
    #[serde(default)]
    host_name: String,
    #[serde(default, rename = "TailscaleIPs")]
    tailscale_ips: Vec<IpAddr>,
    #[serde(default)]
    online: bool,
}

/// The online peers `tailscale status --json` lists: each one's name and addresses, IPv4
/// first.
pub fn parse_tailscale(json: &str) -> Vec<(String, Vec<IpAddr>)> {
    let Ok(status) = serde_json::from_str::<Status>(json) else {
        return Vec::new();
    };
    let mut peers: Vec<(String, Vec<IpAddr>)> = status
        .peer
        .into_values()
        .filter(|peer| peer.online && !peer.tailscale_ips.is_empty())
        .map(|peer| {
            let mut ips = peer.tailscale_ips;
            ips.sort_by_key(IpAddr::is_ipv6);
            (peer.host_name, ips)
        })
        .collect();
    peers.sort();
    peers
}

/// The Tailscale peers that accept a connection on `port`, asked through `tailscale` (the
/// program). None when there is no such program or it gives nothing.
pub fn tailscale_peers(tailscale: &Path, port: u16) -> Vec<Found> {
    let output = match glint_platform::command(tailscale)
        .args(["status", "--json"])
        .output_alone()
    {
        Ok(output) if output.status.success() => output,
        Ok(_) | Err(_) => return Vec::new(),
    };
    let peers = parse_tailscale(&String::from_utf8_lossy(&output.stdout));
    // Each peer is tried at once in a thread of its own: a peer that is away takes the
    // whole wait, and there may be many.
    let probes: Vec<_> = peers
        .into_iter()
        .map(|(name, ips)| {
            std::thread::spawn(move || {
                let addresses: Vec<SocketAddr> = ips
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, port))
                    .filter(|address| TcpStream::connect_timeout(address, PROBE).is_ok())
                    .collect();
                (!addresses.is_empty()).then_some(Found {
                    name,
                    addresses,
                    key: None,
                    via: Via::Tailscale,
                })
            })
        })
        .collect();
    probes
        .into_iter()
        .filter_map(|probe| probe.join().ok().flatten())
        .collect()
}

/// The `tailscale` program, when there is one.
pub fn tailscale_program() -> Option<std::path::PathBuf> {
    if let Some(found) = glint_platform::find_executable("tailscale") {
        return Some(found);
    }
    // The Mac app keeps its command line inside the app; Windows puts it in Program Files.
    let candidates: &[&str] = match glint_platform::Platform::native() {
        glint_platform::Platform::Mac => &["/Applications/Tailscale.app/Contents/MacOS/Tailscale"],
        glint_platform::Platform::Windows => &["C:\\Program Files\\Tailscale\\tailscale.exe"],
        glint_platform::Platform::Linux => &[],
    };
    candidates
        .iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file())
}

/// Every host found now: on the local network and among the Tailscale peers answering on
/// `port`. A Tailscale peer also found on the local network is listed once.
pub fn hosts(port: u16, tailscale: Option<&Path>) -> Vec<Found> {
    let peers = tailscale.map(|program| {
        let program = program.to_path_buf();
        std::thread::spawn(move || tailscale_peers(&program, port))
    });
    let mut found = browse_local(BROWSE);
    if let Some(peers) = peers.and_then(|probe| probe.join().ok()) {
        for peer in peers {
            let known = found.iter().any(|local| {
                local
                    .addresses
                    .iter()
                    .any(|address| peer.addresses.contains(address))
            });
            if !known {
                found.push(peer);
            }
        }
    }
    found
}

/// Opens a link to the paired host with `key`: at `remembered` addresses first, then by
/// mDNS, then among the Tailscale peers on `port`. The session and where it was reached.
pub fn locate(
    me: &Me,
    key: PublicKey,
    remembered: &[SocketAddr],
    port: u16,
    tailscale: Option<&Path>,
) -> Result<Session, Error> {
    let mut last = None;
    let mut tried: Vec<SocketAddr> = Vec::new();
    let mut attempt = |address: SocketAddr, tried: &mut Vec<SocketAddr>| {
        if tried.contains(&address) {
            return None;
        }
        tried.push(address);
        match crate::client::connect(me, address, key) {
            Ok(session) => Some(Ok(session)),
            // A host that answered with its key settles it, whatever it said.
            Err(error @ (Error::Refused(_) | Error::VersionsDiffer(_))) => Some(Err(error)),
            Err(error) => {
                last = Some(error);
                None
            }
        }
    };
    for address in remembered {
        if let Some(result) = attempt(*address, &mut tried) {
            return result;
        }
    }
    for host in browse_local(BROWSE) {
        if host.key != Some(key) {
            continue;
        }
        for address in host.addresses {
            if let Some(result) = attempt(address, &mut tried) {
                return result;
            }
        }
    }
    if let Some(program) = tailscale {
        for host in tailscale_peers(program, port) {
            for address in host.addresses {
                if let Some(result) = attempt(address, &mut tried) {
                    return result;
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| {
        Error::Unreachable(
            "The machine was not found: not at its last address, not on this network and not on Tailscale."
                .into(),
        )
    }))
}
