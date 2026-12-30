//! A stand-in for npm's registry and GitHub's releases, on this machine, as
//! far as Glint's downloads and `glint-store bump` ask them. Tests publish
//! through [`crate::glint::stand_in::GlintStandIn`], which is built on it.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use base64::Engine as _;
use glint_platform::num::saturate;

use super::Sources;

/// The checksum a published version comes with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checksum {
    /// The download's own.
    Right,
    /// One of other bytes.
    Wrong,
    /// None at all.
    Missing,
}

/// One npm version: its tarball and its integrity.
struct NpmVersion {
    version: String,
    tarball: Vec<u8>,
    integrity: Option<String>,
}

/// One GitHub release: its tag and its files.
struct Release {
    tag: String,
    assets: Vec<(String, Vec<u8>)>,
}

#[derive(Default)]
struct State {
    npm: HashMap<String, Vec<NpmVersion>>,
    releases: Vec<Release>,
    requests: Vec<String>,
    offline: bool,
}

/// Holds downloads half-way until released.
#[derive(Clone, Default)]
struct Hold {
    held: Arc<(Mutex<bool>, Condvar)>,
}

impl Hold {
    fn set(&self, held: bool) {
        let (lock, changed) = &*self.held;
        *lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = held;
        changed.notify_all();
    }

    fn wait(&self, stop: &AtomicBool) {
        let (lock, changed) = &*self.held;
        let mut held = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *held && !stop.load(Ordering::Relaxed) {
            held = changed
                .wait(held)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

/// The stand-in server. It stops when dropped.
pub struct StandIn {
    base: String,
    state: Arc<Mutex<State>>,
    hold: Hold,
    stop: Arc<AtomicBool>,
    port: u16,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl StandIn {
    /// Starts it on a free port of `127.0.0.1`.
    pub fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let base = format!("http://127.0.0.1:{port}");
        let state = Arc::new(Mutex::new(State::default()));
        let hold = Hold::default();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (state, hold, stop, base) =
                (state.clone(), hold.clone(), stop.clone(), base.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (state, hold, stop, base) =
                        (state.clone(), hold.clone(), stop.clone(), base.clone());
                    std::thread::spawn(move || serve(stream, &state, &hold, &stop, &base));
                }
            });
        }
        Ok(Self {
            base,
            state,
            hold,
            stop,
            port,
        })
    }

    /// The sources it stands in for.
    pub fn sources(&self) -> Sources {
        Sources {
            npm: format!("{}/npm", self.base),
            github: format!("{}/github", self.base),
        }
    }

    /// What was asked of it so far, in order: `GET /npm/prettier/latest`.
    pub fn requests(&self) -> Vec<String> {
        lock(&self.state).requests.clone()
    }

    /// From now on, every download stops half-way until [`Self::release`].
    pub fn hold_downloads(&self) {
        self.hold.set(true);
    }

    /// Lets the held downloads go on.
    pub fn release(&self) {
        self.hold.set(false);
    }

    /// Answers every request with `503 Service Unavailable` (`true`) or
    /// as before (`false`).
    pub fn set_offline(&self, offline: bool) {
        lock(&self.state).offline = offline;
    }
}

impl StandIn {
    /// Publishes an npm tarball as `version` of `package`, with `integrity` (none: the registry
    /// publishes none). Glint's extensions' stand-in publishes through here.
    pub(crate) fn add_npm(
        &self,
        package: &str,
        version: &str,
        tarball: Vec<u8>,
        integrity: Option<String>,
    ) {
        let mut state = lock(&self.state);
        let versions = state.npm.entry(package.to_string()).or_default();
        versions.retain(|v| v.version != version);
        versions.push(NpmVersion {
            version: version.to_string(),
            tarball,
            integrity,
        });
    }

    /// The size of the npm tarball of `package` at `version`, if published.
    pub(crate) fn npm_size(&self, package: &str, version: &str) -> Option<u64> {
        lock(&self.state)
            .npm
            .get(package)?
            .iter()
            .find(|v| v.version == version)
            .map(|v| v.tarball.len() as u64)
    }

    /// Adds `file` (its bytes) to the release `tag`, made the newest if it
    /// is new.
    pub(crate) fn add_release_file(&self, tag: &str, file: &str, bytes: Vec<u8>) {
        let mut state = lock(&self.state);
        if !state.releases.iter().any(|release| release.tag == tag) {
            state.releases.push(Release {
                tag: tag.to_string(),
                assets: Vec::new(),
            });
        }
        if let Some(release) = state.releases.iter_mut().find(|release| release.tag == tag) {
            release.assets.retain(|(name, _)| name != file);
            release.assets.push((file.to_string(), bytes));
        }
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.hold.set(false);
        // Wakes the accept loop so it sees the stop.
        TcpStream::connect(("127.0.0.1", self.port)).ok();
    }
}

pub(crate) fn integrity(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA512, bytes);
    format!(
        "sha512-{}",
        base64::engine::general_purpose::STANDARD.encode(digest.as_ref())
    )
}

pub(crate) fn sha256(bytes: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .to_vec()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A `.tar.gz` of `entries` (path, bytes), each a plain file.
pub(crate) fn tar_gz(entries: &[(String, &[u8])]) -> std::io::Result<Vec<u8>> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (path, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        // Not executable: the installer makes the program so.
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, path, *bytes)?;
    }
    tar.into_inner().and_then(|gz| gz.finish())
}

/// A zip archive of `files` (name, bytes; deflated).
pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, bytes) in files {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let packed = encoder
            .write_all(bytes)
            .and_then(|()| encoder.finish())
            .unwrap_or_default();
        let offset: u32 = saturate(out.len());
        let crc = crc32(bytes);
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend([20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
        out.extend(crc.to_le_bytes());
        out.extend(saturate::<u32>(packed.len()).to_le_bytes());
        out.extend(saturate::<u32>(bytes.len()).to_le_bytes());
        out.extend(saturate::<u16>(name.len()).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(&packed);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend([20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
        central.extend(crc.to_le_bytes());
        central.extend(saturate::<u32>(packed.len()).to_le_bytes());
        central.extend(saturate::<u32>(bytes.len()).to_le_bytes());
        central.extend(saturate::<u16>(name.len()).to_le_bytes());
        central.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start: u32 = saturate(out.len());
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend(saturate::<u16>(files.len()).to_le_bytes());
    out.extend(saturate::<u16>(files.len()).to_le_bytes());
    out.extend(saturate::<u32>(central.len()).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// What one request gets.
enum Answer {
    Json(String),
    /// `302 Found` to this address.
    Redirect(String),
    /// A download: held half-way when downloads are.
    Bytes(Vec<u8>),
    /// A small file that is never held (a `.sha256`).
    Small(Vec<u8>),
    NotFound,
    Unavailable,
}

/// npm's manifest of one version of `package`.
fn npm_json(base: &str, package: &str, version: &NpmVersion) -> String {
    let short = package.rsplit('/').next().unwrap_or(package);
    let mut dist = serde_json::json!({
        "tarball": format!("{base}/npm/{package}/-/{short}-{}.tgz", version.version),
        "shasum": "0000000000000000000000000000000000000000",
    });
    if let Some(integrity) = &version.integrity {
        dist["integrity"] = integrity.clone().into();
    }
    serde_json::json!({
        "name": package,
        "version": version.version,
        "dist": dist,
    })
    .to_string()
}

fn answer(method: &str, path: &str, state: &Mutex<State>, base: &str) -> Answer {
    let mut state = lock(state);
    state.requests.push(format!("{method} {path}"));
    if state.offline {
        return Answer::Unavailable;
    }
    if let Some(rest) = path.strip_prefix("/npm/") {
        if let Some(package) = rest.strip_suffix("/latest") {
            let newest = state.npm.get(package).and_then(|versions| {
                versions.iter().max_by(|a, b| {
                    match (
                        semver::Version::parse(&a.version),
                        semver::Version::parse(&b.version),
                    ) {
                        (Ok(a), Ok(b)) => a.cmp(&b),
                        _ => a.version.cmp(&b.version),
                    }
                })
            });
            let Some(newest) = newest else {
                return Answer::NotFound;
            };
            return Answer::Json(npm_json(base, package, newest));
        }
        // One version's manifest: `<package>/<version>`.
        if !rest.contains("/-/")
            && let Some((package, version)) = rest.rsplit_once('/')
            && let Some(found) = state
                .npm
                .get(package)
                .and_then(|versions| versions.iter().find(|v| v.version == version))
        {
            return Answer::Json(npm_json(base, package, found));
        }
        if let Some((package, file)) = rest.split_once("/-/") {
            let short = package.rsplit('/').next().unwrap_or(package);
            return state
                .npm
                .get(package)
                .and_then(|versions| {
                    versions
                        .iter()
                        .find(|v| file == format!("{short}-{}.tgz", v.version))
                })
                .map_or(Answer::NotFound, |v| Answer::Bytes(v.tarball.clone()));
        }
    }
    // GitHub's web pages: `/<owner>/<repo>/releases/latest` redirects to the
    // newest tag, `/<owner>/<repo>/releases/download/<tag>/<file>` is a file.
    if let Some(rest) = path.strip_prefix("/github/") {
        if let Some(repository) = rest.strip_suffix("/releases/latest") {
            return match state.releases.last() {
                Some(release) => Answer::Redirect(format!(
                    "{base}/github/{repository}/releases/tag/{}",
                    release.tag
                )),
                None => Answer::NotFound,
            };
        }
        if let Some((_, rest)) = rest.split_once("/releases/download/")
            && let Some((tag, name)) = rest.split_once('/')
        {
            let found = state
                .releases
                .iter()
                .find(|release| release.tag == tag)
                .and_then(|release| release.assets.iter().find(|(n, _)| n == name));
            return match found {
                Some((name, bytes)) if name.ends_with(".sha256") => Answer::Small(bytes.clone()),
                Some((_, bytes)) => Answer::Bytes(bytes.clone()),
                None => Answer::NotFound,
            };
        }
    }
    Answer::NotFound
}

fn serve(stream: TcpStream, state: &Mutex<State>, hold: &Hold, stop: &AtomicBool, base: &str) {
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    // The headers: only a range of the first byte is taken (a size asked
    // for), the others are dropped.
    let mut first_byte = false;
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(0) | Err(_) => break,
            Ok(_) if header == "\r\n" || header == "\n" => break,
            Ok(_) => {
                let header = header.to_ascii_lowercase();
                if header.starts_with("range:") && header.contains("bytes=0-0") {
                    first_byte = true;
                }
            }
        }
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return;
    };
    let answer = answer(method, path, state, base);
    let mut extra = String::new();
    let (status, kind, body, held) = match answer {
        Answer::Json(text) => ("200 OK", "application/json", text.into_bytes(), false),
        Answer::Redirect(to) => {
            extra = format!("Location: {to}\r\n");
            ("302 Found", "text/plain", Vec::new(), false)
        }
        Answer::Bytes(bytes) | Answer::Small(bytes) if first_byte && !bytes.is_empty() => {
            extra = format!("Content-Range: bytes 0-0/{}\r\n", bytes.len());
            (
                "206 Partial Content",
                "application/octet-stream",
                bytes[..1].to_vec(),
                false,
            )
        }
        Answer::Bytes(bytes) => ("200 OK", "application/octet-stream", bytes, true),
        Answer::Small(bytes) => ("200 OK", "text/plain", bytes, false),
        Answer::NotFound => ("404 Not Found", "text/plain", b"not found".to_vec(), false),
        Answer::Unavailable => (
            "503 Service Unavailable",
            "text/plain",
            b"unavailable".to_vec(),
            false,
        ),
    };
    let mut stream = stream;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(head.as_bytes()).is_err() || method == "HEAD" {
        return;
    }
    if held {
        let half = body.len() / 2;
        if stream.write_all(&body[..half]).is_err() || stream.flush().is_err() {
            return;
        }
        hold.wait(stop);
        stream.write_all(&body[half..]).ok();
    } else {
        stream.write_all(&body).ok();
    }
    stream.flush().ok();
}
