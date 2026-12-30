//! The store key: a second Ed25519 key, apart from Glint's release key. Its secret half signs the
//! store's index in the registry's CI and nowhere else; its public half is compiled into Glint
//! ([`super::PUBLIC_KEY`]), which takes no index the key did not sign.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};

/// Why a signature does not hold.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    /// It is not base64.
    #[error("the signature is not base64")]
    NotBase64(#[source] base64::DecodeError),
    /// It was not made by the key over this message.
    #[error("the signature does not match the store key")]
    Mismatch,
}

/// Why a public key's text is not a key.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PublicKeyError {
    /// It is not base64.
    #[error("the store's public key is not base64")]
    NotBase64(#[source] base64::DecodeError),
    /// It is not 32 bytes long.
    #[error("the store's public key is not 32 bytes")]
    WrongLength,
}

/// Why a secret store key could not be made, read or written.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The system gave no random bytes for a new key.
    #[error("the system could not produce random bytes for a key")]
    NoRandom,
    /// The secret key's text is not base64.
    #[error("not a store key (not base64)")]
    SecretNotBase64(#[source] base64::DecodeError),
    /// The secret key's bytes are not an Ed25519 key.
    #[error("not an Ed25519 store key: {0}")]
    NotEd25519(ring::error::KeyRejected),
    /// The key file could not be read.
    #[error("cannot read the store key {}: {source}", path.display())]
    Read {
        /// The key file.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// The key file does not hold a key.
    #[error("{}: {why}", path.display())]
    InFile {
        /// The key file.
        path: PathBuf,
        /// What is wrong with its text.
        #[source]
        why: Box<Error>,
    },
    /// A key file is never overwritten.
    #[error("{} already exists; a store key is never overwritten", .0.display())]
    Exists(PathBuf),
    /// The key file could not be created.
    #[error("cannot create {}: {source}", path.display())]
    Create {
        /// The key file.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// The key file or its folder could not be written.
    #[error("{}: {source}", path.display())]
    Write {
        /// The file or folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

/// The public half of the store key (32 bytes; base64 as text).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// Checks `signature` (base64) over `message`.
    pub fn verify(&self, message: &[u8], signature: &str) -> Result<(), SignatureError> {
        let signature = BASE64
            .decode(signature.trim())
            .map_err(SignatureError::NotBase64)?;
        UnparsedPublicKey::new(&ED25519, self.0)
            .verify(message, &signature)
            .map_err(|_| SignatureError::Mismatch)
    }
}

impl FromStr for PublicKey {
    type Err = PublicKeyError;

    fn from_str(text: &str) -> Result<Self, PublicKeyError> {
        let bytes = BASE64
            .decode(text.trim())
            .map_err(PublicKeyError::NotBase64)?;
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| PublicKeyError::WrongLength)?;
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

/// The secret half of the store key (a PKCS#8 document; base64 in its file).
pub struct SecretKey {
    pair: Ed25519KeyPair,
    document: Vec<u8>,
}

impl SecretKey {
    /// A new random key.
    pub fn generate() -> Result<Self, Error> {
        let document = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .map_err(|_| Error::NoRandom)?;
        Self::from_document(document.as_ref().to_vec())
    }

    fn from_document(document: Vec<u8>) -> Result<Self, Error> {
        let pair = Ed25519KeyPair::from_pkcs8(&document).map_err(Error::NotEd25519)?;
        Ok(Self { pair, document })
    }

    /// Reads a key from its text: what [`SecretKey::save`] writes, as the
    /// registry's `STORE_KEY` secret holds it.
    pub fn from_text(text: &str) -> Result<Self, Error> {
        let document = BASE64.decode(text.trim()).map_err(Error::SecretNotBase64)?;
        Self::from_document(document)
    }

    /// Reads a key file written by [`SecretKey::save`].
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_text(&text).map_err(|why| Error::InFile {
            path: path.to_path_buf(),
            why: Box::new(why),
        })
    }

    /// Writes the key to a new file. On Unix only its owner can read it; on
    /// Windows the file takes the permissions of its folder. An existing file
    /// is never replaced: losing the store key means every Glint must be
    /// given a new public key by a release.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        use std::io::Write as _;
        if path.exists() {
            return Err(Error::Exists(path.to_path_buf()));
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|source| Error::Write {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(|source| Error::Create {
            path: path.to_path_buf(),
            source,
        })?;
        writeln!(file, "{}", BASE64.encode(&self.document)).map_err(|source| Error::Write {
            path: path.to_path_buf(),
            source,
        })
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
    use crate::test_support::TempDir;

    /// Text that is not base64 is refused in a person's words, with where it breaks as the cause: a
    /// public key, a secret one, a signature, and a whole index's signature.
    #[test]
    fn malformed_base64_keeps_the_decoder_error() {
        use std::error::Error as _;
        let key = SecretKey::generate().expect("key").public_key();
        let public = "!".parse::<PublicKey>().unwrap_err();
        let signature = key.verify(b"", "!").unwrap_err();
        let Err(secret) = SecretKey::from_text("!") else {
            panic!("invalid base64");
        };
        let index = crate::store::index::verify(r#"{"payload":"{}","signature":"!"}"#, &key);
        let index = index.unwrap_err();
        let of_index = index.source().expect("the signature's error");
        for (of, error, said) in [
            (
                "a public key",
                &public as &dyn std::error::Error,
                "the store's public key is not base64",
            ),
            ("a secret key", &secret, "not a store key (not base64)"),
            ("a signature", &signature, "the signature is not base64"),
            ("an index", of_index, "the signature is not base64"),
        ] {
            assert_eq!(error.to_string(), said, "{of}");
            assert_eq!(
                error
                    .source()
                    .and_then(|e| e.downcast_ref::<base64::DecodeError>()),
                Some(&base64::DecodeError::InvalidByte(0, b'!')),
                "{of}"
            );
        }
    }

    /// The store's key is written once, for its owner alone, and reads back; losing it would
    /// mean a release with a new one.
    #[test]
    fn a_saved_key_loads_and_is_never_overwritten() {
        let dir = TempDir::new("store-key");
        let path = dir.path().join("keys").join("store.key");
        let key = SecretKey::generate().expect("key");
        key.save(&path).expect("saved");
        let saved = std::fs::read(&path).expect("read");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path)
                .expect("there")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let loaded = SecretKey::load(&path).expect("loads");
        assert_eq!(loaded.public_key(), key.public_key());
        let printed = key.public_key().to_string();
        assert_eq!(printed.parse(), Ok(key.public_key()));

        let another = SecretKey::generate().expect("key");
        let error = another.save(&path).unwrap_err();
        assert!(matches!(error, Error::Exists(_)), "{error}");
        assert_eq!(std::fs::read(&path).expect("read"), saved);
    }
}
