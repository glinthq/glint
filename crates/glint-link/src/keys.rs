//! Each Glint's own key, and the public keys of the Glints it is paired with.
//!
//! A key is Ed25519. Its private half is kept as PKCS#8 in `identity.key` of the link's
//! folder, readable only by its owner; its public half is what pairing hands over and what
//! the TLS handshake is pinned to, sent as a raw public key (RFC 7250) in a
//! SubjectPublicKeyInfo.

use std::io;
use std::path::Path;
use std::sync::Arc;

use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::sign::CertifiedKey;

/// The file of the link's folder that keeps this Glint's private key.
pub const IDENTITY_FILE: &str = "identity.key";

/// What comes before an Ed25519 public key in its SubjectPublicKeyInfo (RFC 8410).
const SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// The public key of a Glint: who it is to the other side.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// The key of these 32 bytes.
    pub const fn from_bytes(bytes: [u8; 32]) -> PublicKey {
        PublicKey(bytes)
    }

    /// Its 32 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Its 64 lower-case hex digits, as settings keep it.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The key 64 hex digits name.
    pub fn from_hex(text: &str) -> Option<PublicKey> {
        let text = text.trim();
        if text.len() != 64 || !text.is_ascii() {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).ok()?;
        }
        Some(PublicKey(bytes))
    }

    /// Its SubjectPublicKeyInfo: what TLS sends as a raw public key.
    pub fn spki(&self) -> Vec<u8> {
        let mut spki = SPKI_PREFIX.to_vec();
        spki.extend_from_slice(&self.0);
        spki
    }

    /// The key in a SubjectPublicKeyInfo, when it is an Ed25519 one.
    pub fn from_spki(spki: &[u8]) -> Option<PublicKey> {
        let key = spki.strip_prefix(&SPKI_PREFIX[..])?;
        Some(PublicKey(key.try_into().ok()?))
    }

    /// A short form for logs: its first 8 hex digits.
    pub fn short(&self) -> String {
        self.to_hex()[..8].to_string()
    }
}

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicKey({})", self.short())
    }
}

impl serde::Serialize for PublicKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> serde::Deserialize<'de> for PublicKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        PublicKey::from_hex(&text)
            .ok_or_else(|| serde::de::Error::custom("not a key: 64 hex digits"))
    }
}

/// This Glint's own key pair.
pub struct Identity {
    pkcs8: Vec<u8>,
    public: PublicKey,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Identity({})", self.public.short())
    }
}

impl Identity {
    /// A new key pair.
    pub fn generate() -> io::Result<Identity> {
        let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| io::Error::other("the system gave no random bytes for a key"))?;
        Identity::from_pkcs8(document.as_ref().to_vec())
    }

    /// The key pair kept as PKCS#8.
    pub fn from_pkcs8(pkcs8: Vec<u8>) -> io::Result<Identity> {
        let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&pkcs8)
            .map_err(|error| io::Error::other(format!("not an Ed25519 key: {error}")))?;
        let public: [u8; 32] = pair
            .public_key()
            .as_ref()
            .try_into()
            .map_err(|_| io::Error::other("an Ed25519 public key is 32 bytes"))?;
        Ok(Identity {
            pkcs8,
            public: PublicKey(public),
        })
    }

    /// The key pair kept in `dir`, made and kept there first when there is none.
    pub fn load_or_create(dir: &Path) -> io::Result<Identity> {
        let file = dir.join(IDENTITY_FILE);
        match std::fs::read(&file) {
            Ok(bytes) => Identity::from_pkcs8(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let identity = Identity::generate()?;
                std::fs::create_dir_all(dir)?;
                let staged = dir.join(format!("{IDENTITY_FILE}.new"));
                write_private(&staged, &identity.pkcs8)?;
                std::fs::rename(&staged, &file)?;
                Ok(identity)
            }
            Err(error) => Err(error),
        }
    }

    /// Its public key.
    pub fn public(&self) -> PublicKey {
        self.public
    }

    /// The key as rustls signs with it, sent as a raw public key.
    pub(crate) fn certified(&self) -> Result<Arc<CertifiedKey>, rustls::Error> {
        let der = PrivatePkcs8KeyDer::from(self.pkcs8.clone());
        let signing = rustls::crypto::ring::sign::any_eddsa_type(&der)?;
        Ok(Arc::new(CertifiedKey::new(
            vec![self.public.spki().into()],
            signing,
        )))
    }
}

/// Writes `bytes` into a new file only its owner reads.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn only_its_owner_reads_the_key() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = glint_platform::temp::run_dir("link-identity");
        Identity::load_or_create(&dir).expect("made");
        let kept = std::fs::metadata(dir.join(IDENTITY_FILE)).expect("kept");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(kept.permissions().mode() & 0o777, 0o600);
    }
}
