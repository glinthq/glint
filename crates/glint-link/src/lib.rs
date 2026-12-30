//! A link between two Glints: one, the **host**, runs programs and keeps files for the other, the
//! way `sshd` does for a machine over SSH, with nothing to set up but a code.
//!
//! - **Keys** ([`keys`]). Each Glint has an Ed25519 key of its own, made once and kept in its
//!   data folder. Pairing gives each side the other's public key; nothing else is trusted.
//! - **Pairing** ([`pairing`]). The host shows a six-digit code that lives ten minutes and works
//!   once. Both sides run SPAKE2 on it and send their keys under the key it agrees, so the code
//!   itself never travels: a wrong code only fails, and the third wrong try throws it away.
//! - **The connection** ([`client`], [`host`]). TLS 1.3 with raw public keys on both sides
//!   (RFC 7250), each pinned to the key from pairing: a Glint the host does not know is refused
//!   in the handshake, before any request. Over it the other Glint asks the host to run a
//!   program (stdin, stdout, stderr as streams, killed on request) and to read, write and list
//!   files: what `glint_platform::remote::Machine` does over `ssh`.
//! - **Finding a host** ([`find`]): its last addresses, then mDNS (`_glint._tcp`) on the local
//!   network, then the peers `tailscale status --json` lists.
//! - **The helper** ([`cli`]): `glint --link-exec …` runs one request and ends, with the exit code
//!   and streams `ssh` would give, so that the code for a machine over `ssh` carries it the same
//!   way.
//!
//! Everything here is blocking and runs on std threads; nothing touches a UI.

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod cli;
pub mod client;
pub mod find;
pub mod host;
pub mod keys;
pub mod pairing;
mod program;
pub mod sessions;
mod tls;
pub mod wire;

/// The bodies of the fuzz targets (`fuzz/`): built for tests and with the `fuzzing` feature only.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;

pub use client::{Attach, Event, Me, Ran, Run, Running, Session, Stdin, Welcome};
pub use host::{Client, Host, HostConfig, HostEvent};
pub use keys::{Identity, PublicKey};

/// The TCP port a host listens on unless `glint.host.port` says otherwise. Not a known
/// service's (IANA lists none at 47107).
pub const DEFAULT_PORT: u16 = 47107;

/// The mDNS service a host announces itself as.
pub const SERVICE: &str = "_glint._tcp.local.";

/// This Glint's version: both sides of a link must run the same one until 1.0.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Why a link did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The host did not answer: away, asleep, or not hosting. The reason, in a sentence.
    Unreachable(String),
    /// The host answered and refused this Glint: it does not know its key (it was never
    /// paired, or the host's owner pressed Disconnect).
    Refused(String),
    /// The host runs another version of Glint (its version).
    VersionsDiffer(String),
    /// Pairing: the code was wrong, with how many tries the code has left (0: it is gone).
    WrongCode(u32),
    /// Pairing: the host shows no code now (it expired, was used or was never asked for).
    NoCode,
    /// The request reached the host and failed there.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unreachable(why) | Error::Refused(why) | Error::Failed(why) => {
                write!(f, "{why}")
            }
            Error::VersionsDiffer(theirs) => {
                write!(
                    f,
                    "The other machine runs Glint {theirs}, this one {VERSION}."
                )
            }
            Error::WrongCode(0) => write!(f, "Wrong code. The PC shows a new one now."),
            Error::WrongCode(_) => write!(f, "Wrong code. Check the code on the PC."),
            Error::NoCode => write!(
                f,
                "The PC shows no code now. Press Pair on the PC for a new one."
            ),
        }
    }
}

impl std::error::Error for Error {}

/// The seconds since 1970, for "last connected".
pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}
