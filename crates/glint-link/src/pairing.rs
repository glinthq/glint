//! Pairing by a six-digit code: the host shows it, the person types it on the other Glint, and
//! the two exchange their public keys.
//!
//! The code never travels. Both sides run SPAKE2 (Ed25519 group) on it: each sends one group
//! element, and both arrive at the same key only when both used the same code. Each then sends
//! its public key, its name and its system sealed (ChaCha20-Poly1305) under a key derived from
//! it, the other Glint first: a host that cannot open what it got counts a wrong try and says
//! so, and the third wrong try throws the code away. A code lives ten minutes and works once.
//!
//! Pairing runs on the host's port, as plain TCP: a connection that starts with [`MAGIC`] is a
//! pairing, one that starts with a TLS record is a link.

use std::io::{self, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity as SpakeIdentity, Password, Spake2};

use crate::Error;
use crate::keys::PublicKey;
use crate::wire::{self, Frame, Msg};

/// What a pairing connection starts with.
pub const MAGIC: &[u8] = b"GLINT-PAIR/1\n";

/// How long a code lives.
pub const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// How many wrong tries a code takes: the last one throws it away.
pub const WRONG_TRIES: u32 = 3;

/// How long a step of pairing may wait for the other side.
const STEP: Duration = Duration::from_secs(15);

/// The SPAKE2 names of the two sides.
const CLIENT_ID: &[u8] = b"glint-link client";
const HOST_ID: &[u8] = b"glint-link host";

/// A new code: six decimal digits, each as likely as any other.
pub fn new_code() -> io::Result<String> {
    // 4_294_000_000 is the largest multiple of a million below 2^32: a draw at or above it
    // is drawn again, so that no code is likelier than another.
    const LIMIT: u32 = 4_294_000_000;
    let random = SystemRandom::new();
    loop {
        let mut bytes = [0u8; 4];
        random
            .fill(&mut bytes)
            .map_err(|_| io::Error::other("the system gave no random bytes"))?;
        let draw = u32::from_be_bytes(bytes);
        if draw < LIMIT {
            return Ok(format!("{:06}", draw % 1_000_000));
        }
    }
}

/// What each side tells the other in pairing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairInfo {
    /// Its public key.
    pub key: PublicKey,
    /// Its name ("Anna's MacBook Pro").
    pub name: String,
    /// Its system: `mac`, `windows` or `linux`.
    pub platform: String,
    /// The host's folder for projects; empty from the other Glint.
    pub folder: String,
    /// The host's home folder; empty from the other Glint.
    pub home: String,
    /// Its Glint version.
    pub version: String,
}

/// The host's code: what it shows, until when, and how many wrong tries it took.
#[derive(Clone, Debug)]
pub(crate) struct Code {
    pub(crate) digits: String,
    pub(crate) expires: Instant,
    wrong: u32,
}

/// The host's code, if it shows one.
#[derive(Debug, Default)]
pub(crate) struct Codes {
    current: Option<Code>,
}

impl Codes {
    /// A new code, living `lifetime` from `now`, in place of any other.
    pub(crate) fn renew(&mut self, now: Instant, lifetime: Duration) -> io::Result<Code> {
        let code = Code {
            digits: new_code()?,
            expires: now + lifetime,
            wrong: 0,
        };
        self.current = Some(code.clone());
        Ok(code)
    }

    /// The code shown now, if it still lives.
    pub(crate) fn live(&mut self, now: Instant) -> Option<Code> {
        if self
            .current
            .as_ref()
            .is_some_and(|code| now >= code.expires)
        {
            self.current = None;
        }
        self.current.clone()
    }

    /// The code is thrown away.
    pub(crate) fn clear(&mut self) {
        self.current = None;
    }

    /// A wrong try against `digits`: the tries it has left; the code goes at none.
    fn wrong(&mut self, digits: &str) -> u32 {
        let Some(code) = self.current.as_mut().filter(|code| code.digits == digits) else {
            return 0;
        };
        code.wrong += 1;
        let left = WRONG_TRIES.saturating_sub(code.wrong);
        if left == 0 {
            self.current = None;
        }
        left
    }

    /// `digits` paired a Glint: the code goes. `false` when it was gone already (another
    /// pairing used it first).
    fn used(&mut self, digits: &str) -> bool {
        if self
            .current
            .as_ref()
            .is_some_and(|code| code.digits == digits)
        {
            self.current = None;
            true
        } else {
            false
        }
    }
}

/// The two sealing keys SPAKE2's key gives: the other Glint's to the host, the host's to it.
fn sealing_keys(shared: &[u8]) -> Result<(LessSafeKey, LessSafeKey), Error> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"glint-link pairing 1").extract(shared);
    let key = |label: &[u8]| -> Result<LessSafeKey, Error> {
        let info = [label];
        let okm = prk
            .expand(&info, &aead::CHACHA20_POLY1305)
            .map_err(|_| Error::Failed("Pairing could not make its keys.".into()))?;
        Ok(LessSafeKey::new(UnboundKey::from(okm)))
    };
    Ok((key(b"to host")?, key(b"to client")?))
}

/// `info` sealed under `key`. Each key seals one message, so the nonce can be zero.
fn seal(key: &LessSafeKey, info: &PairInfo) -> Result<Vec<u8>, Error> {
    let mut bytes = serde_json::to_vec(info)
        .map_err(|error| Error::Failed(format!("Pairing failed: {error}")))?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key([0u8; 12]),
        Aad::from(MAGIC),
        &mut bytes,
    )
    .map_err(|_| Error::Failed("Pairing could not seal its message.".into()))?;
    Ok(bytes)
}

/// What `sealed` says, when `key` opens it: `None` when it does not (another code).
fn open(key: &LessSafeKey, mut sealed: Vec<u8>) -> Option<PairInfo> {
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key([0u8; 12]),
            Aad::from(MAGIC),
            &mut sealed,
        )
        .ok()?;
    serde_json::from_slice(plain).ok()
}

fn lost(error: io::Error) -> Error {
    Error::Unreachable(format!("The connection broke while pairing: {error}"))
}

/// The other Glint's side: pairs with the host at `address` using `code`, telling it `me`.
/// The host's key, name, system and folder on success. Blocking.
pub fn pair(address: SocketAddr, code: &str, me: &PairInfo) -> Result<PairInfo, Error> {
    let mut stream = TcpStream::connect_timeout(&address, STEP)
        .map_err(|error| Error::Unreachable(format!("Nothing answers at {address}: {error}")))?;
    stream.set_read_timeout(Some(STEP)).map_err(lost)?;
    stream.set_nodelay(true).ok();
    pair_over(&mut stream, code, me)
}

/// Whether the host at `address` shows a code now, so that a code typed here would be asked of it.
/// It begins a pairing and hangs up at the host's first answer: no code is guessed, so none of the
/// host's tries is used up. `None` when nothing there answers as a host does. Blocking.
pub fn shows_code(address: SocketAddr, version: &str) -> Option<bool> {
    fn ask(address: SocketAddr, version: &str) -> io::Result<Frame> {
        let mut stream = TcpStream::connect_timeout(&address, STEP)?;
        stream.set_read_timeout(Some(STEP))?;
        stream.set_nodelay(true).ok();
        let (_, outbound) = Spake2::<Ed25519Group>::start_a(
            &Password::new(b""),
            &SpakeIdentity::new(CLIENT_ID),
            &SpakeIdentity::new(HOST_ID),
        );
        stream.write_all(MAGIC)?;
        let version = version.to_string();
        wire::write_frame(&mut stream, &Frame::Control(Msg::Pair { version }))?;
        wire::write_frame(&mut stream, &Frame::Body(outbound))?;
        wire::read_frame_up_to(&mut stream, wire::MAX_PAIRING_FRAME)
    }
    // A host with a code answers with its half of the exchange, one without says so.
    match ask(address, version) {
        Ok(Frame::Body(_)) => Some(true),
        Ok(_) => Some(false),
        Err(_) => None,
    }
}

/// [`pair`] over a stream already open.
pub(crate) fn pair_over(
    stream: &mut TcpStream,
    code: &str,
    me: &PairInfo,
) -> Result<PairInfo, Error> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    let (spake, outbound) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.as_bytes()),
        &SpakeIdentity::new(CLIENT_ID),
        &SpakeIdentity::new(HOST_ID),
    );
    stream.write_all(MAGIC).map_err(lost)?;
    wire::write_frame(
        stream,
        &Frame::Control(Msg::Pair {
            version: me.version.clone(),
        }),
    )
    .map_err(lost)?;
    wire::write_frame(stream, &Frame::Body(outbound)).map_err(lost)?;
    let inbound = match wire::read_frame_up_to(stream, wire::MAX_PAIRING_FRAME).map_err(lost)? {
        Frame::Body(bytes) => bytes,
        Frame::Control(Msg::NoCode) => return Err(Error::NoCode),
        other => return Err(unexpected(&other)),
    };
    let shared = spake
        .finish(&inbound)
        .map_err(|_| Error::Failed("The PC's pairing message was not valid.".into()))?;
    let (to_host, to_me) = sealing_keys(&shared)?;
    wire::write_frame(stream, &Frame::Body(seal(&to_host, me)?)).map_err(lost)?;
    match wire::read_frame_up_to(stream, wire::MAX_PAIRING_FRAME).map_err(lost)? {
        Frame::Body(sealed) => open(&to_me, sealed).ok_or(Error::WrongCode(WRONG_TRIES)),
        Frame::Control(Msg::WrongCode { left }) => Err(Error::WrongCode(left)),
        Frame::Control(Msg::NoCode) => Err(Error::NoCode),
        other => Err(unexpected(&other)),
    }
}

fn unexpected(frame: &Frame) -> Error {
    Error::Failed(format!("The other side answered out of turn: {frame:?}"))
}

/// The host's side of a pairing on `stream` (its [`MAGIC`] not read yet): checks the code
/// against `codes` and, on success, keeps what the other Glint said (`keep`) and then gives
/// it `me`, so that the other Glint hears of the pairing only once the host has it.
pub(crate) fn host_side(
    stream: &mut TcpStream,
    me: &PairInfo,
    codes: &std::sync::Mutex<Codes>,
    now: &dyn Fn() -> Instant,
    keep: &dyn Fn(&PairInfo),
) -> Result<PairInfo, Error> {
    stream.set_read_timeout(Some(STEP)).map_err(lost)?;
    let mut magic = vec![0u8; MAGIC.len()];
    io::Read::read_exact(stream, &mut magic).map_err(lost)?;
    if magic != MAGIC {
        return Err(Error::Failed("Not a pairing.".into()));
    }
    match wire::read_frame_up_to(stream, wire::MAX_PAIRING_FRAME).map_err(lost)? {
        Frame::Control(Msg::Pair { .. }) => {}
        other => return Err(unexpected(&other)),
    }
    let inbound = match wire::read_frame_up_to(stream, wire::MAX_PAIRING_FRAME).map_err(lost)? {
        Frame::Body(bytes) => bytes,
        other => return Err(unexpected(&other)),
    };
    let live = codes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .live(now());
    let Some(code) = live else {
        wire::write_frame(stream, &Frame::Control(Msg::NoCode)).ok();
        return Err(Error::NoCode);
    };
    let (spake, outbound) = Spake2::<Ed25519Group>::start_b(
        &Password::new(code.digits.as_bytes()),
        &SpakeIdentity::new(CLIENT_ID),
        &SpakeIdentity::new(HOST_ID),
    );
    wire::write_frame(stream, &Frame::Body(outbound)).map_err(lost)?;
    let sealed = match wire::read_frame_up_to(stream, wire::MAX_PAIRING_FRAME).map_err(lost)? {
        Frame::Body(bytes) => bytes,
        other => return Err(unexpected(&other)),
    };
    let theirs = spake
        .finish(&inbound)
        .ok()
        .and_then(|shared| sealing_keys(&shared).ok())
        .and_then(|(to_host, to_client)| Some((open(&to_host, sealed)?, to_client)));
    let mut codes = codes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some((theirs, to_client)) = theirs else {
        let left = codes.wrong(&code.digits);
        drop(codes);
        wire::write_frame(stream, &Frame::Control(Msg::WrongCode { left })).ok();
        return Err(Error::WrongCode(left));
    };
    if !codes.used(&code.digits) {
        drop(codes);
        wire::write_frame(stream, &Frame::Control(Msg::NoCode)).ok();
        return Err(Error::NoCode);
    }
    drop(codes);
    keep(&theirs);
    wire::write_frame(stream, &Frame::Body(seal(&to_client, me)?)).map_err(lost)?;
    Ok(theirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_six_digits() {
        for _ in 0..100 {
            let code = new_code().expect("random");
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
    }

    /// Many guesses can be on their way at the same time, each checked against the code that was
    /// there when it came. The right one is too late once three were wrong.
    #[test]
    fn a_right_guess_after_the_third_wrong_one_does_not_pair() {
        let mut codes = Codes::default();
        let code = codes.renew(Instant::now(), CODE_LIFETIME).expect("code");
        let left = [(); 3].map(|()| codes.wrong(&code.digits));
        assert_eq!(left, [2, 1, 0]);
        assert!(!codes.used(&code.digits));
    }
}
