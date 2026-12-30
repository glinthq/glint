//! Downloading an agent's build from the ACP registry: over `https://` (see [`crate::http`]), its
//! SHA-256 checked where the registry lists one, unpacked into `<cache>/agents/<id>/<version>/`.
//!
//! The archive is written and unpacked in a temporary folder beside the
//! agents' and moved into place only once it is whole and checked, so a
//! half-finished download never runs, and a failed or stopped one leaves
//! nothing. Every entry of an archive is checked: nothing is written outside
//! its folder, and no link points out of it.
//!
//! Two chats that start the same agent share one download ([`start`]). A
//! version's folder is held while a chat runs from it ([`hold`]), and an older
//! version, or a removed agent, goes when the last chat that runs it ends.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use ring::digest::{Context as Digest, SHA256};

use crate::http::{self, Patience};
use crate::process::Signal;
pub use crate::registry::{Build, Format};

/// The largest download (a build is a few hundred MB at most).
pub const MAX_DOWNLOAD: u64 = 2 * 1024 * 1024 * 1024;

/// Longer than this without a byte is a stalled download.
pub const STALL: Duration = Duration::from_secs(60);

/// The most an archive may unpack to (a guard against an archive that
/// unpacks to far more than it weighs).
const MAX_UNPACKED: u64 = 8 * 1024 * 1024 * 1024;

/// The limits of one download (the tests give smaller ones).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub max_download: u64,
    pub stall: Duration,
}

/// How a download ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The build is in this folder.
    Done(PathBuf),
    /// Why it did not work (a sentence for the card under the field).
    Failed(String),
    /// [`Download::stop`].
    Stopped,
}

struct Shared {
    received: AtomicU64,
    /// The size the server gave (0: unknown).
    total: AtomicU64,
    stop: AtomicBool,
    outcome: Mutex<Option<Outcome>>,
    /// The chats that wait for it.
    signals: Mutex<Vec<Arc<Signal>>>,
}

impl Shared {
    fn new(signal: Arc<Signal>) -> Self {
        Self {
            received: AtomicU64::new(0),
            total: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            outcome: Mutex::new(None),
            signals: Mutex::new(vec![signal]),
        }
    }

    fn notify(&self) {
        for signal in self
            .signals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            signal.notify();
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.outcome
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn end(&self, outcome: Outcome) {
        *self.outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
        self.notify();
    }
}

/// A download of one agent's build, shared by the chats that start it.
pub struct Download {
    shared: Arc<Shared>,
}

impl Download {
    /// Bytes received, and the size when the server gave one.
    pub fn progress(&self) -> (u64, Option<u64>) {
        let total = self.shared.total.load(Ordering::Relaxed);
        (
            self.shared.received.load(Ordering::Relaxed),
            (total > 0).then_some(total),
        )
    }

    /// Ends the download at its next chunk; it leaves nothing behind.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    /// How it ended, once it has.
    pub fn outcome(&self) -> Option<Outcome> {
        self.shared.outcome()
    }
}

/// The downloads under way, by the folder they fill.
static RUNNING: Mutex<Vec<(PathBuf, Weak<Shared>)>> = Mutex::new(Vec::new());

/// Downloads `build`, the agent `id`'s at `version`, into
/// `<cache>/<id>/<version>/` (`cache` is `<cache>/agents`) on a thread of its
/// own; `signal` wakes the chat as it goes. A download of the same folder
/// under way is shared; a build already there is done at once.
pub fn start(
    cache: &Path,
    id: &str,
    version: &str,
    build: &Build,
    signal: Arc<Signal>,
) -> Download {
    start_with(
        cache,
        id,
        version,
        build,
        signal,
        Limits {
            max_download: MAX_DOWNLOAD,
            stall: STALL,
        },
    )
}

/// [`start`] with its limits.
pub(crate) fn start_with(
    cache: &Path,
    id: &str,
    version: &str,
    build: &Build,
    signal: Arc<Signal>,
    limits: Limits,
) -> Download {
    let dest = cache.join(id).join(version);
    if dest.join(&build.cmd).is_file() {
        let shared = Arc::new(Shared::new(signal));
        shared.end(Outcome::Done(dest));
        return Download { shared };
    }
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    running.retain(|(_, shared)| shared.strong_count() > 0);
    // The one that runs, not a stopped or ended one still held by a chat (a
    // stopped one's worker may not have noticed yet).
    let under_way = running
        .iter()
        .filter(|(folder, _)| *folder == dest)
        .find_map(|(_, shared)| {
            shared
                .upgrade()
                .filter(|shared| shared.outcome().is_none() && !shared.stop.load(Ordering::Relaxed))
        });
    if let Some(shared) = under_way {
        shared
            .signals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(signal);
        return Download { shared };
    }
    let shared = Arc::new(Shared::new(signal));
    running.push((dest.clone(), Arc::downgrade(&shared)));
    drop(running);
    let worker = shared.clone();
    let (cache, build) = (cache.to_path_buf(), build.clone());
    let spawned = std::thread::Builder::new()
        .name("glint-agent-download".into())
        .spawn(move || {
            let outcome = run(&cache, &dest, &build, &worker, limits);
            worker.end(outcome);
        });
    if let Err(error) = spawned {
        shared.end(Outcome::Failed(format!(
            "could not start the download: {error}"
        )));
    }
    Download { shared }
}

/// Why a step stopped.
enum Halt {
    Stopped,
    Failed(String),
}

impl From<io::Error> for Halt {
    fn from(error: io::Error) -> Self {
        Halt::Failed(error.to_string())
    }
}

fn run(cache: &Path, dest: &Path, build: &Build, shared: &Shared, limits: Limits) -> Outcome {
    let temp = match temporary(cache) {
        Ok(temp) => temp,
        Err(error) => {
            return Outcome::Failed(format!("could not write in {}: {error}", cache.display()));
        }
    };
    let result = (|| -> Result<(), Halt> {
        let archive = temp.join("archive");
        fetch(build, &archive, shared, limits)?;
        let unpacked = temp.join("unpacked");
        unpack(&archive, build, &unpacked)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        // A folder of this version without its program (a cache cleaner, a
        // layout changed at the same version) is not the build: it goes,
        // unless a chat still runs from it.
        if dest.exists() && !dest.join(&build.cmd).is_file() {
            if is_held(dest) {
                return Err(Halt::Failed(
                    "an earlier copy of this version is still running: close its chats and try again"
                        .into(),
                ));
            }
            // Only this version's folder: its agent's stays for the rename.
            fs::remove_dir_all(dest)?;
        }
        match fs::rename(&unpacked, dest) {
            Ok(()) => Ok(()),
            // Another run got there first: its copy is as good.
            Err(_) if dest.join(&build.cmd).is_file() => Ok(()),
            Err(error) => Err(Halt::Failed(format!(
                "could not put the build in place ({}): {error}",
                dest.display()
            ))),
        }
    })();
    if let Err(error) = fs::remove_dir_all(&temp)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", temp);
    }
    match result {
        Ok(()) => Outcome::Done(dest.to_path_buf()),
        Err(Halt::Stopped) => Outcome::Stopped,
        Err(Halt::Failed(why)) => Outcome::Failed(why),
    }
}

/// How long a download's temporary folder may go untouched before it is
/// taken for a crash's leftover (a live one writes at least every minute).
const LEFTOVER: Duration = Duration::from_secs(60 * 60);

/// Removes what downloads cut short by a crash or a forced quit left in
/// `cache`: another run's temporary folders untouched for an hour.
fn sweep(cache: &Path) {
    let ours = format!(".download-{}-", std::process::id());
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(".download-") || name.starts_with(&ours) {
            continue;
        }
        let folder = entry.path();
        let touched = fs::metadata(folder.join("archive"))
            .or_else(|_| fs::metadata(&folder))
            .and_then(|meta| meta.modified());
        let old = touched
            .ok()
            .and_then(|touched| touched.elapsed().ok())
            .is_some_and(|age| age >= LEFTOVER);
        if old
            && let Err(error) = fs::remove_dir_all(&folder)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", folder);
        }
    }
}

/// A new temporary folder in `cache`.
fn temporary(cache: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(cache)?;
    sweep(cache);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = cache.join(format!(".download-{}-{n}", std::process::id()));
        match fs::create_dir(&temp) {
            Ok(()) => return Ok(temp),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

fn fetch(build: &Build, to: &Path, shared: &Shared, limits: Limits) -> Result<(), Halt> {
    let what = "the build";
    let mut response = http::get(
        &build.archive,
        what,
        Patience {
            total: None,
            per_read: limits.stall,
        },
    )
    .map_err(|error| Halt::Failed(error.to_string()))?;
    let too_large = || {
        Halt::Failed(format!(
            "the download is larger than {} MB",
            limits.max_download / (1024 * 1024)
        ))
    };
    let total = response
        .headers()
        .get("content-length")
        .and_then(|length| length.to_str().ok()?.parse::<u64>().ok());
    if total.is_some_and(|total| total > limits.max_download) {
        return Err(too_large());
    }
    shared.total.store(total.unwrap_or(0), Ordering::Relaxed);
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(limits.max_download.saturating_add(1))
        .reader();
    let mut file = File::create(to)?;
    let mut digest = Digest::new(&SHA256);
    let mut received = 0u64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return Err(Halt::Stopped);
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if shared.stop.load(Ordering::Relaxed) => {
                log::debug!("agent download stopped: {error}");
                return Err(Halt::Stopped);
            }
            Err(error) if stalled(&error) => {
                return Err(Halt::Failed("the download stalled".into()));
            }
            Err(error) if error.to_string().contains("limit") => return Err(too_large()),
            Err(error) => return Err(Halt::Failed(format!("the download stopped: {error}"))),
        };
        received += read as u64;
        if received > limits.max_download {
            return Err(too_large());
        }
        digest.update(&buffer[..read]);
        file.write_all(&buffer[..read])?;
        shared.received.store(received, Ordering::Relaxed);
        shared.notify();
    }
    file.flush()?;
    if let Some(expected) = &build.sha256
        && hex(digest.finish().as_ref()) != *expected
    {
        return Err(Halt::Failed(
            "the download does not match the checksum the registry lists".into(),
        ));
    }
    Ok(())
}

fn stalled(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::TimedOut
        || error.kind() == io::ErrorKind::WouldBlock
        || error.to_string().to_ascii_lowercase().contains("timeout")
        || error.to_string().to_ascii_lowercase().contains("timed out")
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").ok();
        text
    })
}

// ----- unpacking -----

/// What the file is, by its first bytes, checked against what its address
/// said.
fn sniff(archive: &Path, said: Format) -> Result<Format, Halt> {
    let mut start = [0u8; 4];
    let read = File::open(archive)?.read(&mut start)?;
    let start = &start[..read];
    let found = if start.starts_with(&[0x1f, 0x8b]) {
        Format::TarGz
    } else if start.starts_with(b"PK\x03\x04") || start.starts_with(b"PK\x05\x06") {
        Format::Zip
    } else if start.starts_with(b"BZh") {
        Format::Unsupported("tar.bz2")
    } else {
        Format::Raw
    };
    match (said, found) {
        (Format::Unsupported(format), _) | (_, Format::Unsupported(format)) => Err(Halt::Failed(
            format!("Glint cannot unpack .{format} archives yet"),
        )),
        // An address without an ending may still be an archive.
        (Format::Raw, found) => Ok(found),
        (said, found) if said == found => Ok(said),
        (Format::Zip, _) => Err(Halt::Failed("the build is not a .zip archive".into())),
        _ => Err(Halt::Failed("the build is not a .tar.gz archive".into())),
    }
}

fn unpack(archive: &Path, build: &Build, dest: &Path) -> Result<(), Halt> {
    fs::create_dir_all(dest)?;
    match sniff(archive, build.format())? {
        Format::TarGz => untar(archive, dest)?,
        Format::Zip => unzip(archive, dest)?,
        Format::Raw => {
            let program = dest.join(&build.cmd);
            if let Some(parent) = program.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(archive, &program)?;
        }
        Format::Unsupported(format) => {
            return Err(Halt::Failed(format!(
                "Glint cannot unpack .{format} archives yet"
            )));
        }
    }
    let program = dest.join(&build.cmd);
    if !program.is_file() {
        return Err(Halt::Failed(format!("the build has no {}", build.cmd)));
    }
    executable(&program)?;
    Ok(())
}

/// Whether an archive's entry stays in its folder: relative, no `..`.
fn inside(path: &Path) -> bool {
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// Whether a link's `target` keeps it in the folder: relative and without
/// `..`, so it points at or below the link's own folder. Checking a `..`
/// target by its words is not enough: through other links (`d/up` → `..`,
/// `l` → `d/up/..`) a chain climbs out while each link looks inside, and a
/// file written through it lands outside. A link without `..` only goes down,
/// and so does any chain of them. (An app bundle's `Versions/Current` → `A`
/// is such a link.)
fn link_target_ok(target: &Path) -> bool {
    target.components().next().is_some()
        && target
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// The folder an entry is written into, created, and checked to be in `dest`
/// as the file system has it (links included): nothing is written through a
/// link that leaves the folder.
fn real_parent(dest_real: &Path, out: &Path, path: &Path) -> Result<(), Halt> {
    let parent = out.parent().unwrap_or(out);
    fs::create_dir_all(parent)?;
    let real = fs::canonicalize(parent)?;
    if !real.starts_with(dest_real) {
        return Err(outside(path));
    }
    // A link where the file goes is not written through.
    if fs::symlink_metadata(out).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(outside(path));
    }
    Ok(())
}

fn outside(path: &Path) -> Halt {
    Halt::Failed(format!(
        "the build has an entry outside its folder ({})",
        path.display()
    ))
}

fn untar(archive: &Path, dest: &Path) -> Result<(), Halt> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    tar.set_preserve_permissions(true);
    tar.set_overwrite(true);
    let dest_real = fs::canonicalize(dest)?;
    let mut unpacked = 0u64;
    let not_tar =
        |error: io::Error| Halt::Failed(format!("the build is not a .tar.gz archive: {error}"));
    for entry in tar.entries().map_err(not_tar)? {
        let mut entry = entry.map_err(not_tar)?;
        let path = entry.path().map_err(not_tar)?.into_owned();
        if !inside(&path) {
            return Err(outside(&path));
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            let target = entry
                .link_name()
                .map_err(not_tar)?
                .ok_or_else(|| outside(&path))?
                .into_owned();
            let stays = if kind.is_symlink() {
                link_target_ok(&target)
            } else {
                inside(&target)
            };
            if !stays {
                return Err(Halt::Failed(format!(
                    "the build has a link out of its folder ({})",
                    path.display()
                )));
            }
            // Windows makes a link of the wrong kind for a folder, which does
            // not open: a build's links are left out there, as in a `.zip`.
            #[cfg(not(unix))]
            if kind.is_symlink() {
                log::debug!("agent build: skipped the link {}", path.display());
                continue;
            }
        } else if kind.is_dir() {
            // Made here, writable by its owner: a read-only folder listed
            // before its files would keep them out, and keep the folder from
            // being removed later.
            let out = dest.join(&path);
            fs::create_dir_all(&out)?;
            if !fs::canonicalize(&out)?.starts_with(&dest_real) {
                return Err(outside(&path));
            }
            continue;
        } else if !(kind.is_file() || kind.is_gnu_sparse()) {
            // Devices and pipes are nothing an agent needs.
            log::debug!("agent build: skipped {}", path.display());
            continue;
        }
        unpacked = unpacked.saturating_add(entry.size());
        if unpacked > MAX_UNPACKED {
            return Err(Halt::Failed("the build unpacks to more than 8 GB".into()));
        }
        let written = entry.unpack_in(dest).map_err(|error| {
            Halt::Failed(format!("could not unpack {}: {error}", path.display()))
        })?;
        if !written {
            return Err(outside(&path));
        }
    }
    Ok(())
}

fn unzip(archive: &Path, dest: &Path) -> Result<(), Halt> {
    let not_zip = |error: zip::result::ZipError| {
        Halt::Failed(format!("the build is not a .zip archive: {error}"))
    };
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(not_zip)?;
    let dest_real = fs::canonicalize(dest)?;
    let mut unpacked = 0u64;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(not_zip)?;
        let raw = PathBuf::from(file.name().map_err(not_zip)?.as_ref());
        let Some(path) = file.enclosed_name().filter(|_| inside(&raw)) else {
            return Err(outside(&raw));
        };
        let out = dest.join(&path);
        if file.is_dir() {
            fs::create_dir_all(&out)?;
            if !fs::canonicalize(&out)?.starts_with(&dest_real) {
                return Err(outside(&path));
            }
            continue;
        }
        real_parent(&dest_real, &out, &path)?;
        if file.is_symlink() {
            let mut target = String::new();
            file.by_ref().take(4096).read_to_string(&mut target)?;
            if !link_target_ok(Path::new(&target)) {
                return Err(Halt::Failed(format!(
                    "the build has a link out of its folder ({})",
                    path.display()
                )));
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &out)?;
            #[cfg(not(unix))]
            log::debug!("agent build: skipped the link {}", path.display());
            continue;
        }
        let room = MAX_UNPACKED.saturating_sub(unpacked);
        let mut writer = File::create(&out)?;
        let written = io::copy(&mut file.by_ref().take(room.saturating_add(1)), &mut writer)?;
        unpacked += written;
        if unpacked > MAX_UNPACKED {
            return Err(Halt::Failed("the build unpacks to more than 8 GB".into()));
        }
        #[cfg(unix)]
        if let Some(mode) = file.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

/// Makes `program` runnable (on Windows every file is).
fn executable(program: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(program)?.permissions().mode();
        fs::set_permissions(program, fs::Permissions::from_mode(mode | 0o755))?;
    }
    #[cfg(not(unix))]
    let _ = program;
    Ok(())
}

// ----- versions in use -----

/// The version folders chats run from, and how many chats each.
static HELD: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

/// The folders to remove once no chat runs from them.
static DOOMED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// A chat runs from a version's folder while this lives.
#[derive(Debug)]
pub struct Hold {
    folder: PathBuf,
}

/// Marks `folder` (`<cache>/agents/<id>/<version>`) as run from until the
/// [`Hold`] is dropped.
pub fn hold(folder: &Path) -> Hold {
    // Run again (the agent added back, an older version listed again): no
    // longer to be removed.
    DOOMED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|doomed| doomed != folder);
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    match held.iter_mut().find(|(known, _)| known == folder) {
        Some((_, count)) => *count += 1,
        None => held.push((folder.to_path_buf(), 1)),
    }
    Hold {
        folder: folder.to_path_buf(),
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let free = {
            let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
            let free = match held.iter_mut().find(|(known, _)| *known == self.folder) {
                Some((_, count)) => {
                    *count = count.saturating_sub(1);
                    *count == 0
                }
                None => true,
            };
            held.retain(|(_, count)| *count > 0);
            free
        };
        if !free {
            return;
        }
        let doomed = {
            let mut doomed = DOOMED.lock().unwrap_or_else(PoisonError::into_inner);
            let was = doomed.contains(&self.folder);
            doomed.retain(|folder| *folder != self.folder);
            was
        };
        if doomed {
            remove_now(&self.folder);
        }
    }
}

fn is_held(folder: &Path) -> bool {
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|(known, _)| known == folder)
}

/// Removes a version's folder, and its agent's folder once it is empty, on a
/// thread of its own: a build is hundreds of MB, and a [`Hold`] is dropped
/// wherever its chat is (the UI thread too).
fn remove_now(folder: &Path) {
    let folder = folder.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("glint-agent-remove".into())
        .spawn({
            let folder = folder.clone();
            move || remove_folder(&folder)
        });
    if spawned.is_err() {
        remove_folder(&folder);
    }
}

/// [`remove_now`]'s work, on the calling thread.
fn remove_folder(folder: &Path) {
    if let Err(error) = fs::remove_dir_all(folder)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!(
            "agent build: could not remove {}: {error}",
            folder.display()
        );
    }
    if let Some(agent) = folder.parent() {
        // Only an empty one goes.
        if let Err(error) = fs::remove_dir(agent)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", agent);
        }
    }
}

/// Removes `folder` now, or once no chat runs from it.
fn remove_when_free(folder: &Path) {
    if is_held(folder) {
        let mut doomed = DOOMED.lock().unwrap_or_else(PoisonError::into_inner);
        if !doomed.iter().any(|known| known == folder) {
            doomed.push(folder.to_path_buf());
        }
    } else {
        remove_now(folder);
    }
}

fn versions(cache: &Path, id: &str) -> Vec<PathBuf> {
    // Only an agent id names a folder here: `..`, a path or nothing at all
    // would reach the cache itself, or what is outside it.
    if !crate::registry::is_agent_id(id) {
        return Vec::new();
    }
    fs::read_dir(cache.join(id))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

/// Removes the agent `id`'s versions other than `keep`, each once no chat
/// runs from it.
pub fn remove_older(cache: &Path, id: &str, keep: &str) {
    for folder in versions(cache, id) {
        if folder.file_name() != Some(std::ffi::OsStr::new(keep)) {
            remove_when_free(&folder);
        }
    }
}

/// Removes everything Glint downloaded for the agent `id`, each version once
/// no chat runs from it (on a thread of its own).
pub fn remove_agent(cache: &Path, id: &str) {
    for folder in versions(cache, id) {
        remove_when_free(&folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;
    use crate::test_server::{Gate, Reply, Server};
    use glint_platform::timing::HANG_GUARD;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    const PROGRAM: &[u8] = b"#!/bin/sh\n";

    /// What an archive holds at a path: a file with its mode, a folder with its mode, or a link
    /// with its target.
    #[derive(Clone, Copy)]
    enum Entry {
        File(u32, &'static [u8]),
        Dir(u32),
        Link(&'static str),
    }

    /// A `.tar.gz` holding `entries`.
    fn tar_gz(entries: &[(&str, Entry)]) -> Vec<u8> {
        let level = flate2::Compression::fast();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), level));
        for (path, entry) in entries {
            let (kind, mode, bytes, target): (_, _, &[u8], _) = match *entry {
                Entry::File(mode, bytes) => (tar::EntryType::Regular, mode, bytes, ""),
                Entry::Dir(mode) => (tar::EntryType::Directory, mode, b"", ""),
                Entry::Link(target) => (tar::EntryType::Symlink, 0o777, b"", target),
            };
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(bytes.len() as u64);
            header.set_mode(mode);
            // Written by hand, so a test can name a path `tar` would refuse.
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            header.as_old_mut().linkname[..target.len()].copy_from_slice(target.as_bytes());
            header.set_cksum();
            builder.append(&header, bytes).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    /// A `.zip` holding `entries`.
    fn zip(entries: &[(&str, Entry)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (path, entry) in entries {
            match *entry {
                Entry::File(mode, bytes) => {
                    let options = options.unix_permissions(mode);
                    writer.start_file(*path, options).unwrap();
                    writer.write_all(bytes).unwrap();
                }
                Entry::Dir(_) => writer.add_directory(*path, options).unwrap(),
                Entry::Link(target) => writer.add_symlink(*path, target, options).unwrap(),
            }
        }
        writer.finish().unwrap().into_inner()
    }

    /// The build at `archive`, `bytes`, whose program is `cmd`.
    fn build(archive: String, bytes: &[u8], cmd: &str) -> Build {
        Build {
            archive,
            sha256: Some(hex(ring::digest::digest(&SHA256, bytes).as_ref())),
            cmd: cmd.into(),
            args: vec!["acp".into()],
            env: Default::default(),
        }
    }

    /// A server that has `bytes` at any address.
    fn serving(bytes: &[u8]) -> Server {
        let bytes = bytes.to_vec();
        Server::start(move |_| Reply::ok(bytes.clone()))
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + HANG_GUARD;
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn ended(download: &Download) -> Outcome {
        until("the download ends", || download.outcome().is_some());
        download.outcome().unwrap()
    }

    /// The names in `folder`: the agents, and what a download left behind.
    fn names(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    fn runs(program: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(program).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        program.is_file()
    }

    /// A build is downloaded, checked against the checksum listed for it if there is one, and
    /// unpacked whole from a `.tar.gz`, a `.zip` or a plain program, its `cmd` made to run. An
    /// empty folder is kept, and one that is read-only takes its files and can be removed later.
    #[test]
    fn a_build_is_unpacked_whole() {
        let tgz = tar_gz(&[
            ("dist/", Entry::Dir(0o555)),
            ("dist/agent", Entry::File(0o755, PROGRAM)),
            ("README", Entry::File(0o644, b"hi")),
        ]);
        let zipped = zip(&[
            ("share/empty/", Entry::Dir(0o755)),
            ("bin/agent", Entry::File(0o644, PROGRAM)),
        ]);
        let root = Folder::new("install-unpack");
        // The first download makes the folder of all agents.
        let cache = root.join("agents");
        let there = cache.join("x");
        for (version, at, bytes, cmd) in [
            ("1.0.0", "/a.tar.gz", tgz, "dist/agent"),
            ("2.0.0", "/b.zip", zipped, "bin/agent"),
            ("3.0.0", "/c-linux-arm64", PROGRAM.to_vec(), "c-linux-arm64"),
        ] {
            let server = serving(&bytes);
            let mut build = build(server.url(at), &bytes, &format!("./{cmd}"));
            if version == "3.0.0" {
                build.sha256 = None;
            }
            let download = start(&cache, "x", version, &build, Signal::new());
            let folder = there.join(version);
            assert_eq!(ended(&download), Outcome::Done(folder.clone()), "{at}");
            assert!(runs(&folder.join(cmd)), "{at}: {cmd} runs");
            let size = bytes.len() as u64;
            assert_eq!(download.progress(), (size, Some(size)), "{at}");
        }
        assert_eq!(std::fs::read(there.join("1.0.0/README")).unwrap(), b"hi");
        assert!(there.join("2.0.0/share/empty").is_dir());
        assert_eq!(names(&cache), ["x"], "no temporary folder stays");
        remove_agent(&cache, "x");
        until("the agent goes", || !there.exists());
    }

    /// A download that fails says why, and one that fails or is stopped leaves nothing.
    #[test]
    fn a_failed_download_leaves_nothing() {
        const LIMIT: usize = 1024 * 1024;
        let agent = tar_gz(&[("agent", Entry::File(0o755, PROGRAM))]);
        let bare = tar_gz(&[("README", Entry::File(0o644, b"hi"))]);
        let large = vec![7; LIMIT + 1];
        let never = Gate::default();
        let larger = "the download is larger than 1 MB";
        // How long a download may stand still, not a hang guard: long enough for a busy machine
        // to send the answer's head, which comes before a download can stall.
        let short = Duration::from_millis(500);
        #[rustfmt::skip]
        let rows = [
            ("/a.zip", Reply::ok(agent.clone()), HANG_GUARD, "the build is not a .zip archive"),
            ("/a.tar.gz", Reply::ok(bare), HANG_GUARD, "the build has no ./agent"),
            ("/large", Reply::ok(large.clone()), HANG_GUARD, larger),
            ("/large", Reply::ok(large).unannounced(), HANG_GUARD, larger),
            ("/stalls", Reply::ok(agent.clone()).held(9, &never), short, "the download stalled"),
        ];
        let cache = Folder::new("install-failed");
        for (at, reply, stall, why) in rows {
            let limits = Limits {
                max_download: LIMIT as u64,
                stall,
            };
            let bytes = reply.body.clone();
            let reply = Mutex::new(Some(reply));
            let server = Server::start(move |_| reply.lock().unwrap().take().expect("asked once"));
            let build = build(server.url(at), &bytes, "./agent");
            let download = start_with(&cache, "x", "1.0.0", &build, Signal::new(), limits);
            assert_eq!(ended(&download), Outcome::Failed(why.into()), "{at}");
            assert_eq!(names(&cache), [""; 0], "{at}");
        }

        let server = serving(&agent);
        let other = build(server.url("/a.tar.gz"), b"other bytes", "./agent");
        let download = start(&cache, "x", "1.0.0", &other, Signal::new());
        let why = "the download does not match the checksum the registry lists";
        assert_eq!(ended(&download), Outcome::Failed(why.into()));
        assert_eq!(names(&cache), [""; 0]);
    }

    /// Two chats that start the same agent share a download, also after one that failed for both. A
    /// chat that starts it after a Stop does not get the stopped one, though that still waits for
    /// its server.
    #[test]
    fn two_chats_share_a_download() {
        let bytes = tar_gz(&[("agent", Entry::File(0o755, PROGRAM))]);
        let served = bytes.clone();
        let gates: [Gate; 3] = Default::default();
        let [refuses, goes_on, gives] = gates.clone();
        let asked = AtomicUsize::new(0);
        let server = Server::start(move |_| match asked.fetch_add(1, Ordering::SeqCst) {
            0 => {
                refuses.pass();
                Reply::status(503)
            }
            1 => Reply::ok(served.clone()).held(10, &goes_on),
            _ => {
                gives.pass();
                Reply::ok(served.clone())
            }
        });
        let cache = Folder::new("install-shared");
        let wanted = build(server.url("/a.tar.gz"), &bytes, "./agent");
        let press = || start(&cache, "x", "1.0.0", &wanted, Signal::new());

        let refused = [press(), press()];
        gates[0].open();
        for download in &refused {
            assert!(matches!(ended(download), Outcome::Failed(_)));
        }
        // Both keep their cards, and both press Try Again; then one presses Stop.
        let stopped = [press(), press()];
        until("some of it comes", || stopped[1].progress().0 == 10);
        stopped[0].stop();
        let shared = [press(), press()];
        gates[2].open();
        for download in &shared {
            assert_eq!(ended(download), Outcome::Done(cache.join("x/1.0.0")));
        }
        gates[1].open();
        for download in &stopped {
            assert_eq!(ended(download), Outcome::Stopped);
        }
        assert_eq!(server.requests(), 3);
        assert_eq!(names(&cache), ["x"], "the stopped one leaves nothing");
    }

    /// A download replaces a folder of its version that has lost its program (a cache cleaner, a
    /// layout changed at the same version), and sweeps what a crash left of another run's an hour
    /// ago or more. A fresher one may be another Glint's.
    #[test]
    fn a_download_clears_what_earlier_ones_left() {
        let cache = Folder::new("install-earlier");
        let (dead, live) = (".download-999999-0", ".download-999998-0");
        for (folder, file) in [("x/1.0.0", "old"), (dead, "archive"), (live, "archive")] {
            std::fs::create_dir_all(cache.join(folder)).unwrap();
            std::fs::write(cache.join(folder).join(file), "part").unwrap();
        }
        let an_hour_ago = std::time::SystemTime::now() - LEFTOVER;
        let archive = std::fs::File::options()
            .write(true)
            .open(cache.join(dead).join("archive"))
            .unwrap();
        archive.set_modified(an_hour_ago).unwrap();

        let bytes = tar_gz(&[("agent", Entry::File(0o755, PROGRAM))]);
        let server = serving(&bytes);
        let build = build(server.url("/a.tar.gz"), &bytes, "./agent");
        let download = start(&cache, "x", "1.0.0", &build, Signal::new());
        assert_eq!(ended(&download), Outcome::Done(cache.join("x/1.0.0")));
        assert_eq!(names(&cache.join("x/1.0.0")), ["agent"]);
        assert_eq!(names(&cache), [live, "x"]);
    }

    /// Nothing is written outside the folder, and no link points out of it: not by itself, nor
    /// through other links that each look inside (`m` below is the folder of all agents). One that
    /// stays inside, as an app bundle's `Versions/Current`, is kept.
    #[test]
    fn nothing_is_written_outside_the_folder() {
        let agent = ("agent", Entry::File(0o755, PROGRAM));
        let up = ("../../escaped", Entry::File(0o644, b"x"));
        let chain = [
            ("d/up", Entry::Link("..")),
            ("l", Entry::Link("d/up/..")),
            ("m", Entry::Link("l/..")),
            ("m/escaped", Entry::File(0o644, b"x")),
            agent,
        ];
        let cache = Folder::new("install-outside");
        let entry = "the build has an entry outside its folder (../../escaped)";
        let link = |of: &str| format!("the build has a link out of its folder ({of})");
        for (at, bytes, why) in [
            ("/up.tar.gz", tar_gz(&[up, agent]), entry.to_string()),
            ("/up.zip", zip(&[up, agent]), entry.to_string()),
            ("/chain.tar.gz", tar_gz(&chain), link("d/up")),
            // This archive's path comes back in the system's own spelling.
            (
                "/chain.zip",
                zip(&chain),
                link(&Path::new("d").join("up").display().to_string()),
            ),
            (
                "/root.tar.gz",
                tar_gz(&[("agent", Entry::Link("/bin/sh"))]),
                link("agent"),
            ),
            (
                "/root.zip",
                zip(&[("agent", Entry::Link("/bin/sh"))]),
                link("agent"),
            ),
        ] {
            let server = serving(&bytes);
            let build = build(server.url(at), &bytes, "./agent");
            let download = start(&cache, "x", "1.0.0", &build, Signal::new());
            assert_eq!(ended(&download), Outcome::Failed(why), "{at}");
            assert_eq!(names(&cache), [""; 0], "{at}");
        }

        // On Windows a build's links are left out.
        #[cfg(unix)]
        for (at, archive) in [("/in.tar.gz", tar_gz as fn(&[_]) -> _), ("/in.zip", zip)] {
            let bytes = archive(&[
                ("Versions/A/agent", Entry::File(0o755, PROGRAM)),
                ("Versions/Current", Entry::Link("A")),
            ]);
            let server = serving(&bytes);
            let build = build(server.url(at), &bytes, "./Versions/Current/agent");
            let version = at.trim_start_matches("/in.");
            let download = start(&cache, "x", version, &build, Signal::new());
            let folder = cache.join("x").join(version);
            assert_eq!(ended(&download), Outcome::Done(folder.clone()), "{at}");
            assert!(folder.join("Versions/Current").is_symlink(), "{at}");
        }
    }

    /// An older version, and a removed agent, goes when the last chat that runs it ends; one added
    /// back in the meantime stays.
    #[test]
    fn a_version_goes_when_no_chat_runs_it() {
        let cache = Folder::new("install-versions");
        let agent = cache.join("x");
        let (old, new) = (agent.join("1.0.0"), agent.join("2.0.0"));
        for folder in [&old, &new] {
            std::fs::create_dir_all(folder).unwrap();
        }
        // Folders are removed on a thread each: had an earlier one been, it would be gone now.
        let another_goes = || {
            std::fs::create_dir_all(cache.join("y/1.0.0")).unwrap();
            remove_agent(&cache, "y");
            until("another agent goes", || !cache.join("y").exists());
        };
        let chats = [hold(&old), hold(&old)];
        remove_older(&cache, "x", "2.0.0");
        for chat in chats {
            another_goes();
            assert!(old.exists(), "a chat still runs it");
            drop(chat);
        }
        until("the older version goes", || !old.exists());
        assert!(new.exists());

        let before = hold(&new);
        remove_agent(&cache, "x");
        drop([hold(&new), before]);
        another_goes();
        assert!(new.exists(), "added back while a chat ran it");
        remove_agent(&cache, "x");
        until("nothing runs it", || !agent.exists());
    }

    /// Removing touches the folder of an agent id alone: `..`, a path (all inside this test's
    /// own folder) and no id at all name no folder.
    #[test]
    fn removing_touches_only_an_agents_folder() {
        let root = Folder::new("install-only-ids");
        let cache = root.join("cache");
        for folder in ["sibling/1.0.0", "cache/kept/1.0.0", "elsewhere/inner/1.0.0"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let elsewhere = root.join("elsewhere").display().to_string();
        for id in ["..", "", elsewhere.as_str(), "kept/..", "Kept"] {
            assert_eq!(versions(&cache, id), Vec::<PathBuf>::new(), "{id:?}");
        }
        assert_eq!(versions(&cache, "kept"), [cache.join("kept/1.0.0")]);
    }
}
