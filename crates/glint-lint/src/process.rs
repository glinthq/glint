//! Running a linter's program: its input, its output, a time limit and a way
//! to stop it.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use glint_platform::process::Spawn as _;

use crate::Error;

/// Stops a run that is no longer wanted: [`Cancel::stop`] from any thread,
/// and the linter's program is killed.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Stops the runs that hold this handle.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`Cancel::stop`] was called.
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// What a program wrote and how it ended.
pub(crate) struct Output {
    /// Exit code (`None`: killed by a signal).
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// Runs `program args…` in `cwd` with `input` on its standard input, with
/// `PATH` as a terminal has it (see [`crate::login_path`]) after the
/// program's own folder. Killed after `limit`, or when `cancel` says so.
pub(crate) fn run(
    program: &Path,
    args: &[OsString],
    cwd: &Path,
    input: Option<&str>,
    limit: Duration,
    cancel: &Cancel,
) -> Result<Output, Error> {
    if cancel.is_stopped() {
        return Err(Error::Stopped);
    }
    // No console window flashes up for each run on Windows.
    let mut command = glint_platform::command(program);
    command
        .args(args)
        .current_dir(cwd)
        .env("PATH", path_for(program))
        // Plain output: no colours, no progress bars, no update notices.
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("CI", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn_alone()
        .map_err(|error| Error::Failed(format!("{}: {error}", program.display())))?;
    // The pipes are drained (and fed) from threads: a program that fills one
    // while we wait on another would hang.
    let writer = child
        .stdin
        .take()
        .zip(input.map(str::to_owned))
        .map(|(mut stdin, text)| {
            std::thread::spawn(move || {
                // A linter may exit before it reads all of its input; its exit
                // status and output say what happened, not the broken pipe.
                stdin.write_all(text.as_bytes()).ok();
            })
        });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe
                && let Err(error) = pipe.read_to_end(&mut bytes)
            {
                log::warn!("could not read: {error}");
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !cancel.is_stopped() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                // With its children: on Windows `eslint.cmd` is `cmd.exe`
                // running `node`, which a plain kill would leave behind.
                glint_platform::process::kill_tree(&mut child);
                if let Err(error) = child.wait() {
                    log::warn!("could not wait for a process: {error}");
                }
                return Err(Error::Stopped);
            }
        }
    };
    if let Some(writer) = writer
        && writer.join().is_err()
    {
        log::warn!("a background thread panicked");
    }
    Ok(Output {
        code: status.code(),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// `PATH` for a run of `program`: its own folder (a `node` beside an `eslint`
/// that a version manager installed), then the terminal's `PATH`.
fn path_for(program: &Path) -> OsString {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(dir) = program.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        dirs.push(dir.to_path_buf());
    }
    dirs.extend(std::env::split_paths(&crate::login_path()));
    std::env::join_paths(dirs).unwrap_or_else(|_| crate::login_path())
}

/// Arguments from string slices.
pub(crate) fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

// The stand-in programs are shell scripts.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn a_run_stops_when_asked_or_when_it_takes_too_long() {
        let dir = TempDir::new("process-stop");
        let script = dir.script("sleep", "#!/bin/sh\nsleep 30\n");
        let started = Instant::now();
        let slow = run(
            &script,
            &[],
            dir.path(),
            None,
            Duration::from_millis(150),
            &Cancel::default(),
        );
        assert_eq!(slow.err(), Some(Error::Stopped));
        let cancel = Cancel::default();
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            stopper.stop();
        });
        let stopped = run(
            &script,
            &[],
            dir.path(),
            None,
            Duration::from_secs(30),
            &cancel,
        );
        assert_eq!(stopped.err(), Some(Error::Stopped));
        assert!(started.elapsed() < Duration::from_secs(10));
        // Already stopped: nothing starts.
        let none = run(
            &script,
            &[],
            dir.path(),
            None,
            Duration::from_secs(30),
            &cancel,
        );
        assert_eq!(none.err(), Some(Error::Stopped));
    }
}
