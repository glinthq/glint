//! How a project's own command line is run: by the system's shell, in a process group of its
//! own, for no longer than it is given. A schedule's gate ([`crate::runs::run_gate`]) and a
//! loop's check ([`crate::loop_check::run_check`]) run through here, so both end the same way,
//! with everything they started.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use glint_platform::process::{end_group, kill_tree};

/// How often a running command is looked at.
const PAUSE: Duration = Duration::from_millis(20);

/// Ends a running command from outside. Its copies are one: a stop asked of any of them is
/// asked of the command.
#[derive(Clone, Debug, Default)]
pub struct Stopper(Arc<AtomicBool>);

impl Stopper {
    /// Asks the command to end, with everything it started. A command that has not started
    /// yet does not start.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether it was asked to end.
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// How waiting for a command ended.
#[derive(Debug)]
pub(crate) enum Waited {
    /// It ended by itself.
    Ended(ExitStatus),
    /// It ran longer than it was given, and was ended.
    TooLong,
    /// It was ended from outside.
    Stopped,
    /// The system could not say.
    Failed(io::Error),
}

/// The system's shell with the command `line`, in `folder`. `env` is what the project's
/// terminal adds to the environment (`None` takes a variable out). The caller sets the pipes.
pub(crate) fn command(
    line: &str,
    folder: &Path,
    env: &BTreeMap<String, Option<String>>,
) -> Command {
    let shell = glint_platform::Platform::native().command_shell();
    let mut command = glint_platform::command(shell.program);
    command.args(shell.args);
    add_line(&mut command, line);
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command.current_dir(folder);
    in_own_group(&mut command);
    command
}

/// Waits until `child`, started from [`command`], ends, `timeout` passes or `stopper` asks:
/// then it is ended with what it started, so its output pipes close.
pub(crate) fn wait(child: &mut Child, timeout: Duration, stopper: &Stopper) -> Waited {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Waited::Ended(status),
            Ok(None) if stopper.is_stopped() => {
                end(child);
                return Waited::Stopped;
            }
            Ok(None) if started.elapsed() >= timeout => {
                end(child);
                return Waited::TooLong;
            }
            Ok(None) => std::thread::sleep(PAUSE),
            Err(err) => {
                end(child);
                return Waited::Failed(err);
            }
        }
    }
}

fn end(child: &mut Child) {
    end_group(child.id(), true);
    kill_tree(child);
    if let Err(err) = child.wait() {
        log::warn!("a command could not be waited for after it was ended: {err}");
    }
}

/// Adds the command line as the shell's last argument, as written: `cmd.exe` reads its
/// command line itself, so it must get the line without the quoting other programs need.
fn add_line(command: &mut Command, line: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.raw_arg(format!("\"{line}\""));
    }
    #[cfg(not(windows))]
    {
        command.arg(line);
    }
}

/// On macOS and Linux the command leads a process group of its own, so that a time-out ends
/// what it started too (`sleep` under `sh` outlives `sh` alone). Windows ends the tree.
fn in_own_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    {
        let _ = command;
    }
}
