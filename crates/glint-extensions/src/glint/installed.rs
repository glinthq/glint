//! Glint's extensions folder: what is installed and from where, installing an archive, linking a
//! folder, uninstalling.
//!
//! ```text
//! <data>/extensions/
//!   installed.json                   which extensions, their versions, where from, the permissions accepted
//!   typescript/1.0.0/                the extension as published: glint-extension.json and its files
//!   typescript/.download-…/          one being unpacked; renamed into place when complete
//!   typescript/downloads/tsc/7.0.2/  what its download fetched; removed with the extension
//!   typescript/folder-downloads/…    the downloads of a folder extension of the same id
//! ```
//!
//! A tool Glint 0.5 or 0.6 installed is recorded as an extension of the store too, marked as an
//! earlier Glint's ([`crate::tools::migrate`]): its program stays in `<data>/tools/<id>/`, which
//! goes when the store's version takes its place or when it is uninstalled.
//!
//! An extension linked from a folder (an author's) is read where it is and
//! not copied. One with the id of a store extension takes its place until it
//! is uninstalled; the store's record and files stay as they are, unused.
//!
//! The record lists extensions in the order they were installed: when two
//! serve one language, the one installed first does.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use glint_extension_host::LoadError;

use super::component;
use super::download::{Cancel, System};
use super::manifest::{FILE, Host, Manifest, ReadError, is_id};
use crate::tools::Tool;

/// The record of what is installed, in the extensions folder.
pub const RECORD: &str = "installed.json";
/// A store extension's downloads, in its folder.
pub const DOWNLOADS: &str = "downloads";
/// A folder extension's downloads, in the folder of its id.
pub const FOLDER_DOWNLOADS: &str = "folder-downloads";

/// The largest archive unpacked.
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The record's turn: installs and uninstalls that run at once (the store's
/// check removes several withdrawn extensions while it updates another) read
/// the record, change it and write it one after another, so none undoes
/// another's change.
static RECORD_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn record_turn() -> std::sync::MutexGuard<'static, ()> {
    RECORD_TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Where an installed extension came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// An archive (the store's): its files in Glint's folder.
    Store,
    /// A folder on this machine, read where it is (an author's).
    Folder(PathBuf),
}

/// One line of the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The extension's id.
    pub id: String,
    /// Its version when it was installed or linked.
    pub version: String,
    /// Where it came from.
    pub origin: Origin,
    /// The identities of the permission sentences accepted
    /// ([`super::permissions::Sentence::identity`]).
    pub accepted: Vec<String>,
    /// A tool Glint 0.5 or 0.6 installed: its version is the program's own, it counts as older than
    /// any version in the store, and its program is where that Glint put it.
    pub earlier: bool,
}

/// An installed extension that reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// What it declares.
    pub manifest: Manifest,
    /// Where it came from.
    pub origin: Origin,
    /// Its folder: `<extensions>/<id>/<version>`, or the linked folder.
    pub dir: PathBuf,
    /// Where its downloads go: `<extensions>/<id>/downloads`, or
    /// `<extensions>/<id>/folder-downloads` for a folder extension.
    pub downloads: PathBuf,
    /// A tool Glint 0.5 or 0.6 installed ([`Record::earlier`]).
    pub earlier: bool,
}

/// An installed extension as the record has it, and whether it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// Its line of the record.
    pub record: Record,
    /// The extension, or why it does not read (a broken one is skipped,
    /// never an error for the whole list).
    pub extension: Result<Installed, ReadError>,
}

/// Why installing or uninstalling did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Its manifest is wrong.
    Manifest(ReadError),
    /// Its code cannot run in this Glint: its file in the extension, and why.
    Code {
        /// The component, as `code.wasm` names it.
        wasm: String,
        /// Why it is not taken.
        error: component::Error,
    },
    /// Nothing with this id is installed.
    NotInstalled(String),
    /// Files could not be read or written: why.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Manifest(error) => error.fmt(f),
            // The words of a manifest that says so itself.
            Error::Code {
                error: component::Error::Load(error @ LoadError::NeedsNewerGlint { .. }),
                ..
            } => error.fmt(f),
            Error::Code { wasm, error } => write!(f, "{wasm}: {error}"),
            Error::NotInstalled(id) => write!(f, "{id} is not installed"),
            Error::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Manifest(source) => Some(source),
            Self::Code { error, .. } => Some(error),
            _ => None,
        }
    }
}

fn failed(what: &Path, error: impl std::fmt::Display) -> Error {
    Error::Failed(format!("{}: {error}", what.display()))
}

/// Why `manifest` cannot be installed beside the extensions in `root`: an MCP server name another
/// installed extension gives already. Its own earlier version is no other.
fn taken_server_name(manifest: &Manifest, root: &Path, host: &Host) -> Option<String> {
    if manifest.mcp_servers.is_empty() {
        return None;
    }
    list(root, host)
        .into_iter()
        .filter_map(|listed| listed.extension.ok())
        .filter(|other| other.manifest.id != manifest.id)
        .find_map(|other| {
            let server = manifest.mcp_servers.iter().find(|server| {
                other
                    .manifest
                    .mcp_servers
                    .iter()
                    .any(|theirs| theirs.name == server.name)
            })?;
            Some(format!(
                "{} gives the MCP server `{}` already; uninstall it first",
                other.manifest.name, server.name
            ))
        })
}

/// Glint's own folder for extensions' compiled code, beside the extensions folder `root`:
/// `<data>/compiled-extensions`. Only Glint writes there; the extension host reads it
/// (`glint_extension_host::HostOptions::cache`).
pub fn compiled_folder(root: &Path) -> PathBuf {
    root.with_file_name("compiled-extensions")
}

/// Checks the code of the extension of `manifest` in `dir`, if it has any: its
/// component is there, and this Glint gives what it asks for. It compiles the
/// component, and keeps what it compiled for the extension's first call.
fn check_code(manifest: &Manifest, dir: &Path, root: &Path) -> Result<(), Error> {
    let (Some(code), Some(info)) = (&manifest.code, manifest.code_info(dir)) else {
        return Ok(());
    };
    let path = dir.join(&info.wasm);
    let wasm = std::fs::read(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::Failed(format!(
                "{} is missing: build the extension's code (cargo build --release --target \
                 wasm32-wasip2) and copy the component there",
                path.display()
            ))
        } else {
            failed(&path, error)
        }
    })?;
    let compiled = compiled_folder(root);
    let checked = if manifest.panels.is_empty() {
        component::check_and_keep(&manifest.id, &wasm, &code.api, compiled)
    } else {
        component::check_panels(&manifest.id, &wasm, &code.api, Some(compiled))
    };
    checked.map_err(|error| Error::Code {
        wasm: code.wasm.clone(),
        error,
    })
}

/// The record in `root`, in install order (nothing when there is none or it
/// does not read).
pub fn records(root: &Path) -> Vec<Record> {
    let Ok(text) = std::fs::read_to_string(root.join(RECORD)) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        log::warn!("{}: not JSON", root.join(RECORD).display());
        return Vec::new();
    };
    value
        .get("extensions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry.get("id")?.as_str()?.to_string();
            if !is_id(&id) {
                return None;
            }
            let origin = match entry.get("from")? {
                Value::String(from) if from == "store" => Origin::Store,
                Value::Object(from) => Origin::Folder(PathBuf::from(from.get("folder")?.as_str()?)),
                _ => return None,
            };
            Some(Record {
                id,
                version: entry.get("version")?.as_str()?.to_string(),
                origin,
                accepted: entry
                    .get("permissions")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                earlier: entry.get("earlier").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect()
}

/// Writes `records` to `root`'s record, whole: a new file renamed over the
/// old.
fn write_records(root: &Path, records: &[Record]) -> Result<(), Error> {
    std::fs::create_dir_all(root).map_err(|error| failed(root, error))?;
    let entries: Vec<Value> = records
        .iter()
        .map(|record| {
            let mut entry = json!({
                "id": record.id,
                "version": record.version,
                "from": match &record.origin {
                    Origin::Store => json!("store"),
                    Origin::Folder(folder) => json!({ "folder": folder.to_string_lossy() }),
                },
                "permissions": record.accepted,
            });
            if record.earlier {
                entry["earlier"] = true.into();
            }
            entry
        })
        .collect();
    let text = serde_json::to_string_pretty(&json!({ "extensions": entries }))
        .map_err(|error| failed(&root.join(RECORD), error))?;
    let temporary = root.join(format!(
        ".{RECORD}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&temporary, text).map_err(|error| failed(&temporary, error))?;
    let record = root.join(RECORD);
    std::fs::rename(&temporary, &record).map_err(|error| {
        if let Err(error) = std::fs::remove_file(&temporary)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", temporary);
        }
        failed(&record, error)
    })
}

/// The folder of the extension `id` in `root`.
fn home(root: &Path, id: &str) -> PathBuf {
    root.join(id)
}

/// What the record says is installed in `root`, each id once: a folder
/// extension in the place of a store one of the same id. In install order.
pub fn list(root: &Path, host: &Host) -> Vec<Listed> {
    let all = records(root);
    let has_folder = |id: &str| {
        all.iter()
            .any(|r| r.id == id && matches!(r.origin, Origin::Folder(_)))
    };
    let has_store = |id: &str| all.iter().any(|r| r.id == id && r.origin == Origin::Store);
    let mut out = Vec::new();
    for record in &all {
        let shown = match &record.origin {
            // A folder extension of this id takes the store one's place.
            Origin::Store if has_folder(&record.id) => all
                .iter()
                .find(|r| r.id == record.id && matches!(r.origin, Origin::Folder(_))),
            Origin::Folder(_) if has_store(&record.id) => None,
            _ => Some(record),
        };
        if let Some(record) = shown {
            out.push(Listed {
                record: record.clone(),
                extension: read(root, record, host),
            });
        }
    }
    out
}

/// The extension `record` names, read.
fn read(root: &Path, record: &Record, host: &Host) -> Result<Installed, ReadError> {
    let (dir, downloads) = match &record.origin {
        Origin::Store => (
            home(root, &record.id).join(&record.version),
            home(root, &record.id).join(DOWNLOADS),
        ),
        Origin::Folder(folder) => (
            folder.clone(),
            home(root, &record.id).join(FOLDER_DOWNLOADS),
        ),
    };
    let manifest = Manifest::read(&dir, host)?;
    if manifest.id != record.id {
        return Err(ReadError::Unreadable(format!(
            "its id is now \"{}\", not \"{}\": install it again",
            manifest.id, record.id
        )));
    }
    // A folder stays linked to the author's copy. Editing its manifest must
    // not silently give an installed panel more data on the next reload.
    if !manifest.panels.is_empty()
        && identities(&manifest, host)
            .iter()
            .any(|identity| identity.starts_with("panel ") && !record.accepted.contains(identity))
    {
        return Err(ReadError::Unreadable(format!(
            "the panel permissions of {} changed. Install the extension again to review them.",
            record.id
        )));
    }
    if !manifest.editable_views.is_empty()
        && identities(&manifest, host)
            .iter()
            .any(|identity| identity.starts_with("edits ") && !record.accepted.contains(identity))
    {
        return Err(ReadError::Unreadable(format!(
            "the view permissions of {} changed. Install the extension again to review them.",
            record.id
        )));
    }
    Ok(Installed {
        manifest,
        origin: record.origin.clone(),
        dir,
        downloads,
        earlier: record.earlier,
    })
}

/// The identities of what `manifest` asks for on this system.
fn identities(manifest: &Manifest, host: &Host) -> Vec<String> {
    System::native()
        .map(|system| {
            super::permissions::sentences(manifest, system, host, &|_| None)
                .into_iter()
                .map(|sentence| sentence.identity)
                .collect()
        })
        .unwrap_or_default()
}

/// The `glint-extension.json` at the top of the `.tar.gz` `archive`.
pub(crate) fn manifest_in(archive: &[u8]) -> Result<String, Error> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let entries = tar
        .entries()
        .map_err(|error| Error::Failed(format!("not a .tar.gz: {error}")))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| Error::Failed(format!("damaged: {error}")))?;
        let path = entry
            .path()
            .map_err(|error| Error::Failed(format!("damaged: {error}")))?
            .into_owned();
        let top: Vec<_> = path
            .components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .collect();
        if top.len() == 1 && top[0].as_os_str() == FILE {
            let mut text = String::new();
            entry
                .by_ref()
                .take(4 * 1024 * 1024)
                .read_to_string(&mut text)
                .map_err(|error| Error::Failed(format!("{FILE}: {error}")))?;
            return Ok(text);
        }
    }
    Err(Error::Failed(format!(
        "the archive has no {FILE} at its top"
    )))
}

/// Installs the extension in the `.tar.gz` `archive` (with `glint-extension.json` at its top) into
/// `root`: checked against `host`, unpacked into a `.download-*` folder of its id and renamed into
/// `<root>/<id>/<version>`, then recorded as from the store. An older version goes; a folder
/// extension of the same id keeps its place. The store's archives are installed through here.
pub fn install_archive(archive: &[u8], root: &Path, host: &Host) -> Result<Installed, Error> {
    install_archive_checked(archive, root, host, false)
}

/// An automatic install must not replace a folder or a version installed while it fetched.
pub(crate) fn install_archive_checked(
    archive: &[u8],
    root: &Path,
    host: &Host,
    only_missing: bool,
) -> Result<Installed, Error> {
    if archive.len() as u64 > MAX_ARCHIVE {
        return Err(Error::Failed("the archive is too large".into()));
    }
    let text = manifest_in(archive)?;
    // Checked before anything is written; read again where it lands.
    let mut first = Manifest::parse(root, &text, host).map_err(Error::Manifest)?;
    if let Some(why) = taken_server_name(&first, root, host) {
        return Err(Error::Failed(why));
    }
    let home = home(root, &first.id);
    std::fs::create_dir_all(&home).map_err(|error| failed(&home, error))?;
    let staging = home.join(format!(
        ".download-{}-{}-{}",
        first.version,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        std::fs::create_dir_all(&staging).map_err(|error| failed(&staging, error))?;
        super::download::unpack(archive, "extension.tar.gz", &staging, &Cancel::default())
            .map_err(|error| Error::Failed(error.to_string()))?;
        // A tar member appearing later can replace the manifest read from the first
        // member. Check the bytes that would actually be installed before touching dest.
        let staged = staging.join(FILE);
        let written = std::fs::read(&staged).map_err(|error| failed(&staged, error))?;
        if written != text.as_bytes() {
            return Err(Error::Failed(format!(
                "the extracted {FILE} does not match the checked manifest"
            )));
        }
        // Before it takes an installed version's place.
        first.read_grammars(&staging).map_err(Error::Manifest)?;
        check_code(&first, &staging, root)?;
        let _turn = record_turn();
        let mut all = records(root);
        if only_missing && all.iter().any(|r| r.id == first.id) {
            return Err(Error::Failed(format!("{} is already installed", first.id)));
        }
        let dest = home.join(&first.version);
        if dest.exists() {
            std::fs::remove_dir_all(&dest).map_err(|error| failed(&dest, error))?;
        }
        std::fs::rename(&staging, &dest).map_err(|error| failed(&dest, error))?;
        let manifest = Manifest::read(&dest, host).map_err(Error::Manifest)?;
        let accepted = identities(&manifest, host);
        let record = Record {
            id: manifest.id.clone(),
            version: manifest.version.clone(),
            origin: Origin::Store,
            accepted,
            earlier: false,
        };
        let mut replaced_earlier = false;
        match all
            .iter_mut()
            .find(|r| r.id == record.id && r.origin == Origin::Store)
        {
            Some(existing) => {
                replaced_earlier = existing.earlier;
                *existing = record;
            }
            None => all.push(record),
        }
        write_records(root, &all)?;
        // The store's version took an earlier Glint's place: what that Glint
        // installed goes.
        if replaced_earlier && let Some(tool) = Tool::from_id(&manifest.id) {
            crate::tools::remove_earlier(root, tool);
        }
        // The older versions of the store's go (not its downloads, nor a
        // folder extension's).
        if let Ok(entries) = std::fs::read_dir(&home) {
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if entry.path().is_dir()
                    && name != manifest.version
                    && name != DOWNLOADS
                    && name != FOLDER_DOWNLOADS
                    && !name.starts_with(".download-")
                    && let Err(error) = std::fs::remove_dir_all(entry.path())
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("could not remove {:?}: {error}", entry.path());
                }
            }
        }
        Ok(Installed {
            downloads: home.join(DOWNLOADS),
            manifest,
            origin: Origin::Store,
            dir: dest,
            earlier: false,
        })
    })();
    if let Err(error) = std::fs::remove_dir_all(&staging)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", staging);
    }
    if result.is_err() && !records(root).iter().any(|r| r.id == first.id) {
        // Nothing of a first install is left.
        if let Err(error) = std::fs::remove_dir_all(&home)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", home);
        }
    }
    result
}

/// Links the extension in `folder` (an author's) into `root`: checked
/// against `host` and recorded as installed from that folder, not copied.
/// Linking it again reads it again. One with the id of a store extension
/// takes its place, with its own `folder-downloads/`.
pub fn link_folder(folder: &Path, root: &Path, host: &Host) -> Result<Installed, Error> {
    let folder = std::fs::canonicalize(folder)
        .map(|folder| without_verbatim(&folder))
        .map_err(|error| failed(folder, error))?;
    let manifest = Manifest::read(&folder, host).map_err(Error::Manifest)?;
    if let Some(why) = taken_server_name(&manifest, root, host) {
        return Err(Error::Failed(why));
    }
    check_code(&manifest, &folder, root)?;
    let _turn = record_turn();
    let mut all = records(root);
    let record = Record {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        origin: Origin::Folder(folder.clone()),
        accepted: identities(&manifest, host),
        earlier: false,
    };
    // One record for the folder, and one folder for the id: a folder linked
    // again keeps its place.
    let place = all.iter().position(|r| {
        matches!(&r.origin, Origin::Folder(linked) if *linked == folder)
            || (r.id == record.id && matches!(r.origin, Origin::Folder(_)))
    });
    all.retain(|r| {
        !(matches!(&r.origin, Origin::Folder(linked) if *linked == folder)
            || (r.id == record.id && matches!(r.origin, Origin::Folder(_))))
    });
    match place {
        Some(place) => all.insert(place.min(all.len()), record),
        None => all.push(record),
    }
    write_records(root, &all)?;
    Ok(Installed {
        downloads: home(root, &manifest.id).join(FOLDER_DOWNLOADS),
        manifest,
        origin: Origin::Folder(folder.clone()),
        dir: folder,
        earlier: false,
    })
}

/// Records the extension of `manifest`, in `<root>/<id>/<version>`, as a tool
/// an earlier Glint installed ([`Record::earlier`]); a store record of its id
/// already there keeps its place.
pub(crate) fn adopt(root: &Path, manifest: &Manifest, host: &Host) -> Result<(), Error> {
    let _turn = record_turn();
    let mut all = records(root);
    if all
        .iter()
        .any(|r| r.id == manifest.id && r.origin == Origin::Store)
    {
        return Ok(());
    }
    all.push(Record {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        origin: Origin::Store,
        accepted: identities(manifest, host),
        earlier: true,
    });
    write_records(root, &all)
}

/// Whether `root`'s record can be written without losing anything: there is
/// none, or every one of its entries reads.
pub(crate) fn record_reads(root: &Path) -> bool {
    if !root.join(RECORD).exists() {
        return true;
    }
    recorded_ids(root).is_some_and(|ids| ids.len() == records(root).len())
}

/// What an uninstall removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uninstalled {
    /// Where the extension removed came from.
    pub origin: Origin,
    /// What could not be removed now (a program that still runs, on
    /// Windows): the next start removes it.
    pub left: Vec<PathBuf>,
}

/// `path` without the `\\?\` prefix Windows' canonical paths carry, so it
/// reads as people write it.
pub fn without_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// Uninstalls the extension `id` from `root`. A folder extension: its
/// record and its `folder-downloads/` go; the author's folder stays, and so
/// does a store extension of the same id, which takes its place again. A
/// store extension: its record and its folder in `root` (every version, its
/// downloads). The record goes first: what cannot be removed now (a program
/// that still runs, on Windows) is said in [`Uninstalled::left`], and
/// [`tidy`] removes it at the next start.
pub fn uninstall(id: &str, root: &Path) -> Result<Uninstalled, Error> {
    if !is_id(id) {
        return Err(Error::NotInstalled(id.to_string()));
    }
    let turn = record_turn();
    let mut all = records(root);
    let home = home(root, id);
    if let Some(place) = all
        .iter()
        .position(|r| r.id == id && matches!(r.origin, Origin::Folder(_)))
    {
        let removed = all.remove(place);
        write_records(root, &all)?;
        drop(turn);
        let left = remove(&home.join(FOLDER_DOWNLOADS));
        // Nothing else of this id: its folder in `root` goes too.
        if let Err(error) = std::fs::remove_dir(&home)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", home);
        }
        return Ok(Uninstalled {
            origin: removed.origin,
            left,
        });
    }
    let Some(place) = all
        .iter()
        .position(|r| r.id == id && r.origin == Origin::Store)
    else {
        return Err(Error::NotInstalled(id.to_string()));
    };
    let removed = all.remove(place);
    write_records(root, &all)?;
    drop(turn);
    remove_earlier(root, &removed);
    Ok(Uninstalled {
        origin: Origin::Store,
        left: remove(&home),
    })
}

/// Uninstalls only the store's copy of `id` from `root` (a withdrawn version): its record, its
/// versions and its `downloads/`. A folder extension of the same id is the author's own: its record
/// and its `folder-downloads/` stay, and it keeps its place.
pub fn uninstall_store(id: &str, root: &Path) -> Result<Uninstalled, Error> {
    if !is_id(id) {
        return Err(Error::NotInstalled(id.to_string()));
    }
    let turn = record_turn();
    let mut all = records(root);
    let Some(place) = all
        .iter()
        .position(|r| r.id == id && r.origin == Origin::Store)
    else {
        return Err(Error::NotInstalled(id.to_string()));
    };
    let removed = all.remove(place);
    write_records(root, &all)?;
    drop(turn);
    remove_earlier(root, &removed);
    let home = home(root, id);
    if !all.iter().any(|r| r.id == id) {
        return Ok(Uninstalled {
            origin: Origin::Store,
            left: remove(&home),
        });
    }
    let mut left = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&home) {
        for entry in entries.filter_map(Result::ok) {
            if entry.file_name() != FOLDER_DOWNLOADS && entry.path().is_dir() {
                left.extend(remove(&entry.path()));
            }
        }
    }
    Ok(Uninstalled {
        origin: Origin::Store,
        left,
    })
}

/// Removes what an earlier Glint installed of the tool `record` stood for,
/// so the next start does not bring it back.
fn remove_earlier(root: &Path, record: &Record) {
    if record.earlier
        && let Some(tool) = Tool::from_id(&record.id)
    {
        crate::tools::remove_earlier(root, tool);
    }
}

/// Removes `dir` and what is in it; what could not be removed.
fn remove(dir: &Path) -> Vec<PathBuf> {
    if !dir.exists() || std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
        Vec::new()
    } else {
        vec![dir.to_path_buf()]
    }
}

/// The ids the record names, whatever shape each entry has; `None` when
/// there is no record or it does not read.
fn recorded_ids(root: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(root.join(RECORD)).ok()?;
    let value = serde_json::from_str::<Value>(&text).ok()?;
    Some(
        value
            .get("extensions")?
            .as_array()?
            .iter()
            .filter_map(|entry| entry.get("id")?.as_str().map(str::to_string))
            .collect(),
    )
}

/// What a stopped install or download left in `root`, the folder of an
/// extension no record names (an uninstall whose removal failed: Windows
/// cannot delete a running program), and every version of a download other
/// than the one its manifest names now: removed (at Glint's start, when
/// nothing runs them). Returns what could not be removed.
pub fn tidy(root: &Path, listed: &[Listed]) -> Vec<PathBuf> {
    let mut left = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return left;
    };
    // A record that does not read (a hand edit, a newer Glint's) removes
    // nothing: only a folder a record that reads does not name goes.
    let recorded = recorded_ids(root);
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_id(&name)
            && recorded
                .as_ref()
                .is_some_and(|recorded| !recorded.contains(&name))
        {
            if std::fs::remove_dir_all(&path).is_err() {
                left.push(path);
            }
            continue;
        }
        if let Ok(inner) = std::fs::read_dir(&path) {
            for inner in inner.filter_map(Result::ok) {
                let name = inner.file_name().to_string_lossy().into_owned();
                if name.starts_with(".download-")
                    && !super::download::unpacking_now(&inner.path(), &name)
                    && std::fs::remove_dir_all(inner.path()).is_err()
                {
                    left.push(inner.path());
                }
            }
        }
    }
    for listed in listed {
        let Ok(installed) = &listed.extension else {
            continue;
        };
        for download in &installed.manifest.downloads {
            let keep = download.version().to_string();
            left.extend(super::download::prune(
                &installed.downloads,
                &download.name,
                &keep,
                &|_| false,
            ));
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glint::stand_in::{Entry, tar_gz};
    use crate::glint::test_host;
    use crate::test_support::TempDir;

    fn manifest(id: &str, version: &str, extra: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "name": "{id} extension", "version": "{version}", "publisher": "me",
               "description": "A test extension.", "license": "MIT",
               "repository": "https://example.com/{id}", "glint": ">=0.5.0"{extra} }}"#
        )
    }

    const THEMED: &str = r#", "contributes": { "themes": [{ "label": "Test Dark", "uiTheme": "vs-dark", "path": "themes/dark.json" }] }"#;

    const PACK: &str = r#", "contributes":{"grammars":[
        {"language":"ada","label":"Ada","scopeName":"source.ada","path":"ada.json","extensions":[".ada"],"filenames":["Adafile"]},
        {"scopeName":"source.part","path":"part.json"}
    ]}"#;
    const ADA: &str = r#"{"scopeName":"source.ada","patterns":[{"include":"source.part"}]}"#;
    const PART: &str =
        r#"{"scopeName":"source.part","patterns":[{"match":"if","name":"keyword"}]}"#;

    #[test]
    fn grammar_pack_is_data_and_an_invalid_replacement_leaves_it_installed() {
        let root = TempDir::new("grammar-install");
        let text = manifest("ada", "1.0.0", PACK);
        let pack = |body: &str| {
            tar_gz(&[
                Entry::File(FILE, text.as_bytes()),
                Entry::File("ada.json", ADA.as_bytes()),
                Entry::File("part.json", body.as_bytes()),
            ])
            .expect("pack")
        };
        let install = |data: &[u8]| install_archive(data, root.path(), &test_host());
        let ok = install(&pack(PART)).expect("data-only grammar");
        assert!(ok.manifest.code.is_none());
        for invalid in [
            "{}",
            ADA,
            r#"{"scopeName":"source.part","patterns":false}"#,
            "bad JSON",
        ] {
            assert!(install(&pack(invalid)).is_err(), "{invalid}");
            assert_eq!(
                std::fs::read_to_string(ok.dir.join("part.json")).unwrap(),
                PART
            );
        }
        assert_eq!(
            list(root.path(), &test_host())[0].extension.as_ref(),
            Ok(&ok)
        );
    }

    #[test]
    fn grammar_paths_and_associations_are_checked_before_use() {
        let parse = |extra: &str| {
            Manifest::parse(
                Path::new("pack"),
                &manifest("ada", "1.0.0", extra),
                &test_host(),
            )
        };
        parse(PACK).expect("a new language and a private scope");
        for (valid, invalid) in [
            ("ada.json", "../ada.json"),
            ("source.part", "source.ada"),
            ("source.part", "source space"),
            ("Adafile", "../Adafile"),
            (".ada", "*"),
            (".ada", "."),
            ("filenames", "filename"),
            ("\"ada\"", "\"plaintext\""),
            ("\"ada\"", "\"a b\""),
        ] {
            let changed = PACK.replace(valid, invalid);
            assert!(parse(&changed).is_err(), "{changed}");
        }
        let commented = |comments: &str| {
            parse(&PACK.replace(
                r#""label":"Ada","#,
                &format!(r#""label":"Ada","comments":{comments},"#),
            ))
        };
        let both = commented(r#"{"lineComment":"--","blockComment":["{-","-}"]}"#).unwrap();
        let ada = both.grammar_languages().next().unwrap();
        assert_eq!(ada.comments.line.as_deref(), Some("--"));
        assert_eq!(ada.comments.block, Some(("{-".into(), "-}".into())));
        for invalid in [
            "{}",
            r#""--""#,
            r#"{"lineComment":""}"#,
            r#"{"lineComment":"-- "}"#,
            r#"{"blockComment":["","-}"]}"#,
            r#"{"lineComment":"--\n"}"#,
            r#"{"lineComment":"--","blockComment":["{-"]}"#,
            r#"{"blockComment":["{-","-}","-"]}"#,
            r#"{"line":"--"}"#,
        ] {
            assert!(commented(invalid).is_err(), "{invalid}");
        }
        let dir = TempDir::new("grammar-read");
        dir.write(FILE, &manifest("ada", "1.0.0", PACK));
        dir.write("ada.json", ADA);
        assert!(
            Manifest::read(dir.path(), &test_host()).is_err(),
            "missing embedded grammar"
        );
        dir.write(
            "part.json",
            &format!("{PART}{}", " ".repeat(2 * 1024 * 1024)),
        );
        assert!(
            Manifest::read(dir.path(), &test_host()).is_err(),
            "oversized"
        );
    }

    #[test]
    fn grammar_staging_checks_the_manifest_that_will_be_installed() {
        let root = TempDir::new("grammar-shadow");
        let original = manifest("demo", "1.0.0", PACK);
        let contents = |shadow: &str| {
            tar_gz(&[
                Entry::File(FILE, original.as_bytes()),
                Entry::File("ada.json", ADA.as_bytes()),
                Entry::File("part.json", PART.as_bytes()),
                Entry::File(FILE, shadow.as_bytes()),
            ])
            .expect("archive")
        };
        let install = |tar: &[u8]| install_archive(tar, root.path(), &test_host());
        let first = install(&archive("demo", "1.0.0")).expect("the existing install");
        install(&contents("{}")).expect_err("the last entry is invalid");
        assert!(first.dir.join("themes/dark.json").is_file());
        install(&contents(&manifest("other", "1.0.0", ""))).expect_err("a different manifest");
        assert_eq!(
            list(root.path(), &test_host())[0].extension.as_ref(),
            Ok(&first)
        );
    }

    #[test]
    fn grammar_rejects_malformed_repositories_and_captures_before_replacement() {
        let root = TempDir::new("grammar-named");
        let text = manifest("demo", "1.0.0", PACK);
        let pack = |body: &str| {
            tar_gz(&[
                Entry::File(FILE, text.as_bytes()),
                Entry::File("ada.json", ADA.as_bytes()),
                Entry::File("part.json", body.as_bytes()),
            ])
            .unwrap()
        };
        let install = |tar: &[u8]| install_archive(tar, root.path(), &test_host());
        let first = install(&pack(PART)).expect("working pack");
        for rule in [
            r#"{"match":42}"#,
            r#"{"match":"if","name":false}"#,
            r#"{"begin":"if","end":{}}"#,
            r#"{"match":"(if)","captures":{"1":{"name":true}}}"#,
        ] {
            let body = format!(
                r##"{{"scopeName":"source.part","patterns":[{{"include":"#word"}}],"repository":{{"word":{rule}}}}}"##
            );
            install(&pack(&body)).expect_err(rule);
            assert_eq!(
                std::fs::read_to_string(first.dir.join("part.json")).unwrap(),
                PART
            );
        }
    }

    #[test]
    fn grammar_nested_rules_and_error_sources_are_checked() {
        let dir = TempDir::new("grammar-nested");
        dir.write(FILE, &manifest("ada", "1.0.0", PACK));
        dir.write("ada.json", ADA);
        for patterns in [r#"{"patterns":[null]}"#, r#"{"patterns":[{"match":42}]}"#] {
            dir.write(
                "part.json",
                &format!(r#"{{"scopeName":"source.part","patterns":[{patterns}]}}"#),
            );
            Manifest::read(dir.path(), &test_host()).expect_err("malformed embedded rule");
        }
        dir.write("part.json", "{");
        let failure = Manifest::read(dir.path(), &test_host()).expect_err("malformed JSON");
        assert!(failure.to_string().contains("part.json"));
        assert!(std::error::Error::source(&failure).is_some());
    }

    #[test]
    fn grammar_file_io_is_preserved_through_the_manifest() {
        let dir = TempDir::new("grammar-error");
        dir.write(FILE, &manifest("ada", "1.0.0", PACK));
        let missing = Manifest::read(dir.path(), &test_host()).expect_err("missing file");
        let mut cause = std::error::Error::source(&missing);
        while let Some(error) = cause {
            if let Some(io) = error.downcast_ref::<std::io::Error>() {
                assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
                return;
            }
            cause = error.source();
        }
        panic!("no typed source in {missing}");
    }

    #[test]
    fn grammar_language_ids_are_safe_snippet_file_names() {
        for id in ["nul", "LPT1", "con.alias", "COM3", "PRN"] {
            let text = manifest(
                "demo",
                "1.0.0",
                &PACK.replace("\"ada\"", &format!("\"{id}\"")),
            );
            Manifest::parse(Path::new("pack"), &text, &test_host()).expect_err(id);
        }
    }

    #[test]
    fn grammar_top_level_patterns_must_be_rules() {
        let dir = TempDir::new("grammar-rules");
        dir.write(FILE, &manifest("ada", "1.0.0", PACK));
        dir.write("part.json", PART);
        for rules in [
            "[]",
            "[null]",
            "[false]",
            r#"[{"match":42}]"#,
            r#"[{"include":true}]"#,
        ] {
            dir.write(
                "ada.json",
                &format!(r#"{{"scopeName":"source.ada","patterns":{rules}}}"#),
            );
            assert!(Manifest::read(dir.path(), &test_host()).is_err(), "{rules}");
        }
        // The version check runs before any attempt to read a future field or the file.
        dir.write(
            FILE,
            &manifest("ada", "1.0.0", PACK).replace(">=0.5.0", ">=0.13.0"),
        );
        assert!(matches!(
            Manifest::read(dir.path(), &test_host()),
            Err(ReadError::NeedsGlint { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn grammar_cannot_read_through_a_link_out_of_a_folder() {
        let dir = TempDir::new("grammar-link");
        dir.write("pack/glint-extension.json", &manifest("ada", "1.0.0", PACK));
        dir.write("pack/ada.json", ADA);
        let outside = dir.write("outside.json", PART);
        std::os::unix::fs::symlink(outside, dir.path().join("pack/part.json")).unwrap();
        Manifest::read(&dir.path().join("pack"), &test_host()).expect_err("outside the pack");
    }

    fn archive(id: &str, version: &str) -> Vec<u8> {
        let text = manifest(id, version, THEMED);
        tar_gz(&[
            Entry::File(FILE, text.as_bytes()),
            Entry::File("themes/dark.json", b"{ \"type\": \"dark\" }"),
        ])
        .expect("archive")
    }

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

    #[test]
    fn editable_views_cannot_gain_permission_on_reload() {
        let author = TempDir::new("linked-views");
        let root = TempDir::new("installed-views");
        let mut linked = Record {
            id: "board".into(),
            version: "1.0.0".into(),
            origin: Origin::Folder(author.path().into()),
            accepted: vec!["runs code".into(), "shows *.board".into()],
            earlier: false,
        };
        author.write(
            FILE,
            &manifest(
                "board",
                "1.0.0",
                r#",
            "code": { "wasm": "extension.wasm", "api": "0.3" },
            "contributes": { "views": [
                { "id": "board.view", "title": "Board", "files": ["*.board"], "edits": true }
            ] }"#,
            ),
        );
        let load = |record: &Record| read(root.path(), record, &test_host());
        let error = load(&linked).expect_err("the linked manifest asks for more");
        assert!(error.to_string().contains("Install the extension again"));
        linked.accepted.push("edits *.board".into());
        load(&linked).expect("reviewed on reinstall");
    }

    /// An extension's component is checked before anything of it is in place, in an archive and in
    /// an author's folder; the version installed before stays.
    #[test]
    fn code_is_checked_at_install() {
        const PROBE: &[u8] =
            include_bytes!("../../../glint-extension-host/tests/fixtures/probe.wasm");
        const SOCKETS: &[u8] =
            include_bytes!("../../../glint-extension-host/tests/fixtures/sockets.wasm");
        const NEWER: &[u8] =
            include_bytes!("../../../glint-extension-host/tests/fixtures/newer-api.wasm");
        let root = TempDir::new("installed-code");
        let text = |version: &str| {
            manifest(
                "probe",
                version,
                r#", "code": { "wasm": "code/probe.wasm", "api": "0.1" },
                   "contributes": { "commands": [{ "id": "probe.print", "title": "Print" }] }"#,
            )
        };
        let archive = |version: &str, wasm: Option<&[u8]>| {
            let text = text(version);
            let mut files = vec![Entry::File(FILE, text.as_bytes())];
            files.extend(wasm.map(|wasm| Entry::File("code/probe.wasm", wasm)));
            tar_gz(&files).expect("archive")
        };
        let install = |archive: &[u8]| install_archive(archive, root.path(), &test_host());
        let installed = install(&archive("1.0.0", Some(PROBE))).expect("it runs in Glint");
        assert!(installed.manifest.code.is_some());
        for (wasm, said) in [
            (
                Some(SOCKETS),
                "code/probe.wasm: imports wasi:sockets, which Glint does not give",
            ),
            (Some(NEWER), "Needs a newer Glint"),
            (
                Some(b"not wasm".as_slice()),
                "is not a component Glint can run",
            ),
            (None, "is missing"),
        ] {
            let error = install(&archive("1.1.0", wasm)).expect_err(said);
            assert!(error.to_string().contains(said), "{error}");
            assert_eq!(records(root.path())[0].version, "1.0.0");
            assert_eq!(names(&root.path().join("probe")), ["1.0.0"]);
        }

        let author = TempDir::new("installed-code-author");
        author.write(FILE, &text("2.0.0"));
        let error = link_folder(author.path(), root.path(), &test_host())
            .expect_err("nothing is built yet");
        assert!(
            error
                .to_string()
                .contains("cargo build --release --target wasm32-wasip2"),
            "{error}"
        );
        author.write("code/README", "the component goes here");
        std::fs::write(author.path().join("code/probe.wasm"), PROBE).expect("built");
        link_folder(author.path(), root.path(), &test_host()).expect("built and linked");
    }

    /// A server name another installed connector gives is refused for the second one at install; a
    /// new version of the same connector is not.
    #[test]
    fn a_taken_mcp_server_name_is_refused() {
        let root = TempDir::new("installed-mcp-name");
        let connector = |id: &str, version: &str| {
            let text = manifest(
                id,
                version,
                r#", "contributes": { "mcpServers": [{ "name": "linear", "remote": { "url": "https://mcp.linear.app/mcp" } }] }"#,
            );
            tar_gz(&[Entry::File(FILE, text.as_bytes())]).expect("archive")
        };
        install_archive(&connector("linear", "1.0.0"), root.path(), &test_host())
            .expect("the first one");
        install_archive(&connector("linear", "1.1.0"), root.path(), &test_host())
            .expect("its own update");
        let refused = install_archive(&connector("linear-two", "1.0.0"), root.path(), &test_host())
            .expect_err("the second one");
        assert_eq!(
            refused.to_string(),
            "linear extension gives the MCP server `linear` already; uninstall it first"
        );
        assert_eq!(
            records(root.path())
                .into_iter()
                .map(|r| r.id)
                .collect::<Vec<_>>(),
            ["linear"]
        );
    }

    /// Installs and uninstalls that run at once each keep their change to the record (the store's
    /// check removes several withdrawn extensions while it updates another).
    #[test]
    fn installs_at_once_all_stay_recorded() {
        let root = crate::test_support::TempDir::new("installed-at-once");
        let ids: Vec<String> = (0..8).map(|n| format!("ext{n}")).collect();
        std::thread::scope(|scope| {
            for id in &ids {
                let root = root.path();
                scope.spawn(move || {
                    install_archive(&archive(id, "1.0.0"), root, &test_host()).expect("installed")
                });
            }
        });
        let mut recorded: Vec<String> = records(root.path()).into_iter().map(|r| r.id).collect();
        recorded.sort();
        assert_eq!(recorded, ids);
        std::thread::scope(|scope| {
            for id in ids.iter().take(4) {
                let root = root.path();
                scope.spawn(move || uninstall_store(id, root).expect("uninstalled"));
            }
        });
        let mut left: Vec<String> = records(root.path()).into_iter().map(|r| r.id).collect();
        left.sort();
        assert_eq!(left, ids[4..].to_vec());
    }

    /// An archive goes in `<id>/<version>`, recorded as from the store; a new version replaces the
    /// old.
    #[test]
    fn installs_an_archive() {
        let data = TempDir::new("glint-installed-archive");
        let root = data.path().join("extensions");
        let host = test_host();
        let installed =
            install_archive(&archive("themed", "1.0.0"), &root, &host).expect("installed");
        assert_eq!(installed.dir, root.join("themed").join("1.0.0"));
        assert_eq!(installed.downloads, root.join("themed").join(DOWNLOADS));
        assert_eq!(installed.origin, Origin::Store);
        assert_eq!(
            installed.manifest.themes[0].path,
            installed.dir.join("themes").join("dark.json")
        );
        assert!(installed.manifest.themes[0].path.is_file());
        assert_eq!(names(&root), ["installed.json", "themed"]);
        assert_eq!(
            names(&root.join("themed")),
            ["1.0.0"],
            "no download folder left"
        );
        let all = list(&root, &host);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].record.id, "themed");
        assert_eq!(all[0].record.version, "1.0.0");
        assert_eq!(all[0].record.origin, Origin::Store);
        assert_eq!(all[0].record.accepted, ["color themes"]);
        assert_eq!(all[0].extension.as_ref().ok(), Some(&installed));
        // A newer version: in its place, the old one gone.
        install_archive(&archive("themed", "1.1.0"), &root, &host).expect("updated");
        assert_eq!(names(&root.join("themed")), ["1.1.0"]);
        let all = list(&root, &host);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].record.version, "1.1.0");
        // What is refused leaves nothing: a wrong manifest, one that is not at the top, and a
        // path out of the folder (`download::unpack` has the table of those).
        let (extra, nested, evil) = (
            manifest("broken", "1.0.0", ", \"extra\": 1"),
            manifest("nested", "1.0.0", ""),
            manifest("evil", "1.0.0", ""),
        );
        let refused: &[(&[Entry<'_>], &str)] = &[
            (
                &[Entry::File(FILE, extra.as_bytes())],
                "unknown field `extra`",
            ),
            (
                &[Entry::File("x/glint-extension.json", nested.as_bytes())],
                "the archive has no glint-extension.json at its top",
            ),
            (
                &[
                    Entry::File(FILE, evil.as_bytes()),
                    Entry::File("../../../outside.txt", b"x"),
                ],
                "the download has a path outside its folder",
            ),
        ];
        for (entries, words) in refused {
            let archive = tar_gz(entries).expect("archive");
            let error = install_archive(&archive, &root, &host).expect_err(words);
            assert!(error.to_string().contains(words), "{error}");
            assert_eq!(names(&root), ["installed.json", "themed"]);
            assert_eq!(names(data.path()), ["extensions"]);
        }
        // A broken extension stays listed, with why.
        std::fs::write(root.join("themed").join("1.1.0").join(FILE), "{ broken").expect("break");
        let all = list(&root, &host);
        assert_eq!(all.len(), 1);
        all[0].extension.as_ref().unwrap_err();
    }

    /// A folder is recorded, not copied; linking it again reads it again.
    #[test]
    fn links_a_folder() {
        let data = TempDir::new("glint-installed-link");
        let root = data.path().join("extensions");
        let author = data.path().join("my-extension");
        let host = test_host();
        data.write(
            "my-extension/glint-extension.json",
            &manifest("mine", "0.1.0", THEMED),
        );
        data.write("my-extension/themes/dark.json", "{}");
        let installed = link_folder(&author, &root, &host).expect("linked");
        let author = without_verbatim(&std::fs::canonicalize(&author).expect("canonical"));
        assert_eq!(installed.dir, author);
        assert_eq!(installed.origin, Origin::Folder(author.clone()));
        assert_eq!(
            installed.downloads,
            root.join("mine").join(FOLDER_DOWNLOADS)
        );
        assert!(!root.join("mine").exists(), "nothing is copied");
        // Edited, then linked again: read again, still one record.
        data.write(
            "my-extension/glint-extension.json",
            &manifest("mine", "0.2.0", THEMED),
        );
        link_folder(&author, &root, &host).expect("linked again");
        let all = list(&root, &host);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].record.version, "0.2.0");
        assert_eq!(
            all[0]
                .extension
                .as_ref()
                .map(|e| e.manifest.version.as_str()),
            Ok("0.2.0")
        );
        // A wrong one is refused with its line and column, and the record
        // stays as it was.
        data.write(
            "my-extension/glint-extension.json",
            "{\n  \"glint\": \">=0.5.0\",\n  \"languageServer\": []\n}",
        );
        let error = link_folder(&author, &root, &host).expect_err("refused");
        assert_eq!(
            error.to_string(),
            "glint-extension.json:3:3: unknown field `languageServer`"
        );
        assert_eq!(records(&root).len(), 1);
    }

    /// Uninstalling a folder extension keeps the author's folder.
    #[test]
    fn uninstall_keeps_a_folder_extensions_files() {
        let data = TempDir::new("glint-installed-uninstall");
        let root = data.path().join("extensions");
        let host = test_host();
        let author = data.path().join("work");
        data.write("work/glint-extension.json", &manifest("work", "0.1.0", ""));
        link_folder(&author, &root, &host).expect("linked");
        data.write("extensions/work/folder-downloads/tool/1.0.0/tool", "x");
        assert_eq!(
            uninstall("work", &root).map(|u| u.origin),
            Ok(Origin::Folder(without_verbatim(
                &std::fs::canonicalize(&author).expect("c")
            )))
        );
        assert!(author.join(FILE).is_file(), "the author's folder stays");
        assert!(!root.join("work").exists());
        assert!(list(&root, &host).is_empty());
        // A store extension: its folder, every version and its downloads.
        install_archive(&archive("themed", "1.0.0"), &root, &host).expect("installed");
        data.write("extensions/themed/downloads/tool/1.0.0/tool", "x");
        data.write("extensions/keep.txt", "beside");
        assert_eq!(
            uninstall("themed", &root).map(|u| u.origin),
            Ok(Origin::Store)
        );
        assert!(!root.join("themed").exists());
        assert!(root.join("keep.txt").is_file());
        assert!(list(&root, &host).is_empty());
        // Not installed, and an id that would be a path.
        assert_eq!(
            uninstall("themed", &root),
            Err(Error::NotInstalled("themed".into()))
        );
        uninstall("..", &root).unwrap_err();
        uninstall("../extensions", &root).unwrap_err();
        assert!(root.join("keep.txt").is_file());
    }

    /// A folder extension with a store extension's id takes its place with its own downloads;
    /// uninstalling it brings the store's back untouched, and removing the store's leaves it.
    #[test]
    fn a_folder_extension_shadows_the_stores() {
        let data = TempDir::new("glint-installed-shadow");
        let root = data.path().join("extensions");
        let host = test_host();
        let store = install_archive(&archive("themed", "1.0.0"), &root, &host).expect("installed");
        data.write("extensions/themed/downloads/tool/1.0.0/tool", "store's");
        let before = names(&root.join("themed"));
        let author = data.path().join("themed-dev");
        data.write(
            "themed-dev/glint-extension.json",
            &manifest("themed", "2.0.0-dev", ""),
        );
        let linked = link_folder(&author, &root, &host).expect("linked");
        assert_eq!(linked.downloads, root.join("themed").join(FOLDER_DOWNLOADS));
        let all = list(&root, &host);
        assert_eq!(all.len(), 1, "one extension of the id");
        assert!(matches!(all[0].record.origin, Origin::Folder(_)));
        assert_eq!(all[0].record.version, "2.0.0-dev");
        // The store's files and record stay, unused.
        assert_eq!(names(&root.join("themed")), before);
        assert_eq!(records(&root).len(), 2);
        // Its own downloads; uninstalled: the store's is back as it was.
        data.write(
            "extensions/themed/folder-downloads/tool/9.0.0/tool",
            "author's",
        );
        assert!(matches!(
            uninstall("themed", &root).map(|u| u.origin),
            Ok(Origin::Folder(_))
        ));
        assert_eq!(names(&root.join("themed")), before);
        assert_eq!(
            std::fs::read_to_string(root.join("themed/downloads/tool/1.0.0/tool"))
                .expect("store's"),
            "store's"
        );
        let all = list(&root, &host);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].extension.as_ref().ok(), Some(&store));

        // The other way round: the store withdraws its copy, and the author's stays with its
        // downloads.
        link_folder(&author, &root, &host).expect("linked again");
        data.write("extensions/themed/folder-downloads/tool/9.0.0/tool", "x");
        uninstall_store("themed", &root).expect("the store's copy goes");
        assert_eq!(names(&root.join("themed")), [FOLDER_DOWNLOADS]);
        let left = records(&root);
        assert_eq!(left.len(), 1);
        assert!(matches!(left[0].origin, Origin::Folder(_)));
        assert!(author.join(FILE).is_file());
        assert_eq!(
            uninstall_store("themed", &root),
            Err(Error::NotInstalled("themed".into())),
            "no store copy is left"
        );
    }

    /// Files that cannot be removed now (a program that still runs, on Windows) leave the
    /// extension uninstalled, and the uninstall says what is left.
    #[test]
    fn uninstall_says_what_it_could_not_remove() {
        let data = TempDir::new("glint-installed-uninstall-busy");
        let root = data.path().join("extensions");
        let host = test_host();
        install_archive(&archive("themed", "1.0.0"), &root, &host).expect("installed");
        // A folder that is a file cannot be removed as a folder, on any system and by any
        // user.
        let home = root.join("themed");
        std::fs::remove_dir_all(&home).expect("removed by hand");
        std::fs::write(&home, "busy").expect("a file in its place");
        assert_eq!(
            uninstall("themed", &root),
            Ok(Uninstalled {
                origin: Origin::Store,
                left: vec![home],
            })
        );
        assert!(list(&root, &host).is_empty(), "it is uninstalled");
    }

    /// A folder linked on Windows is recorded and shown
    /// without the `\\?\` prefix canonicalizing adds.
    #[test]
    fn verbatim_prefixes_are_dropped() {
        assert_eq!(
            without_verbatim(Path::new(r"\\?\C:\Users\me\dusk")),
            PathBuf::from(r"C:\Users\me\dusk")
        );
        assert_eq!(
            without_verbatim(Path::new(r"\\?\UNC\server\share\dusk")),
            PathBuf::from(r"\\server\share\dusk")
        );
        assert_eq!(
            without_verbatim(Path::new("/home/me/dusk")),
            PathBuf::from("/home/me/dusk")
        );
    }

    /// What a stop left and a failed uninstall's folder go at start. What the record names
    /// stays, and a record that does not read removes nothing.
    #[test]
    fn tidy_removes_only_what_no_record_names() {
        let data = TempDir::new("glint-installed-tidy");
        let root = data.path().join("extensions");
        install_archive(&archive("themed", "1.0.0"), &root, &test_host()).expect("installed");
        data.write("extensions/gone/1.0.0/glint-extension.json", "{}");
        data.write("extensions/notes.txt", "beside");
        // What a stopped run left two hours ago (a younger one may be another Glint's
        // download under way).
        let stopped = root.join("themed").join(".download-1.1.0-1-1");
        std::fs::create_dir_all(&stopped).expect("a folder");
        // A folder's time is set through a handle only where a folder opens as a file.
        #[cfg(unix)]
        std::fs::File::open(&stopped)
            .and_then(|folder| {
                folder.set_modified(
                    std::time::SystemTime::now() - std::time::Duration::from_secs(7200),
                )
            })
            .expect("aged");

        std::fs::write(root.join(RECORD), "{").expect("broken record");
        assert!(tidy(&root, &[]).is_empty());
        assert_eq!(
            names(&root),
            ["gone", "installed.json", "notes.txt", "themed"]
        );
        // An entry of a newer Glint's shape names its folder all the same.
        std::fs::write(
            root.join(RECORD),
            r#"{ "extensions": [{ "id": "themed", "from": { "registry": "x" } }] }"#,
        )
        .expect("record");
        assert!(tidy(&root, &[]).is_empty());
        assert_eq!(names(&root), ["installed.json", "notes.txt", "themed"]);
        assert!(root.join("themed").join("1.0.0").is_dir());
        #[cfg(unix)]
        assert!(!stopped.exists());
    }
}
