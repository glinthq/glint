//! Helpers for unit tests: self-cleaning temp directories and throwaway git repositories.
//!
//! Git repositories are fully isolated from the user's configuration
//! ([`isolated_git_env`]), so tests never read or modify global git state.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use glint_platform::Platform;
use glint_platform::process::Spawn as _;

use crate::events::ProjectEvent;
use crate::git::{CommitFile, FileState, GitOptions, Repository, StatusReport};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A unique directory under [`std::env::temp_dir`], removed on drop.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = glint_platform::temp::run_dir(&format!("glint-project-{label}-{n}-{nanos}"));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `contents` to `rel` (creating parent directories).
    pub(crate) fn write(&self, rel: &str, contents: &str) -> PathBuf {
        let path = self.path.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&path, contents).expect("write file");
        path
    }

    /// Writes the shell script `body` to `rel`, as a program.
    #[cfg(unix)]
    pub(crate) fn script(&self, rel: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let path = self.write(rel, &format!("#!/bin/sh\n{body}\n"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    /// The text of the file `rel`; `None` when there is none.
    pub(crate) fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.path.join(rel)).ok()
    }

    /// Every file and folder below, sorted, with `/` between and after a folder.
    pub(crate) fn listing(&self) -> Vec<String> {
        fn below(dir: &Path, prefix: &str, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("read").flatten() {
                let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.file_type().expect("type").is_dir() {
                    below(&entry.path(), &format!("{name}/"), found);
                    found.push(format!("{name}/"));
                } else {
                    found.push(name);
                }
            }
        }
        let mut found = Vec::new();
        below(&self.path, "", &mut found);
        found.sort();
        found
    }

    pub(crate) fn mkdir(&self, rel: &str) -> PathBuf {
        let path = self.path.join(rel);
        std::fs::create_dir_all(&path).expect("mkdir");
        path
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", self.path);
        }
    }
}

/// What a watcher says about the files of `root`, in short and with commas between: `+ a` was made,
/// `- a` is gone, `~ a` changed, `a > b` was renamed, `! a` is to be read again, `git` has a new
/// state. A folder that was made or renamed ends in `/`; `.` is `root`.
pub(crate) fn events(root: &Path, said: &str) -> Vec<ProjectEvent> {
    let at = |rel: &str| match rel.trim_end_matches('/') {
        "." => root.to_path_buf(),
        rel => root.join(rel),
    };
    let one = |said: &str| {
        if said == "git" {
            return ProjectEvent::GitStateChanged;
        }
        if let Some((from, to)) = said.split_once(" > ") {
            return ProjectEvent::Renamed {
                from: at(from),
                to: at(to),
                is_dir: to.ends_with('/'),
            };
        }
        let (what, rel) = said.split_once(' ').expect(said);
        let path = at(rel);
        match what {
            "+" => ProjectEvent::Created {
                path,
                is_dir: rel.ends_with('/'),
            },
            "-" => ProjectEvent::Removed { path },
            "~" => ProjectEvent::Modified { path },
            "!" => ProjectEvent::Rescan { path },
            _ => panic!("{said}"),
        }
    };
    let each = said.split(", ").filter(|said| !said.is_empty());
    each.map(one).collect()
}

/// The file that is always empty, as `platform` names it. Windows' is `NUL`, written
/// `nul` here: Git for Windows looks for that spelling (its older versions for no other).
pub(crate) fn null_device(platform: Platform) -> &'static str {
    platform.pick3("/dev/null", "nul", "/dev/null")
}

/// Environment that isolates git from the user's configuration (global, system, and what a
/// surrounding program passes in variables) and says who commits and when.
pub(crate) fn isolated_git_env() -> Vec<(OsString, OsString)> {
    let time = "2026-01-01T00:00:00Z";
    [
        ("GIT_CONFIG_GLOBAL", null_device(Platform::native())),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_COUNT", "0"),
        ("GIT_AUTHOR_NAME", "Glint Test"),
        ("GIT_AUTHOR_EMAIL", "glint@example.invalid"),
        ("GIT_AUTHOR_DATE", time),
        ("GIT_COMMITTER_NAME", "Glint Test"),
        ("GIT_COMMITTER_EMAIL", "glint@example.invalid"),
        ("GIT_COMMITTER_DATE", time),
    ]
    .map(|(name, value)| (name.into(), value.into()))
    .into()
}

/// [`GitOptions`] for tests (isolated environment).
pub(crate) fn git_options() -> GitOptions {
    GitOptions {
        env: isolated_git_env(),
        ..GitOptions::default()
    }
}

/// The repository `dir` is in, with the isolated environment.
pub(crate) fn repo(dir: impl AsRef<Path>) -> Repository {
    repo_with(dir, git_options())
}

/// The repository `dir` is in, with `options`.
pub(crate) fn repo_with(dir: impl AsRef<Path>, options: GitOptions) -> Repository {
    let found = Repository::discover_with(dir, options).expect("discover");
    found.expect("is a repository")
}

/// `git` in `dir` with the isolated environment and no inherited repository redirection
/// (`GIT_DIR`, `GIT_INDEX_FILE`, ... from a surrounding hook must never leak into tests).
pub(crate) fn git_command(dir: impl AsRef<Path>) -> Command {
    let mut command = glint_platform::command("git");
    command.current_dir(dir).envs(isolated_git_env());
    for var in crate::git::REPO_LOCAL_ENV {
        command.env_remove(var);
    }
    command
}

/// Runs git in `dir` with the isolated environment and panics on failure.
pub(crate) fn git(dir: impl AsRef<Path>, args: &[&str]) -> String {
    let output = git_command(dir).args(args).output_alone();
    let output = output.expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Runs git in `dir` and returns whether it succeeded (for commands expected to fail).
pub(crate) fn git_status(dir: impl AsRef<Path>, args: &[&str]) -> bool {
    let output = git_command(dir).args(args).output_alone();
    output.is_ok_and(|output| output.status.success())
}

/// The entries of `report` as `git status` writes them in short, in its order: what is staged, what
/// is not, the file, and `< a` where it was renamed from `a`.
pub(crate) fn changed(report: &StatusReport) -> Vec<String> {
    let letter = |state| match state {
        FileState::Unmodified => '.',
        FileState::Modified => 'M',
        FileState::Added => 'A',
        FileState::Deleted => 'D',
        FileState::Renamed => 'R',
        FileState::Copied => 'C',
        FileState::TypeChanged => 'T',
        FileState::Untracked => '?',
        FileState::Ignored => '!',
        FileState::Conflicted => 'U',
    };
    let entries = report.entries.iter().map(|entry| {
        let (index, worktree) = (letter(entry.index), letter(entry.worktree));
        let from = entry.orig_path.as_ref();
        let from = from.map_or(String::new(), |from| format!(" < {}", from.display()));
        format!("{index}{worktree} {}{from}", entry.path.display())
    });
    entries.collect()
}

/// The files of a commit or of a comparison: how each changed, `< a` where it was renamed from `a`,
/// and the lines added and removed (none for a binary file).
pub(crate) fn changed_files(files: &[CommitFile]) -> Vec<String> {
    let files = files.iter().map(|file| {
        let from = file.old_path.as_ref();
        let from = from.map_or(String::new(), |from| format!(" < {}", from.display()));
        let lines = file.lines;
        let lines = lines.map_or(String::new(), |(added, removed)| {
            format!(" +{added} -{removed}")
        });
        format!(
            "{} {}{from}{lines}",
            file.kind.letter(),
            file.path.display()
        )
    });
    files.collect()
}

/// Commits everything in `dir`.
pub(crate) fn commit_all(dir: impl AsRef<Path>, message: &str) {
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", message]);
}

/// A repository in a folder of its own, on the branch `main` without a commit.
pub(crate) fn init_repo(label: &str) -> TempDir {
    let tmp = TempDir::new(label);
    git(&tmp, &["init", "-q", "-b", "main"]);
    tmp
}
