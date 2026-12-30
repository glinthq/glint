//! `PATH` as the person's terminal has it.
//!
//! An app started from Finder gets a bare `PATH` (`/usr/bin:/bin:…`): no
//! Homebrew, no version manager's `node`, no `~/.cargo/bin`. Linters are
//! found and run with the login shell's `PATH` instead, asked once.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::sync::OnceLock;

#[cfg(any(unix, test))]
const START: &str = "__GLINT_PATH__";
#[cfg(any(unix, test))]
const END: &str = "__GLINT_END__";

/// The login shell's `PATH` (this process's own when the shell does not
/// answer in a few seconds). Asked once per run of the app; the first call
/// may take as long as the shell's profile does, so not on the UI thread.
pub fn login_path() -> OsString {
    static PATH: OnceLock<OsString> = OnceLock::new();
    PATH.get_or_init(|| {
        let own = std::env::var_os("PATH").unwrap_or_default();
        match ask_shell() {
            Some(shell) if !shell.is_empty() => merge(&shell, &own),
            _ => own,
        }
    })
    .clone()
}

/// The shell's folders, then this process's that the shell did not name.
fn merge(shell: &str, own: &OsString) -> OsString {
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(shell).collect();
    for dir in std::env::split_paths(own) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| own.clone())
}

#[cfg(unix)]
fn ask_shell() -> Option<String> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty())?;
    ask(&shell, std::time::Duration::from_secs(4))
}

/// The variables `names` as the person's terminal has them: the login shell's, else this process's
/// (`None`: not set). Only names of letters, digits and `_` are asked; another reads as not set.
/// The shell is asked each call, so not on the UI thread; an app asks only when the names change
/// (an MCP server's `${env:NAME}`).
pub fn login_vars(names: &[String]) -> BTreeMap<String, Option<String>> {
    let plain = |name: &String| {
        name.chars().next().is_some_and(|c| !c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let asked: Vec<&String> = names.iter().filter(|name| plain(name)).collect();
    let mut out: BTreeMap<String, Option<String>> =
        names.iter().map(|name| (name.clone(), None)).collect();
    let from_shell = if asked.is_empty() {
        None
    } else {
        shell_vars(&asked)
    };
    for name in asked {
        let value = match &from_shell {
            Some(vars) => vars.get(name.as_str()).cloned().flatten(),
            None => std::env::var(name).ok(),
        };
        out.insert(name.clone(), value);
    }
    out
}

/// Each of `names` (checked to be plain) from the login shell: `NAME=1value` when set,
/// `NAME=0` when not, each ended by a NUL.
#[cfg(unix)]
fn shell_vars(names: &[&String]) -> Option<BTreeMap<String, Option<String>>> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty())?;
    let names: Vec<&str> = names.iter().map(|name| name.as_str()).collect();
    let script = names_script(&names);
    let answer = ask_script(&shell, &script, std::time::Duration::from_secs(4))?;
    Some(read_vars(&answer))
}

/// The script that prints `names` for [`read_vars`].
#[cfg(unix)]
fn names_script(names: &[&str]) -> String {
    names
        .iter()
        // `1` and the value when set, `0` when not.
        .map(|name| format!("printf '%s=%s\\0' {name} \"${{{name}+1}}${{{name}-0}}\""))
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(not(unix))]
fn shell_vars(_: &[&String]) -> Option<BTreeMap<String, Option<String>>> {
    None
}

/// `NAME=1value\0NAME=0\0…` as names and values.
#[cfg(any(unix, test))]
fn read_vars(answer: &str) -> BTreeMap<String, Option<String>> {
    answer
        .split('\0')
        .filter_map(|entry| {
            let (name, value) = entry.split_once('=')?;
            Some((name.to_owned(), value.strip_prefix('1').map(str::to_owned)))
        })
        .collect()
}

/// Asks `shell` (a login shell, interactive, as a terminal starts it) for its `PATH`,
/// waiting at most `wait`.
#[cfg(unix)]
fn ask(shell: &str, wait: std::time::Duration) -> Option<String> {
    ask_script(shell, "printf '%s' \"$PATH\"", wait)
}

/// Runs `script` in `shell` (a login shell, interactive, as a terminal starts it) and
/// reads what it prints between the markers, waiting at most `wait`.
#[cfg(unix)]
fn ask_script(shell: &str, script: &str, wait: std::time::Duration) -> Option<String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use glint_platform::process::Spawn as _;

    let mut child = Command::new(shell)
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf '{START}'; {script}; printf '{END}'"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn_alone()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // The answer is read up to its end marker, not to the end of the output: a daemon the
    // profile starts (an agent, a version manager's server) keeps the output open after
    // the shell is gone, and every git of a trusted folder waits for this answer.
    let (send, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    out.extend_from_slice(&chunk[..n]);
                    if between(&String::from_utf8_lossy(&out)).is_some() {
                        break;
                    }
                }
            }
        }
        send.send(String::from_utf8_lossy(&out).into_owned()).ok();
    });
    let deadline = Instant::now() + wait;
    let out = answer.recv_timeout(wait).ok();
    // The shell ends right after its answer; one still running at the deadline, answer or
    // not, is stopped.
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    child.kill().ok();
    if let Err(error) = child.wait() {
        log::warn!("could not wait for a process: {error}");
    }
    between(&out?).map(str::to_owned)
}

/// Elsewhere an app gets the person's `PATH` as it is.
#[cfg(not(unix))]
fn ask_shell() -> Option<String> {
    None
}

/// What the shell printed between the markers (a profile may print more
/// around them).
#[cfg(any(unix, test))]
fn between(output: &str) -> Option<&str> {
    let start = output.rfind(START)? + START.len();
    let end = output[start..].find(END)? + start;
    Some(&output[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shells_answer_is_read_between_the_markers() {
        let noisy = format!("welcome!\n{START}/opt/homebrew/bin:/usr/bin{END}\nbye");
        assert_eq!(between(&noisy), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(between("nothing"), None);
        // `PATH` as the system spells it (`:` on Unix, `;` on Windows).
        let path = |dirs: &[&str]| std::env::join_paths(dirs).expect("joins");
        let shell = path(&["/a", "/b"]);
        let merged = merge(shell.to_str().expect("text"), &path(&["/b", "/c"]));
        assert_eq!(merged, path(&["/a", "/b", "/c"]));
    }

    /// A stand-in login shell: `script` with the executable bit, in a folder of its own.
    #[cfg(unix)]
    fn shell(name: &str, script: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = glint_platform::temp::run_dir(&format!("glint-lint-shell-{name}"));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("shell");
        std::fs::write(&path, script).expect("script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    /// The shell is waited for only so long, and what its profile left running not at all: a
    /// daemon keeps the shell's output open after the shell is gone, and every git of a trusted
    /// folder waits for this answer.
    #[cfg(unix)]
    #[test]
    fn the_shell_is_waited_for_only_so_long() {
        use std::time::{Duration, Instant};
        for (name, script, wait, answer) in [
            (
                "daemon",
                format!("#!/bin/sh\nsleep 20 &\nprintf '{START}/from/the/shell{END}'\n"),
                Duration::from_secs(4),
                Some("/from/the/shell"),
            ),
            (
                "silent",
                "#!/bin/sh\nsleep 20\n".to_owned(),
                Duration::from_millis(300),
                None,
            ),
        ] {
            let shell = shell(name, &script);
            let started = Instant::now();
            assert_eq!(
                ask(shell.to_str().expect("text"), wait).as_deref(),
                answer,
                "{name}"
            );
            // Less than the 20 seconds that both sleep: not a hang guard.
            let waited = started.elapsed();
            assert!(waited < Duration::from_secs(10), "{name}: {waited:?}");
        }
    }

    /// The variables a profile exports reach Glint as its terminal has them; an unset
    /// one, or a name that is not plain, is not set.
    #[cfg(unix)]
    #[test]
    fn variables_as_the_terminal_has_them() {
        let shell = shell(
            "vars",
            "#!/bin/sh\nexport GLINT_T1='a b=c'\nexport GLINT_T2=\nexec /bin/sh -c \"$4\"\n",
        );
        let script = names_script(&["GLINT_T1", "GLINT_T2", "GLINT_T3"]);
        let answer = ask_script(
            shell.to_str().expect("text"),
            &script,
            std::time::Duration::from_secs(4),
        )
        .expect("answer");
        let vars = read_vars(&answer);
        assert_eq!(vars["GLINT_T1"].as_deref(), Some("a b=c"));
        assert_eq!(vars["GLINT_T2"].as_deref(), Some(""));
        assert_eq!(vars["GLINT_T3"], None);
        let names = ["$(id)".to_owned()];
        assert_eq!(login_vars(&names)["$(id)"], None, "never asked");
    }
}
