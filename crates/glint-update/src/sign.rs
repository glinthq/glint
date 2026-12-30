//! The release key: Ed25519. The secret half signs each archive of a release
//! and never leaves the machine that publishes; the public half is compiled
//! into the app, which accepts nothing the key did not sign.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};

/// The public half of the release key (32 bytes; base64 as text).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// Checks `signature` (base64) over `message`.
    pub fn verify(&self, message: &[u8], signature: &str) -> Result<()> {
        let signature = BASE64
            .decode(signature.trim())
            .map_err(|_| anyhow!("the signature is not base64"))?;
        UnparsedPublicKey::new(&ED25519, self.0)
            .verify(message, &signature)
            .map_err(|_| anyhow!("the signature does not match the release key"))
    }
}

impl FromStr for PublicKey {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let bytes = BASE64
            .decode(text.trim())
            .map_err(|_| anyhow!("the public key is not base64"))?;
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow!("the public key is not 32 bytes"))?;
        Ok(Self(bytes))
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&BASE64.encode(self.0))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({self})")
    }
}

/// The secret half of the release key (a PKCS#8 document; base64 in its file).
pub struct SecretKey {
    pair: Ed25519KeyPair,
    document: Vec<u8>,
}

impl SecretKey {
    /// A new random key.
    pub fn generate() -> Result<Self> {
        let document = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .map_err(|_| anyhow!("the system could not produce random bytes for a key"))?;
        Self::from_document(document.as_ref().to_vec())
    }

    fn from_document(document: Vec<u8>) -> Result<Self> {
        let pair = Ed25519KeyPair::from_pkcs8(&document)
            .map_err(|error| anyhow!("not an Ed25519 release key: {error}"))?;
        Ok(Self { pair, document })
    }

    /// Reads a key file written by [`SecretKey::save`].
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read the release key {}", path.display()))?;
        let document = BASE64
            .decode(text.trim())
            .map_err(|_| anyhow!("{} is not a release key", path.display()))?;
        Self::from_document(document)
    }

    /// Writes the key to a new file. On Unix only its owner can read it; on
    /// Windows the file takes the permissions of its folder, so keep it in one
    /// that is yours alone. An existing file is never replaced: losing a release
    /// key means no installed copy can update.
    pub fn save(&self, path: &Path) -> Result<()> {
        use std::io::Write as _;
        if path.exists() {
            bail!(
                "{} already exists; a release key is never overwritten",
                path.display()
            );
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options
            .open(path)
            .with_context(|| format!("cannot create {}", path.display()))?;
        writeln!(file, "{}", BASE64.encode(&self.document))?;
        Ok(())
    }

    /// The public half.
    pub fn public_key(&self) -> PublicKey {
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(self.pair.public_key().as_ref());
        PublicKey(bytes)
    }

    /// Signs `message`; the signature is base64.
    pub fn sign(&self, message: &[u8]) -> String {
        BASE64.encode(self.pair.sign(message).as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_through_text_and_files() {
        let key = SecretKey::generate().expect("key");
        let public: PublicKey = key.public_key().to_string().parse().expect("parses");
        assert_eq!(public, key.public_key());
        assert!("AAAA".parse::<PublicKey>().is_err(), "too short");
        assert!("???".parse::<PublicKey>().is_err(), "not base64");

        let dir = glint_platform::temp::run_dir("glint-update-key");
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join("keys/release.key");
        key.save(&path).expect("saved");
        let loaded = SecretKey::load(&path).expect("loaded");
        assert_eq!(loaded.public_key(), key.public_key());
        public
            .verify(b"message", &loaded.sign(b"message"))
            .expect("the loaded key signs for the same public key");
        assert!(key.save(&path).is_err(), "never overwritten");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "only the owner reads the key");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
