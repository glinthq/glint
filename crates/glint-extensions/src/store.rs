//! Glint's extension store: `extensions.tryglint.dev`, built from the public repository
//! `glinthq/extensions` and signed with the store key.
//!
//! - [`index`] reads the store's index, checks its signature, sequence and
//!   expiry, keeps the last one accepted, and chooses the version this Glint
//!   installs.
//! - [`search`] finds extensions in an index as the person types.
//! - [`permissions`] compares two versions' permission sentences by identity,
//!   to tell when an update asks for more.
//! - [`install`] installs an extension from the store: its archive checked
//!   against the index, its downloads for this system fetched.
//! - [`updates`] decides what the daily check does: update, wait for the
//!   person, or remove a withdrawn version.
//! - [`reviews`] is the store's install counts, ratings and reviews.
//! - [`publish`] is the registry's side, which `glint-store` runs: checking
//!   an entry, building an archive, writing and signing the index.
//! - [`stand_in`] is a stand-in store on this machine, for tests.
//!
//! The store vouches for nothing by itself: Glint takes an index only with
//! the store key's signature ([`PUBLIC_KEY`]), and an archive only with the
//! size and SHA-256 the index gives. Everything here blocks: call it off the
//! UI thread.

pub mod compile;
pub mod index;
pub mod install;
pub mod key;
pub mod languages;
#[cfg(test)]
mod panels;
pub mod permissions;
pub mod publish;
pub mod reviews;
pub mod search;
pub mod stand_in;
pub mod updates;

pub use index::{Choice, Entry, Index, Kept, Refused, Time, Version, Withdrawn};
pub use key::{PublicKey, SecretKey};

use std::io::Read as _;
use std::path::Path;

/// The public half of the store key, base64; a second Ed25519 key, apart from the release key, made
/// when the store first opened; the store's CI signs its index with the secret half. An empty key
/// means no index is taken, and the store says so. Tests use a key of their own.
pub const PUBLIC_KEY: &str = "dSzxyUKMnpCxpF5z63Zku4yk3PawjTDkvVeAuEHju2A=";

/// Glint's store.
pub const URL: &str = "https://extensions.tryglint.dev";

/// The client id of the GitHub OAuth app "Glint Extension Store", which signs a person in to rate
/// extensions; it is not a secret. The owner makes the app at the first switch
/// (`infra/extensions-worker/README.md`). Empty, this Glint shows installs, ratings and reviews,
/// and offers no sign-in.
pub const SIGN_IN_CLIENT_ID: &str = "Ov23liYMEhoRlDqoh9RH";

/// A store: where its index is and the key it is signed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    /// Its address, without a trailing `/`: `https://extensions.tryglint.dev`.
    pub url: String,
    /// Its public key, or why there is none.
    pub key: Result<PublicKey, NoKey>,
    /// Where a person signs in to rate its extensions, if this Glint can.
    pub sign_in: Option<reviews::SignIn>,
}

/// Why a store has no key to check its index with.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoKey {
    /// This Glint was built without one.
    #[error("this Glint has no store key yet")]
    Missing,
    /// An alternate store has no key for the stated reason.
    #[error("{0}")]
    Unavailable(&'static str),
    /// The one it was built with does not read.
    #[error(transparent)]
    Unreadable(#[from] key::PublicKeyError),
}

impl From<&'static str> for NoKey {
    fn from(reason: &'static str) -> Self {
        Self::Unavailable(reason)
    }
}

impl Store {
    /// Glint's own store, with the key compiled into Glint.
    pub fn glint() -> Self {
        Self {
            url: URL.to_string(),
            key: if PUBLIC_KEY.is_empty() {
                Err(NoKey::Missing)
            } else {
                PUBLIC_KEY.parse().map_err(NoKey::from)
            },
            sign_in: (!SIGN_IN_CLIENT_ID.is_empty()).then(|| reviews::SignIn {
                github: "https://github.com".into(),
                client_id: SIGN_IN_CLIENT_ID.into(),
            }),
        }
    }

    /// A store at `url` signed with `key` (a stand-in's).
    pub fn new(url: impl Into<String>, key: PublicKey) -> Self {
        Self {
            url: url.into().trim_end_matches('/').to_string(),
            key: Ok(key),
            sign_in: None,
        }
    }

    /// Its index's address.
    pub fn index_url(&self) -> String {
        format!("{}/index.json", self.url)
    }
}

/// What a look at the store found.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// A fresh index, accepted now.
    Fresh,
    /// The store could not be reached, or its answer was refused (why); the
    /// index kept from before is shown.
    Offline(String),
    /// The index (the store's, or the one kept) is past its expiry: for
    /// browsing only, nothing is installed or updated from it.
    Expired,
    /// The store could not be reached (why), and nothing is kept.
    Unreachable(String),
    /// This Glint has no store key (a build from before the key existed): it
    /// asks no store, and takes no index.
    NoKey,
}

/// An index to show and what state it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    /// The index to show, if any.
    pub index: Option<Index>,
    /// Its state.
    pub state: State,
}

impl Lookup {
    /// Whether Install and Update may use [`Lookup::index`] as it is.
    pub fn can_install(&self) -> bool {
        self.state == State::Fresh && self.index.is_some()
    }
}

/// The index kept in `root` (the extensions folder), without going online:
/// "Offline" when it holds, "Expired" past its expiry, nothing without one.
pub fn kept(store: &Store, root: &Path, now: Time) -> Option<Lookup> {
    let key = store.key.as_ref().ok()?;
    let index = Kept::load(root)?.index(key)?;
    let state = if index.expired(now) {
        State::Expired
    } else {
        State::Offline(String::new())
    };
    Some(Lookup {
        index: Some(index),
        state,
    })
}

/// When the index kept in `root` was last fetched, if one is kept.
pub fn last_fetched(root: &Path) -> Option<Time> {
    Kept::load(root).map(|kept| kept.fetched)
}

/// The text at `url`, at most `limit` bytes.
pub(crate) fn get_text(url: &str, limit: u64) -> Result<String, crate::tools::Error> {
    let mut response = crate::tools::agent(url)
        .get(url)
        .call()
        .map_err(|error| crate::tools::http_error(url, error))?;
    let mut text = String::new();
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .reader()
        .take(limit)
        .read_to_string(&mut text)
        .map_err(|error| crate::tools::source_error(url, error))?;
    Ok(text)
}

/// Fetches `store`'s index and takes it when it holds ([`index::accept`]),
/// keeping it in `root`. When it cannot be fetched or is refused, the index
/// kept from before is shown, and nothing kept changes. An index past its
/// expiry (the store's or the one kept) is shown for browsing only.
pub fn refresh(store: &Store, root: &Path, now: Time) -> Lookup {
    let Ok(key) = store.key else {
        return Lookup {
            index: None,
            state: State::NoKey,
        };
    };
    let refused = match get_text(&store.index_url(), index::MAX_INDEX) {
        Ok(text) => match index::accept(&text, &key, root, now) {
            Ok(index) => {
                return Lookup {
                    index: Some(index),
                    state: State::Fresh,
                };
            }
            Err(Refused::Expired(index)) => {
                // Shown for browsing, never kept; a newer kept one is shown
                // in its place.
                let shown = kept(store, root, now)
                    .and_then(|kept| kept.index)
                    .filter(|kept| kept.sequence > index.sequence)
                    .unwrap_or(*index);
                return Lookup {
                    index: Some(shown),
                    state: State::Expired,
                };
            }
            Err(refused) => refused.to_string(),
        },
        Err(why) => why.to_string(),
    };
    match kept(store, root, now) {
        Some(Lookup {
            index,
            state: State::Expired,
        }) => Lookup {
            index,
            state: State::Expired,
        },
        Some(Lookup { index, .. }) => Lookup {
            index,
            state: State::Offline(refused),
        },
        None => Lookup {
            index: None,
            state: State::Unreachable(refused),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::index::{Kept, signed_file};
    use super::key::SecretKey;
    use super::stand_in::StoreStandIn;
    use super::*;
    use crate::test_support::TempDir;

    /// The first switch: Glint's own store has its key compiled in, and it is the key that signed
    /// the store's first published index (glinthq/extensions, sequence 1, 2026-12-01), kept as a
    /// fixture.
    #[test]
    fn glints_store_has_the_key_that_signed_its_index() {
        let key = Store::glint().key.expect("the store key is compiled in");
        let text = include_str!("../tests/fixtures/store/index-1.json");
        let index = index::verify(text, &key).expect("the published index verifies");
        assert_eq!(index.sequence, 1);
        assert!(
            index
                .extensions
                .iter()
                .any(|entry| entry.id == "typescript")
        );
    }
    /// Looking at the store: a new index, no answer with an index kept, a forged one, one past
    /// its expiry, and no answer with nothing kept. A Glint with no key asks no store.
    #[test]
    fn refresh_says_what_it_found() {
        const MANIFEST: &str = r#"{ "id": "notes", "name": "Notes", "version": "1.0.0",
            "publisher": "glint", "description": "Notes.", "license": "MIT",
            "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0" }"#;
        let stand_in = StoreStandIn::start().expect("store");
        stand_in
            .publish(&[("glint-extension.json", MANIFEST.as_bytes())])
            .expect("published");
        let store = stand_in.store();
        let root = TempDir::new("store-refresh");
        let now = Time::now();
        let after = |days: u64| Time(now.0 + days * 86_400);

        let fresh = refresh(&store, root.path(), now);
        assert_eq!(fresh.state, State::Fresh);
        assert!(fresh.can_install());
        let index = fresh.index.expect("an index");
        assert!(index.entry("notes").is_some());

        stand_in.set_offline(true);
        let offline = refresh(&store, root.path(), now);
        assert!(
            matches!(offline.state, State::Offline(ref why) if why.contains("503")),
            "{:?}",
            offline.state
        );
        assert!(offline.index.is_some(), "the kept index is shown");
        assert!(!offline.can_install());
        // Past its expiry it is shown for browsing.
        let expired = kept(&store, root.path(), after(31)).expect("kept");
        assert_eq!(expired.state, State::Expired);
        let expired = refresh(&store, root.path(), after(31));
        assert_eq!(expired.state, State::Expired);
        // Nothing kept and nothing reached.
        let empty = TempDir::new("store-refresh-empty");
        let unreachable = refresh(&store, empty.path(), now);
        assert!(matches!(unreachable.state, State::Unreachable(_)));
        stand_in.set_offline(false);

        // A forged index is refused, and the kept one is shown.
        let forged = signed_file(&index.payload, &SecretKey::generate().expect("key"));
        stand_in.serve_index_text(Some(forged));
        let refused = refresh(&store, root.path(), now);
        assert!(
            matches!(refused.state, State::Offline(ref why) if why.contains("not signed")),
            "{:?}",
            refused.state
        );
        assert!(refused.index.is_some());
        stand_in.serve_index_text(None);

        // An index that expired at the store is shown for browsing too, and not kept.
        stand_in.set_clock(Time(now.0 - 40 * 86_400));
        stand_in.sign();
        let stale = refresh(&store, empty.path(), now);
        assert_eq!(stale.state, State::Expired);
        assert!(stale.index.is_some());
        assert_eq!(Kept::load(empty.path()), None);

        let asked = stand_in.index_requests();
        let keyless = Store {
            key: Err(NoKey::Missing),
            ..store
        };
        assert_eq!(refresh(&keyless, root.path(), now).state, State::NoKey);
        assert_eq!(stand_in.index_requests(), asked);
    }
}
