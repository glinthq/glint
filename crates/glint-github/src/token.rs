//! The GitHub CLI's token: `gh auth token --hostname github.com`.
//!
//! A local call: `gh` prints the token it keeps (and renews) for github.com, and nothing goes
//! to GitHub. `gh` is found in the login shell's `PATH`, as linters find their programs
//! (`gh.exe` on Windows).

use std::ffi::OsStr;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use glint_platform::Platform;
use glint_platform::process::Spawn as _;

use crate::client::Token;

/// How long `gh` may take to print its token (it may ask the system's keychain first).
const DEADLINE: Duration = Duration::from_secs(20);

/// Why the GitHub CLI's account cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// `gh` is not on the `PATH`.
    NotAvailable,
    /// `gh` is there but has no account for github.com (`gh auth login` was never run).
    NotSignedIn,
    /// `gh` could not be run, or did not answer in time.
    Failed(String),
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CliError::NotAvailable => f.write_str("The GitHub CLI (gh) is not installed"),
            CliError::NotSignedIn => f.write_str("The GitHub CLI is not signed in to github.com"),
            CliError::Failed(why) => write!(f, "The GitHub CLI did not answer: {why}"),
        }
    }
}

/// The names the GitHub CLI's program has on `platform`.
pub fn gh_names(platform: Platform) -> &'static [&'static str] {
    if platform.is_windows() {
        &["gh.exe"]
    } else {
        &["gh"]
    }
}

/// The GitHub CLI's program in `path` (a `PATH` value, the login shell's), if it is there.
pub fn find_gh(path: &OsStr, platform: Platform) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| {
            gh_names(platform)
                .iter()
                .map(|name| dir.join(name))
                .find(|candidate| glint_platform::is_executable(candidate))
        })
}

/// The token of the GitHub CLI's account for github.com, with `gh` looked up in `path`.
pub fn cli_token(path: &OsStr, platform: Platform) -> Result<Token, CliError> {
    let gh = find_gh(path, platform).ok_or(CliError::NotAvailable)?;
    run_gh(&gh, path)
}

fn run_gh(gh: &Path, path: &OsStr) -> Result<Token, CliError> {
    let mut command = glint_platform::command(gh);
    command
        .args(["auth", "token", "--hostname", "github.com"])
        .env("PATH", path)
        // Never a question on a terminal there is none of.
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command
        .spawn_alone()
        .map_err(|error| CliError::Failed(error.to_string()))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < DEADLINE => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                glint_platform::process::kill_tree(&mut child);
                return Err(CliError::Failed("it took too long".into()));
            }
            Err(error) => return Err(CliError::Failed(error.to_string())),
        }
    };
    let mut out = String::new();
    if let Some(stdout) = child.stdout.take()
        && let Err(error) = stdout.take(64 * 1024).read_to_string(&mut out)
    {
        log::warn!("could not read: {error}");
    }
    if !status.success() {
        return Err(CliError::NotSignedIn);
    }
    Token::new(&out).ok_or(CliError::NotSignedIn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_per_platform() {
        assert_eq!(gh_names(Platform::Windows), &["gh.exe"]);
        assert_eq!(gh_names(Platform::Mac), &["gh"]);
        assert_eq!(gh_names(Platform::Linux), &["gh"]);
    }

    /// A folder of its own under the system's temporary folder, removed afterwards.
    #[cfg(unix)]
    struct Dir(PathBuf);

    #[cfg(unix)]
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = glint_platform::temp::run_dir(&format!(
                "glint-github-{name}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&dir).expect("a temporary folder");
            Dir(dir)
        }

        fn script(&self, name: &str, body: &str) {
            use std::os::unix::fs::PermissionsExt as _;
            let path = self.0.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write the stand-in");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("make it runnable");
        }
    }

    #[cfg(unix)]
    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[cfg(unix)]
    #[test]
    fn reads_the_cli_token() {
        // A stand-in `gh` that prints a token only when asked exactly as Glint asks.
        let dir = Dir::new("gh");
        dir.script(
            "gh",
            r#"if [ "$*" = "auth token --hostname github.com" ]; then echo "gho_standin123"; exit 0; fi
echo "unexpected: $*" >&2; exit 2"#,
        );
        let path = std::env::join_paths([
            dir.0.clone(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("a PATH");
        let token = cli_token(&path, Platform::Mac).expect("the CLI's token");
        assert_eq!(token.secret(), "gho_standin123");

        // A `gh` with no account for github.com.
        let signed_out = Dir::new("gh-out");
        signed_out.script(
            "gh",
            r#"echo "no oauth token found for github.com" >&2; exit 1"#,
        );
        let path =
            std::env::join_paths([signed_out.0.clone(), PathBuf::from("/bin")]).expect("a PATH");
        assert_eq!(cli_token(&path, Platform::Mac), Err(CliError::NotSignedIn));

        // No `gh` at all: "not available".
        let empty = Dir::new("no-gh");
        let path = std::env::join_paths([empty.0.clone()]).expect("a PATH");
        assert_eq!(cli_token(&path, Platform::Mac), Err(CliError::NotAvailable));
        assert_eq!(
            cli_token(OsStr::new(""), Platform::Mac),
            Err(CliError::NotAvailable)
        );
    }
}
