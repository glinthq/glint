//! Asking the feed for a newer version and downloading its archive.
//!
//! Both calls block (a few seconds for the feed, as long as the network needs
//! for the archive); the app runs them off the main thread and watches
//! [`Progress`].

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use ring::digest::{Context as Digest, SHA256};
use semver::Version;

use crate::feed::{self, Manifest, Release};
use crate::sign::PublicKey;

/// The feed is small; anything larger is not a feed.
const MAX_MANIFEST_SIZE: u64 = 1024 * 1024;

/// Where updates come from and whose signature they carry.
#[derive(Clone, Debug)]
pub struct Source {
    /// The feed's URL (`https://…/latest.json`).
    pub feed_url: String,
    /// The release key's public half.
    pub public_key: PublicKey,
    /// `User-Agent` of the requests (`Glint/0.1.0`).
    pub user_agent: String,
}

/// How far a download is; shared with the thread that shows it.
#[derive(Debug, Default)]
pub struct Progress {
    received: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    /// Bytes received so far.
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    /// Stops the download at its next chunk.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Whether [`Progress::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

fn agent(source: &Source, url: &str) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        // What the OS trusts, so a company's own root certificate works.
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        // An https feed never continues over http (a redirect is followed only
        // to https); http is for a feed on this machine.
        .https_only(feed::is_https(url))
        .user_agent(source.user_agent.as_str())
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        // A stalled download ends; a slow one goes on.
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build()
        .new_agent()
}

/// Asks the feed whether a version newer than `current` exists for this
/// platform. `None`: up to date.
pub fn check(source: &Source, current: &Version) -> Result<Option<Release>> {
    check_for(source, current, &crate::platform())
}

/// [`check`] for a named platform.
pub fn check_for(source: &Source, current: &Version, platform: &str) -> Result<Option<Release>> {
    feed::check_url(&source.feed_url)?;
    let text = agent(source, &source.feed_url)
        .get(&source.feed_url)
        // A CDN's stale copy would hide a new version.
        .header("Cache-Control", "no-cache")
        .call()
        .map_err(|error| describe(error, "the update feed"))?
        .body_mut()
        .with_config()
        .limit(MAX_MANIFEST_SIZE)
        .read_to_string()
        .map_err(|error| describe(error, "the update feed"))?;
    Manifest::parse(&text)?.release_for(&source.feed_url, platform, current, &source.public_key)
}

/// Downloads the release's archive into `dir` and returns its path. The file is
/// kept only when its size and SHA-256 are the ones the release key signed. An
/// archive already there (an earlier run) is used as it is.
pub fn download(
    source: &Source,
    release: &Release,
    dir: &Path,
    progress: &Progress,
) -> Result<PathBuf> {
    feed::check_url(&release.url)?;
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let name = crate::archive_name(&release.version, &crate::platform());
    let path = dir.join(&name);
    if let Ok((size, digest)) = digest_of(&path)
        && size == release.size
        && digest == release.sha256
    {
        progress.received.store(size, Ordering::Relaxed);
        return Ok(path);
    }
    let part = dir.join(format!("{name}.part"));
    let result = fetch_to(source, release, &part, progress);
    if result.is_err()
        && let Err(error) = std::fs::remove_file(&part)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", part);
    }
    result?;
    std::fs::rename(&part, &path)
        .with_context(|| format!("cannot move the download to {}", path.display()))?;
    Ok(path)
}

fn fetch_to(source: &Source, release: &Release, part: &Path, progress: &Progress) -> Result<()> {
    progress.received.store(0, Ordering::Relaxed);
    let mut response = agent(source, &release.url)
        .get(&release.url)
        .call()
        .map_err(|error| describe(error, "the update"))?;
    let mut reader = response
        .body_mut()
        .with_config()
        // One byte over the signed size is already not our archive.
        .limit(release.size + 1)
        .reader();
    let mut file =
        std::fs::File::create(part).with_context(|| format!("cannot write {}", part.display()))?;
    let mut digest = Digest::new(&SHA256);
    let mut received = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if progress.is_cancelled() {
            bail!("the download was cancelled");
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => bail!("the download stopped: {error}"),
        };
        received += read as u64;
        ensure!(
            received <= release.size,
            "the download is larger than the release ({} bytes)",
            release.size
        );
        digest.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .with_context(|| format!("cannot write {}", part.display()))?;
        progress.received.store(received, Ordering::Relaxed);
    }
    file.sync_all().ok();
    ensure!(
        received == release.size,
        "the download ended early ({received} of {} bytes)",
        release.size
    );
    ensure!(
        hex(digest.finish().as_ref()) == release.sha256,
        "the download is not the archive the release names (SHA-256 differs)"
    );
    Ok(())
}

/// A file's size and SHA-256 (lowercase hex).
pub fn digest_of(path: &Path) -> Result<(u64, String)> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut digest = Digest::new(&SHA256);
    let mut size = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        digest.update(&buffer[..read]);
    }
    Ok((size, hex(digest.finish().as_ref())))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").ok();
        text
    })
}

/// A network error in words a person can act on.
fn describe(error: ureq::Error, what: &str) -> anyhow::Error {
    use ureq::Error;
    match error {
        Error::StatusCode(404) => anyhow::anyhow!("{what} was not found on the server (404)"),
        Error::StatusCode(code) => anyhow::anyhow!("the server answered {code} for {what}"),
        Error::HostNotFound => anyhow::anyhow!("the update server was not found; are you online?"),
        Error::ConnectionFailed | Error::Io(_) => {
            anyhow::anyhow!("could not connect to the update server; are you online?")
        }
        Error::Timeout(_) => anyhow::anyhow!("the update server did not answer in time"),
        Error::BodyExceedsLimit(_) => anyhow::anyhow!("{what} is larger than it may be"),
        other => anyhow::anyhow!("could not fetch {what}: {other}"),
    }
}
