//! The update feed: `latest.json`.
//!
//! ```json
//! {
//!   "version": "0.2.0",
//!   "notes_url": "https://example.com/glint/0.2.0",
//!   "platforms": {
//!     "macos-aarch64": {
//!       "url": "Glint-0.2.0-macos-aarch64.tar.gz",
//!       "size": 18734211,
//!       "sha256": "9f2c…",
//!       "signature": "base64…"
//!     }
//!   }
//! }
//! ```
//!
//! `url` is absolute or relative to the feed, so a release is a folder of static
//! files that can live anywhere. The signature covers everything the app acts
//! on ([`signed_message`]): the version, the platform, the archive's size and
//! digest, and the release-notes link.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::sign::PublicKey;

/// No archive is larger than this (a wrong or hostile size is refused early).
pub const MAX_ARCHIVE_SIZE: u64 = 2 * 1024 * 1024 * 1024;

/// The feed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The newest version (semver).
    pub version: String,
    /// A page about this version (https), opened by "Release Notes".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_url: Option<String>,
    /// The archive per platform (`macos-aarch64`, …).
    #[serde(default)]
    pub platforms: BTreeMap<String, Asset>,
}

/// One platform's archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// Where the archive is: absolute, or relative to the feed.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, lowercase hex.
    pub sha256: String,
    /// The release key's signature over [`signed_message`], base64.
    pub signature: String,
}

/// A newer version this platform can install, checked against the release key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version.
    pub version: Version,
    /// The page about it.
    pub notes_url: Option<String>,
    /// The archive's absolute URL.
    pub url: String,
    /// The archive's size in bytes.
    pub size: u64,
    /// The archive's SHA-256, lowercase hex.
    pub sha256: String,
}

/// What the release key signs for one archive. Every field the app acts on is
/// here, so none can be changed on the host without the key.
pub fn signed_message(
    version: &Version,
    platform: &str,
    size: u64,
    sha256: &str,
    notes_url: Option<&str>,
) -> Vec<u8> {
    format!(
        "glint-update-v1\nversion={version}\nplatform={platform}\nsize={size}\nsha256={sha256}\nnotes={}\n",
        notes_url.unwrap_or("")
    )
    .into_bytes()
}

impl Manifest {
    /// Parses a feed.
    pub fn parse(text: &str) -> Result<Self> {
        serde_json::from_str(text).context("the update feed is not a valid manifest")
    }

    /// The feed's version.
    pub fn version(&self) -> Result<Version> {
        Version::parse(self.version.trim())
            .with_context(|| format!("the update feed names version {:?}", self.version))
    }

    /// The release to install on `platform` over `current`: `None` when the feed
    /// is not newer or has nothing for this platform. An entry that the release
    /// key did not sign is an error.
    pub fn release_for(
        &self,
        feed_url: &str,
        platform: &str,
        current: &Version,
        key: &PublicKey,
    ) -> Result<Option<Release>> {
        let version = self.version()?;
        if version <= *current {
            return Ok(None);
        }
        let Some(asset) = self.platforms.get(platform) else {
            log::info!("version {version} has no build for {platform} yet");
            return Ok(None);
        };
        ensure!(
            asset.sha256.len() == 64
                && asset
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "the update feed's digest is not a SHA-256"
        );
        ensure!(
            asset.size > 0 && asset.size <= MAX_ARCHIVE_SIZE,
            "the update feed's size ({} bytes) is not plausible",
            asset.size
        );
        let notes_url = self.notes_url.as_deref().filter(|url| !url.is_empty());
        let message = signed_message(&version, platform, asset.size, &asset.sha256, notes_url);
        key.verify(&message, &asset.signature)
            .with_context(|| format!("version {version} for {platform}"))?;
        // Signed, so it is ours; a link a browser will open is still https only.
        let notes_url = notes_url
            .filter(|url| url.starts_with("https://"))
            .map(str::to_owned);
        let url = resolve(feed_url, &asset.url)?;
        check_url(&url)?;
        Ok(Some(Release {
            version,
            notes_url,
            url,
            size: asset.size,
            sha256: asset.sha256.clone(),
        }))
    }
}

/// `reference` as an absolute URL: itself when it has a scheme, otherwise
/// relative to the feed (`/x` to its host, `x` to its folder).
pub fn resolve(feed_url: &str, reference: &str) -> Result<String> {
    let reference = reference.trim();
    ensure!(
        !reference.is_empty(),
        "the update feed has an empty archive URL"
    );
    if reference.contains("://") {
        return Ok(reference.to_owned());
    }
    ensure!(
        !reference.split('/').any(|segment| segment == ".."),
        "the archive URL {reference:?} leaves the feed's folder"
    );
    let feed = feed_url
        .split(['?', '#'])
        .next()
        .unwrap_or(feed_url)
        .trim_end();
    let (scheme, rest) = feed
        .split_once("://")
        .ok_or_else(|| anyhow!("the feed URL {feed_url:?} has no scheme"))?;
    let (host, path) = match rest.find('/') {
        Some(slash) => rest.split_at(slash),
        None => (rest, "/"),
    };
    if let Some(absolute) = reference.strip_prefix('/') {
        return Ok(format!("{scheme}://{host}/{absolute}"));
    }
    let folder = &path[..=path.rfind('/').unwrap_or(0)];
    Ok(format!("{scheme}://{host}{folder}{reference}"))
}

/// Updates come over https. Plain http is accepted from this machine only
/// (`127.0.0.1`, `localhost`, `::1`), which is how the tests serve a feed.
pub fn check_url(url: &str) -> Result<()> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if let Some(rest) = url.strip_prefix("http://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let host = match host.strip_prefix('[') {
            // [::1]:8080
            Some(v6) => v6.split(']').next().unwrap_or(""),
            None => host.rsplit_once(':').map_or(host, |(name, _)| name),
        };
        if matches!(host, "127.0.0.1" | "localhost" | "::1") {
            return Ok(());
        }
    }
    bail!("updates are fetched over https only, not from {url}")
}

/// Whether `url` is https (the connection then refuses a redirect to http).
pub fn is_https(url: &str) -> bool {
    url.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign::SecretKey;

    const FEED: &str = "https://updates.example.com/glint/latest.json";
    const MAC: &str = "macos-aarch64";
    const NOTES: &str = "https://example.com/glint/0.2.0";
    const DIGEST: &str = "9f2c1d4e5a6b7c8d9e0f1a2b3c4d5e6f9f2c1d4e5a6b7c8d9e0f1a2b3c4d5e6f";

    /// What `key` signs for the archive of 0.2.0 on `platform`.
    fn signature(key: &SecretKey, platform: &str) -> String {
        let version = Version::new(0, 2, 0);
        key.sign(&signed_message(
            &version,
            platform,
            1000,
            DIGEST,
            Some(NOTES),
        ))
    }

    /// The feed of 0.2.0, which is built for one platform.
    fn feed(key: &SecretKey) -> Manifest {
        let archive = Asset {
            url: "Glint-0.2.0-macos-aarch64.tar.gz".into(),
            size: 1000,
            sha256: DIGEST.into(),
            signature: signature(key, MAC),
        };
        Manifest {
            version: "0.2.0".into(),
            notes_url: Some(NOTES.into()),
            platforms: BTreeMap::from([(MAC.into(), archive)]),
        }
    }

    #[test]
    fn a_feed_offers_only_a_newer_version_for_this_platform() {
        let key = SecretKey::generate().expect("key");
        // Through JSON, as the app reads it.
        let json = serde_json::to_string(&feed(&key)).expect("json");
        let feed = Manifest::parse(&json).expect("a feed");
        let release = Release {
            version: Version::new(0, 2, 0),
            notes_url: Some(NOTES.into()),
            url: "https://updates.example.com/glint/Glint-0.2.0-macos-aarch64.tar.gz".into(),
            size: 1000,
            sha256: DIGEST.into(),
        };
        for (platform, running, offered) in [
            (MAC, "0.1.0", Some(&release)),
            // A pre-release is older than its release.
            (MAC, "0.2.0-beta.1", Some(&release)),
            (MAC, "0.2.0", None),
            (MAC, "0.2.1", None),
            (MAC, "1.0.0", None),
            ("linux-x86_64", "0.1.0", None),
        ] {
            let current = Version::parse(running).expect(running);
            let found = feed.release_for(FEED, platform, &current, &key.public_key());
            let found = found.expect("signed");
            assert_eq!(found.as_ref(), offered, "{platform} {running}");
        }
    }

    /// Whoever holds the feed's host has no release key: nothing they change is taken.
    #[test]
    fn what_the_key_did_not_sign_is_refused() {
        const UNSIGNED: &str = "the signature does not match the release key";
        type Change<'a> = &'a dyn Fn(&mut Manifest);
        fn mac(feed: &mut Manifest) -> &mut Asset {
            feed.platforms.get_mut(MAC).expect("its archive")
        }
        let key = SecretKey::generate().expect("key");
        let foreign = signature(&SecretKey::generate().expect("another key"), MAC);
        let linux = signature(&key, "linux-x86_64");
        let mirror = "http://mirror.example.com/Glint.tar.gz";
        #[rustfmt::skip]
        let changes: [(&str, Change, &str); 11] = [
            ("an old archive as a new version", &|feed| feed.version = "0.3.0".into(), UNSIGNED),
            ("other notes", &|feed| feed.notes_url = Some("https://example.org".into()), UNSIGNED),
            ("other bytes", &|feed| mac(feed).sha256 = "0".repeat(64), UNSIGNED),
            ("another size", &|feed| mac(feed).size = 999, UNSIGNED),
            ("another platform's archive", &|feed| mac(feed).signature.clone_from(&linux), UNSIGNED),
            ("another key", &|feed| mac(feed).signature.clone_from(&foreign), UNSIGNED),
            ("no signature", &|feed| mac(feed).signature.clear(), UNSIGNED),
            ("words for a signature", &|feed| mac(feed).signature = "signed!".into(), "the signature is not base64"),
            ("not a digest", &|feed| mac(feed).sha256 = "xyz".into(), "the update feed's digest is not a SHA-256"),
            ("not a version", &|feed| feed.version = "next".into(), "the update feed names version \"next\""),
            ("plain http", &|feed| mac(feed).url = mirror.into(), "updates are fetched over https only"),
        ];
        for (what, change, why) in changes {
            let mut feed = feed(&key);
            change(&mut feed);
            let found = feed.release_for(FEED, MAC, &Version::new(0, 1, 0), &key.public_key());
            let refused = format!("{:#}", found.expect_err(what));
            assert!(refused.contains(why), "{what}: {refused}");
        }
        let page = Manifest::parse("<html>404</html>").expect_err("a page");
        assert_eq!(page.to_string(), "the update feed is not a valid manifest");
    }

    #[test]
    fn archives_come_from_https_or_this_machine() {
        for (url, ok) in [
            ("https://example.com/latest.json", true),
            ("http://127.0.0.1:8080/latest.json", true),
            ("http://localhost/latest.json", true),
            ("http://[::1]:9000/latest.json", true),
            ("http://example.com/latest.json", false),
            ("http://127.0.0.1.example.com/latest.json", false),
            ("http://localhost@example.com/latest.json", false),
            ("http://example.com:80@127.0.0.1/latest.json", true),
            ("file:///tmp/latest.json", false),
            ("ftp://example.com/latest.json", false),
        ] {
            assert_eq!(check_url(url).is_ok(), ok, "{url}");
        }
    }

    #[test]
    fn archive_urls_resolve_against_the_feed() {
        let query = "https://example.com/latest.json?channel=stable";
        let port = "http://127.0.0.1:4000/feed/latest.json";
        #[rustfmt::skip]
        let resolved = [
            (FEED, "a.tar.gz", "https://updates.example.com/glint/a.tar.gz"),
            (FEED, "0.2.0/a.tar.gz", "https://updates.example.com/glint/0.2.0/a.tar.gz"),
            (FEED, "/files/a.tar.gz", "https://updates.example.com/files/a.tar.gz"),
            (FEED, "https://cdn.example.com/a.tar.gz", "https://cdn.example.com/a.tar.gz"),
            (query, "a.tar.gz", "https://example.com/a.tar.gz"),
            ("https://example.com", "a.tar.gz", "https://example.com/a.tar.gz"),
            (port, "a.tar.gz", "http://127.0.0.1:4000/feed/a.tar.gz"),
        ];
        for (feed, reference, url) in resolved {
            assert_eq!(resolve(feed, reference).expect(url), url);
        }
        for (feed, reference, why) in [
            (FEED, "../a.tar.gz", "leaves the feed's folder"),
            (FEED, "", "an empty archive URL"),
            ("latest.json", "a.tar.gz", "has no scheme"),
        ] {
            let refused = resolve(feed, reference).expect_err(why).to_string();
            assert!(refused.contains(why), "{refused}");
        }
    }
}
