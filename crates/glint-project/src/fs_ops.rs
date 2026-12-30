//! File operations used by the project tree: create, rename/move, copy, delete, trash,
//! plus [`write_atomic`] for rewriting a file in place (search and replace).
//!
//! All functions are blocking and never overwrite an existing destination (except
//! [`write_atomic`], whose job it is). Run them on a background thread for large copies
//! or deletes.
//!
//! What a system allows in a file name ([`validate_name_for`]) and when it has no trash
//! for an item are rules that take a [`Platform`], so each system's answer is tested on
//! any of them; `cfg` is left around the calls into a system's own API.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use glint_platform::Platform;
// Only macOS moves to the Trash through a program (`system_trash`).
#[cfg(target_os = "macos")]
use glint_platform::process::Spawn as _;

use crate::error::{Error, Result};

/// Checks a single file name typed by the user against the rules of the system Glint
/// runs on (see [`validate_name_for`]).
pub fn validate_name(name: &str) -> Result<()> {
    validate_name_for(name, Platform::native())
}

/// Checks a single file name typed by the user against the rules of `platform`.
///
/// Everywhere: not empty, not `.` or `..`, no path separator, no NUL, at most 255 bytes
/// (on Windows 255 UTF-16 units, which is how its file systems count).
///
/// On Windows also: none of `< > : " | ? *`, no control character, no dot or space at
/// the end (Windows drops them, so the file would get another name than the one typed),
/// and not the name of a device: `CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`,
/// `LPT0`–`LPT9`, in any case and with any extension (`nul.txt` is the null device).
pub fn validate_name_for(name: &str, platform: Platform) -> Result<()> {
    let invalid = |reason| {
        Err(Error::InvalidName {
            name: name.to_owned(),
            reason,
        })
    };
    if name.trim().is_empty() {
        return invalid("the name is empty");
    }
    if name == "." || name == ".." {
        return invalid("`.` and `..` are reserved");
    }
    if name.contains('/') || (platform.is_windows() && name.contains('\\')) {
        return invalid("the name contains a path separator");
    }
    if name.contains('\0') {
        return invalid("the name contains a NUL character");
    }
    if platform.is_windows() {
        if let Some(reason) = windows_name_problem(name) {
            return invalid(reason);
        }
    } else if name.len() > 255 {
        return invalid("the name is longer than 255 bytes");
    }
    Ok(())
}

/// What Windows has against `name` beyond the rules of every system, if anything.
fn windows_name_problem(name: &str) -> Option<&'static str> {
    // U+0001 to U+001F. (DEL, U+007F, is an ordinary character of a Windows name.)
    if name.chars().any(|c| c < ' ') {
        return Some("the name contains a control character");
    }
    if name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return Some("the name contains a character Windows does not allow (< > : \" | ? *)");
    }
    if name.ends_with(['.', ' ']) {
        return Some("Windows does not keep a dot or a space at the end of a name");
    }
    if is_windows_device_name(name) {
        return Some(
            "Windows reserves this name for a device (CON, PRN, AUX, NUL, COM0 to COM9, LPT0 to LPT9)",
        );
    }
    if name.encode_utf16().count() > 255 {
        return Some("the name is longer than 255 characters");
    }
    None
}

/// Whether Windows reads `name` as a device and not as a file. It decides on the part
/// before the first dot, without the spaces at its end and in any case: `NUL`, `nul.txt`,
/// `Nul.tar.gz` and `con .log` are all devices. The ports are `COM` and `LPT` with one
/// digit, which may also be a superscript `¹`, `²` or `³` (Windows takes those for digits).
fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || port.is_some_and(|number| {
            let mut digits = number.chars();
            matches!(
                (digits.next(), digits.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
}

/// Creates an empty file (and missing parent directories). Fails if `path` exists.
pub fn create_file(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(drop)
        .map_err(|e| Error::io(path, e))
}

/// Creates a directory (and missing parents). Fails if `path` exists.
pub fn create_dir(path: &Path) -> Result<()> {
    if path.symlink_metadata().is_ok() {
        return Err(Error::AlreadyExists(path.to_path_buf()));
    }
    fs::create_dir_all(path).map_err(|e| Error::io(path, e))
}

/// Renames or moves `from` to `to` without overwriting.
///
/// A case-only rename (`readme.md` → `README.md`) is allowed on case-insensitive file systems,
/// where the destination "exists" because it is the same file. Moving a directory into itself
/// is rejected.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    from.symlink_metadata().map_err(|e| Error::io(from, e))?;
    if to.starts_with(from) && to != from {
        return Err(Error::InvalidName {
            name: to.display().to_string(),
            reason: "cannot move a directory into itself",
        });
    }
    if to.symlink_metadata().is_ok() && !is_case_only_rename(from, to) {
        return Err(Error::AlreadyExists(to.to_path_buf()));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    fs::rename(from, to).map_err(|e| Error::io(from, e))
}

/// Copies a file, symlink or whole directory tree to `to` without overwriting.
pub fn copy(from: &Path, to: &Path) -> Result<()> {
    let meta = from.symlink_metadata().map_err(|e| Error::io(from, e))?;
    if to.symlink_metadata().is_ok() {
        return Err(Error::AlreadyExists(to.to_path_buf()));
    }
    if meta.is_dir() && to.starts_with(from) {
        return Err(Error::InvalidName {
            name: to.display().to_string(),
            reason: "cannot copy a directory into itself",
        });
    }
    copy_recursive(from, to, &meta)
}

fn copy_recursive(from: &Path, to: &Path, meta: &fs::Metadata) -> Result<()> {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = fs::read_link(from).map_err(|e| Error::io(from, e))?;
        return copy_symlink(from, meta, &target, to);
    }
    if file_type.is_dir() {
        fs::create_dir(to).map_err(|e| Error::io(to, e))?;
        for entry in fs::read_dir(from).map_err(|e| Error::io(from, e))? {
            let entry = entry.map_err(|e| Error::io(from, e))?;
            let child_meta = entry
                .path()
                .symlink_metadata()
                .map_err(|e| Error::io(entry.path(), e))?;
            copy_recursive(&entry.path(), &to.join(entry.file_name()), &child_meta)?;
        }
        return Ok(());
    }
    fs::copy(from, to).map(drop).map_err(|e| Error::io(from, e))
}

/// Makes `link` a symbolic link to `target`: a copy of the link at `from`, whose own
/// metadata (not its target's) is `meta`.
#[cfg(unix)]
fn copy_symlink(_from: &Path, _meta: &fs::Metadata, target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link).map_err(|e| Error::io(link, e))
}

/// Makes `link` a symbolic link to `target`: a copy of the link at `from`, whose own
/// metadata (not its target's) is `meta`. Windows has two kinds of link, see
/// [`copies_as_dir_link`].
#[cfg(windows)]
fn copy_symlink(from: &Path, meta: &fs::Metadata, target: &Path, link: &Path) -> Result<()> {
    use std::os::windows::fs::{FileTypeExt as _, symlink_dir, symlink_file};
    let target_is_dir = fs::metadata(from).ok().map(|target| target.is_dir());
    let made = if copies_as_dir_link(meta.file_type().is_symlink_dir(), target_is_dir) {
        symlink_dir(target, link)
    } else {
        symlink_file(target, link)
    };
    made.map_err(|source| symlink_failure(link, source))
}

#[cfg(not(any(unix, windows)))]
fn copy_symlink(_from: &Path, _meta: &fs::Metadata, _target: &Path, _link: &Path) -> Result<()> {
    Err(Error::Unsupported("copying symbolic links"))
}

/// Whether the copy of a Windows link is made as a link to a directory. Windows links
/// come in two kinds, to a file and to a directory, and one of the wrong kind does not
/// open. What the link leads to decides (`target_is_dir`); a link that leads nowhere
/// (`None`) is copied as the kind it is.
#[cfg(any(windows, test))]
fn copies_as_dir_link(original_is_dir_link: bool, target_is_dir: Option<bool>) -> bool {
    target_is_dir.unwrap_or(original_is_dir_link)
}

/// The system error code of Windows' `ERROR_PRIVILEGE_NOT_HELD`.
#[cfg(any(windows, test))]
const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

/// The error for a symbolic link Windows did not create. Windows lets a program create
/// links only in Developer Mode or with administrator rights, and says "a required
/// privilege is not held" otherwise, which tells nobody what to do: that case names the
/// setting instead.
#[cfg(any(windows, test))]
fn symlink_failure(link: &Path, source: io::Error) -> Error {
    if source.raw_os_error() != Some(ERROR_PRIVILEGE_NOT_HELD) {
        return Error::io(link, source);
    }
    Error::Io {
        path: link.to_path_buf(),
        source: io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Windows creates symbolic links only in Developer Mode \
             (\"For developers\" in Settings) or for an administrator",
        ),
    }
}

/// Permanently deletes a file, symlink (not its target) or directory tree.
pub fn delete(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata().map_err(|e| Error::io(path, e))?;
    let removed = if meta.is_dir() {
        fs::remove_dir_all(path)
    } else if is_dir_link(&meta) {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    };
    removed.map_err(|e| Error::io(path, e))
}

/// Whether `meta` is a Windows link to a directory (a directory symlink or a junction).
/// Windows removes such a link the way it removes an empty directory, and refuses to
/// remove it as a file; the target stays either way. Never true elsewhere, where a
/// link is removed as a file whatever it leads to.
fn is_dir_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt as _;
        meta.file_type().is_symlink_dir()
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

/// What [`move_to_trash`] answers when there is no trash to move an item to.
const NO_TRASH: &str = "moving files to the trash";

/// Moves `path` to the system's trash: the Trash of macOS (15+, through `/usr/bin/trash`,
/// so Finder's "Put Back" works), the Recycle Bin of Windows, the freedesktop.org Trash
/// of a Linux desktop.
///
/// Returns [`Error::Unsupported`] when there is no trash to move it to, and callers can
/// then offer [`delete`]: no trash helper (macOS before 15), a drive without a Recycle
/// Bin or an item too large for it (Windows), no home directory to keep a Trash in
/// (Linux). Every other failure is an [`Error::Io`], and `path` is still in its place.
pub fn move_to_trash(path: &Path) -> Result<()> {
    path.symlink_metadata().map_err(|e| Error::io(path, e))?;
    system_trash(path)
}

#[cfg(target_os = "macos")]
fn system_trash(path: &Path) -> Result<()> {
    const TRASH: &str = "/usr/bin/trash";
    if !Path::new(TRASH).exists() {
        return Err(Error::Unsupported(NO_TRASH));
    }
    let absolute = std::path::absolute(path).map_err(|e| Error::io(path, e))?;
    let output = glint_platform::command(TRASH)
        .arg("-s")
        .arg(&absolute)
        .stdin(std::process::Stdio::null())
        .output_alone()
        .map_err(|e| Error::io(TRASH, e))?;
    if output.status.success() && absolute.symlink_metadata().is_err() {
        Ok(())
    } else {
        Err(Error::Io {
            path: absolute,
            source: io::Error::other(String::from_utf8_lossy(&output.stderr).into_owned()),
        })
    }
}

/// The Recycle Bin and the freedesktop.org Trash, through the `trash` crate.
#[cfg(not(target_os = "macos"))]
fn system_trash(path: &Path) -> Result<()> {
    let absolute = std::path::absolute(path).map_err(|e| Error::io(path, e))?;
    let failed = |message: String| Error::Io {
        path: absolute.clone(),
        source: io::Error::other(message),
    };
    // On a thread of its own. The Recycle Bin is reached through COM, which the library
    // sets up for the thread it is called on and panics when that thread was set up
    // another way; a new thread has no setup yet, and gives it back when it ends. And a
    // panic inside the library (it has a few `unwrap`s on what the system reports) ends
    // that thread, not the application.
    let outcome = std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("glint-trash".into())
            .spawn_scoped(scope, || trash::delete(&absolute))
            .map_err(|error| error.to_string())?;
        thread
            .join()
            .map_err(|_panic| "the system's trash failed unexpectedly".to_string())
    });
    let error = match outcome {
        Ok(Ok(())) if absolute.symlink_metadata().is_err() => return Ok(()),
        Ok(Ok(())) => return Err(failed("the system left it in its place".into())),
        Ok(Err(error)) => error,
        Err(message) => return Err(failed(message)),
    };
    let failure = match &error {
        trash::Error::Os { code, .. } => TrashFailure::Code(*code),
        trash::Error::Unknown { .. } => TrashFailure::Unexplained,
        _ => TrashFailure::Other,
    };
    if has_no_trash(Platform::native(), failure) {
        log::debug!("no trash for {}: {error:?}", absolute.display());
        return Err(Error::Unsupported(NO_TRASH));
    }
    Err(match error {
        #[cfg(unix)]
        trash::Error::FileSystem { path, source } => Error::io(path, source),
        trash::Error::Os { description, .. } | trash::Error::Unknown { description } => {
            failed(description)
        }
        trash::Error::TargetedRoot => failed("the root of a drive cannot be moved there".into()),
        trash::Error::CouldNotAccess { target } => failed(format!("cannot access {target}")),
        trash::Error::CanonicalizePath { original } => {
            failed(format!("cannot resolve {}", original.display()))
        }
        other => failed(other.to_string()),
    })
}

/// What the system's trash reported about an item it did not take, reduced to what
/// [`has_no_trash`] decides on. (The library's own error type exists only where the
/// library is built, and the rule is tested on every system.)
#[cfg(any(not(target_os = "macos"), test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrashFailure {
    /// The system's own result code: an `HRESULT` of the Windows shell.
    Code(i32),
    /// No reason the library could name. On Linux this is how it says that it found no
    /// place for a Trash: no home directory, or no list of the mounted volumes.
    Unexplained,
    /// A file operation that failed, or a path that could not be read.
    Other,
}

/// Result codes of the Windows shell (`sherrors.h`, `COPYENGINE_E_RECYCLE_*`) for an item
/// the Recycle Bin cannot take: the drive has none (a network share, some removable
/// drives), the item is larger than the bin, its path is too long for the bin, or the
/// bin is missing. File Explorer offers to delete such an item for good.
#[cfg(any(not(target_os = "macos"), test))]
const RECYCLE_BIN_REFUSALS: [u32; 4] = [0x8027_0036, 0x8027_0037, 0x8027_0038, 0x8027_003A];

/// Whether `failure` means that `platform` has no trash to move the item to — and the
/// caller may offer to delete it instead — rather than that moving it there failed.
#[cfg(any(not(target_os = "macos"), test))]
fn has_no_trash(platform: Platform, failure: TrashFailure) -> bool {
    match (platform, failure) {
        (Platform::Windows, TrashFailure::Code(code)) => {
            RECYCLE_BIN_REFUSALS.contains(&(code.cast_unsigned()))
        }
        (Platform::Linux, TrashFailure::Unexplained) => true,
        _ => false,
    }
}

/// True when `to` is `from` with a differently cased name on a case-insensitive file system
/// (same directory, names equal ignoring case, same file on disk). Two hard links to one file
/// are *not* a case-only rename: `rename(2)` would silently do nothing for them.
fn is_case_only_rename(from: &Path, to: &Path) -> bool {
    let same_dir = from.parent() == to.parent();
    let same_name = match (from.file_name(), to.file_name()) {
        (Some(a), Some(b)) => {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        }
        _ => false,
    };
    same_dir && same_name && same_file(from, to)
}

/// True when both paths name the same file (same device and inode on Unix).
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (a.symlink_metadata(), b.symlink_metadata()) {
            (Ok(ma), Ok(mb)) => ma.dev() == mb.dev() && ma.ino() == mb.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca == cb,
            _ => false,
        }
    }
}

/// Follows a chain of symbolic links (possibly dangling) to the file it names.
fn resolve_symlinks(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..32 {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => match fs::read_link(&current) {
                Ok(target) => {
                    current = match current.parent() {
                        Some(parent) if target.is_relative() => parent.join(target),
                        _ => target,
                    };
                }
                Err(_) => break,
            },
            _ => break,
        }
    }
    current
}

/// Replaces the contents of `path` atomically: a new temporary file next to the real
/// file (a symlink at `path` is followed, so the link stays and its target changes) is
/// created, written, synced, given the original permissions and renamed over it. The
/// temporary file is removed on every failure.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let target = resolve_symlinks(path);
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let original = fs::metadata(&target).ok();
    let names = std::iter::repeat_with(|| {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        dir.join(format!(
            ".{name}.glint-{}-{n}-{nanos:08x}.tmp",
            std::process::id()
        ))
    });
    let (tmp, mut file) = create_new(names.take(17))?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        if let Some(meta) = &original {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, &target)
    })();
    if result.is_err()
        && let Err(error) = fs::remove_file(&tmp)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", tmp);
    }
    result
}

/// Makes a file under the first of `names` that is free. A name that is taken is passed over: a
/// file, or a link that somebody put there, is never followed nor written.
fn create_new(names: impl Iterator<Item = PathBuf>) -> io::Result<(PathBuf, fs::File)> {
    let mut taken = io::Error::from(io::ErrorKind::AlreadyExists);
    for name in names {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&name)
        {
            Ok(file) => return Ok((name, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => taken = e,
            Err(e) => return Err(e),
        }
    }
    Err(taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[cfg(unix)]
    #[test]
    fn write_atomic_keeps_links_and_never_follows_temp_names() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new("fsops-atomic");
        let real = tmp.path().join("shared/real.txt");
        fs::create_dir_all(real.parent().expect("parent")).expect("dir");
        fs::write(&real, "old\n").expect("write");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).expect("chmod");
        let link = tmp.path().join("link.txt");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        write_atomic(&link, b"new\n").expect("write through the link");
        assert!(
            fs::symlink_metadata(&link)
                .expect("meta")
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).expect("read"), "new\n");
        let mode = fs::metadata(&real).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        let leftovers = fs::read_dir(real.parent().expect("parent"))
            .expect("dir")
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".glint-"))
            .count();
        assert_eq!(leftovers, 0, "no temporary file left behind");
        // Its temporary names, were they taken: by a link to a file of somebody else's, and by a
        // file.
        let [planted, file, free] = ["planted", "file", "free"].map(|n| tmp.path().join(n));
        std::os::unix::fs::symlink(&real, &planted).expect("symlink");
        fs::write(&file, "mine\n").expect("write");
        let taken = [planted, file.clone()];
        create_new(taken.clone().into_iter()).unwrap_err();
        let (made, _) = create_new(taken.into_iter().chain([free.clone()])).expect("a file");
        assert_eq!(made, free);
        assert_eq!(fs::read_to_string(&real).expect("read"), "new\n");
        assert_eq!(fs::read_to_string(&file).expect("read"), "mine\n");
    }

    #[test]
    fn file_names_follow_each_systems_rules() {
        let long = |what: &str, times| what.repeat(times);
        let [bytes_255, bytes_256] = [255, 256].map(|times| long("x", times));
        // One letter is two bytes, and one of the units that Windows counts.
        let [letters_127, letters_128, letters_256] = [127, 128, 256].map(|n| long("я", n));
        // One picture is four bytes, and two units.
        let [pictures_63, pictures_64] = [63, 64].map(|times| long("📝", times));
        let [pictures_127, pictures_128] = [127, 128].map(|times| long("📝", times));
        // The names, what macOS and Linux have against them, and what Windows has.
        let rows = [
            ("main.rs  .env  a b.txt  v1.2-rc  заметки 📝.md", "", ""),
            ("", "is empty", "is empty"),
            (" ", "is empty", "is empty"),
            (".  ..", "reserved", "reserved"),
            ("a/b", "separator", "separator"),
            ("a\0b", "NUL", "NUL"),
            (r"a\b", "", "separator"),
            (
                "a<b  a>b  a:b  a\"b  a|b  what?  *.rs",
                "",
                "does not allow",
            ),
            (
                "tab\tname  two\nlines  bell\u{7}  \u{1f}",
                "",
                "control character",
            ),
            ("notes.  dots...", "", "at the end"),
            ("notes ", "", "at the end"),
            // Devices: any case, any extension, spaces before the dot, superscript digits.
            (
                "NUL  nul  Nul.txt  nul.tar.gz  con  CON.log  con .log",
                "",
                "device",
            ),
            (
                "prn  AUX  aux.h  COM1  com9.txt  COM0  lpt1  LPT9.doc",
                "",
                "device",
            ),
            ("COM¹  com²  lpt³.txt", "", "device"),
            // What only looks like one.
            (
                "null  nul1  console.log  con-fig  aux2  .nul  my.nul",
                "",
                "",
            ),
            ("COM10  com  lpt  com1x.txt  DEL\u{7f}", "", ""),
            (&bytes_255, "", ""),
            (&letters_127, "", ""),
            (&pictures_63, "", ""),
            (&letters_128, "longer", ""),
            (&pictures_64, "longer", ""),
            (&pictures_127, "longer", ""),
            (&bytes_256, "longer", "longer"),
            (&letters_256, "longer", "longer"),
            (&pictures_128, "longer", "longer"),
        ];
        for (names, unix, windows) in rows {
            let each = names
                .split("  ")
                .flat_map(|name| Platform::ALL.map(|on| (name, on)));
            for (name, platform) in each {
                let want = platform.pick3(unix, windows, unix);
                match validate_name_for(name, platform) {
                    Ok(()) => assert_eq!(want, "", "{platform}: {name:?}"),
                    Err(Error::InvalidName { name: of, reason }) => {
                        assert_eq!(of, name);
                        let said = !want.is_empty() && reason.contains(want);
                        assert!(said, "{platform}: {name:?}: {reason}");
                    }
                    Err(other) => panic!("{platform}: {name:?}: {other}"),
                }
            }
        }
        // The system the tests run on.
        validate_name("main.rs").unwrap();
        validate_name("a/b").unwrap_err();
    }

    #[test]
    fn only_a_missing_trash_is_unsupported() {
        // Windows: the Recycle Bin cannot take the item (no bin on the drive, too large,
        // too deep, bin missing). The same numbers mean nothing elsewhere.
        for code in [0x8027_0036_u32, 0x8027_0037, 0x8027_0038, 0x8027_003A] {
            let failure = TrashFailure::Code(code.cast_signed());
            assert!(has_no_trash(Platform::Windows, failure), "{code:#x}");
            assert!(!has_no_trash(Platform::Linux, failure), "{code:#x}");
            assert!(!has_no_trash(Platform::Mac, failure), "{code:#x}");
        }
        // Cancelled, an unknown Recycle Bin error, access denied, in use, no error.
        for code in [0x8027_0000_u32, 0x8027_0035, 0x8007_0005, 0x8007_0020, 0] {
            let failure = TrashFailure::Code(code.cast_signed());
            assert!(!has_no_trash(Platform::Windows, failure), "{code:#x}");
        }
        // Linux: no place for a Trash was found. On Windows the same answer is an
        // operation that was aborted.
        assert!(has_no_trash(Platform::Linux, TrashFailure::Unexplained));
        assert!(!has_no_trash(Platform::Windows, TrashFailure::Unexplained));
        assert!(!has_no_trash(Platform::Mac, TrashFailure::Unexplained));
        for platform in Platform::ALL {
            assert!(!has_no_trash(platform, TrashFailure::Other), "{platform}");
        }
    }

    #[test]
    fn a_windows_link_is_copied_as_what_it_leads_to() {
        // What the link leads to decides, whatever kind the link was made as.
        assert!(copies_as_dir_link(false, Some(true)));
        assert!(copies_as_dir_link(true, Some(true)));
        assert!(!copies_as_dir_link(true, Some(false)));
        assert!(!copies_as_dir_link(false, Some(false)));
        // A link that leads nowhere keeps its kind.
        assert!(copies_as_dir_link(true, None));
        assert!(!copies_as_dir_link(false, None));
    }

    #[test]
    fn a_link_windows_refuses_names_developer_mode() {
        let link = Path::new("link");
        let refused = io::Error::from_raw_os_error(ERROR_PRIVILEGE_NOT_HELD);
        match symlink_failure(link, refused) {
            Error::Io { path, source } => {
                assert_eq!(path, link);
                assert!(source.to_string().contains("Developer Mode"), "{source}");
            }
            other => panic!("{other:?}"),
        }
        // Every other failure is reported as it is.
        let exists = io::Error::from(io::ErrorKind::AlreadyExists);
        assert!(matches!(
            symlink_failure(link, exists),
            Error::AlreadyExists(_)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn copies_and_deletes_windows_links_by_kind() {
        use std::os::windows::fs::{FileTypeExt as _, symlink_dir, symlink_file};
        let tmp = TempDir::new("fsops-winlink");
        let dir = tmp.mkdir("dir");
        let file = tmp.write("file.txt", "");
        let dir_link = tmp.path().join("dir link");
        // Without Developer Mode this machine makes no links: there is nothing to copy.
        if symlink_dir("dir", &dir_link).is_err() {
            return;
        }
        let file_link = tmp.path().join("file link");
        symlink_file("file.txt", &file_link).expect("file link");
        let dangling = tmp.path().join("dangling");
        symlink_dir("gone", &dangling).expect("dangling link");

        let kind = |path: &Path| path.symlink_metadata().expect("meta").file_type();
        let dir_copy = tmp.path().join("dir link copy");
        copy(&dir_link, &dir_copy).expect("copy a link to a folder");
        assert!(kind(&dir_copy).is_symlink_dir());
        assert_eq!(fs::read_link(&dir_copy).expect("link"), Path::new("dir"));
        let file_copy = tmp.path().join("file link copy");
        copy(&file_link, &file_copy).expect("copy a link to a file");
        assert!(kind(&file_copy).is_symlink_file());
        let dangling_copy = tmp.path().join("dangling copy");
        copy(&dangling, &dangling_copy).expect("copy a link to nothing");
        assert!(kind(&dangling_copy).is_symlink_dir());

        // Deleting a link, of either kind, keeps what it leads to.
        for link in [&dir_copy, &file_copy, &dangling_copy, &dir_link, &file_link] {
            delete(link).expect("delete a link");
            link.symlink_metadata().unwrap_err();
        }
        assert!(dir.is_dir() && file.is_file());
    }

    /// Nothing is ever written over, moved into itself or lost.
    #[test]
    fn create_rename_copy_delete() {
        let tmp = TempDir::new("fsops");
        let at = |rel: &str| tmp.path().join(rel);
        let taken = |done: Result<()>| assert!(matches!(done, Err(Error::AlreadyExists(_))));
        let refused = |done: Result<()>| assert!(matches!(done, Err(Error::InvalidName { .. })));
        create_file(&at("a/b/заметки 📝.md")).unwrap();
        create_dir(&at("dir/sub")).unwrap();
        taken(create_file(&at("a/b/заметки 📝.md")));
        taken(create_dir(&at("dir")));
        taken(create_dir(&at("a/b/заметки 📝.md")));

        // A move makes the folders on its way.
        let other = tmp.write("other.txt", "other\n");
        rename(&at("a/b/заметки 📝.md"), &at("dir/new/moved.md")).unwrap();
        assert!(!at("a/b/заметки 📝.md").exists());
        taken(rename(&other, &at("dir/new/moved.md")));
        refused(rename(&at("dir"), &at("dir/sub/dir")));
        rename(&at("gone"), &at("here")).unwrap_err();

        tmp.write("dir/sub/deep/text.txt", "deep\n");
        copy(&at("dir"), &at("dir copy")).unwrap();
        assert!(at("dir copy/new/moved.md").is_file());
        let copied = fs::read_to_string(at("dir copy/sub/deep/text.txt")).unwrap();
        assert_eq!(copied, "deep\n");
        taken(copy(&at("dir"), &at("dir copy")));
        taken(copy(&at("dir/sub/deep/text.txt"), &other));
        assert_eq!(fs::read_to_string(&other).unwrap(), "other\n");
        refused(copy(&at("dir"), &at("dir/sub/dir")));
        assert!(!at("dir/sub/dir").exists());

        delete(&at("dir copy")).unwrap();
        delete(&other).unwrap();
        assert!(!at("dir copy").exists() && !other.exists());
        assert!(delete(&other).expect_err("gone").is_not_found());
        assert!(move_to_trash(&other).expect_err("gone").is_not_found());
    }

    /// The Trash of a Linux desktop is a folder of the person's data. This runs the test again as a
    /// program whose data is in a folder of the test. macOS and Windows have one Trash, the person's.
    #[cfg(target_os = "linux")]
    #[test]
    fn moves_a_file_and_a_folder_to_the_trash() {
        use glint_platform::process::Spawn as _;
        const FOLDER: &str = "GLINT_TEST_TRASHES_IN";
        if let Some(folder) = std::env::var_os(FOLDER) {
            for name in ["old.txt", "old"] {
                move_to_trash(&Path::new(&folder).join(name)).unwrap();
            }
            return;
        }
        let tmp = TempDir::new("fsops-trash");
        tmp.write("old.txt", "a file\n");
        tmp.write("old/inner.txt", "a folder\n");
        let name = "fs_ops::tests::moves_a_file_and_a_folder_to_the_trash";
        let ran = glint_platform::command(std::env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(FOLDER, tmp.path())
            .env("XDG_DATA_HOME", tmp.path().join("data"))
            .output_alone()
            .unwrap();
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stdout)
        );
        assert!(!tmp.path().join("old.txt").exists() && !tmp.path().join("old").exists());
        let trash = tmp.path().join("data/Trash");
        let read = |rel: &str| fs::read_to_string(trash.join(rel)).unwrap();
        assert_eq!(read("files/old.txt"), "a file\n");
        assert_eq!(read("files/old/inner.txt"), "a folder\n");
        // Where to put it back.
        assert!(read("info/old.txt.trashinfo").contains("/old.txt\n"));
    }

    #[cfg(unix)]
    #[test]
    fn copies_symlinks_as_links() {
        let tmp = TempDir::new("fsops-link");
        let target = tmp.path().join("target.txt");
        create_file(&target).expect("create");
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink("target.txt", &link).expect("symlink");
        copy(&link, &tmp.path().join("link2")).expect("copy link");
        let read = fs::read_link(tmp.path().join("link2")).expect("is a link");
        assert_eq!(read, Path::new("target.txt"));
        delete(&link).expect("delete link");
        assert!(target.exists(), "deleting a link keeps the target");
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_are_not_case_only_renames() {
        let tmp = TempDir::new("fsops-hardlink");
        let a = tmp.path().join("a.txt");
        fs::write(&a, "data").expect("write");
        let b = tmp.path().join("b.txt");
        fs::hard_link(&a, &b).expect("hard link");
        // rename(2) would silently do nothing here; we must report the conflict instead.
        assert!(matches!(rename(&a, &b), Err(Error::AlreadyExists(_))));
        assert!(a.exists() && b.exists());
        // Same name, different directory, same inode: also not a case-only rename.
        let dir = tmp.path().join("dir");
        fs::create_dir(&dir).expect("mkdir");
        fs::hard_link(&a, dir.join("A.txt")).expect("hard link");
        assert!(matches!(
            rename(&a, &dir.join("A.txt")),
            Err(Error::AlreadyExists(_))
        ));
    }
}
