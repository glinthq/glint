//! The programs a Glint extension downloads: one pinned version from npm or a GitHub release, for
//! each system, checked against the checksum its manifest pins, and put in place through a
//! `.download-*` folder, so a stopped or failed download leaves nothing.
//!
//! ```text
//! <downloads>/tsc/7.0.2/          what the download `tsc` fetched
//! <downloads>/tsc/.download-…/    one being unpacked; renamed into place when complete
//! ```
//!
//! `<downloads>` is the extension's `downloads/` folder (`folder-downloads/`
//! for an extension linked from a folder; see [`super::installed`]). A new
//! version is fetched beside the old one; [`prune`] removes the old one once
//! nothing runs it.
//!
//! The network is HTTPS only (plain HTTP to this machine only, for the tests' stand-ins), through
//! the same agent as the tools' downloads.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use base64::Engine as _;
use glint_platform::Platform;

use super::manifest::{Download, DownloadSource};
pub use crate::tools::{Arch, Cancel, Phase, Progress, Sources};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A system Glint has releases for: an operating system and a CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct System {
    /// The operating system.
    pub platform: Platform,
    /// The CPU.
    pub arch: Arch,
}

impl System {
    /// Every system, in the order Glint's releases list them.
    pub const ALL: [System; 6] = [
        System::new(Platform::Mac, Arch::Aarch64),
        System::new(Platform::Mac, Arch::X86_64),
        System::new(Platform::Linux, Arch::X86_64),
        System::new(Platform::Linux, Arch::Aarch64),
        System::new(Platform::Windows, Arch::X86_64),
        System::new(Platform::Windows, Arch::Aarch64),
    ];

    /// The system of `platform` on `arch`.
    pub const fn new(platform: Platform, arch: Arch) -> Self {
        Self { platform, arch }
    }

    /// The system this build runs on; `None` on a CPU Glint has no
    /// releases for.
    pub fn native() -> Option<Self> {
        Arch::native().map(|arch| Self::new(Platform::native(), arch))
    }

    /// Its name, as Glint's releases name it: `macos-aarch64`.
    pub fn name(self) -> &'static str {
        match (self.platform, self.arch) {
            (Platform::Mac, Arch::Aarch64) => "macos-aarch64",
            (Platform::Mac, Arch::X86_64) => "macos-x86_64",
            (Platform::Linux, Arch::X86_64) => "linux-x86_64",
            (Platform::Linux, Arch::Aarch64) => "linux-aarch64",
            (Platform::Windows, Arch::X86_64) => "windows-x86_64",
            (Platform::Windows, Arch::Aarch64) => "windows-aarch64",
        }
    }

    /// The system named `name` (`macos-aarch64`).
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|system| system.name() == name)
    }

    /// `{npm-os}`: `darwin`, `linux`, `win32`.
    pub fn npm_os(self) -> &'static str {
        match self.platform {
            Platform::Mac => "darwin",
            Platform::Linux => "linux",
            Platform::Windows => "win32",
        }
    }

    /// `{npm-cpu}`: `arm64`, `x64`.
    pub fn npm_cpu(self) -> &'static str {
        match self.arch {
            Arch::Aarch64 => "arm64",
            Arch::X86_64 => "x64",
        }
    }

    /// `{os}`: `macos`, `linux`, `windows`.
    pub fn os(self) -> &'static str {
        match self.platform {
            Platform::Mac => "macos",
            Platform::Linux => "linux",
            Platform::Windows => "windows",
        }
    }

    /// `{arch}`: `aarch64`, `x86_64`.
    pub fn arch_name(self) -> &'static str {
        match self.arch {
            Arch::Aarch64 => "aarch64",
            Arch::X86_64 => "x86_64",
        }
    }

    /// `{rust-target}`: `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, …
    /// (Linux: the glibc builds, as npm picks them on the usual desktops).
    pub fn rust_target(self) -> &'static str {
        match (self.platform, self.arch) {
            (Platform::Mac, Arch::Aarch64) => "aarch64-apple-darwin",
            (Platform::Mac, Arch::X86_64) => "x86_64-apple-darwin",
            (Platform::Linux, Arch::X86_64) => "x86_64-unknown-linux-gnu",
            (Platform::Linux, Arch::Aarch64) => "aarch64-unknown-linux-gnu",
            (Platform::Windows, Arch::X86_64) => "x86_64-pc-windows-msvc",
            (Platform::Windows, Arch::Aarch64) => "aarch64-pc-windows-msvc",
        }
    }

    /// `template` with its placeholders filled for this system: `{npm-os}`,
    /// `{npm-cpu}`, `{os}`, `{arch}`, `{rust-target}`.
    pub fn fill(self, template: &str) -> String {
        template
            .replace("{npm-os}", self.npm_os())
            .replace("{npm-cpu}", self.npm_cpu())
            .replace("{os}", self.os())
            .replace("{arch}", self.arch_name())
            .replace("{rust-target}", self.rust_target())
    }
}

/// A ZIP failure shared by copies of the same download result.
/// Distinct attempts may have different I/O causes even when their messages agree.
#[derive(Clone, Debug)]
pub struct ZipError(Arc<crate::vsix::Error>);

impl PartialEq for ZipError {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ZipError {}

/// Why a download did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Stopped by its [`Cancel`].
    Stopped,
    /// The download has no build for this system (its name).
    NoBuild(String),
    /// Its source did not answer, or not with the file: its host and why.
    Source(String),
    /// What came does not match the checksum the manifest pins: it was
    /// deleted.
    Checksum,
    /// Unpacking this ZIP failed. The source is the original VSIX error.
    Zip {
        /// Name of the downloaded archive.
        file: String,
        /// The shared failure.
        error: ZipError,
    },
    /// It could not be unpacked or put in place: why.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Stopped => f.write_str("stopped"),
            Error::NoBuild(system) => write!(f, "No build for this system ({system})."),
            Error::Zip { error, .. } => error.0.fmt(f),
            Error::Source(why) | Error::Failed(why) => f.write_str(why),
            Error::Checksum => {
                f.write_str("the download did not match its published checksum and was deleted")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Zip { error, .. } => Some(error.0.as_ref()),
            _ => None,
        }
    }
}

impl From<crate::tools::Error> for Error {
    fn from(error: crate::tools::Error) -> Self {
        use crate::tools::Error as Tools;
        match error {
            Tools::Stopped => Error::Stopped,
            Tools::Source(why) => Error::Source(why),
            Tools::Checksum => Error::Checksum,
            Tools::Failed(why) => Error::Failed(why),
            Tools::NoChecksum => Error::Failed("no checksum".into()),
        }
    }
}

/// The checksum a download must have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checksum {
    /// npm's `dist.integrity`: SHA-512.
    Sha512(Vec<u8>),
    /// A GitHub asset's SHA-256.
    Sha256(Vec<u8>),
}

/// A download for one system: where it comes from and what it must be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// The download's name in the manifest.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The npm package (placeholders filled) or the GitHub repository.
    pub package: String,
    /// The file's address.
    pub url: String,
    /// The host it is fetched from: `registry.npmjs.org`.
    pub host: String,
    /// The file: `typescript-darwin-arm64-7.0.2.tgz`.
    pub file: String,
    /// The checksum the manifest pins.
    pub checksum: Checksum,
    /// The program in the unpacked download, `/`-separated, placeholders
    /// filled (without Windows' suffix, which is looked for).
    pub program: String,
    /// Whether it came from npm (an npm tarball's `package/` folder is
    /// dropped).
    pub npm: bool,
    /// A script Node.js runs: its program is found as it is named.
    pub runs_with_node: bool,
}

/// `download` for `system`, from `sources`: its address, checksum and
/// program. A system the manifest names no build for is
/// [`Error::NoBuild`].
pub fn resolve(download: &Download, system: System, sources: &Sources) -> Result<Resolved, Error> {
    let no_build = || Error::NoBuild(system.name().to_string());
    match &download.source {
        DownloadSource::Npm {
            package,
            version,
            program,
            integrity,
        } => {
            let integrity = integrity.get(system.name()).ok_or_else(no_build)?;
            let digest = integrity
                .strip_prefix("sha512-")
                .and_then(|encoded| {
                    base64::engine::general_purpose::STANDARD
                        .decode(encoded)
                        .ok()
                })
                .filter(|digest| digest.len() == 64)
                .ok_or_else(|| Error::Failed(format!("{}: not a SHA-512", download.name)))?;
            let package = system.fill(package);
            let short = package.rsplit('/').next().unwrap_or(&package);
            let file = format!("{short}-{version}.tgz");
            let url = format!("{}/{package}/-/{file}", sources.npm.trim_end_matches('/'));
            Ok(Resolved {
                name: download.name.clone(),
                version: version.clone(),
                host: crate::tools::host_of(&url),
                url,
                file,
                package,
                checksum: Checksum::Sha512(digest),
                program: system.fill(program),
                npm: true,
                runs_with_node: download.runs_with_node,
            })
        }
        DownloadSource::GitHub {
            repository,
            tag,
            assets,
        } => {
            let asset = assets.get(system.name()).ok_or_else(no_build)?;
            let digest = decode_hex(&asset.sha256)
                .filter(|digest| digest.len() == 32)
                .ok_or_else(|| Error::Failed(format!("{}: not a SHA-256", download.name)))?;
            let file = system.fill(&asset.file);
            let url = format!(
                "{}/{repository}/releases/download/{tag}/{file}",
                sources.github.trim_end_matches('/')
            );
            Ok(Resolved {
                name: download.name.clone(),
                version: download.version().to_string(),
                host: crate::tools::host_of(&url),
                url,
                file,
                package: repository.clone(),
                checksum: Checksum::Sha256(digest),
                program: system.fill(&asset.program),
                npm: false,
                runs_with_node: download.runs_with_node,
            })
        }
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

/// A download in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    /// The download's name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// Its folder: `<downloads>/<name>/<version>`.
    pub dir: PathBuf,
    /// Its program (a script Node.js runs, for `runsWith: node`).
    pub program: PathBuf,
}

/// The file of `program` (relative, `/`-separated) in `dir` on `platform`:
/// on Windows with the system's suffixes (`.exe`, `.cmd`), as a program on
/// `PATH` is.
fn program_in(dir: &Path, program: &str, platform: Platform) -> Option<PathBuf> {
    let path = program
        .split('/')
        .fold(dir.to_path_buf(), |path, part| path.join(part));
    if !platform.is_windows() {
        return path.is_file().then_some(path);
    }
    let parent = path.parent()?;
    let name = path.file_name()?.to_str()?;
    glint_platform::process::executable_names(name, platform, None)
        .into_iter()
        .map(|name| parent.join(name))
        .find(|candidate| candidate.is_file())
}

/// The script `program` (relative, `/`-separated) in `dir`, as it is named:
/// a script Node.js runs takes no suffix, on Windows either.
fn script_in(dir: &Path, program: &str) -> Option<PathBuf> {
    let path = program
        .split('/')
        .fold(dir.to_path_buf(), |path, part| path.join(part));
    path.is_file().then_some(path)
}

/// The program of a download in `dir`: a script Node.js runs as it is
/// named, a program with Windows' suffixes on Windows.
fn download_program(
    dir: &Path,
    program: &str,
    script: bool,
    platform: Platform,
) -> Option<PathBuf> {
    if script {
        script_in(dir, program)
    } else {
        program_in(dir, program, platform)
    }
}

/// `download` as fetched into `downloads` for `system`, if its version is
/// there with its program.
pub fn fetched(download: &Download, system: System, downloads: &Path) -> Option<Fetched> {
    let resolved = resolve(download, system, &Sources::default()).ok()?;
    let dir = downloads.join(&download.name).join(&resolved.version);
    let program = download_program(
        &dir,
        &resolved.program,
        download.runs_with_node,
        system.platform,
    )?;
    Some(Fetched {
        name: download.name.clone(),
        version: resolved.version,
        dir,
        program,
    })
}

/// The lock of one download's folder: two fetches of it (two windows' first
/// starts) take turns, and the second finds the first's in place.
fn folder_lock(dest: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(dest.to_path_buf())
        .or_default()
        .clone()
}

/// Fetches `download` for `system` from `sources` into `downloads`: checks
/// it against the manifest's checksum, unpacks it into a `.download-*`
/// folder and renames that into `<downloads>/<name>/<version>`. One already
/// in place is used as it is, never fetched again or replaced under a
/// server that runs from it; two fetches of one download take turns.
/// Another version already there stays (see [`prune`]). `progress` hears
/// how far it is; `cancel` stops it. A stopped or failed download leaves
/// nothing.
pub fn fetch(
    download: &Download,
    system: System,
    downloads: &Path,
    sources: &Sources,
    progress: &mut dyn FnMut(Progress),
    cancel: &Cancel,
) -> Result<Fetched, Error> {
    if cancel.is_stopped() {
        return Err(Error::Stopped);
    }
    let resolved = resolve(download, system, sources)?;
    if !super::manifest::is_plain_name(&resolved.version) {
        return Err(Error::Failed(format!(
            "{}: not a version",
            resolved.version
        )));
    }
    let lock = folder_lock(&downloads.join(&download.name).join(&resolved.version));
    let _turn = lock.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = fetched(download, system, downloads) {
        return Ok(found);
    }
    let home = downloads.join(&download.name);
    let fresh = !home.exists();
    std::fs::create_dir_all(&home).map_err(|error| failed(&home, error))?;
    let staging = home.join(format!(
        ".download-{}-{}-{}",
        resolved.version,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = fetch_into(&resolved, system, &home, &staging, progress, cancel);
    if let Err(error) = std::fs::remove_dir_all(&staging)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", staging);
    }
    if result.is_err() && fresh {
        // Nothing of a first download is left: not even its folders.
        if let Err(error) = std::fs::remove_dir(&home)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", home);
        }
        if let Err(error) = std::fs::remove_dir(downloads)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", downloads);
        }
    }
    result
}

fn failed(what: &Path, error: impl std::fmt::Display) -> Error {
    Error::Failed(format!("{}: {error}", what.display()))
}

fn fetch_into(
    resolved: &Resolved,
    system: System,
    home: &Path,
    staging: &Path,
    progress: &mut dyn FnMut(Progress),
    cancel: &Cancel,
) -> Result<Fetched, Error> {
    let expected = match &resolved.checksum {
        Checksum::Sha512(digest) => crate::tools::Expected::Sha512(digest.clone()),
        Checksum::Sha256(digest) => crate::tools::Expected::Sha256(digest.clone()),
    };
    let bytes = crate::tools::fetch(&resolved.url, None, &expected, progress, cancel)?;
    progress(Progress {
        phase: Phase::Unpacking,
        received: bytes.len() as u64,
        total: Some(bytes.len() as u64),
    });
    if cancel.is_stopped() {
        return Err(Error::Stopped);
    }
    let unpacked = staging.join("unpacked");
    std::fs::create_dir_all(&unpacked).map_err(|error| failed(&unpacked, error))?;
    unpack(&bytes, &resolved.file, &unpacked, cancel)?;
    if cancel.is_stopped() {
        return Err(Error::Stopped);
    }
    let root = if resolved.npm {
        let package = unpacked.join("package");
        if !package.is_dir() {
            return Err(Error::Failed("the download is not an npm package".into()));
        }
        package
    } else {
        unpacked
    };
    let program = download_program(
        &root,
        &resolved.program,
        resolved.runs_with_node,
        system.platform,
    )
    .ok_or_else(|| Error::Failed(format!("the download has no {}", resolved.program)))?;
    crate::tools::make_executable(&program)?;
    let relative = program
        .strip_prefix(&root)
        .map(Path::to_path_buf)
        .map_err(|_| Error::Failed("the program is outside the download".into()))?;
    let dest = home.join(&resolved.version);
    // Another Glint (its own lock) may have put the same version in place
    // meanwhile: that one stays, a server may run from it.
    let ready = download_program(
        &dest,
        &resolved.program,
        resolved.runs_with_node,
        system.platform,
    );
    if let Some(program) = ready {
        return Ok(Fetched {
            name: resolved.name.clone(),
            version: resolved.version.clone(),
            program,
            dir: dest,
        });
    }
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|error| failed(&dest, error))?;
    }
    std::fs::rename(&root, &dest).map_err(|error| failed(&dest, error))?;
    Ok(Fetched {
        name: resolved.name.clone(),
        version: resolved.version.clone(),
        program: dest.join(relative),
        dir: dest,
    })
}

/// Unpacks `bytes` (the file `file`) into `dest`: `.tgz` and `.tar.gz`,
/// `.zip`, `.gz` (one file), or a plain file. Nothing lands outside `dest`:
/// a path with `..`, an absolute path or a link that points out is refused.
pub(crate) fn unpack(bytes: &[u8], file: &str, dest: &Path, cancel: &Cancel) -> Result<(), Error> {
    let lower = file.to_ascii_lowercase();
    if lower.ends_with(".tgz") || lower.ends_with(".tar.gz") {
        untar(bytes, dest, cancel)
    } else if lower.ends_with(".zip") {
        crate::vsix::unpack(bytes, "", dest).map_err(|error| Error::Zip {
            file: file.into(),
            error: ZipError(Arc::new(error)),
        })
    } else if let Some(name) = file
        .strip_suffix(".gz")
        .or_else(|| file.strip_suffix(".GZ"))
    {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(bytes)
            .take(crate::tools::MAX_DOWNLOAD)
            .read_to_end(&mut out)
            .map_err(|error| Error::Failed(format!("the download is not a .gz: {error}")))?;
        write_plain(dest, name, &out)
    } else {
        write_plain(dest, file, bytes)
    }
}

fn write_plain(dest: &Path, name: &str, bytes: &[u8]) -> Result<(), Error> {
    if !super::manifest::is_plain_name(name) {
        return Err(Error::Failed(format!("{name}: not a file's name")));
    }
    let path = dest.join(name);
    std::fs::write(&path, bytes).map_err(|error| failed(&path, error))
}

/// `path` (an archive's entry) as a path inside its folder; `None` for one
/// with `..`, a root or a drive.
fn relative_inside(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// Whether `path` (inside the archive) goes through one of `links`, the
/// symbolic links the archive made before it: what is under a link may be
/// anywhere.
fn through_link(path: &Path, links: &HashSet<PathBuf>) -> bool {
    path.ancestors()
        .skip(1)
        .any(|ancestor| !ancestor.as_os_str().is_empty() && links.contains(ancestor))
}

/// Whether a link at `entry` (inside the archive) pointing to `target`
/// leaves the archive's folder, or goes through one of `links` (the
/// symbolic links made before it), whose own target decides where it ends.
/// A symbolic link's target is from the link's folder; a hard link's from
/// the archive's top.
fn link_leaves(entry: &Path, target: &Path, symbolic: bool, links: &HashSet<PathBuf>) -> bool {
    let mut depth: Vec<std::ffi::OsString> = if symbolic {
        entry
            .parent()
            .map(|parent| {
                parent
                    .components()
                    .map(|c| c.as_os_str().to_os_string())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for component in target.components() {
        match component {
            Component::Normal(part) => {
                depth.push(part.to_os_string());
                if links.contains(&depth.iter().collect::<PathBuf>()) {
                    return true;
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth.pop().is_none() {
                    return true;
                }
            }
            Component::RootDir | Component::Prefix(_) => return true,
        }
    }
    // A target written with `\` on Unix is one name; a drive in it is not.
    target.to_string_lossy().contains(':')
}

/// Unpacks the `.tar.gz` `bytes` into `dest`.
fn untar(bytes: &[u8], dest: &Path, cancel: &Cancel) -> Result<(), Error> {
    let outside = || Error::Failed("the download has a path outside its folder".into());
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    archive.set_preserve_permissions(true);
    archive.set_preserve_mtime(false);
    archive.set_unpack_xattrs(false);
    let entries = archive
        .entries()
        .map_err(|error| Error::Failed(format!("the download is not a .tar.gz: {error}")))?;
    let mut links: HashSet<PathBuf> = HashSet::new();
    for entry in entries {
        if cancel.is_stopped() {
            return Err(Error::Stopped);
        }
        let mut entry =
            entry.map_err(|error| Error::Failed(format!("the download is damaged: {error}")))?;
        let path = entry
            .path()
            .map_err(|error| Error::Failed(format!("the download is damaged: {error}")))?
            .into_owned();
        let relative = relative_inside(&path).ok_or_else(outside)?;
        if through_link(&relative, &links) {
            return Err(Error::Failed(
                "the download has a path through a link".into(),
            ));
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            let target = entry
                .link_name()
                .map_err(|error| Error::Failed(format!("the download is damaged: {error}")))?
                .ok_or_else(|| Error::Failed("the download has a link to nothing".into()))?
                .into_owned();
            if link_leaves(&relative, &target, kind.is_symlink(), &links) {
                return Err(Error::Failed(
                    "the download has a link that points outside its folder".into(),
                ));
            }
            if kind.is_symlink() {
                links.insert(relative);
            }
        }
        let inside = entry
            .unpack_in(dest)
            .map_err(|error| Error::Failed(format!("cannot unpack the download: {error}")))?;
        if !inside {
            return Err(outside());
        }
    }
    Ok(())
}

/// How long a `.download-*` folder may be another Glint's download under
/// way (Glint can run twice), as glint-agent's sweep keeps them.
const UNDER_WAY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Whether the `.download-*` folder at `path`, named `name`, may be a
/// download under way: this run's (`.download-<version>-<this
/// process>-<n>`), or one younger than an hour (another Glint's). Only an
/// older one is what a stopped run left.
pub(crate) fn unpacking_now(path: &Path, name: &str) -> bool {
    let mut parts = name.rsplitn(3, '-');
    let (_, pid) = (parts.next(), parts.next());
    if pid.is_some_and(|pid| pid == std::process::id().to_string()) {
        return true;
    }
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_none_or(|age| age < UNDER_WAY)
}

/// Removes the versions of the download `name` in `downloads` other than
/// `keep`, and what a stopped download left (not one under way: this run's,
/// or one younger than an hour), except a version `in_use` says something
/// runs. Returns the
/// versions left (in use, or whose removal failed: Windows cannot delete a
/// running program; the next start of Glint removes them).
pub fn prune(
    downloads: &Path,
    name: &str,
    keep: &str,
    in_use: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let home = downloads.join(name);
    let Ok(entries) = std::fs::read_dir(&home) else {
        return Vec::new();
    };
    let mut left = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let file = entry.file_name();
        let file = file.to_string_lossy();
        if !path.is_dir() || file == keep {
            continue;
        }
        let staging = file.starts_with(".download-");
        if staging && unpacking_now(&path, &file) {
            continue;
        }
        if !staging && in_use(&path) {
            left.push(path);
            continue;
        }
        if std::fs::remove_dir_all(&path).is_err() {
            left.push(path);
        }
    }
    left.sort();
    left
}

#[cfg(test)]
mod tests {
    use super::super::manifest::Asset;
    use super::super::stand_in::{Entry, GlintStandIn, tar_gz};
    use super::*;
    use crate::test_support::TempDir;
    use crate::tools::stand_in::Checksum as Published;
    use glint_platform::timing::HANG_GUARD;
    use std::collections::BTreeMap;

    const HERE: System = System::new(Platform::Mac, Arch::Aarch64);
    const WINDOWS: System = System::new(Platform::Windows, Arch::X86_64);

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// Whether this user may make symbolic links here: always off Windows;
    /// on Windows only with the right to (an administrator, or Developer
    /// Mode). Probed once in `dir`: os error 1314 says no; any other error
    /// fails the test.
    fn can_make_links(dir: &Path) -> bool {
        #[cfg(windows)]
        {
            let probe = dir.join("link-probe");
            std::fs::create_dir_all(&probe).expect("probe folder");
            let target = probe.join("target");
            std::fs::write(&target, b"x").expect("probe target");
            let made = match std::os::windows::fs::symlink_file(&target, probe.join("link")) {
                Ok(()) => true,
                Err(error) if error.raw_os_error() == Some(1314) => false,
                Err(error) => panic!("probing for symbolic links: {error}"),
            };
            std::fs::remove_dir_all(&probe).ok();
            made
        }
        #[cfg(not(windows))]
        {
            let _ = dir;
            true
        }
    }

    /// A manifest's download `tool` from npm: a build for `system`.
    fn npm(
        package: &str,
        version: &str,
        program: &str,
        system: System,
        integrity: String,
    ) -> Download {
        Download {
            name: "tool".into(),
            source: DownloadSource::Npm {
                package: package.into(),
                version: version.into(),
                program: program.into(),
                integrity: BTreeMap::from([(system.name().to_string(), integrity)]),
            },
            runs_with_node: false,
        }
    }

    /// A manifest's download `tool` from a GitHub release: a build for `system`.
    fn github(tag: &str, file: &str, program: &str, system: System, sha256: String) -> Download {
        let asset = Asset {
            file: file.into(),
            sha256,
            program: program.into(),
        };
        Download {
            name: "tool".into(),
            source: DownloadSource::GitHub {
                repository: "someone/tool".into(),
                tag: tag.into(),
                assets: BTreeMap::from([(system.name().to_string(), asset)]),
            },
            runs_with_node: false,
        }
    }

    /// npm names, GitHub assets, placeholders and Windows' suffixes resolve for every system and
    /// CPU; a missing system says so.
    #[test]
    fn every_system() {
        let sha512 = format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode([7u8; 64])
        );
        for (name, npm_name, target) in [
            ("macos-aarch64", "darwin-arm64", "aarch64-apple-darwin"),
            ("macos-x86_64", "darwin-x64", "x86_64-apple-darwin"),
            ("linux-x86_64", "linux-x64", "x86_64-unknown-linux-gnu"),
            ("linux-aarch64", "linux-arm64", "aarch64-unknown-linux-gnu"),
            ("windows-x86_64", "win32-x64", "x86_64-pc-windows-msvc"),
            ("windows-aarch64", "win32-arm64", "aarch64-pc-windows-msvc"),
        ] {
            let system = System::named(name).expect(name);
            let from_npm = npm(
                "@typescript/typescript-{npm-os}-{npm-cpu}",
                "7.0.2",
                "lib/{os}-{arch}/tsc",
                system,
                sha512.clone(),
            );
            assert_eq!(
                resolve(&from_npm, system, &Sources::default()),
                Ok(Resolved {
                    name: "tool".into(),
                    version: "7.0.2".into(),
                    package: format!("@typescript/typescript-{npm_name}"),
                    url: format!(
                        "https://registry.npmjs.org/@typescript/typescript-{npm_name}/-/typescript-{npm_name}-7.0.2.tgz"
                    ),
                    host: "registry.npmjs.org".into(),
                    file: format!("typescript-{npm_name}-7.0.2.tgz"),
                    checksum: Checksum::Sha512(vec![7; 64]),
                    program: format!("lib/{name}/tsc"),
                    npm: true,
                    runs_with_node: false,
                })
            );
            let from_github = github(
                "v0.17.6",
                "tool-{rust-target}.tar.gz",
                "tool-{rust-target}/tool",
                system,
                "ab".repeat(32),
            );
            assert_eq!(
                resolve(&from_github, system, &Sources::default()),
                Ok(Resolved {
                    name: "tool".into(),
                    version: "0.17.6".into(),
                    package: "someone/tool".into(),
                    url: format!(
                        "https://github.com/someone/tool/releases/download/v0.17.6/tool-{target}.tar.gz"
                    ),
                    host: "github.com".into(),
                    file: format!("tool-{target}.tar.gz"),
                    checksum: Checksum::Sha256(vec![0xab; 32]),
                    program: format!("tool-{target}/tool"),
                    npm: false,
                    runs_with_node: false,
                })
            );
            // Every other system has no build of either.
            for other in System::ALL.into_iter().filter(|other| *other != system) {
                let no_build = Err(Error::NoBuild(other.name().to_string()));
                assert_eq!(resolve(&from_npm, other, &Sources::default()), no_build);
                assert_eq!(resolve(&from_github, other, &Sources::default()), no_build);
            }
        }
        assert_eq!(
            Error::NoBuild("linux-aarch64".into()).to_string(),
            "No build for this system (linux-aarch64)."
        );

        // The program in its version's folder: on Windows with the system's suffixes, as on
        // `PATH`, and a script Node.js runs as it is named there too.
        let data = TempDir::new("glint-download-suffixes");
        let version = data.path().join("tool").join("1.0.0");
        for file in ["lib/tsc.exe", "bin/tool.cmd", "bin/plain", "server.js"] {
            data.write(&format!("tool/1.0.0/{file}"), "x");
        }
        for (system, program, runs_with_node, found) in [
            (WINDOWS, "lib/tsc", false, Some("lib/tsc.exe")),
            (WINDOWS, "lib/tsc.exe", false, Some("lib/tsc.exe")),
            (WINDOWS, "bin/tool", false, Some("bin/tool.cmd")),
            (WINDOWS, "server.js", true, Some("server.js")),
            (HERE, "lib/tsc", false, None),
            (HERE, "bin/plain", false, Some("bin/plain")),
        ] {
            let download = Download {
                runs_with_node,
                ..npm("tool-pkg", "1.0.0", program, system, sha512.clone())
            };
            assert_eq!(
                fetched(&download, system, data.path()).map(|there| there.program),
                found.map(|file| version.join(file)),
                "{program} on {}",
                system.name()
            );
        }
    }

    /// From a stand-in npm and GitHub, checked against what the manifest pins, put in
    /// `<downloads>/<name>/<version>/`: an npm package, a `.tar.gz`, a `.zip`, a `.gz` and a plain
    /// file.
    #[test]
    fn a_download_of_each_kind_lands_in_its_version_folder() {
        let registry = GlintStandIn::start().expect("stand-in");
        let data = TempDir::new("glint-download-kinds");
        let downloads = data.path().join("ext").join("downloads");
        let integrity = registry
            .publish_npm(
                "@typescript/typescript-darwin-arm64",
                "7.0.2",
                &[("lib/tsc", b"tool"), ("lib/lib.d.ts", b"// lib\n")],
                Published::Right,
            )
            .expect("integrity");
        let package = "@typescript/typescript-{npm-os}-{npm-cpu}";
        let mut published = vec![(
            npm(package, "7.0.2", "lib/tsc", HERE, integrity),
            "7.0.2/lib/tsc",
            "npm/@typescript/typescript-darwin-arm64/-/typescript-darwin-arm64-7.0.2.tgz",
        )];
        for (tag, file, program, placed, address) in [
            (
                "v1.0.0",
                "tool.tar.gz",
                "tool-1/bin/tool",
                "1.0.0/tool-1/bin/tool",
                "github/someone/tool/releases/download/v1.0.0/tool.tar.gz",
            ),
            (
                "1.1.0",
                "tool.zip",
                "bin/tool",
                "1.1.0/bin/tool",
                "github/someone/tool/releases/download/1.1.0/tool.zip",
            ),
            (
                "1.2.0",
                "tool.gz",
                "tool",
                "1.2.0/tool",
                "github/someone/tool/releases/download/1.2.0/tool.gz",
            ),
            (
                "1.3.0",
                "tool",
                "tool",
                "1.3.0/tool",
                "github/someone/tool/releases/download/1.3.0/tool",
            ),
        ] {
            let sha256 = registry
                .publish_release(
                    "someone/tool",
                    tag,
                    file,
                    &[(program, b"tool")],
                    Published::Right,
                )
                .expect("sha256");
            published.push((github(tag, file, program, HERE, sha256), placed, address));
        }
        for (download, placed, address) in published {
            assert_eq!(fetched(&download, HERE, &downloads), None, "not yet there");
            let mut seen = Vec::new();
            let got = fetch(
                &download,
                HERE,
                &downloads,
                &registry.sources(),
                &mut |progress| seen.push(progress),
                &Cancel::default(),
            )
            .unwrap_or_else(|error| panic!("{address}: {error}"));
            assert_eq!(got.program, downloads.join("tool").join(placed));
            assert_eq!(std::fs::read(&got.program).expect("program"), b"tool");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = std::fs::metadata(&got.program).expect("program");
                assert_eq!(mode.permissions().mode() & 0o111, 0o111, "{address}");
            }
            assert_eq!(fetched(&download, HERE, &downloads), Some(got));
            assert_eq!(
                registry.requests().last(),
                Some(&format!("GET /{address}")),
                "asked from its own address"
            );
            // How far it is, from nothing to all of it.
            let phases: Vec<Phase> = seen.iter().map(|progress| progress.phase).collect();
            assert_eq!(phases.first(), Some(&Phase::Downloading));
            assert!(phases.contains(&Phase::Checking), "{phases:?}");
            assert_eq!(phases.last(), Some(&Phase::Unpacking));
            assert_eq!(seen[0].received, 0);
            let last = seen[seen.len() - 1];
            assert_eq!(Some(last.received), last.total);
        }
        let home = downloads.join("tool");
        assert_eq!(
            names(&home),
            ["1.0.0", "1.1.0", "1.2.0", "1.3.0", "7.0.2"],
            "each version beside the others, and no folder of a download under way"
        );
        assert_eq!(names(&home.join("7.0.2")), ["lib"], "package/ is dropped");
        assert_eq!(names(&home.join("7.0.2").join("lib")), ["lib.d.ts", "tsc"]);
    }

    /// A download that does not match, does not unpack, does not come or is stopped leaves nothing,
    /// not even its folders.
    #[test]
    fn a_download_that_fails_leaves_nothing() {
        let registry = GlintStandIn::start().expect("stand-in");
        let data = TempDir::new("glint-download-fails");
        let downloads = data.path().join("downloads");
        // npm sends other bytes than the manifest pins.
        let publish = |bytes: &[u8]| {
            registry
                .publish_npm("changed", "1.0.0", &[("tool", bytes)], Published::Right)
                .expect("integrity")
        };
        let pinned = publish(b"one");
        publish(b"other");
        let changed = npm("changed", "1.0.0", "tool", HERE, pinned);
        // So does GitHub.
        registry.publish_release_bytes("someone/tool", "2.0.0", "tool", b"x".to_vec());
        let other = github("2.0.0", "tool", "tool", HERE, "00".repeat(32));
        // An archive that may not be unpacked, with the bytes that are pinned.
        let evil = tar_gz(&[Entry::Symlink("link", "/")]).expect("tar");
        let sha256 = registry.publish_release_bytes("someone/tool", "3.0.0", "tool.tgz", evil);
        let evil = github("3.0.0", "tool.tgz", "tool", HERE, sha256);
        let integrity = registry
            .publish_npm("good", "1.0.0", &[("tool", b"tool")], Published::Right)
            .expect("integrity");
        let good = npm("good", "1.0.0", "tool", HERE, integrity);

        // `download` for `system`, stopped at `stop`.
        let ask = |download: &Download, system: System, stop: Option<Phase>| {
            let cancel = Cancel::default();
            let stopper = cancel.clone();
            let mut progress = |progress: Progress| {
                if Some(progress.phase) == stop {
                    stopper.stop();
                }
            };
            fetch(
                download,
                system,
                &downloads,
                &registry.sources(),
                &mut progress,
                &cancel,
            )
        };
        let link = "the download has a link that points outside its folder";
        for (what, download, stop, error) in [
            ("other bytes from npm", &changed, None, Error::Checksum),
            ("other bytes from GitHub", &other, None, Error::Checksum),
            ("a link out of it", &evil, None, Error::Failed(link.into())),
            ("stopped", &good, Some(Phase::Downloading), Error::Stopped),
            ("stopped", &good, Some(Phase::Checking), Error::Stopped),
            ("stopped", &good, Some(Phase::Unpacking), Error::Stopped),
        ] {
            let row = format!("{what}, stop: {stop:?}");
            assert_eq!(ask(download, HERE, stop), Err(error), "{row}");
            assert!(!downloads.exists(), "{row} leaves {:?}", names(&downloads));
        }
        assert_eq!(
            Error::Checksum.to_string(),
            "the download did not match its published checksum and was deleted"
        );

        // What cannot be had is not asked for.
        let asked = registry.requests().len();
        let linux = System::new(Platform::Linux, Arch::Aarch64);
        assert_eq!(
            ask(&good, linux, None),
            Err(Error::NoBuild("linux-aarch64".into()))
        );
        let stopped = Cancel::default();
        stopped.stop();
        assert_eq!(
            fetch(
                &good,
                HERE,
                &downloads,
                &registry.sources(),
                &mut |_| {},
                &stopped
            ),
            Err(Error::Stopped)
        );
        assert_eq!(registry.requests().len(), asked);

        // A source that fails is said with its host.
        registry.set_offline(true);
        let error = ask(&good, HERE, None).expect_err("offline");
        assert!(
            matches!(&error, Error::Source(why) if why.contains("127.0.0.1")),
            "{error:?}"
        );
        assert!(!downloads.exists());
    }

    /// Two windows that need one download fetch it once, and what is in place is not fetched
    /// again nor replaced under a server that runs from it.
    #[test]
    fn two_fetches_at_once_download_once() {
        let registry = GlintStandIn::start().expect("stand-in");
        let data = TempDir::new("glint-download-twice");
        let downloads = data.path().join("downloads");
        let integrity = registry
            .publish_npm(
                "tool-pkg",
                "1.0.0",
                &[("tool", &[7u8; 300_000])],
                Published::Right,
            )
            .expect("integrity");
        let download = npm("tool-pkg", "1.0.0", "tool", HERE, integrity);
        let sources = registry.sources();
        let ask = || {
            fetch(
                &download,
                HERE,
                &downloads,
                &sources,
                &mut |_| {},
                &Cancel::default(),
            )
        };
        registry.hold_downloads();
        let dest = downloads.join("tool").join("1.0.0");
        let both: Vec<Result<Fetched, Error>> = std::thread::scope(|scope| {
            let threads = [scope.spawn(ask), scope.spawn(ask)];
            // The first is held half-way, and the second has come for the folder's lock:
            // the list of locks, this test and both of them hold it.
            let lock = folder_lock(&dest);
            let deadline = std::time::Instant::now() + HANG_GUARD;
            while registry.requests().is_empty() || Arc::strong_count(&lock) < 4 {
                assert!(
                    std::time::Instant::now() < deadline,
                    "one downloads and one waits: {:?}",
                    registry.requests()
                );
                std::thread::yield_now();
            }
            registry.release();
            threads.map(|thread| thread.join().expect("thread")).into()
        });
        let there = both[0].clone().expect("fetched");
        assert_eq!(both[1], Ok(there.clone()));
        assert_eq!(registry.requests().len(), 1, "{:?}", registry.requests());

        // Something the running server made beside its program stays.
        let marker = dest.join("in-use.txt");
        std::fs::write(&marker, "running").expect("marker");
        assert_eq!(ask(), Ok(there));
        assert_eq!(registry.requests().len(), 1, "nothing was asked for");
        assert!(marker.is_file(), "the folder was not replaced");
    }

    /// The old version goes when nothing runs it, or at the next start; a download under way stays,
    /// this Glint's or another's.
    #[test]
    fn prune_keeps_what_runs_and_what_is_under_way() {
        let data = TempDir::new("glint-download-prune");
        let downloads = data.path().join("downloads");
        let home = downloads.join("tool");
        let this = std::process::id();
        let ours = format!(".download-1.2.0-{this}-7");
        let others = format!(".download-1.2.0-{}-7", this.wrapping_add(1));
        for name in ["1.0.0", "1.1.0", &ours, &others] {
            std::fs::create_dir_all(home.join(name)).expect("folder");
        }
        let running = home.join("1.0.0").join("tool");
        let in_use = |dir: &Path| running.starts_with(dir);
        assert_eq!(
            prune(&downloads, "tool", "1.1.0", &in_use),
            [home.join("1.0.0")],
            "a server still runs the old one"
        );
        assert_eq!(names(&home).len(), 4, "{:?}", names(&home));

        // Two hours old: another Glint's is what a stopped run left. (A folder's time is
        // set through a handle only where a folder opens as a file.)
        #[cfg(unix)]
        {
            let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
            for name in [&ours, &others] {
                std::fs::File::open(home.join(name))
                    .and_then(|folder| folder.set_modified(old))
                    .expect("aged");
            }
            prune(&downloads, "tool", "1.1.0", &in_use);
            assert_eq!(names(&home), [ours.as_str(), "1.0.0", "1.1.0"]);
        }

        // Nothing runs it: that server stopped, or Glint starts again.
        assert_eq!(
            prune(&downloads, "tool", "1.1.0", &|_| false),
            [] as [PathBuf; 0]
        );
        assert!(!home.join("1.0.0").exists());
        assert!(home.join("1.1.0").is_dir());
    }

    /// An archive with `..`, an absolute path or a link out of its folder is refused and leaves
    /// nothing.
    #[test]
    fn refuses_paths_out_of_the_folder() {
        let data = TempDir::new("glint-download-escape");
        let outside = data.path().join("outside.txt");
        let rows: &[(&str, &[Entry<'_>])] = &[
            ("parent", &[Entry::File("../outside.txt", b"x")]),
            ("deep parent", &[Entry::File("a/../../outside.txt", b"x")]),
            ("absolute", &[Entry::File("/tmp/glint-escape.txt", b"x")]),
            ("symlink out", &[Entry::Symlink("link", "../")]),
            ("absolute symlink", &[Entry::Symlink("a/link", "/etc")]),
            (
                "symlink then through it",
                &[
                    Entry::Symlink("a/link", "../.."),
                    Entry::File("a/link/outside.txt", b"x"),
                ],
            ),
            ("hard link out", &[Entry::HardLink("a/x", "../outside.txt")]),
            (
                "a chain of links",
                &[Entry::Symlink("x", "."), Entry::Symlink("x/x/y", "../..")],
            ),
            (
                "a file through a link",
                &[
                    Entry::Symlink("x", "."),
                    Entry::File("x/x/outside.txt", b"x"),
                ],
            ),
        ];
        for (what, entries) in rows {
            let archive = tar_gz(entries).expect("tar");
            let dest = data.path().join("dest");
            std::fs::create_dir_all(&dest).expect("dest");
            let result = unpack(&archive, "tool.tar.gz", &dest, &Cancel::default());
            assert!(
                matches!(result, Err(Error::Failed(_))),
                "{what}: {result:?}"
            );
            assert!(!outside.exists(), "{what}");
            std::fs::remove_dir_all(&dest).ok();
        }
        // A link that stays inside is fine.
        let dest = data.path().join("fine");
        std::fs::create_dir_all(&dest).expect("dest");
        let inside = tar_gz(&[
            Entry::File("bin/tool", b"x"),
            Entry::Symlink("tool", "bin/tool"),
        ])
        .expect("tar");
        // Windows without the right to make links (os error 1314, a runner's
        // user that is not an administrator, without Developer Mode) cannot
        // unpack it: only there is it skipped. Any error elsewhere fails.
        if can_make_links(data.path()) {
            unpack(&inside, "tool.tar.gz", &dest, &Cancel::default())
                .unwrap_or_else(|error| panic!("inside: {error}"));
        } else {
            eprintln!("no symbolic link can be made here: the link inside is not unpacked");
        }
        // A zip with `..`, and a plain file with a path for a name.
        let zip = crate::tools::stand_in::zip(&[("../outside.txt", b"x")]);
        assert!(unpack(&zip, "tool.zip", &dest, &Cancel::default()).is_err());
        assert!(unpack(b"x", "..", &dest, &Cancel::default()).is_err());
        assert!(!outside.exists());
    }
}
