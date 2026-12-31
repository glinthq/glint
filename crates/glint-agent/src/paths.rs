//! Paths as each system writes them: a `file://` address turned back into a
//! path, `~` for the home folder, Windows' `\\?\` form made plain, a path
//! told relative to a folder.
//!
//! These are conventions, not calls into the system, so each takes the
//! [`Platform`] as a value: the Windows rules are tested on any machine.
//! `std::path` cannot do that, since it only knows the rules of the system it
//! was compiled for.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use glint_platform::Platform;
use glint_platform::num::saturate;

/// `%20` and the like, back to what they stand for.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| (byte as char).to_digit(16);
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2]))
        {
            out.push(saturate(high * 16 + low));
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `text` starts with a drive (`C:`) that a separator or nothing
/// follows.
pub(crate) fn starts_with_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes.get(2).is_none_or(|next| matches!(next, b'/' | b'\\'))
}

/// The path a `file://` address names on `platform`, with `%20` and the like
/// decoded; `None` when `url` is not such an address.
///
/// - `file:///Users/me/a.rs` and `file://localhost/Users/me/a.rs` are
///   `/Users/me/a.rs` on macOS and Linux.
/// - On Windows the path comes out as Windows writes it, backslashes and a
///   capital drive letter, however the address spelled it:
///   `file:///C:/Users/me/a.rs`, `file:///c%3A/Users/me/a.rs` (how VS Code
///   writes it) and `file://C:/Users/me/a.rs` are all `C:\Users\me\a.rs`.
///   Without this the path would start with `/C:`, which Windows reads as
///   relative to the current drive.
/// - Any other text after `file://` is taken as the path it spells
///   (`file://src/a.rs` is `src/a.rs`, as an agent may write a relative one).
///   It is never read as a host: looking a made-up one up on the network
///   would hang the click that asked.
pub(crate) fn file_url_path(url: &str, platform: Platform) -> Option<String> {
    const SCHEME: &str = "file://";
    let scheme = url.get(..SCHEME.len())?;
    if !scheme.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let rest = &url[SCHEME.len()..];
    let path = match rest.find('/') {
        // No host, or this machine by its name.
        Some(slash) if slash == 0 || rest[..slash].eq_ignore_ascii_case("localhost") => {
            &rest[slash..]
        }
        _ => rest,
    };
    let path = percent_decode(path);
    if !platform.is_windows() {
        return Some(path);
    }
    // `/C:/Users` is the drive's path behind the address's own slash.
    let path = match path.strip_prefix('/') {
        Some(drive) if starts_with_drive(drive) => drive,
        _ => path.as_str(),
    };
    let mut windows = path.replace('/', "\\");
    if starts_with_drive(&windows) {
        // Windows shows drives in capitals; the same spelling as the
        // project's own path lets one be told relative to the other.
        windows[..1].make_ascii_uppercase();
    }
    Some(windows)
}

/// What follows `~/` in `path` (on Windows, `~\` as well): the part below the
/// home folder. `None` when `path` does not start there.
pub(crate) fn home_relative(path: &str, platform: Platform) -> Option<&str> {
    path.strip_prefix("~/").or_else(|| {
        platform
            .is_windows()
            .then(|| path.strip_prefix("~\\"))
            .flatten()
    })
}

/// `path` without Windows' `\\?\` prefix, which `std::fs::canonicalize`
/// returns there: `\\?\C:\Users\me` is `C:\Users\me`, `\\?\UNC\host\share` is
/// `\\host\share`. The plain form is the one other programs take (`cmd.exe`
/// refuses the prefixed one as a working folder) and the one a CLI names its
/// own files by. Left as it is on other systems, and where no plain form
/// exists (`\\?\Volume{…}\`).
pub(crate) fn strip_verbatim(path: &str, platform: Platform) -> Cow<'_, str> {
    const VERBATIM: &str = r"\\?\";
    if !platform.is_windows() {
        return Cow::Borrowed(path);
    }
    let Some(rest) = path.strip_prefix(VERBATIM) else {
        return Cow::Borrowed(path);
    };
    if starts_with_drive(rest) {
        return Cow::Borrowed(rest);
    }
    match rest.get(..4) {
        Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => Cow::Owned(format!(r"\\{}", &rest[4..])),
        _ => Cow::Borrowed(path),
    }
}

/// [`strip_verbatim`] for a path of this machine.
pub(crate) fn plain(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) => PathBuf::from(strip_verbatim(text, Platform::native()).into_owned()),
        None => path.to_path_buf(),
    }
}

/// Whether `c` separates folders on `platform`: `/`, and on Windows `\` too.
pub(crate) fn is_separator(c: char, platform: Platform) -> bool {
    c == '/' || (platform.is_windows() && c == '\\')
}

/// What is left of `path` below the folder `root` (empty for `root` itself),
/// or `None` when `path` is not inside it. Whole folder names are compared,
/// so `/proj-old/a.rs` is not below `/proj`; on Windows either separator and
/// either case match, as the file system there takes them.
pub(crate) fn below<'a>(path: &'a str, root: &str, platform: Platform) -> Option<&'a str> {
    let separator = |c: char| is_separator(c, platform);
    if root.is_empty() {
        return None;
    }
    // `/proj/` and `/proj` name the same folder; `/` alone trims to nothing,
    // which every absolute path starts with.
    let root = root.trim_end_matches(separator);
    let head = path.get(..root.len())?;
    let same = if platform.is_windows() {
        head.chars()
            .zip(root.chars())
            .all(|(a, b)| a.eq_ignore_ascii_case(&b) || (separator(a) && separator(b)))
    } else {
        head == root
    };
    let rest = &path[root.len()..];
    (same && (rest.is_empty() || rest.starts_with(separator)))
        .then(|| rest.trim_start_matches(separator))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However an address spells it, on macOS and Linux and on Windows. A folder may be named
    /// `C:` on the first two, where nothing is rewritten.
    #[test]
    #[rustfmt::skip]
    fn file_addresses_become_each_systems_paths() {
        for (address, unix, windows) in [
            ("file:///Users/me/a.rs", "/Users/me/a.rs", r"\Users\me\a.rs"),
            ("FILE:///C:/Users/me/a.rs", "/C:/Users/me/a.rs", r"C:\Users\me\a.rs"),
            ("file://localhost/C:/Users/me/a.rs", "/C:/Users/me/a.rs", r"C:\Users\me\a.rs"),
            // VS Code's spelling: a small drive letter, its colon escaped.
            ("file:///c%3A/Users/me/a.rs", "/c:/Users/me/a.rs", r"C:\Users\me\a.rs"),
            // Two slashes instead of three, and backslashes, as people write it.
            ("file://C:/Users/me/a.rs", "C:/Users/me/a.rs", r"C:\Users\me\a.rs"),
            (r"file:///C:\Users\me\a.rs", r"/C:\Users\me\a.rs", r"C:\Users\me\a.rs"),
            ("file:///D:", "/D:", "D:"),
            // Not a host: the path as it is spelled.
            ("file://src/a.rs", "src/a.rs", r"src\a.rs"),
            // Four slashes spell a share out in full.
            ("file:////server/share/a.rs", "//server/share/a.rs", r"\\server\share\a.rs"),
            // What only looks like an escape is left alone.
            ("file:///my%20notes/%D0%B0.md", "/my notes/а.md", r"\my notes\а.md"),
            ("file:///a%zzb/100%.txt/100%", "/a%zzb/100%.txt/100%", r"\a%zzb\100%.txt\100%"),
        ] {
            for (platform, path) in [(Platform::Mac, unix), (Platform::Linux, unix), (Platform::Windows, windows)] {
                assert_eq!(file_url_path(address, platform).as_deref(), Some(path), "{address} on {platform}");
            }
        }
        for other in ["/Users/me/a.rs", r"C:\Users\me\a.rs", "https://example.com/a.rs", "file:/Users/me/a.rs", "fil"] {
            for platform in Platform::ALL {
                assert_eq!(file_url_path(other, platform), None, "{other} on {platform}");
            }
        }
    }

    #[test]
    fn the_home_folder_is_written_with_a_tilde() {
        for platform in Platform::ALL {
            assert_eq!(
                home_relative("~/bin/claude", platform),
                Some("bin/claude"),
                "{platform}"
            );
            assert_eq!(home_relative("~", platform), None);
            assert_eq!(home_relative("/usr/bin/claude", platform), None);
            assert_eq!(home_relative("~user/bin", platform), None);
        }
        assert_eq!(
            home_relative(r"~\bin\claude.cmd", Platform::Windows),
            Some(r"bin\claude.cmd")
        );
        // Elsewhere a backslash is a character of a file's name.
        assert_eq!(home_relative(r"~\bin", Platform::Mac), None);
        assert_eq!(home_relative(r"~\bin", Platform::Linux), None);
    }

    #[test]
    fn the_verbatim_prefix_comes_off_on_windows() {
        let plain = |path: &str| strip_verbatim(path, Platform::Windows).into_owned();
        assert_eq!(plain(r"\\?\C:\Users\me\proj"), r"C:\Users\me\proj");
        assert_eq!(plain(r"\\?\UNC\server\share\proj"), r"\\server\share\proj");
        assert_eq!(plain(r"C:\Users\me\proj"), r"C:\Users\me\proj");
        assert_eq!(plain(r"\\server\share\proj"), r"\\server\share\proj");
        // No plain form: kept.
        assert_eq!(plain(r"\\?\Volume{1b2c}\proj"), r"\\?\Volume{1b2c}\proj");
        // Not a prefix anywhere else.
        for unix in [Platform::Mac, Platform::Linux] {
            assert_eq!(strip_verbatim(r"\\?\C:\x", unix), r"\\?\C:\x");
        }
    }

    #[test]
    fn a_path_is_told_below_a_folder() {
        for platform in Platform::ALL {
            let below = |path, root| below(path, root, platform);
            assert_eq!(below("/proj/src/a.rs", "/proj"), Some("src/a.rs"));
            assert_eq!(below("/proj/src/a.rs", "/proj/"), Some("src/a.rs"));
            assert_eq!(below("/proj", "/proj"), Some(""));
            assert_eq!(below("/proj/", "/proj"), Some(""));
            assert_eq!(below("/etc/hosts", "/"), Some("etc/hosts"));
            // A folder whose name only starts the same.
            assert_eq!(below("/proj-old/a.rs", "/proj"), None);
            assert_eq!(below("/elsewhere/a.rs", "/proj"), None);
            assert_eq!(below("/p", "/proj"), None);
            assert_eq!(below("src/a.rs", "/"), None);
            assert_eq!(below("/proj/a.rs", ""), None);
        }
        // Case matters where the file system says so.
        assert_eq!(below("/Proj/a.rs", "/proj", Platform::Linux), None);
        assert_eq!(below("/Proj/a.rs", "/proj", Platform::Mac), None);
        let windows = |path, root| below(path, root, Platform::Windows);
        assert_eq!(windows(r"C:\proj\src\a.rs", r"C:\proj"), Some(r"src\a.rs"));
        assert_eq!(windows(r"c:\Proj\src\a.rs", r"C:\proj\"), Some(r"src\a.rs"));
        assert_eq!(windows("C:/proj/src/a.rs", r"C:\proj"), Some("src/a.rs"));
        assert_eq!(windows(r"C:\a.rs", r"C:\"), Some("a.rs"));
        assert_eq!(windows(r"C:\proj-old\a.rs", r"C:\proj"), None);
        assert_eq!(windows(r"D:\proj\a.rs", r"C:\proj"), None);
        // A name that is not ASCII is compared as it is, never cut in half.
        assert_eq!(windows(r"C:\проект\a.rs", r"C:\проект"), Some("a.rs"));
        assert_eq!(windows(r"C:\проект", r"C:\projects"), None);
    }
}
