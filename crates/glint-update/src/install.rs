//! Putting a downloaded version in place of the running app.
//!
//! The archive is unpacked next to nothing important, checked, then swapped
//! with the installed copy by renames in its own folder. The running process
//! keeps the files it has open, so the swap happens while Glint runs and the new
//! version is what the next start (or "Restart to Update") opens. Nothing here
//! needs a helper process or administrator rights; where the folder cannot be
//! written, [`check_installable`] says so before anything is downloaded.
//!
//! What an installed copy looks like differs between systems. That is a value
//! here ([`Layout`]), not a `cfg`: an [`Installation`] is found from the path of
//! its executable, and every layout's rules run in the tests on any machine.
//!
//! | [`Layout`] | On disk | Replaced |
//! |---|---|---|
//! | `MacBundle` | `Glint.app/Contents/MacOS/Glint` | whole, by two renames beside it |
//! | `LinuxDir` | `glint.app/bin/glint`, `glint.app/release.json` | whole, the same way |
//! | `WindowsDir` | `Glint\Glint.exe`, `Glint\release.json` | entry by entry, inside the folder |
//!
//! Windows differs because it cannot rename a folder that holds a running
//! program, while it can rename the running `.exe` itself.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use glint_platform::Platform;

use crate::notes::Notes;
use semver::Version;
use serde::{Deserialize, Serialize};

/// How an installed copy of Glint is laid out on disk, and so how an update
/// takes its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layout {
    /// macOS: the bundle `Glint.app`, its executable in `Contents/MacOS/`. The
    /// bundle is replaced as a whole.
    MacBundle,
    /// Linux: an app folder (a release names it `glint.app`) with the executable
    /// in `bin/`, `share/…` beside it and `release.json` at its top. The folder
    /// is replaced as a whole.
    LinuxDir,
    /// Windows: the install folder with `<name>.exe` and `release.json` at its
    /// top. Its entries are replaced one by one, and what an installer keeps
    /// there for itself (`unins000.exe`) is left alone.
    WindowsDir,
}

impl Layout {
    /// The layout of a copy installed on `platform`.
    pub const fn of(platform: Platform) -> Self {
        match platform {
            Platform::Mac => Self::MacBundle,
            Platform::Linux => Self::LinuxDir,
            Platform::Windows => Self::WindowsDir,
        }
    }

    /// Where a release keeps its notes (`CHANGELOG.md`) inside the app, so the
    /// running version can show an installed update's notes before the restart:
    /// `Contents/Resources/` of a bundle, the top of the other layouts' folder.
    pub const fn notes_path(self) -> &'static str {
        match self {
            Self::MacBundle => "Contents/Resources/CHANGELOG.md",
            Self::LinuxDir | Self::WindowsDir => "CHANGELOG.md",
        }
    }
}

/// An installed copy of Glint that an update can replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    /// How it is laid out.
    pub layout: Layout,
    /// What an update replaces: the bundle (`/Applications/Glint.app`), the app
    /// folder (`~/.local/glint.app`) or the install folder
    /// (`…\Programs\Glint`).
    pub root: PathBuf,
    /// The program inside `root`: `Contents/MacOS/Glint`, `bin/glint`,
    /// `Glint.exe`.
    pub executable: PathBuf,
}

impl Installation {
    /// The installation `executable` belongs to, going by where it sits: in
    /// `X.app/Contents/MacOS/` on macOS; in the `bin/` of a folder that holds
    /// `release.json` on Linux; an `.exe` beside `release.json` on Windows.
    /// `None` for a bare binary such as a `cargo run` build, which no update
    /// should replace.
    pub fn of_executable(executable: &Path, platform: Platform) -> Option<Self> {
        let layout = Layout::of(platform);
        let root = match layout {
            Layout::MacBundle => bundle_of(executable)?,
            Layout::LinuxDir => {
                let bin = executable.parent()?;
                let root = bin.parent()?;
                (bin.file_name()? == "bin" && is_stamped(root)).then(|| root.to_path_buf())?
            }
            Layout::WindowsDir => {
                let root = executable.parent()?;
                let is_program = executable
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
                (is_program && is_stamped(root)).then(|| root.to_path_buf())?
            }
        };
        Some(Self {
            layout,
            root,
            executable: executable.to_path_buf(),
        })
    }

    /// What to start so the installed version runs: the bundle on macOS (the
    /// system opens a bundle, not the file inside it), the executable elsewhere.
    pub fn restart_target(&self) -> &Path {
        match self.layout {
            Layout::MacBundle => &self.root,
            Layout::LinuxDir | Layout::WindowsDir => &self.executable,
        }
    }

    /// The folder [`install`] makes its renames in, which therefore has to be
    /// writable: beside the bundle or the app folder, inside the Windows folder.
    fn swap_dir(&self) -> &Path {
        match self.layout {
            Layout::MacBundle | Layout::LinuxDir => self.root.parent().unwrap_or(Path::new("/")),
            Layout::WindowsDir => &self.root,
        }
    }

    /// Where the executable is inside `root` (`bin/glint`): an update has to
    /// hold one at the same place.
    fn executable_in_root(&self) -> Result<&Path> {
        self.executable.strip_prefix(&self.root).map_err(|_| {
            anyhow!(
                "{} is not inside {}",
                self.executable.display(),
                self.root.display()
            )
        })
    }
}

/// Whether `root` is a released app folder: it holds `release.json`. A folder
/// without a name (the `bin/glint` of a relative path) is not one: the file
/// would be looked for wherever the process happens to stand.
fn is_stamped(root: &Path) -> bool {
    !root.as_os_str().is_empty() && root.join(ReleaseInfo::FILE_NAME).is_file()
}

/// The app bundle that holds `executable` (`…/Glint.app` for
/// `…/Glint.app/Contents/MacOS/Glint`); `None` for a bare binary such as a
/// `cargo run` build.
pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app")
        .then(|| app.to_path_buf())
}

/// The installation this process runs from, when it is one that can be
/// replaced. Ask once, at start: after an update the process's own path names
/// the copy that was moved aside.
pub fn running_installation() -> Option<Installation> {
    let executable = std::env::current_exe().ok()?;
    Installation::of_executable(&real_path(executable), Platform::native())
}

/// Started through a symlink (a `glint` command on the PATH, such as
/// `~/.local/bin/glint`): the real place, where the rest of the app is.
fn real_path(executable: PathBuf) -> PathBuf {
    match executable.canonicalize() {
        Ok(real) => without_verbatim_prefix(&real).unwrap_or(executable),
        Err(_) => executable,
    }
}

/// `path` without the `\\?\` that Windows puts before a canonical path
/// (`\\?\C:\Users\…`). That form is for the system's own calls: shown to a
/// person, compared with other paths or handed to another program it only gets
/// in the way. `None` when the path has no everyday spelling (`\\?\Volume{…}\`).
fn without_verbatim_prefix(path: &Path) -> Option<PathBuf> {
    let text = path.to_str()?;
    let Some(rest) = text.strip_prefix(r"\\?\") else {
        return Some(path.to_path_buf());
    };
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        // \\?\UNC\server\share is \\server\share.
        return Some(PathBuf::from(format!(r"\\{share}")));
    }
    let drive = rest.as_bytes();
    (drive.len() >= 3 && drive[0].is_ascii_alphabetic() && drive[1] == b':' && drive[2] == b'\\')
        .then(|| PathBuf::from(rest))
}

/// What a released app folder says about itself, in `release.json` at its top:
///
/// ```json
/// {"version":"0.2.0","platform":"linux-x86_64"}
/// ```
///
/// Linux and Windows have no `Info.plist`. The file marks a folder as a release
/// (a `cargo run` build has none, and is never replaced), and lets an unpacked
/// update be checked before it takes the place of the installed copy.
/// `glint-release stamp` writes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    /// The version (semver).
    pub version: String,
    /// The platform it was built for, as the feed names it (`linux-x86_64`).
    pub platform: String,
}

impl ReleaseInfo {
    /// The file's name inside the app folder.
    pub const FILE_NAME: &'static str = "release.json";

    /// The stamp of `version` built for `platform`.
    pub fn new(version: &Version, platform: &str) -> Self {
        Self {
            version: version.to_string(),
            platform: platform.to_owned(),
        }
    }

    /// The version.
    pub fn version(&self) -> Result<Version> {
        Version::parse(self.version.trim())
            .with_context(|| format!("{} names version {:?}", Self::FILE_NAME, self.version))
    }

    /// Reads the stamp of the app folder `dir`.
    pub fn read(dir: &Path) -> Result<Self> {
        let path = dir.join(Self::FILE_NAME);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} is not a stamp", path.display()))
    }

    /// Writes the stamp into the app folder `dir`. The same stamp is always the
    /// same bytes, so it does not change what the folder packs to.
    pub fn write(&self, dir: &Path) -> Result<()> {
        let path = dir.join(Self::FILE_NAME);
        let text = serde_json::to_string(self)? + "\n";
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
    }
}

/// Why the app cannot replace itself where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// macOS runs a downloaded app that was never moved from a temporary,
    /// read-only copy ("App Translocation").
    Translocated,
    /// The folder the swap happens in cannot be written: a disk image, a copy
    /// installed by a system package or for every user, another user's folder.
    /// What to do about it depends on the layout.
    NotWritable(Layout, PathBuf),
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Translocated => f.write_str(
                "Glint is running from a temporary copy. Move it to the Applications \
                 folder and open it from there to get updates.",
            ),
            Self::NotWritable(Layout::MacBundle, dir) => write!(
                f,
                "Glint cannot update itself in {}. Move it to the Applications folder.",
                dir.display()
            ),
            Self::NotWritable(Layout::LinuxDir, dir) => write!(
                f,
                "Glint cannot update itself in {}: the folder is not writable. A copy \
                 installed by a system package or by another user cannot update itself; \
                 a copy in your home folder can.",
                dir.display()
            ),
            Self::NotWritable(Layout::WindowsDir, dir) => write!(
                f,
                "Glint cannot update itself in {}: the folder is not writable. Install \
                 Glint again for the current user to get updates.",
                dir.display()
            ),
        }
    }
}

/// Whether [`install`] can work on `installation`.
pub fn check_installable(installation: &Installation) -> Result<(), Blocked> {
    if installation.layout == Layout::MacBundle
        && installation
            .root
            .components()
            .any(|c| c.as_os_str() == "AppTranslocation")
    {
        return Err(Blocked::Translocated);
    }
    // Tried where the renames will happen: permissions, a read-only disk and
    // whatever else stands in the way all answer the same question.
    let dir = installation.swap_dir();
    let probe = dir.join(format!(".glint-update-probe-{}", std::process::id()));
    match std::fs::create_dir(&probe) {
        Ok(()) => {
            if let Err(error) = std::fs::remove_dir(&probe)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", probe);
            }
            Ok(())
        }
        Err(_) => Err(Blocked::NotWritable(installation.layout, dir.to_path_buf())),
    }
}

/// Unpacks a release archive into the empty folder `into` (created, emptied
/// first) and returns the one thing it holds: the app (`Glint.app`, or the app
/// folder of the other layouts).
pub fn unpack(archive: &Path, into: &Path) -> Result<PathBuf> {
    if into.exists() {
        std::fs::remove_dir_all(into)
            .with_context(|| format!("cannot clear {}", into.display()))?;
    }
    std::fs::create_dir_all(into).with_context(|| format!("cannot create {}", into.display()))?;
    let file = std::fs::File::open(archive)
        .with_context(|| format!("cannot read {}", archive.display()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    tar.set_preserve_permissions(true);
    // The files are new on this disk; the archive's dates are fixed ones.
    tar.set_preserve_mtime(false);
    // Entries that would land outside `into` are refused by `unpack`.
    tar.unpack(into)
        .with_context(|| format!("cannot unpack {}", archive.display()))?;
    let mut entries = std::fs::read_dir(into)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            // macOS metadata that some archivers add beside the real entry.
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.starts_with("._") && name != ".DS_Store")
        });
    let (Some(app), None) = (entries.next(), entries.next()) else {
        bail!("the update archive does not hold exactly one app");
    };
    Ok(app)
}

/// The release notes an unpacked app carries ([`Layout::notes_path`]), cut to
/// `version`. `None` when the file is missing, larger than
/// [`notes::MAX_BYTES`](crate::notes::MAX_BYTES), not UTF-8 or does not parse,
/// or has no section for `version`: the update goes on without notes.
pub fn staged_notes(staged: &Path, layout: Layout, version: &Version) -> Option<Notes> {
    let path = staged.join(layout.notes_path());
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > crate::notes::MAX_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    match crate::notes::parse(&text) {
        // Notes that stop before the update's own version are an older file:
        // showing them under the new version's name would mislead.
        Ok(notes) => Some(notes.up_to(version)).filter(|notes| notes.get(version).is_some()),
        Err(error) => {
            log::warn!("{}: {error:#}", path.display());
            None
        }
    }
}

/// The version an unpacked macOS app names in its `Info.plist`.
pub fn bundle_version(app: &Path) -> Option<Version> {
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let (_, after) = plist.split_once("<key>CFBundleShortVersionString</key>")?;
    let (_, after) = after.split_once("<string>")?;
    let (version, _) = after.split_once("</string>")?;
    Version::parse(version.trim()).ok()
}

/// Checks that the unpacked `staged` app is what the release says before it
/// replaces `installation`: the same kind of app, with the executable where the
/// installed one is, at `version` (and, where the app says so, built for this
/// platform). A mispackaged release stops here instead of leaving an app that
/// does not start, or one that offers the same update forever.
pub fn check_staged(staged: &Path, installation: &Installation, version: &Version) -> Result<()> {
    check_staged_for(staged, installation, version, &crate::platform())
}

/// [`check_staged`] for a named platform (`linux-x86_64`).
pub fn check_staged_for(
    staged: &Path,
    installation: &Installation,
    version: &Version,
    platform: &str,
) -> Result<()> {
    let executable = installation.executable_in_root()?;
    let named = match installation.layout {
        Layout::MacBundle => {
            ensure!(
                staged.extension() == installation.root.extension(),
                "the update holds {:?}, not an app like {:?}",
                staged.file_name().unwrap_or_default(),
                installation.root.file_name().unwrap_or_default()
            );
            // An `Info.plist` does not name a platform; the feed's signature
            // already tied the archive to this one.
            bundle_version(staged)
                .ok_or_else(|| anyhow!("the update's app does not name its version"))?
        }
        Layout::LinuxDir | Layout::WindowsDir => {
            let info =
                ReleaseInfo::read(staged).context("the update's app does not say what it is")?;
            ensure!(
                info.platform == platform,
                "the update's app is built for {}, not for {platform}",
                info.platform
            );
            info.version()?
        }
    };
    ensure!(
        named == *version,
        "the update's app is version {named}, the release says {version}"
    );
    ensure!(
        staged.join(executable).is_file(),
        "the update's app has no executable {}",
        executable.display()
    );
    Ok(())
}

/// Replaces `installation` with the unpacked `staged` app. On failure the
/// installation is what it was. `staged` is consumed either way.
///
/// A bundle or a Linux app folder is swapped whole. A Windows folder is swapped
/// entry by entry, and entries the update does not hold stay as they are.
pub fn install(staged: &Path, installation: &Installation) -> Result<()> {
    match installation.layout {
        Layout::MacBundle => {
            swap_folder(staged, &installation.root, &mut rename)?;
            // So Finder and Launch Services notice the app changed.
            touch(&installation.root);
            Ok(())
        }
        Layout::LinuxDir => swap_folder(staged, &installation.root, &mut rename),
        Layout::WindowsDir => swap_entries(
            staged,
            &installation.root,
            installation.executable.file_name(),
            &mut rename,
            &try_remove,
        ),
    }
}

/// A rename as the swaps make one. A parameter so that the tests can make any
/// one of them fail, as a file in use does on Windows.
type Rename<'a> = &'a mut dyn FnMut(&Path, &Path) -> std::io::Result<()>;

/// A removal as [`swap_entries`] makes one: the tests refuse it, as Windows does
/// for a program that runs.
type Remove<'a> = &'a dyn Fn(&Path) -> std::io::Result<()>;

/// The system's own [`Rename`].
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// Replaces the folder `app` with the folder `staged` by two renames in `app`'s
/// own folder. A process running from `app` keeps the files it has open (Unix).
fn swap_folder(staged: &Path, app: &Path, rename: Rename<'_>) -> Result<()> {
    let parent = app
        .parent()
        .ok_or_else(|| anyhow!("{} has no folder", app.display()))?;
    let name = app
        .file_name()
        .ok_or_else(|| anyhow!("{} has no name", app.display()))?
        .to_string_lossy()
        .into_owned();
    let id = std::process::id();
    // Both in the app's own folder: the renames below never cross a disk.
    let incoming = parent.join(format!(".{name}.update-{id}"));
    let outgoing = parent.join(format!(".{name}.old-{id}"));
    remove(&incoming);
    remove(&outgoing);

    move_tree(staged, &incoming)
        .with_context(|| format!("cannot place the update next to {}", app.display()))?;
    if let Err(error) = rename(app, &outgoing) {
        remove(&incoming);
        return Err(error).with_context(|| format!("cannot move {} aside", app.display()));
    }
    if let Err(error) = rename(&incoming, app) {
        // Put the running version back.
        let restored = rename(&outgoing, app);
        remove(&incoming);
        if let Err(restore) = restored {
            log::error!(
                "the previous version is at {} and could not be moved back: {restore}",
                outgoing.display()
            );
        }
        return Err(error).with_context(|| format!("cannot put the update at {}", app.display()));
    }
    remove(&outgoing);
    Ok(())
}

/// One top-level entry of an update on its way into the install folder.
struct Swap {
    /// Where it belongs: `root/<name>`.
    target: PathBuf,
    /// The new entry, waiting beside it: `root/<name>.update-<pid>`.
    incoming: PathBuf,
    /// Where the installed entry goes: `root/<name>.old-<pid>`.
    outgoing: PathBuf,
}

/// Replaces the top-level entries of the folder `root` with those of `staged`,
/// one by one: Windows refuses to rename a folder a program runs from, but lets
/// the running `.exe` itself (and a loaded library) be renamed.
///
/// Everything new is brought into `root` first, under spare names, so that the
/// part that touches the installed copy is renames in one folder and nothing
/// else. If one of them fails, those already made are made back. Entries of
/// `root` that `staged` does not have are not touched.
///
/// `executable` (a file name) is swapped last. A swap cut short by a power cut
/// then leaves the old program, which finds the same update at its next start
/// and installs it again.
fn swap_entries(
    staged: &Path,
    root: &Path,
    executable: Option<&OsStr>,
    rename: Rename<'_>,
    remove_one: Remove<'_>,
) -> Result<()> {
    let mut names: Vec<OsString> = std::fs::read_dir(staged)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect()
        })
        .with_context(|| format!("cannot read the update at {}", staged.display()))?;
    ensure!(
        !names.is_empty(),
        "the update at {} is empty",
        staged.display()
    );
    names.sort();
    // A stable sort: the others stay in name order.
    names.sort_by_key(|name| executable.is_some_and(|exe| exe.eq_ignore_ascii_case(name)));

    // Bring every entry beside its place. Staging on another disk is copied
    // here, while the installed copy is still whole.
    let mut swaps: Vec<Swap> = Vec::with_capacity(names.len());
    for name in &names {
        let target = root.join(name);
        let placed = spare_name(&target, "update", remove_one).and_then(|incoming| {
            let outgoing = spare_name(&target, "old", remove_one)?;
            let moved = move_tree(&staged.join(name), &incoming);
            // Listed before the move is known to have worked: what a failed
            // copy left is then removed with the rest.
            swaps.push(Swap {
                target,
                incoming,
                outgoing,
            });
            moved
        });
        if let Err(error) = placed {
            abandon(&swaps, staged);
            return Err(error)
                .with_context(|| format!("cannot place the update in {}", root.display()));
        }
    }

    // Swap them. `replaced` says whether an installed entry was moved aside.
    let mut done: Vec<(&Swap, bool)> = Vec::with_capacity(swaps.len());
    let mut failure = None;
    for swap in &swaps {
        let replaced = std::fs::symlink_metadata(&swap.target).is_ok();
        if replaced && let Err(error) = rename(&swap.target, &swap.outgoing) {
            failure = Some(
                anyhow::Error::new(error)
                    .context(format!("cannot move {} aside", swap.target.display())),
            );
            break;
        }
        if let Err(error) = rename(&swap.incoming, &swap.target) {
            if replaced {
                put_back(swap, rename);
            }
            failure = Some(anyhow::Error::new(error).context(format!(
                "cannot put the update at {}",
                swap.target.display()
            )));
            break;
        }
        done.push((swap, replaced));
    }
    if let Some(error) = failure {
        // Back to the version that runs, last swap first.
        for (swap, replaced) in done.into_iter().rev() {
            if let Err(undo) = rename(&swap.target, &swap.incoming) {
                log::error!(
                    "the update's {} could not be taken out again: {undo}",
                    swap.target.display()
                );
                continue;
            }
            if replaced {
                put_back(swap, rename);
            }
        }
        abandon(&swaps, staged);
        return Err(error);
    }

    // The old program cannot be deleted while this process runs from it. It
    // stays under its spare name until the next start (`clean_leftovers`).
    for swap in &swaps {
        discard(&swap.outgoing, remove_one);
    }
    remove(staged);
    Ok(())
}

/// Moves an installed entry back to its place after a failed swap.
fn put_back(swap: &Swap, rename: Rename<'_>) {
    if let Err(restore) = rename(&swap.outgoing, &swap.target) {
        log::error!(
            "the previous version of {} is at {} and could not be moved back: {restore}",
            swap.target.display(),
            swap.outgoing.display()
        );
    }
}

/// Removes what an install that is given up brought into the folder, and the
/// rest of the staged update.
fn abandon(swaps: &[Swap], staged: &Path) {
    for swap in swaps {
        remove(&swap.incoming);
    }
    remove(staged);
}

/// How many spare names are tried for one entry before giving up.
const SPARE_NAMES: u32 = 100;

/// A name beside `target` that nothing holds, for this process to move things
/// to: `<name>.<kind>-<pid>`. What an earlier attempt left there is removed.
/// Where that cannot be removed a number goes in (`<name>.1.<kind>-<pid>`): on
/// Windows it is the program this process still runs from, moved aside by an
/// update earlier in the same run, and the next update must not fail on it.
fn spare_name(target: &Path, kind: &str, remove_one: Remove<'_>) -> Result<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| anyhow!("{} has no name", target.display()))?;
    let id = std::process::id();
    for attempt in 0..SPARE_NAMES {
        let mut spare = name.to_os_string();
        if attempt > 0 {
            spare.push(format!(".{attempt}"));
        }
        spare.push(format!(".{kind}-{id}"));
        let path = target.with_file_name(spare);
        discard(&path, remove_one);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(path);
        }
    }
    bail!(
        "cannot make room for the update beside {}",
        target.display()
    )
}

/// Removes what an interrupted [`install`] left behind (call at startup):
/// beside a bundle or a Linux app folder, `.Name.update-*` and `.Name.old-*`;
/// at the top of a Windows folder, the entries named `<name>.update-<digits>`
/// or `<name>.old-<digits>`. On Windows that is also how every update ends:
/// the previous version's program could not be deleted while it ran.
pub fn clean_leftovers(installation: &Installation) {
    let root = &installation.root;
    match installation.layout {
        Layout::MacBundle | Layout::LinuxDir => {
            let (Some(parent), Some(name)) = (root.parent(), root.file_name()) else {
                return;
            };
            let name = name.to_string_lossy();
            let (update, old) = (format!(".{name}.update-"), format!(".{name}.old-"));
            remove_entries(parent, |entry| {
                entry.starts_with(&update) || entry.starts_with(&old)
            });
        }
        Layout::WindowsDir => remove_entries(root, is_leftover),
    }
}

/// Removes the entries of `dir` whose names `unwanted` picks.
fn remove_entries(dir: &Path, unwanted: impl Fn(&str) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if unwanted(&entry.file_name().to_string_lossy()) {
            remove(&entry.path());
        }
    }
}

/// Whether an entry of a Windows install folder is a spare name of
/// [`swap_entries`]: `<name>.old-<digits>` or `<name>.update-<digits>`.
fn is_leftover(name: &str) -> bool {
    let Some((entry, id)) = name.rsplit_once('-') else {
        return false;
    };
    !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
        && [".old", ".update"]
            .into_iter()
            .any(|kind| entry.strip_suffix(kind).is_some_and(|of| !of.is_empty()))
}

/// Removes a file or a folder (a link itself, not what it points to). Nothing
/// there is not an error.
fn try_remove(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(_) => Ok(()),
    }
}

fn remove(path: &Path) {
    if let Err(error) = try_remove(path) {
        log::warn!("cannot remove {}: {error}", path.display());
    }
}

/// [`remove`] where failing is expected and harmless: Windows does not delete a
/// program that runs.
fn discard(path: &Path, remove_one: Remove<'_>) {
    if let Err(error) = remove_one(path) {
        log::debug!("{} stays for now: {error}", path.display());
    }
}

/// Marks `path` as changed now.
fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::open(path)
        && let Err(error) = file.set_modified(std::time::SystemTime::now())
    {
        log::warn!("could not set the modified time of a file: {error}");
    }
}

/// Moves a file or a folder: a rename, or a copy when the two places are on
/// different disks.
fn move_tree(from: &Path, to: &Path) -> Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            let copied = copy_tree(from, to);
            if copied.is_err() {
                remove(to);
            }
            remove(from);
            copied
        }
        Err(error) => Err(error.into()),
    }
}

/// Copies a file or a folder with its symlinks (as links) and permissions.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(from)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, to)?;
        #[cfg(not(unix))]
        bail!(
            "cannot copy the link {} -> {}",
            from.display(),
            target.display()
        );
    } else if meta.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        std::fs::set_permissions(to, meta.permissions())?;
    } else {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-update-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn version(text: &str) -> Version {
        Version::parse(text).expect("version")
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
    }

    /// A minimal `Glint.app` whose executable holds `marker`.
    fn fake_app(at: &Path, version: &str, marker: &str) {
        std::fs::create_dir_all(at.join("Contents/MacOS")).expect("dirs");
        std::fs::create_dir_all(at.join("Contents/Resources")).expect("dirs");
        std::fs::write(
            at.join("Contents/Info.plist"),
            format!(
                "<plist><dict>\n<key>CFBundleShortVersionString</key>\n<string>{version}</string>\n</dict></plist>\n"
            ),
        )
        .expect("plist");
        let exe = at.join("Contents/MacOS/Glint");
        std::fs::write(&exe, marker).expect("exe");
        #[cfg(unix)]
        {
            set_mode(&exe, 0o755);
            std::os::unix::fs::symlink("../MacOS/Glint", at.join("Contents/Resources/glint"))
                .expect("link");
        }
    }

    /// A minimal Linux app folder (`glint.app`) whose executable holds `marker`.
    fn fake_linux_dir(at: &Path, release: &str, marker: &str) {
        std::fs::create_dir_all(at.join("bin")).expect("dirs");
        std::fs::create_dir_all(at.join("share/applications")).expect("dirs");
        std::fs::write(
            at.join("share/applications/glint.desktop"),
            format!("[Desktop Entry]\nX-Version={release}\n"),
        )
        .expect("desktop");
        let exe = at.join("bin/glint");
        std::fs::write(&exe, marker).expect("exe");
        #[cfg(unix)]
        set_mode(&exe, 0o755);
        ReleaseInfo::new(&version(release), "linux-x86_64")
            .write(at)
            .expect("stamp");
    }

    /// A minimal Windows install folder whose `Glint.exe` holds `marker`.
    fn fake_windows_dir(at: &Path, release: &str, marker: &str) {
        std::fs::create_dir_all(at.join("resources")).expect("dirs");
        std::fs::write(at.join("resources/icon.ico"), format!("icon of {release}")).expect("icon");
        std::fs::write(at.join("Glint.exe"), marker).expect("exe");
        ReleaseInfo::new(&version(release), "windows-x86_64")
            .write(at)
            .expect("stamp");
    }

    fn mac(app: &Path) -> Installation {
        Installation::of_executable(&app.join("Contents/MacOS/Glint"), Platform::Mac)
            .expect("a bundle")
    }

    fn linux(app: &Path) -> Installation {
        Installation::of_executable(&app.join("bin/glint"), Platform::Linux).expect("an app folder")
    }

    fn windows(folder: &Path) -> Installation {
        Installation::of_executable(&folder.join("Glint.exe"), Platform::Windows)
            .expect("an install folder")
    }

    /// The names in a folder, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .expect("dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Everything under a folder: each path (with `/`, on any system) and its
    /// file's text.
    fn tree(dir: &Path) -> Vec<(String, String)> {
        fn walk(dir: &Path, base: &Path, found: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).expect("dir").flatten() {
                let path = entry.path();
                let name = path
                    .strip_prefix(base)
                    .expect("inside")
                    .iter()
                    .map(|part| part.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                if path.is_dir() {
                    found.push((name, "<folder>".into()));
                    walk(&path, base, found);
                } else {
                    found.push((name, std::fs::read_to_string(&path).expect("file")));
                }
            }
        }
        let mut found = Vec::new();
        walk(dir, dir, &mut found);
        found.sort();
        found
    }

    /// How the app of one system is made here and found again, and the platform it is built for.
    #[derive(Clone, Copy)]
    struct System {
        fake: fn(&Path, &str, &str),
        found: fn(&Path) -> Installation,
        built_for: &'static str,
    }

    const MAC: System = System {
        fake: fake_app,
        found: mac,
        built_for: "macos-aarch64",
    };
    const LINUX: System = System {
        fake: fake_linux_dir,
        found: linux,
        built_for: "linux-x86_64",
    };
    const WINDOWS: System = System {
        fake: fake_windows_dir,
        found: windows,
        built_for: "windows-x86_64",
    };

    /// Only a released app is one an update may replace: a build from source, a developer's `bin`
    /// folder and a stray file are not.
    #[test]
    fn an_installation_is_known_by_where_its_executable_is() {
        use Platform::{Linux, Mac, Windows};
        let dir = scratch("installation");
        // The folder's name is the person's to choose.
        for stamped in ["home/glint.app", "home/My Glint", "Programs/Glint"] {
            let folder = dir.join(stamped);
            std::fs::create_dir_all(&folder).expect("dir");
            ReleaseInfo::new(&version("0.1.0"), "any")
                .write(&folder)
                .expect("stamp");
        }
        // The system and the program; then what an update replaces, the folder its renames happen
        // in and what a restart opens.
        #[rustfmt::skip]
        let rows: [(Platform, &str, Option<[&str; 3]>); 14] = [
            // The system opens the bundle, not the file in it.
            (Mac, "Apps/Glint.app/Contents/MacOS/Glint", Some(["Apps/Glint.app", "Apps", "Apps/Glint.app"])),
            (Mac, "Apps/Glint/Contents/MacOS/Glint", None),
            (Mac, "Apps/Glint.app/Other/MacOS/Glint", None),
            (Mac, "Apps/Glint.app/Contents/Other/Glint", None),
            (Mac, "ide/target/release/Glint", None),
            (Linux, "home/glint.app/bin/glint", Some(["home/glint.app", "home", "home/glint.app/bin/glint"])),
            (Linux, "home/My Glint/bin/glint", Some(["home/My Glint", "home", "home/My Glint/bin/glint"])),
            (Linux, "home/glint.app/libexec/glint", None),
            (Linux, "ide/target/bin/glint", None),
            // The renames happen inside the folder.
            (Windows, "Programs/Glint/Glint.exe", Some(["Programs/Glint", "Programs/Glint", "Programs/Glint/Glint.exe"])),
            (Windows, "Programs/Glint/GLINT.EXE", Some(["Programs/Glint", "Programs/Glint", "Programs/Glint/GLINT.EXE"])),
            (Windows, "Programs/Glint/glint", None),
            (Windows, "ide/target/release/Glint.exe", None),
            // A Linux folder is not what Windows installs.
            (Windows, "home/glint.app/bin/glint", None),
        ];
        for (platform, executable, expected) in rows {
            let found = Installation::of_executable(&dir.join(executable), platform);
            assert_eq!(
                found.as_ref().map(|found| {
                    [&found.root, found.swap_dir(), found.restart_target()].map(Path::to_path_buf)
                }),
                expected.map(|paths| paths.map(|path| dir.join(path))),
                "{platform}: {executable}"
            );
        }
        // No folder to look in: not wherever the process happens to stand.
        std::env::set_current_dir(dir.join("home/glint.app")).expect("a stamped folder");
        for (platform, relative) in [(Linux, "bin/glint"), (Windows, "Glint.exe")] {
            let found = Installation::of_executable(Path::new(relative), platform);
            assert_eq!(found, None, "{relative}");
        }
        std::env::set_current_dir("/").expect("out of the folder to remove");
        std::fs::remove_dir_all(&dir).ok();
    }

    const NOTES: &str = "# Release notes\n\n## 0.4.0 — 2026-12-01\n\n- **Later:** not this build's.\n\n## 0.3.0 — 2026-11-25\n\n- **Area:** this one.\n\nIn detail.\n\n## 0.2.0 — 2026-11-24\n\n- **Area:** an earlier one.\n";

    #[test]
    fn notes_are_read_from_a_staged_update() {
        use Layout::{LinuxDir, MacBundle, WindowsDir};
        // Where the file is, what it holds, the update's version, and the versions it has notes of.
        type Row<'a> = (Layout, &'a str, &'a [u8], &'a str, Option<&'a [&'a str]>);
        let dir = scratch("staged-notes");
        let padding = "x".repeat(glint_platform::num::saturate(crate::notes::MAX_BYTES));
        let too_large = format!("{NOTES}\n{padding}\n");
        let not_utf8 = [NOTES.as_bytes(), &[0xff, 0xfe, 0xfd]].concat();
        #[rustfmt::skip]
        let rows: [Row; 9] = [
            (MacBundle, "Contents/Resources/CHANGELOG.md", NOTES.as_bytes(), "0.3.0", Some(&["0.3.0", "0.2.0"])),
            (LinuxDir, "CHANGELOG.md", NOTES.as_bytes(), "0.3.0", Some(&["0.3.0", "0.2.0"])),
            (WindowsDir, "CHANGELOG.md", NOTES.as_bytes(), "0.3.0", Some(&["0.3.0", "0.2.0"])),
            // Anything wrong with the notes: the update goes on without them.
            (LinuxDir, "elsewhere.md", NOTES.as_bytes(), "0.3.0", None),
            (LinuxDir, "CHANGELOG.md", too_large.as_bytes(), "0.3.0", None),
            (LinuxDir, "CHANGELOG.md", &not_utf8, "0.3.0", None),
            (LinuxDir, "CHANGELOG.md", b"## 0.3.0\n\n- **Area:** no date\n", "0.3.0", None),
            // An older file's notes are not this update's.
            (LinuxDir, "CHANGELOG.md", NOTES.as_bytes(), "0.3.5", None),
            (LinuxDir, "CHANGELOG.md", NOTES.as_bytes(), "0.1.0", None),
        ];
        for (ix, (layout, path, text, release, expected)) in rows.into_iter().enumerate() {
            let app = dir.join(ix.to_string());
            let file = app.join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dirs");
            std::fs::write(&file, text).expect("notes");
            let read = staged_notes(&app, layout, &version(release)).map(|notes| {
                let versions = notes.versions.iter();
                versions.map(|n| n.version.to_string()).collect::<Vec<_>>()
            });
            let expected = expected.map(|versions| versions.to_vec());
            assert_eq!(
                read.as_ref()
                    .map(|read| read.iter().map(String::as_str).collect()),
                expected,
                "row {ix}: {layout:?}, {path}, {release}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_on_the_path_leads_to_the_installation() {
        let dir = scratch("link");
        let app = dir.join("opt/glint.app");
        fake_linux_dir(&app, "0.1.0", "glint");
        std::fs::create_dir_all(dir.join("bin")).expect("dir");
        let link = dir.join("bin/glint");
        std::os::unix::fs::symlink(app.join("bin/glint"), &link).expect("link");

        // Where the link is, there is no app; where it leads, there is.
        assert_eq!(Installation::of_executable(&link, Platform::Linux), None);
        let found = Installation::of_executable(&real_path(link), Platform::Linux).expect("found");
        assert_eq!(found.root, app.canonicalize().expect("the real folder"));

        // A path that cannot be resolved stays as it is.
        let missing = dir.join("nowhere/glint");
        assert_eq!(real_path(missing.clone()), missing);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_canonical_windows_path_loses_its_prefix() {
        #[rustfmt::skip]
        let rows = [
            (r"\\?\C:\Users\me\Programs\Glint\Glint.exe", Some(r"C:\Users\me\Programs\Glint\Glint.exe")),
            (r"\\?\d:\Glint\Glint.exe", Some(r"d:\Glint\Glint.exe")),
            (r"\\?\UNC\server\share\Glint\Glint.exe", Some(r"\\server\share\Glint\Glint.exe")),
            // Already plain, on any system.
            (r"C:\Glint\Glint.exe", Some(r"C:\Glint\Glint.exe")),
            ("/home/me/.local/glint.app/bin/glint", Some("/home/me/.local/glint.app/bin/glint")),
            // No everyday spelling: the caller keeps the path it had.
            (r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\Glint.exe", None),
            (r"\\?\C:", None),
        ];
        for (canonical, plain) in rows {
            assert_eq!(
                without_verbatim_prefix(Path::new(canonical)),
                plain.map(PathBuf::from),
                "{canonical}"
            );
        }
    }

    /// A bundle and a Linux app folder are swapped whole.
    #[test]
    fn an_update_takes_the_place_of_the_app() {
        for system in [MAC, LINUX] {
            let dir = scratch(&format!("install-{}", system.built_for));
            // Under a name of the person's choosing, which the update keeps.
            let home = dir.join("home");
            let app = home.join("My Glint.app");
            (system.fake)(&app, "0.1.0", "old");
            std::fs::write(app.join("removed-in-0.2"), "x").expect("file");
            let installation = (system.found)(&app);
            let staged = dir.join("staging/Glint.app");

            // A rename that fails (the old app aside, then the new one in its place) leaves the
            // app as it was, and nothing beside it.
            let before = tree(&app);
            for (failing, said) in [(0, "aside"), (1, "cannot put the update at")] {
                (system.fake)(&staged, "0.2.0", "new");
                let mut renames = 0;
                let result = swap_folder(&staged, &app, &mut |from, to| {
                    renames += 1;
                    if renames - 1 == failing {
                        return Err(std::io::Error::other("the disk says no"));
                    }
                    std::fs::rename(from, to)
                });
                let error = result.expect_err("a rename failed").to_string();
                assert!(error.contains(said), "{error}");
                assert_eq!(tree(&app), before, "after failing rename {failing}");
                assert_eq!(names(&home), ["My Glint.app"], "after rename {failing}");
                assert!(!staged.exists(), "the staged app is used up");
            }
            install(&dir.join("nothing staged"), &installation).unwrap_err();
            assert_eq!(tree(&app), before, "nothing staged");

            (system.fake)(&staged, "0.2.0", "new");
            let update = tree(&staged);
            assert_eq!(check_installable(&installation), Ok(()));
            check_staged_for(&staged, &installation, &version("0.2.0"), system.built_for)
                .expect("is 0.2.0 for this platform");
            install(&staged, &installation).expect("installed");
            assert_eq!(tree(&app), update, "replaced, not merged");
            assert_eq!(names(&home), ["My Glint.app"], "nothing else stays");
            assert!(!staged.exists(), "the staged app moved");

            // What a crash in the middle leaves is cleaned at the next start, and only that.
            for folder in [
                ".My Glint.app.old-123/bin",
                ".My Glint.app.update-123",
                ".Other.app.old-123",
                "bin",
                "My Glint.app/cache.old-123",
            ] {
                std::fs::create_dir_all(home.join(folder)).expect("dir");
            }
            clean_leftovers(&installation);
            assert_eq!(
                names(&home),
                [".Other.app.old-123", "My Glint.app", "bin"],
                "{}",
                system.built_for
            );
            assert!(
                app.join("cache.old-123").exists(),
                "inside is not looked at"
            );
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn a_wrong_package_is_refused() {
        fn as_it_is(_: &Path) {}
        fn without(app: &Path, file: &str) {
            std::fs::remove_file(app.join(file)).expect("rm");
        }
        /// The package's program under another name.
        fn renamed(app: &Path, program: &str) {
            std::fs::rename(app.join(program), app.join(program).with_file_name("other"))
                .expect("mv");
        }
        fn stamped(app: &Path, text: &str) {
            std::fs::write(app.join("release.json"), text).expect("stamp");
        }
        let dir = scratch("staged");
        let release = version("0.2.0");
        let install_of = |system: System| {
            let app = dir.join(format!("installed-{}/Glint.app", system.built_for));
            if !app.exists() {
                (system.fake)(&app, "0.1.0", "old");
            }
            (system.found)(&app)
        };

        // The package's version, what is done to it, the platform that asks and the answer.
        type Row = (System, &'static str, fn(&Path), &'static str, &'static str);
        #[rustfmt::skip]
        let rows: [Row; 15] = [
            // Another version than the release names would offer itself forever.
            (MAC, "0.1.9", as_it_is, "macos-aarch64", "the update's app is version 0.1.9, the release says 0.2.0"),
            (LINUX, "0.1.9", as_it_is, "linux-x86_64", "the update's app is version 0.1.9, the release says 0.2.0"),
            (WINDOWS, "0.1.9", as_it_is, "windows-x86_64", "the update's app is version 0.1.9, the release says 0.2.0"),
            // Not the program that the installed app starts.
            (MAC, "0.2.0", |app| renamed(app, "Contents/MacOS/Glint"), "macos-aarch64", "the update's app has no executable Contents/MacOS/Glint"),
            (LINUX, "0.2.0", |app| renamed(app, "bin/glint"), "linux-x86_64", "the update's app has no executable bin/glint"),
            (WINDOWS, "0.2.0", |app| renamed(app, "Glint.exe"), "windows-x86_64", "the update's app has no executable Glint.exe"),
            // It does not say what it is.
            (MAC, "0.2.0", |app| without(app, "Contents/Info.plist"), "macos-aarch64", "the update's app does not name its version"),
            (LINUX, "0.2.0", |app| without(app, "release.json"), "linux-x86_64", "the update's app does not say what it is"),
            (WINDOWS, "0.2.0", |app| without(app, "release.json"), "windows-x86_64", "the update's app does not say what it is"),
            (LINUX, "0.2.0", |app| stamped(app, "<html>"), "linux-x86_64", "the update's app does not say what it is"),
            (LINUX, "0.2.0", |app| stamped(app, r#"{"version":"0.2.0"}"#), "linux-x86_64", "the update's app does not say what it is"),
            (LINUX, "0.2.0", |app| stamped(app, r#"{"version":"latest","platform":"linux-x86_64"}"#), "linux-x86_64", "release.json names version \"latest\""),
            // Another platform's build under this platform's name.
            (LINUX, "0.2.0", as_it_is, "linux-aarch64", "the update's app is built for linux-x86_64, not for linux-aarch64"),
            (WINDOWS, "0.2.0", as_it_is, "windows-aarch64", "the update's app is built for windows-x86_64, not for windows-aarch64"),
            // An `Info.plist` names no platform: the feed's signature tied the archive to one.
            (MAC, "0.2.0", as_it_is, "macos-x86_64", ""),
        ];
        for (ix, (system, packaged, change, asks, answer)) in rows.into_iter().enumerate() {
            let staged = dir.join(format!("{ix}/Glint.app"));
            (system.fake)(&staged, packaged, "new");
            change(&staged);
            let said = check_staged_for(&staged, &install_of(system), &release, asks)
                .map_or_else(|error| error.to_string(), |()| String::new());
            assert_eq!(said, answer, "row {ix}, asked by {asks}");
        }

        // A bundle where a folder is installed, and the other way around.
        let (bundle, folder) = (dir.join("0/Glint.app"), dir.join("folder"));
        fake_linux_dir(&folder, "0.2.0", "new");
        let error = check_staged_for(&bundle, &install_of(LINUX), &release, "linux-x86_64");
        let error = error.expect_err("a bundle").to_string();
        assert_eq!(error, "the update's app does not say what it is");
        let error = check_staged_for(&folder, &install_of(MAC), &release, "macos-aarch64");
        let error = error.expect_err("a folder").to_string();
        assert_eq!(
            error,
            "the update holds \"folder\", not an app like \"Glint.app\""
        );

        // Asked without a platform it is the one this build is for; a field that a later release
        // adds to the stamp is not this one's business.
        let own = crate::platform();
        stamped(
            &folder,
            &format!(r#"{{ "version": "0.2.0", "platform": "{own}", "channel": "stable" }}"#),
        );
        check_staged(&folder, &install_of(LINUX), &release).expect("this build's platform");

        // An installation whose executable is somewhere else is not one.
        let broken = Installation {
            layout: Layout::LinuxDir,
            root: dir.join("a"),
            executable: dir.join("b/bin/glint"),
        };
        let error = check_staged(&folder, &broken, &release).expect_err("not inside");
        assert!(error.to_string().contains("is not inside"), "{error}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_windows_update_replaces_the_folder_entry_by_entry() {
        let dir = scratch("install-windows");
        let folder = dir.join("Programs/Glint");
        fake_windows_dir(&folder, "0.1.0", "old");
        // The installer's own files, and one the update no longer ships.
        std::fs::write(folder.join("unins000.exe"), "uninstaller").expect("file");
        std::fs::write(folder.join("unins000.dat"), "uninstall log").expect("file");
        std::fs::write(folder.join("removed-in-0.2.dll"), "old library").expect("file");
        std::fs::write(folder.join("resources/removed-in-0.2"), "x").expect("file");
        let staged = dir.join("staging/Glint");
        fake_windows_dir(&staged, "0.2.0", "new");
        std::fs::write(staged.join("added-in-0.2.dll"), "new library").expect("file");
        let installation = windows(&folder);

        assert_eq!(check_installable(&installation), Ok(()));
        install(&staged, &installation).expect("installed");

        assert_eq!(
            tree(&folder),
            [
                ("Glint.exe", "new"),
                ("added-in-0.2.dll", "new library"),
                (
                    "release.json",
                    "{\"version\":\"0.2.0\",\"platform\":\"windows-x86_64\"}\n"
                ),
                // Not in the update: left alone.
                ("removed-in-0.2.dll", "old library"),
                // A folder of the update replaces the installed one whole.
                ("resources", "<folder>"),
                ("resources/icon.ico", "icon of 0.2.0"),
                ("unins000.dat", "uninstall log"),
                ("unins000.exe", "uninstaller"),
            ]
            .map(|(name, text)| (name.to_owned(), text.to_owned()))
        );
        assert!(!staged.exists(), "the staged folder is used up");
        assert_eq!(names(&dir.join("Programs")), ["Glint"], "nothing beside it");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_windows_update_swaps_the_program_last() {
        let dir = scratch("install-windows-order");
        let folder = dir.join("Glint");
        fake_windows_dir(&folder, "0.1.0", "old");
        let staged = dir.join("staging/Glint");
        fake_windows_dir(&staged, "0.2.0", "new");
        std::fs::write(staged.join("zlib.dll"), "library").expect("file");

        // Written another way than in the folder, as Windows allows.
        let mut put: Vec<String> = Vec::new();
        swap_entries(
            &staged,
            &folder,
            Some(OsStr::new("glint.EXE")),
            &mut |from, to| {
                let installed = to.file_name().expect("name").to_string_lossy().into_owned();
                if !is_leftover(&installed) {
                    put.push(installed);
                }
                std::fs::rename(from, to)
            },
            &try_remove,
        )
        .expect("installed");
        // In name order, but for the program: until it is swapped, a start
        // still runs the old version, which looks for the update again.
        assert_eq!(put, ["release.json", "resources", "zlib.dll", "Glint.exe"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_windows_update_that_fails_midway_is_undone() {
        let dir = scratch("install-windows-undo");
        let mut failures = 0;
        // Fail the first rename, then the second, … until none is left to fail.
        for failing in 0.. {
            let folder = dir.join(format!("{failing}/Glint"));
            fake_windows_dir(&folder, "0.1.0", "old");
            std::fs::write(folder.join("unins000.exe"), "uninstaller").expect("file");
            let staged = dir.join(format!("{failing}/staging/Glint"));
            fake_windows_dir(&staged, "0.2.0", "new");
            std::fs::write(staged.join("added-in-0.2.dll"), "new library").expect("file");
            let before = tree(&folder);

            let mut renames = 0;
            let result = swap_entries(
                &staged,
                &folder,
                Some(OsStr::new("Glint.exe")),
                &mut |from, to| {
                    renames += 1;
                    if renames - 1 == failing {
                        // What Windows says of a file another program holds.
                        return Err(std::io::Error::other("the file is in use"));
                    }
                    std::fs::rename(from, to)
                },
                &try_remove,
            );
            if result.is_ok() {
                assert_ne!(tree(&folder), before, "installed");
                break;
            }
            failures += 1;
            assert_eq!(tree(&folder), before, "after failing rename {failing}");
            assert!(!staged.exists(), "the staged folder is used up");
            let error = format!("{:#}", result.expect_err("failed"));
            assert!(error.contains("in use"), "{error}");
        }
        // Three entries replace an installed one (aside, then in) and one is new.
        assert_eq!(failures, 7);

        // Nothing staged, or nothing in it: the folder is not touched.
        let folder = dir.join("0/Glint");
        let before = tree(&folder);
        let installation = windows(&folder);
        assert!(install(&dir.join("missing/Glint"), &installation).is_err());
        let empty = dir.join("empty/Glint");
        std::fs::create_dir_all(&empty).expect("dir");
        assert!(install(&empty, &installation).is_err());
        assert_eq!(tree(&folder), before);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Windows does not delete a program that runs: after an update the old
    /// `Glint.exe` stays under its spare name, and a second update in the same
    /// run finds that name taken.
    #[test]
    fn a_leftover_that_cannot_be_removed_does_not_stop_an_update() {
        let dir = scratch("install-windows-held");
        let folder = dir.join("Glint");
        fake_windows_dir(&folder, "0.1.0", "the program that runs");
        let held = folder.join(format!("Glint.exe.old-{}", std::process::id()));
        let staged = dir.join("staging/Glint");
        for release in ["0.2.0", "0.3.0"] {
            fake_windows_dir(&staged, release, release);
            swap_entries(
                &staged,
                &folder,
                Some(OsStr::new("Glint.exe")),
                &mut |from, to| std::fs::rename(from, to),
                &|path| {
                    if path == held && held.exists() {
                        return Err(std::io::Error::other("the program runs"));
                    }
                    try_remove(path)
                },
            )
            .expect("installed beside the leftover");
            let read = |path: &Path| std::fs::read_to_string(path).expect("a program");
            assert_eq!(read(&folder.join("Glint.exe")), release);
            assert_eq!(read(&held), "the program that runs", "{release}");
        }
        // The next start removes it, once nothing holds it.
        clean_leftovers(&windows(&folder));
        assert_eq!(names(&folder), ["Glint.exe", "release.json", "resources"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn windows_leftovers_are_known_by_their_names() {
        for leftover in [
            "Glint.exe.old-4242",
            "Glint.exe.update-4242",
            "Glint.exe.1.old-4242",
            "resources.old-7",
            "release.json.update-123456",
        ] {
            assert!(is_leftover(leftover), "{leftover}");
        }
        for kept in [
            "Glint.exe",
            "release.json",
            "unins000.exe",
            "resources",
            "Glint.exe.old",
            "Glint.exe.old-",
            "Glint.exe.old-12a",
            "Glint.exe.older-12",
            "Glint.exe.update-1.2",
            ".old-12",
            ".update-12",
            "old-12",
            "notes-2024",
        ] {
            assert!(!is_leftover(kept), "{kept}");
        }

        let dir = scratch("leftovers-windows");
        let folder = dir.join("Glint");
        fake_windows_dir(&folder, "0.2.0", "new");
        std::fs::write(folder.join("unins000.exe"), "uninstaller").expect("file");
        std::fs::write(folder.join("Glint.exe.old-4242"), "old").expect("file");
        std::fs::write(folder.join("release.json.update-77"), "{}").expect("file");
        std::fs::create_dir_all(folder.join("resources.old-4242/icons")).expect("dir");
        std::fs::create_dir_all(folder.join("resources/themes.old-1")).expect("dir");
        // Beside the folder nothing is this installation's.
        std::fs::create_dir_all(dir.join(".Glint.old-1")).expect("dir");
        clean_leftovers(&windows(&folder));
        assert_eq!(
            names(&folder),
            ["Glint.exe", "release.json", "resources", "unins000.exe"]
        );
        assert!(
            folder.join("resources/themes.old-1").exists(),
            "top level only"
        );
        assert_eq!(names(&dir), [".Glint.old-1", "Glint"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The person is told what to do about it, which differs between systems.
    #[test]
    fn places_that_cannot_be_updated() {
        use Blocked::{NotWritable, Translocated};
        use Layout::{LinuxDir, MacBundle, WindowsDir};
        #[rustfmt::skip]
        let rows = [
            (MacBundle, "/private/var/folders/ab/T/AppTranslocation/1234/d/Glint.app", Translocated,
             "Glint is running from a temporary copy. Move it to the Applications folder and open it from there to get updates."),
            (MacBundle, "/no-such-volume/Glint.app", NotWritable(MacBundle, "/no-such-volume".into()),
             "Glint cannot update itself in /no-such-volume. Move it to the Applications folder."),
            // Tried beside the app folder. Translocation is macOS's alone.
            (LinuxDir, "/no-such-volume/AppTranslocation/glint.app", NotWritable(LinuxDir, "/no-such-volume/AppTranslocation".into()),
             "Glint cannot update itself in /no-such-volume/AppTranslocation: the folder is not writable. A copy installed by a system package or by another user cannot update itself; a copy in your home folder can."),
            // Tried inside the install folder.
            (WindowsDir, "/no-such-volume/Glint", NotWritable(WindowsDir, "/no-such-volume/Glint".into()),
             "Glint cannot update itself in /no-such-volume/Glint: the folder is not writable. Install Glint again for the current user to get updates."),
        ];
        for (layout, root, blocked, words) in rows {
            let installation = Installation {
                layout,
                root: root.into(),
                executable: Path::new(root).join("Glint"),
            };
            let said = check_installable(&installation).expect_err(root);
            assert_eq!(said.to_string(), words);
            assert_eq!(said, blocked);
        }
    }

    /// A folder the person may not write, as `/opt` or `/usr/lib` is.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_written_blocks_the_update() {
        let dir = scratch("read-only");
        let (app, folder) = (dir.join("opt/glint.app"), dir.join("Programs/Glint"));
        fake_linux_dir(&app, "0.1.0", "old");
        fake_windows_dir(&folder, "0.1.0", "old");
        let inside = ["Glint.exe", "release.json", "resources"];
        for (installation, tried, holds) in [
            (linux(&app), dir.join("opt"), &["glint.app"][..]),
            (windows(&folder), folder.clone(), &inside[..]),
        ] {
            assert_eq!(check_installable(&installation), Ok(()));
            assert_eq!(names(&tried), holds, "the probe left nothing behind");
            set_mode(&tried, 0o555);
            // An administrator may write anywhere; then there is nothing to refuse.
            let everywhere = std::fs::create_dir(tried.join("probe")).is_ok();
            let blocked = Blocked::NotWritable(installation.layout, tried.clone());
            let expected = if everywhere { Ok(()) } else { Err(blocked) };
            assert_eq!(check_installable(&installation), expected);
            set_mode(&tried, 0o755);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
