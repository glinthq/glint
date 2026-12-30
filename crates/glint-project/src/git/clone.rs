//! `git clone` with progress and a way to stop it.
//!
//! [`clone`] blocks until git is done: run it on a background thread. git's progress
//! ("Receiving objects:  45% (450/1000)") arrives through a callback as it prints it, and a
//! flag the caller sets stops git. A clone that fails or is stopped leaves no folder behind.

use std::ffi::OsString;
use std::fmt;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use glint_platform::process::Spawn as _;

use super::{GitError, GitOptions, REPO_LOCAL_ENV};

/// How often the flag that stops git is looked at while git prints nothing.
const POLL: Duration = Duration::from_millis(100);

/// The error lines kept for the message of a failed clone.
const KEPT_LINES: usize = 20;

/// One line of git's progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloneProgress {
    /// What git is doing: "Receiving objects", "Resolving deltas".
    pub phase: String,
    /// How far, when git says.
    pub percent: Option<u8>,
}

impl CloneProgress {
    /// "Receiving objects 45%", or the phase alone.
    pub fn label(&self) -> String {
        match self.percent {
            Some(percent) => format!("{} {percent}%", self.phase),
            None => self.phase.clone(),
        }
    }
}

/// Why a clone did not happen.
#[derive(Debug)]
pub enum CloneError {
    /// The destination exists and is not an empty folder; git did not run.
    Exists(PathBuf),
    /// The caller stopped it.
    Cancelled,
    /// git failed (or could not start).
    Git(GitError),
}

impl CloneError {
    /// The line to show a person: git's own last error line for a failed clone
    /// ("fatal: repository '…' not found").
    pub fn summary(&self) -> String {
        match self {
            CloneError::Exists(path) => format!("{} already exists", path.display()),
            CloneError::Cancelled => "Cancelled".to_string(),
            CloneError::Git(GitError::Command { stderr, .. }) => stderr
                .lines()
                .rev()
                .map(str::trim)
                .find(|line| line.starts_with("fatal:") || line.starts_with("error:"))
                .or_else(|| stderr.lines().map(str::trim).rfind(|l| !l.is_empty()))
                .map(str::to_string)
                .unwrap_or_else(|| "git clone failed".to_string()),
            CloneError::Git(error) => error.to_string(),
        }
    }
}

impl fmt::Display for CloneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

impl std::error::Error for CloneError {}

/// The repository's name in `url`, which a clone's folder takes, as `git clone` names it:
/// the last part of the path without `.git`. Works for `https://`, `ssh://`, scp-like
/// `git@host:owner/name.git` and local paths (either slash). `None` for text that names no
/// repository: empty, a bare host, or one that starts with `-` (git would read an option).
pub fn repository_name(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_control) {
        return None;
    }
    // The path part: after `scheme://host`, or after `host:` of scp-like syntax.
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map(|(_, path)| path)?,
        None => match url.split_once(':') {
            // `C:\repos\x` is a Windows path, not `host:path`.
            Some((host, path)) if host.len() > 1 && !host.contains(['/', '\\']) => path,
            _ => url,
        },
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let last = path
        .split(['/', '\\'])
        .rfind(|part| !part.is_empty() && *part != ".git")?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_string())
}

/// Reads one line git printed with `--progress` ("remote: Counting objects:  10% (1/10)",
/// "Receiving objects:  45% (450/1000), 1.20 MiB | 2.00 MiB/s"). `None` for any other line.
pub fn parse_progress(line: &str) -> Option<CloneProgress> {
    let line = line.trim();
    let line = line.strip_prefix("remote:").unwrap_or(line).trim();
    let (phase, rest) = line.split_once(':')?;
    let phase = phase.trim();
    if phase.is_empty() || !phase.chars().all(|c| c.is_alphabetic() || c == ' ') {
        return None;
    }
    let rest = rest.trim();
    let percent = rest
        .split_once('%')
        .and_then(|(number, _)| number.trim().parse::<u8>().ok());
    // "Cloning into 'x'..." has no colon in the right place; a phase without a number
    // ("Enumerating objects: 12, done.") is progress too.
    let numbered = percent.is_some() || rest.starts_with(|c: char| c.is_ascii_digit());
    numbered.then(|| CloneProgress {
        phase: phase.to_string(),
        percent,
    })
}

/// Clones `url` into `dest` (which must not exist, or be an empty folder), reporting git's
/// progress to `progress` as it comes. Setting `cancel` stops git. Blocks until git is done.
pub fn clone(
    url: &str,
    dest: &Path,
    options: &GitOptions,
    cancel: &AtomicBool,
    mut progress: impl FnMut(CloneProgress),
) -> Result<(), CloneError> {
    if url.trim().is_empty() || url.trim().starts_with('-') {
        return Err(CloneError::Git(GitError::InvalidArgument(
            "not a repository URL",
        )));
    }
    let created = match std::fs::read_dir(dest) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(CloneError::Exists(dest.to_path_buf()));
            }
            false
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if dest.exists() {
                return Err(CloneError::Exists(dest.to_path_buf()));
            }
            true
        }
        // A file there, or a folder that cannot be read.
        Err(_) => return Err(CloneError::Exists(dest.to_path_buf())),
    };
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // The folders on the way to it that are made here, the innermost first.
    let made: Vec<&Path> = parent
        .ancestors()
        .take_while(|folder| !folder.as_os_str().is_empty() && !folder.exists())
        .collect();
    let result = std::fs::create_dir_all(parent)
        .map_err(|e| CloneError::Git(GitError::Io(e)))
        .and_then(|()| run(url.trim(), dest, parent, options, cancel, &mut progress));
    if result.is_err() {
        remove_clone(dest, created);
        for folder in made {
            // Only an empty one goes: somebody else may have put something there meanwhile.
            if std::fs::remove_dir(folder).is_err() {
                break;
            }
        }
    }
    result
}

fn run(
    url: &str,
    dest: &Path,
    parent: &Path,
    options: &GitOptions,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(CloneProgress),
) -> Result<(), CloneError> {
    let mut command = glint_platform::command(&options.git_binary);
    if let Some(path) = options.program_path() {
        command.env("PATH", path);
    }
    command
        .current_dir(parent)
        .envs(options.env.iter().map(|(k, v)| (k, v)))
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for var in REPO_LOCAL_ENV {
        command.env_remove(var);
    }
    command.args(["-c", "core.fsmonitor=false", "clone", "--progress", "--"]);
    command.arg(url).arg(OsString::from(dest.as_os_str()));
    let mut child = command
        .spawn_alone()
        .map_err(|e| CloneError::Git(GitError::spawn(e)))?;

    // git rewrites a progress line in place with `\r`: each piece is a line here.
    let (lines_tx, lines) = mpsc::channel::<String>();
    let reader = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            let mut pending = Vec::new();
            loop {
                let read = match stderr.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => read,
                };
                for &byte in &buffer[..read] {
                    if byte == b'\r' || byte == b'\n' {
                        if !pending.is_empty() {
                            let line = String::from_utf8_lossy(&pending).into_owned();
                            pending.clear();
                            if lines_tx.send(line).is_err() {
                                return;
                            }
                        }
                    } else {
                        pending.push(byte);
                    }
                }
            }
            if !pending.is_empty() {
                lines_tx
                    .send(String::from_utf8_lossy(&pending).into_owned())
                    .ok();
            }
        })
    });

    let mut kept: Vec<String> = Vec::new();
    let mut take =
        |line: String, progress: &mut dyn FnMut(CloneProgress)| match parse_progress(&line) {
            Some(step) => progress(step),
            None => {
                kept.push(line);
                if kept.len() > KEPT_LINES {
                    kept.remove(0);
                }
            }
        };
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill().ok();
            if let Err(error) = child.wait() {
                log::warn!("could not wait for a process: {error}");
            }
            if let Some(reader) = reader
                && reader.join().is_err()
            {
                log::warn!("a background thread panicked");
            }
            return Err(CloneError::Cancelled);
        }
        match lines.recv_timeout(POLL) {
            Ok(line) => take(line, progress),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // stderr closed: git is finishing.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break child.wait().map_err(|e| CloneError::Git(GitError::Io(e)))?;
            }
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|e| CloneError::Git(GitError::Io(e)))?
        {
            break status;
        }
    };
    if let Some(reader) = reader
        && reader.join().is_err()
    {
        log::warn!("a background thread panicked");
    }
    for line in lines.try_iter() {
        take(line, progress);
    }
    if status.success() {
        Ok(())
    } else {
        Err(CloneError::Git(GitError::Command {
            args: "clone".to_string(),
            code: status.code(),
            stderr: kept.join("\n"),
        }))
    }
}

/// What a clone running on its own thread ([`spawn`]) says.
#[derive(Debug)]
pub enum CloneEvent {
    /// git's progress.
    Progress(CloneProgress),
    /// The clone ended; the last event.
    Done(Result<(), CloneError>),
}

/// A clone running on its own thread.
pub struct CloneHandle {
    events: crossbeam_channel::Receiver<CloneEvent>,
    cancel: std::sync::Arc<AtomicBool>,
}

impl CloneHandle {
    /// What the clone says, ending with [`CloneEvent::Done`].
    pub fn events(&self) -> &crossbeam_channel::Receiver<CloneEvent> {
        &self.events
    }

    /// The flag that stops git when set.
    pub fn cancel_flag(&self) -> std::sync::Arc<AtomicBool> {
        self.cancel.clone()
    }
}

/// [`clone`] on a thread of its own; its progress and its end come through the handle.
pub fn spawn(url: String, dest: PathBuf, options: GitOptions) -> CloneHandle {
    let (tx, events) = crossbeam_channel::unbounded();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let started = std::thread::Builder::new()
        .name("git-clone".to_owned())
        .spawn({
            let tx = tx.clone();
            move || {
                let result = clone(&url, &dest, &options, &flag, |step| {
                    tx.send(CloneEvent::Progress(step)).ok();
                });
                tx.send(CloneEvent::Done(result)).ok();
            }
        });
    if let Err(error) = started {
        tx.send(CloneEvent::Done(Err(CloneError::Git(GitError::Io(error)))))
            .ok();
    }
    CloneHandle { events, cancel }
}

/// Removes what a clone that did not finish left: the folder it made, or what it put into
/// the empty folder it was given.
fn remove_clone(dest: &Path, created: bool) {
    if created {
        if let Err(error) = std::fs::remove_dir_all(dest)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", dest);
        }
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dest) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !path.is_symlink() {
                if let Err(error) = std::fs::remove_dir_all(&path)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("could not remove {:?}: {error}", path);
                }
            } else {
                if let Err(error) = std::fs::remove_file(&path)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("could not remove {:?}: {error}", path);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, commit_all, git_options, init_repo};

    #[test]
    fn names_from_urls() {
        let cases = [
            ("https://github.com/glinthq/glint", Some("glint")),
            ("https://github.com/glinthq/glint.git", Some("glint")),
            ("https://github.com/glinthq/glint/", Some("glint")),
            ("https://github.com/glinthq/glint.git/", Some("glint")),
            ("  https://gitlab.com/a/b/c.git  ", Some("c")),
            ("git@github.com:glinthq/glint.git", Some("glint")),
            ("git@github.com:glint", Some("glint")),
            ("ssh://git@example.com:2222/team/app.git", Some("app")),
            ("/home/me/repos/tool.git", Some("tool")),
            ("/home/me/repos/tool/.git", Some("tool")),
            ("../tool", Some("tool")),
            (r"C:\repos\tool", Some("tool")),
            ("https://example.com/a/b?x=1", Some("b")),
            ("", None),
            ("   ", None),
            ("https://github.com/", None),
            ("https://github.com", None),
            ("--upload-pack=touch x", None),
            ("/", None),
        ];
        for (url, name) in cases {
            assert_eq!(repository_name(url).as_deref(), name, "{url:?}");
        }
    }

    #[test]
    fn reads_progress() {
        let step = |line| parse_progress(line).map(|p| p.label());
        assert_eq!(
            step("Receiving objects:  45% (450/1000), 1.20 MiB | 2.00 MiB/s"),
            Some("Receiving objects 45%".to_string())
        );
        assert_eq!(
            step("remote: Counting objects: 100% (10/10), done."),
            Some("Counting objects 100%".to_string())
        );
        assert_eq!(
            step("remote: Enumerating objects: 12, done."),
            Some("Enumerating objects".to_string())
        );
        assert_eq!(step("Cloning into 'glint'..."), None);
        assert_eq!(
            step("fatal: repository 'https://x/y' not found"),
            None,
            "an error is not progress"
        );
        assert_eq!(
            step("warning: You appear to have cloned an empty repository."),
            None
        );
    }

    /// A repository with one commit, and a URL that git reads the way it reads a server: a plain
    /// path is copied, with no progress to show.
    fn origin() -> (TempDir, String) {
        let tmp = init_repo("clone-origin");
        tmp.write("README.md", "hello\n");
        commit_all(&tmp, "first");
        let path = tmp.path().display().to_string().replace('\\', "/");
        // `file:///C:/…` on Windows.
        let slash = if path.starts_with('/') { "" } else { "/" };
        (tmp, format!("file://{slash}{path}"))
    }

    #[test]
    fn a_clone_fills_a_new_or_an_empty_folder() {
        let (_origin, url) = origin();
        let into = TempDir::new("clone-into");
        into.mkdir("empty");
        for dest in ["not/there/yet", "empty"] {
            let handle = spawn(url.clone(), into.path().join(dest), git_options());
            let mut events: Vec<CloneEvent> = handle.events().iter().collect();
            let end = events.pop();
            assert!(matches!(end, Some(CloneEvent::Done(Ok(())))), "{end:?}");
            let steps = events.iter().map(|event| match event {
                CloneEvent::Progress(step) => step.label(),
                CloneEvent::Done(result) => panic!("done twice: {result:?}"),
            });
            let steps: Vec<String> = steps.collect();
            let last = "Receiving objects 100%".to_owned();
            assert!(steps.contains(&last), "{steps:?}");
            let read = |file: &str| into.read(&format!("{dest}/{file}"));
            assert_eq!(read("README.md").as_deref(), Some("hello\n"));
            assert!(read(".git/HEAD").is_some(), "a repository");
        }
    }

    #[test]
    fn a_clone_that_does_not_happen_leaves_the_folder_as_it_was() {
        let (_origin, url) = origin();
        let missing = format!("{url}-is-not-there");
        let into = TempDir::new("clone-refused");
        into.write("used/mine.txt", "keep\n");
        into.write("file", "");
        into.mkdir("empty");
        let before = into.listing();
        for (dest, url, stopped, said) in [
            ("used", &*url, false, "used already exists"),
            ("file", &url, false, "file already exists"),
            ("new", &missing, false, "fatal: "),
            ("empty", &missing, false, "fatal: "),
            ("new", "-oops", false, "not a repository URL"),
            ("new", " ", false, "not a repository URL"),
            ("new", &url, true, "Cancelled"),
            ("not/there/yet", &missing, false, "fatal: "),
            ("used/deeper/new", &url, true, "Cancelled"),
            ("empty", &url, true, "Cancelled"),
        ] {
            let path = into.path().join(dest);
            let stop = AtomicBool::new(stopped);
            let error = clone(url, &path, &git_options(), &stop, |_| {}).unwrap_err();
            let summary = error.summary();
            assert!(summary.contains(said), "{dest} {url:?}: {summary}");
            assert_eq!(into.listing(), before, "{dest} {url:?}");
        }
    }

    /// Cancel comes while git works: git is stopped, and what it has written goes.
    #[cfg(unix)]
    #[test]
    fn a_clone_stopped_halfway_leaves_nothing() {
        let into = TempDir::new("clone-stopped");
        let body = "for dest; do :; done; mkdir -p \"$dest/.git\"; touch \"$dest/half\"
echo 'Receiving objects:  45% (450/1000)' >&2; exec sleep 600";
        let options = GitOptions {
            git_binary: into.script("git", body),
            ..git_options()
        };
        into.mkdir("empty");
        let before = into.listing();
        for dest in ["new", "empty"] {
            let stop = AtomicBool::new(false);
            let path = into.path().join(dest);
            let result = clone("any", &path, &options, &stop, |step| {
                assert_eq!(step.label(), "Receiving objects 45%");
                assert!(path.join("half").exists());
                stop.store(true, Ordering::Relaxed);
            });
            assert!(matches!(result, Err(CloneError::Cancelled)), "{result:?}");
            assert_eq!(into.listing(), before, "{dest}");
        }
    }
}
