//! Links in a reply: which point at a file of the project (and at what line),
//! and which at the web.
//!
//! Agents are asked ([`FILE_LINKS`]) to write the files they mention as
//! Markdown links whose target is the path, as the Claude app does:
//! `[foo.ts](src/utils/foo.ts)`, `[Bar.tsx:42](app/components/Bar.tsx:42)`.

use std::path::{Path, PathBuf};

use glint_platform::Platform;

use crate::paths;

/// What the agent is told at the start of a chat, on top of its own
/// instructions, so the files it mentions can be clicked.
pub const FILE_LINKS: &str = "When you mention a file in a reply, write it as a Markdown link \
the user can click to open it: the file's name as the text and its path relative to the \
working directory as the target, with `:line` after the path when a line matters. Examples: \
[foo.ts](src/utils/foo.ts), [Bar.tsx:42](app/components/Bar.tsx:42).";

/// Where a link in a reply leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// A file, to open in the editor.
    File {
        /// The file.
        path: PathBuf,
        /// The line to show (1-based), when the link names one.
        line: Option<u32>,
    },
    /// An address for the browser (or the mail program).
    Url(String),
}

/// Where `href` leads, for a chat working in `cwd`: a file when it names one
/// that exists (relative to `cwd`, absolute, `~/…` or `file://…`; `:42`,
/// `:42:7`, `#L42` and `#L42-L50` name a line), else an address when it has a
/// scheme. `None` for anything else (a path that is not there).
///
/// Paths are read the way this system writes them: on Windows `C:\src\a.rs:42`
/// and `~\notes.md` are files too, and `file:///C:/src/a.rs` is `C:\src\a.rs`.
pub fn link_target(href: &str, cwd: &Path) -> Option<LinkTarget> {
    link_target_with(href, cwd, Platform::native(), |path| path.is_file())
}

/// [`link_target`] for a chat on another machine whose system is `platform`: the files are there,
/// not under `cwd` here, so the likeliest reading of `href` is taken without looking for it on
/// disk, and paths are read the way that machine writes them (`D:\work\a.rs:3` is absolute when it
/// is Windows).
pub fn link_target_there(href: &str, cwd: &Path, platform: Platform) -> Option<LinkTarget> {
    let href = href.trim();
    let lower = href.to_ascii_lowercase();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        return Some(LinkTarget::Url(href.to_string()));
    }
    // A place in the reply itself, as here: it names no file.
    if href.starts_with('#') {
        return None;
    }
    if has_scheme(href) && !lower.starts_with("file:") {
        return Some(LinkTarget::Url(href.to_string()));
    }
    // Nothing to look for on disk: a reading that names a line is taken over the whole
    // target, since a file's name rarely ends in `:42`.
    let all = readings(href, platform);
    let (path, line) = all
        .iter()
        .find(|(_, line)| line.is_some())
        .or(all.first())
        .filter(|_| !href.is_empty())?;
    // An absolute path is that machine's own, kept as it is written; a relative one is under
    // the chat's folder (this machine's mirror of the worktree there).
    let path = if absolute_on(path, platform) {
        PathBuf::from(path)
    } else {
        cwd.join(path)
    };
    Some(LinkTarget::File { path, line: *line })
}

/// Whether `path` is absolute as `platform` writes paths (`D:\a`, `\\server\share`, `/a`),
/// whatever this machine is.
fn absolute_on(path: &str, platform: Platform) -> bool {
    match platform {
        Platform::Windows => {
            let bytes = path.as_bytes();
            path.starts_with(r"\\")
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'\\' | b'/'))
        }
        _ => path.starts_with('/'),
    }
}

fn link_target_with(
    href: &str,
    cwd: &Path,
    platform: Platform,
    is_file: impl Fn(&Path) -> bool,
) -> Option<LinkTarget> {
    let href = href.trim();
    if href.is_empty() {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        return Some(LinkTarget::Url(href.to_string()));
    }
    for (path, line) in readings(href, platform) {
        let path = resolve(&path, cwd, platform);
        if is_file(&path) {
            return Some(LinkTarget::File { path, line });
        }
    }
    has_scheme(href).then(|| LinkTarget::Url(href.to_string()))
}

/// The ways `href` reads as a path and a line, the likeliest first: the path
/// as `platform` writes it, `%20` and the like decoded and a `file://`
/// address turned into the path it names.
fn readings(href: &str, platform: Platform) -> Vec<(String, Option<u32>)> {
    // The whole target first: a file's name may hold a `:` or a `#` itself.
    [Some((href, None)), split_fragment(href), split_colon(href)]
        .into_iter()
        .flatten()
        .map(|(target, line)| {
            let path = paths::file_url_path(target, platform)
                .unwrap_or_else(|| paths::percent_decode(target));
            (path, line)
        })
        .collect()
}

/// `path#L42`, `path#L42-L50`, `path#42`: the path and the first line.
fn split_fragment(target: &str) -> Option<(&str, Option<u32>)> {
    let (path, fragment) = target.rsplit_once('#')?;
    let first = fragment.split('-').next()?;
    let line = first.trim_start_matches(['L', 'l']).parse().ok()?;
    Some((path, Some(line)))
}

/// `path:42`, `path:42:7`, `path:42-50`: the path and the line.
fn split_colon(target: &str) -> Option<(&str, Option<u32>)> {
    let number = |text: &str| text.split('-').next()?.parse::<u32>().ok();
    let (rest, last) = target.rsplit_once(':')?;
    let last = number(last)?;
    // A column after the line.
    if let Some((path, line)) = rest.rsplit_once(':')
        && let Some(line) = number(line)
    {
        return Some((path, Some(line)));
    }
    Some((rest, Some(last)))
}

/// The file `path` names: below the home folder for `~/…` (on Windows `~\…`
/// too), else as it is when absolute, else below `cwd`.
fn resolve(path: &str, cwd: &Path, platform: Platform) -> PathBuf {
    let full = match (paths::home_relative(path, platform), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => {
            let path = Path::new(path);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                // On Windows a path that starts at the root of a drive
                // without naming one lands on `cwd`'s drive.
                cwd.join(path)
            }
        }
    };
    // Rebuilt from its parts, so the file is named the way the system writes
    // it: a link's `src/a.rs` below `C:\proj` is `C:\proj\src\a.rs`, the
    // same name the editor has for that file.
    full.components().collect()
}

/// Whether `href` starts with a scheme (`zed://`, `vscode:`): letters, then a
/// colon that is not a line number's.
fn has_scheme(href: &str) -> bool {
    let Some((scheme, rest)) = href.split_once(':') else {
        return false;
    };
    scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'))
        && !rest.is_empty()
        && !rest.starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that is there opens at its line, named the way this system writes it; an address
    /// goes to the browser; a file that is not there goes nowhere.
    #[test]
    fn where_a_link_leads() {
        // The files there are; the chat works in /work.
        let files = [
            "/work/src/utils/foo.ts",
            "/work/app/components/Bar.tsx",
            "/work/docs/my notes.md",
            "/work/odd:name.txt",
            "/abs/elsewhere.rs",
        ];
        #[rustfmt::skip]
        let cases = [
            ("src/utils/foo.ts", "/work/src/utils/foo.ts"),
            ("./src//utils/foo.ts:3", "/work/src/utils/foo.ts, line 3"),
            ("app/components/Bar.tsx:42", "/work/app/components/Bar.tsx, line 42"),
            ("app/components/Bar.tsx:42:7", "/work/app/components/Bar.tsx, line 42"),
            ("app/components/Bar.tsx:42-50", "/work/app/components/Bar.tsx, line 42"),
            ("app/components/Bar.tsx#L10", "/work/app/components/Bar.tsx, line 10"),
            ("app/components/Bar.tsx#L10-L24", "/work/app/components/Bar.tsx, line 10"),
            ("docs/my%20notes.md", "/work/docs/my notes.md"),
            ("/abs/elsewhere.rs:3", "/abs/elsewhere.rs, line 3"),
            ("file:///abs/elsewhere.rs", "/abs/elsewhere.rs"),
            ("file://localhost/abs/elsewhere.rs:3", "/abs/elsewhere.rs, line 3"),
            ("file:///work/docs/my%20notes.md#L7", "/work/docs/my notes.md, line 7"),
            // Without its third slash, as agents write it.
            ("file://src/utils/foo.ts", "/work/src/utils/foo.ts"),
            // A name with a colon of its own is taken whole.
            ("odd:name.txt", "/work/odd:name.txt"),
            ("https://example.com/a:1", "browser"),
            ("HTTP://example.com", "browser"),
            ("mailto:someone@example.com", "browser"),
            ("vscode://file/x", "browser"),
            ("src/gone.ts", "nowhere"),
            ("src/gone.ts:12", "nowhere"),
            ("gone.ts:12:3", "nowhere"),
            ("", "nowhere"),
            ("#section", "nowhere"),
        ];
        for (href, leads) in cases {
            let there = |path: &Path| files.iter().any(|file| Path::new(file) == path);
            let to = match link_target_with(href, Path::new("/work"), Platform::native(), there) {
                Some(LinkTarget::File { path, line }) => {
                    let line = line
                        .map(|line| format!(", line {line}"))
                        .unwrap_or_default();
                    format!("{}{line}", path.display())
                }
                Some(LinkTarget::Url(url)) => {
                    assert_eq!(url, href);
                    "browser".to_string()
                }
                None => "nowhere".to_string(),
            };
            let leads = leads.replace('/', std::path::MAIN_SEPARATOR_STR);
            assert_eq!(to, leads, "{href}");
        }
    }

    /// A chat on a Windows machine names its files the way Windows writes them, whatever this
    /// machine is.
    #[test]
    fn a_link_there_reads_as_that_machine_writes() {
        let mirror = Path::new("/data/mirror");
        assert_eq!(
            link_target_there(r"D:\w\src\a.rs:3", mirror, Platform::Windows),
            Some(LinkTarget::File {
                path: PathBuf::from(r"D:\w\src\a.rs"),
                line: Some(3)
            })
        );
        assert_eq!(
            link_target_there("src/a.rs#L7", mirror, Platform::Linux),
            Some(LinkTarget::File {
                path: mirror.join("src/a.rs"),
                line: Some(7)
            })
        );
        assert_eq!(link_target_there("  ", mirror, Platform::Linux), None);
        // An address is one there too, and a place in the reply is no file.
        let address = "vscode://file/w/src/a.rs";
        assert_eq!(
            link_target_there(address, mirror, Platform::Linux),
            Some(LinkTarget::Url(address.into()))
        );
        assert_eq!(link_target_there("#usage", mirror, Platform::Linux), None);
        for (href, platform, path, line) in [
            ("Makefile:42", Platform::Linux, "/data/mirror/Makefile", 42),
            ("file:///w/a.rs#L3", Platform::Linux, "/w/a.rs", 3),
            ("C:/w/a.rs:3", Platform::Windows, "C:/w/a.rs", 3),
        ] {
            let there = link_target_there(href, mirror, platform);
            let (path, line) = (PathBuf::from(path), Some(line));
            assert_eq!(there, Some(LinkTarget::File { path, line }), "{href}");
        }
    }

    #[test]
    fn windows_paths_read_as_paths() {
        let windows = |href: &str| readings(href, Platform::Windows);
        let read = |path: &str, line: Option<u32>| (path.to_string(), line);
        // A drive's colon is not a line number's.
        assert_eq!(
            windows(r"C:\proj\src\a.rs"),
            [read(r"C:\proj\src\a.rs", None)]
        );
        assert_eq!(
            windows(r"C:\proj\src\a.rs:42"),
            [
                read(r"C:\proj\src\a.rs:42", None),
                read(r"C:\proj\src\a.rs", Some(42))
            ]
        );
        assert!(windows(r"C:\proj\src\a.rs:42:7").contains(&read(r"C:\proj\src\a.rs", Some(42))));
        assert!(windows(r"src\a.rs#L10-L24").contains(&read(r"src\a.rs", Some(10))));
        // A file address names the drive's path, not `/C:/…`.
        assert_eq!(
            windows("file:///C:/proj/my%20notes.md"),
            [read(r"C:\proj\my notes.md", None)]
        );
        assert!(
            windows("file:///c%3A/proj/src/a.rs:42").contains(&read(r"C:\proj\src\a.rs", Some(42)))
        );
        assert!(
            windows("file:///C:/proj/src/a.rs#L3").contains(&read(r"C:\proj\src\a.rs", Some(3)))
        );
        // Elsewhere the same address is the path it spells.
        assert_eq!(
            readings("file:///C:/proj/a.rs", Platform::Linux),
            [read("/C:/proj/a.rs", None)]
        );
        // Not an address the browser takes: a path that is not there is nothing.
        assert!(!has_scheme(r"C:\proj\gone.rs"));
        assert!(!has_scheme("C:/proj/gone.rs:12"));
    }

    /// `resolve` on the system whose paths these are.
    #[cfg(windows)]
    #[test]
    fn windows_paths_resolve() {
        let cwd = Path::new(r"C:\proj");
        let resolve = |path: &str| resolve(path, cwd, Platform::Windows);
        assert_eq!(
            resolve("src/utils/foo.ts").to_str(),
            Some(r"C:\proj\src\utils\foo.ts")
        );
        assert_eq!(resolve(r"D:\other\a.rs").to_str(), Some(r"D:\other\a.rs"));
        assert_eq!(resolve("C:/proj/a.rs").to_str(), Some(r"C:\proj\a.rs"));
        // No drive named: `cwd`'s.
        assert_eq!(
            resolve(r"\Users\me\a.rs").to_str(),
            Some(r"C:\Users\me\a.rs")
        );
        if let Some(home) = dirs::home_dir() {
            assert_eq!(resolve(r"~\notes.md"), home.join("notes.md"));
        }
    }
}
