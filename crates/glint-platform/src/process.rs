//! Finding and starting programs.
//!
//! Two things differ on Windows. A program's name is not its file's name: `git` is
//! `git.exe`, an npm-installed `claude` is `claude.cmd`, and the extensions to try are
//! listed in `PATHEXT`. And a windowed application that starts a console program gets
//! a console window for it unless it asks for none.
//!
//! On macOS a program started at the same moment as another can take that one's
//! pipes along, so every program is started through [`Spawn`], one at a time.
//!
//! ```no_run
//! use glint_platform::process::Spawn as _;
//!
//! let git = glint_platform::find_executable("git");          // …\Git\cmd\git.exe
//! let status = glint_platform::command("git").arg("status").status_alone();
//! # let _ = (git, status);
//! ```

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::Platform;

/// The extensions Windows tries when `PATHEXT` is not set.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Held while a program starts (see [`start_alone`]).
static STARTING: Mutex<()> = Mutex::new(());

/// Runs `start`, which starts a program, while no other program of this app starts.
///
/// On macOS the standard library makes a child's pipes with `pipe()` and marks them
/// close-on-exec only a moment later. A program that another thread starts in
/// between inherits them and holds them open for as long as it runs. A command whose
/// output is read to its end (`git status`) then waits for that program too: an agent
/// CLI or a shell that started at the same moment holds it up until the chat or the
/// terminal is closed. Linux makes pipes close-on-exec at once (`pipe2`), and on
/// Windows the standard library already starts one process at a time, so no lock is
/// taken there.
///
/// [`Spawn`] does this for a [`Command`]. This is for a program a library starts (a
/// terminal's shell). `start` must not start programs through [`Spawn`] itself: the
/// lock is not reentrant.
pub fn start_alone<T>(start: impl FnOnce() -> T) -> T {
    let _alone = cfg!(target_vendor = "apple")
        .then(|| STARTING.lock().unwrap_or_else(PoisonError::into_inner));
    start()
}

/// Whether starts are counted (see [`count_starts`]).
static COUNTING: AtomicBool = AtomicBool::new(false);

/// The programs started since the count was last taken, by name.
static STARTS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Starts or stops counting the programs started through [`Spawn`] (the performance log says which
/// programs Glint starts how often). While it is off a start costs one atomic load more. Stopping
/// empties the count.
pub fn count_starts(on: bool) {
    COUNTING.store(on, Ordering::Relaxed);
    let mut starts = STARTS.lock().unwrap_or_else(PoisonError::into_inner);
    *starts = on.then(HashMap::new);
}

/// The programs started through [`Spawn`] since the last call, by name (`git`,
/// `claude`: the program's file name without its extension), the most started first,
/// and names alike in alphabetical order. Starts the count again from zero. Empty
/// while counting is off.
pub fn take_start_counts() -> Vec<(String, u64)> {
    let mut starts = STARTS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(counts) = starts.as_mut() else {
        return Vec::new();
    };
    let mut counts: Vec<(String, u64)> = counts.drain().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
}

/// Counts one start of `program` while counting is on.
fn count_start(program: &OsStr) {
    if !COUNTING.load(Ordering::Relaxed) {
        return;
    }
    let path = Path::new(program);
    let name = path
        .file_stem()
        .unwrap_or(program)
        .to_string_lossy()
        .into_owned();
    let mut starts = STARTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(counts) = starts.as_mut() {
        *counts.entry(name).or_default() += 1;
    }
}

/// Starting a [`Command`] while no other program of this app starts (see
/// [`start_alone`]). Every program Glint starts goes through these, in place of
/// [`Command::spawn`], [`Command::output`] and [`Command::status`], which Clippy
/// refuses (`clippy.toml`). Only the start is one at a time: the programs run
/// side by side.
pub trait Spawn {
    /// [`Command::spawn`], alone.
    fn spawn_alone(&mut self) -> io::Result<Child>;

    /// [`Command::output`], alone: stdin reads nothing, stdout and stderr are
    /// captured, and the program runs to its end.
    fn output_alone(&mut self) -> io::Result<Output>;

    /// [`Command::status`], alone: the program runs to its end.
    fn status_alone(&mut self) -> io::Result<ExitStatus>;
}

/// How many times a start refused as busy is tried (see [`retry_busy`]).
const BUSY_TRIES: u32 = 50;

/// The pause between those tries: 50 of them wait half a second at most.
const BUSY_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);

/// Runs `start` again while Linux refuses it with "Text file busy" (`ETXTBSY`): the
/// program's file is still open for writing somewhere. A file this app has just
/// written (a test's stand-in script, a program an extension downloaded) is closed
/// here, but a program another thread starts at that moment holds a copy of every
/// descriptor between its fork and its exec, close-on-exec ones included. That window
/// is a few milliseconds, so a few tries get past it; a file that stays busy gives its
/// error after [`BUSY_TRIES`].
fn retry_busy<T>(mut start: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 1;
    loop {
        match start() {
            Err(error)
                if error.kind() == io::ErrorKind::ExecutableFileBusy && tries < BUSY_TRIES =>
            {
                tries += 1;
                std::thread::sleep(BUSY_PAUSE);
            }
            result => return result,
        }
    }
}

#[allow(clippy::disallowed_methods)]
impl Spawn for Command {
    fn spawn_alone(&mut self) -> io::Result<Child> {
        // The lock is let go between tries, so that the start holding the file can end.
        let child = retry_busy(|| start_alone(|| self.spawn()))?;
        count_start(self.get_program());
        Ok(child)
    }

    fn output_alone(&mut self) -> io::Result<Output> {
        self.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.spawn_alone()?.wait_with_output()
    }

    fn status_alone(&mut self) -> io::Result<ExitStatus> {
        self.spawn_alone()?.wait()
    }
}

/// A [`Command`] for `program` that opens no console window (see [`hide_console`]).
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    hide_console(&mut command);
    command
}

/// Keeps Windows from opening a console window for `command`. A windowed app has no
/// console of its own, so every `git` or agent CLI it starts would flash one up.
/// Does nothing elsewhere. Not for a terminal's shell, which gets a pseudo console.
pub fn hide_console(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        /// `CREATE_NO_WINDOW`: the process has a console, which is never shown.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Ends `child` together with the processes it started. On Windows a `.cmd` shim
/// (how npm installs a CLI) runs the real program as its own child, which killing
/// the shim alone leaves running; `taskkill /T` ends the whole tree. Elsewhere this
/// is [`Child::kill`].
pub fn kill_tree(child: &mut Child) {
    if cfg!(windows) {
        // Best effort: `child.kill()` below still ends the shim itself.
        command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status_alone()
            .ok();
    }
    child.kill().ok();
}

/// Ends the process `pid` with the processes it started, when it leads a process group of its own,
/// as a terminal's program does (a dev server). On Windows `taskkill /T /F` ends the tree at once:
/// a console program hears no polite request from another process. Elsewhere the whole group gets
/// `SIGTERM`, which a server answers by closing, or `SIGKILL` when `force`. Runs a program and
/// waits for it: never on the UI thread.
pub fn end_group(pid: u32, force: bool) {
    let mut command = if cfg!(windows) {
        let mut taskkill = command("taskkill");
        taskkill.args(["/PID", &pid.to_string(), "/T", "/F"]);
        taskkill
    } else {
        let mut kill = command("kill");
        let signal = if force { "KILL" } else { "TERM" };
        // A negative id names the group.
        kill.args(["-s", signal, "--", &format!("-{pid}")]);
        kill
    };
    // A group already gone is the outcome asked for; the caller checks what is left.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status_alone()
        .ok();
}

/// Whether a process of the group `pid` leads is still there (one not yet waited for
/// counts). Always `false` on Windows, where [`end_group`] ends the tree at once. Runs a
/// program and waits for it: never on the UI thread.
pub fn group_alive(pid: u32) -> bool {
    if cfg!(windows) {
        return false;
    }
    command("kill")
        .args(["-0", "--", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status_alone()
        .is_ok_and(|status| status.success())
}

/// The extensions of runnable files on `platform`, lowercase with their dot
/// (`.exe`, `.cmd`, …), from `pathext` (the `PATHEXT` variable's value). Empty off
/// Windows, where any file with the executable bit runs.
pub fn runnable_extensions(platform: Platform, pathext: Option<&str>) -> Vec<String> {
    if !platform.is_windows() {
        return Vec::new();
    }
    pathext
        .filter(|list| !list.trim().is_empty())
        .unwrap_or(DEFAULT_PATHEXT)
        .split(';')
        .map(|ext| ext.trim().to_ascii_lowercase())
        .filter(|ext| ext.len() > 1 && ext.starts_with('.'))
        .collect()
}

/// The file names `name` may have on `platform`: itself, or on Windows itself with
/// each runnable extension (`claude` → `claude.com`, `claude.exe`, `claude.bat`,
/// `claude.cmd`). A name that already ends in a runnable extension stays as it is.
pub fn executable_names(name: &str, platform: Platform, pathext: Option<&str>) -> Vec<String> {
    let extensions = runnable_extensions(platform, pathext);
    if extensions.is_empty() {
        return vec![name.to_string()];
    }
    let lower = name.to_ascii_lowercase();
    if extensions.iter().any(|ext| lower.ends_with(ext.as_str())) {
        return vec![name.to_string()];
    }
    extensions
        .iter()
        .map(|ext| format!("{name}{ext}"))
        .collect()
}

/// Whether the file at `path` can be started: a file with an executable bit on Unix,
/// a file with a runnable extension on Windows (npm also leaves an extensionless
/// shell script named `claude` beside `claude.cmd`, which Windows cannot start).
pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let pathext = std::env::var("PATHEXT").ok();
        let extensions = runnable_extensions(Platform::native(), pathext.as_deref());
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let runnable = extensions.is_empty() || extensions.iter().any(|ext| name.ends_with(ext));
        runnable && path.is_file()
    }
}

/// The first of `dirs` that holds a runnable `name`, as its full path.
/// `is_runnable` says whether a candidate file is one (tests pass their own).
pub fn search(
    name: &str,
    dirs: impl IntoIterator<Item = PathBuf>,
    platform: Platform,
    pathext: Option<&str>,
    is_runnable: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let names = executable_names(name, platform, pathext);
    dirs.into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| {
            names
                .iter()
                .map(|name| dir.join(name))
                .find(|candidate| is_runnable(candidate))
        })
}

/// Finds the program `name` in `PATH`, as the system itself would: on Windows with
/// the extensions of `PATHEXT`.
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let pathext = std::env::var("PATHEXT").ok();
    search(
        name,
        std::env::split_paths(&path),
        Platform::native(),
        pathext.as_deref(),
        is_executable,
    )
}

/// The runnable file a path names: `path` itself, or on Windows `path` with a
/// runnable extension added (`C:\tools\claude` → `C:\tools\claude.cmd`).
pub fn resolve_executable(path: &Path) -> Option<PathBuf> {
    if is_executable(path) {
        return Some(path.to_path_buf());
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(OsStr::to_str)) else {
        return None;
    };
    let pathext = std::env::var("PATHEXT").ok();
    executable_names(name, Platform::native(), pathext.as_deref())
        .into_iter()
        .map(|name| dir.join(name))
        .find(|candidate| candidate != path && is_executable(candidate))
}

/// The name of the console program that answers `Glint task` on Windows, beside `Glint.exe`.
pub const TASK_PROGRAM: &str = "glint-task.exe";

/// The program that answers `Glint task` on `platform` where Glint is `glint`: Glint itself. On
/// Windows a released Glint has no console, and PowerShell neither waits for such a program nor
/// has its exit code, so there it is [`TASK_PROGRAM`] beside it, when it was installed.
pub fn task_program_beside(glint: &Path, platform: Platform) -> PathBuf {
    let console = glint.with_file_name(TASK_PROGRAM);
    if platform == Platform::Windows && console.is_file() {
        console
    } else {
        glint.to_path_buf()
    }
}

/// [`task_program_beside`] for the running Glint.
pub fn task_program() -> PathBuf {
    let glint = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Glint"));
    task_program_beside(&glint, Platform::native())
}

/// Whether `program` can be started: a path to a runnable file, or a name in `PATH`.
pub fn runs(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        resolve_executable(path).is_some()
    } else {
        find_executable(program).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dev server's Stop: the program and what it started end together. A shell that leads its
    /// own group starts `sleep` in the background and waits for it.
    #[cfg(unix)]
    #[test]
    fn ending_a_group_ends_what_it_started() {
        use std::os::unix::process::CommandExt as _;
        let dir = crate::temp::run_dir("glint-platform-end-group");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("the folder");
        let pid_file = dir.join("child.pid");
        let script = format!(
            "sleep 600 & echo $! > '{}.part' && mv '{}.part' '{}'; wait",
            pid_file.display(),
            pid_file.display(),
            pid_file.display()
        );
        let mut leader = command("/bin/sh")
            .args(["-c", &script])
            .process_group(0)
            .stdin(Stdio::null())
            .spawn_alone()
            .expect("the shell starts");
        let started = std::time::Instant::now();
        let child = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file) {
                break text.trim().to_string();
            }
            assert!(
                started.elapsed() < crate::timing::HANG_GUARD,
                "the shell never started its child"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let group = leader.id();
        assert!(group_alive(group), "the group runs");
        end_group(group, false);
        leader.wait().ok();
        let started = std::time::Instant::now();
        while group_alive(group) {
            assert!(
                started.elapsed() < crate::timing::HANG_GUARD,
                "sleep {child} outlived its group's end"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Linux refuses to start a file that is open for writing somewhere ("Text file busy"): a
    /// script just written, which a program that another thread is starting still holds. That
    /// passes in a moment, so it is tried again; no other refusal is, and not for ever.
    #[test]
    fn only_a_start_refused_as_busy_is_tried_again() {
        use io::ErrorKind::{ExecutableFileBusy, NotFound};
        // What the tries say, the last one from then on; the answer, and how many there were.
        for (says, answer, tries) in [
            (
                &[Some(ExecutableFileBusy), Some(ExecutableFileBusy), None][..],
                Ok(()),
                3,
            ),
            (&[Some(NotFound)], Err(NotFound), 1),
            (&[Some(ExecutableFileBusy)], Err(ExecutableFileBusy), 50),
        ] {
            let mut calls = 0;
            let result = retry_busy(|| {
                let refused = says.get(calls).or(says.last()).copied().flatten();
                calls += 1;
                refused.map_or(Ok(()), |kind| Err(io::Error::from(kind)))
            });
            assert_eq!(result.map_err(|error| error.kind()), answer, "{says:?}");
            assert_eq!(calls, tries, "{says:?}");
        }
    }

    #[test]
    fn a_programs_file_names_on_each_system() {
        use Platform::{Linux, Mac, Windows};
        const USUAL: &[&str] = &["claude.com", "claude.exe", "claude.bat", "claude.cmd"];
        for (name, platform, pathext, names) in [
            ("claude", Windows, None, USUAL),
            ("claude", Windows, Some(" "), USUAL),
            // PATHEXT decides, in its order; case does not matter.
            (
                "git",
                Windows,
                Some(".EXE; .Cmd ;;x"),
                &["git.exe", "git.cmd"],
            ),
            // Already a runnable file's name, and a dot that starts no extension Windows runs.
            ("pwsh.EXE", Windows, None, &["pwsh.EXE"]),
            ("python3.12", Windows, Some(".EXE"), &["python3.12.exe"]),
            ("claude", Mac, None, &["claude"]),
            ("run.cmd", Linux, Some(".EXE"), &["run.cmd"]),
        ] {
            let found = executable_names(name, platform, pathext);
            assert_eq!(found, names, "{name} on {platform} with {pathext:?}");
        }
    }

    #[test]
    fn the_first_folder_with_a_runnable_file_wins() {
        let dirs = || {
            vec![
                PathBuf::new(),
                PathBuf::from("npm"),
                PathBuf::from("local").join("bin"),
            ]
        };
        // npm leaves `claude` (a shell script) and `claude.cmd`; only the second runs.
        let on_disk = [
            PathBuf::from("npm").join("claude"),
            PathBuf::from("npm").join("claude.cmd"),
            PathBuf::from("local").join("bin").join("claude.exe"),
        ];
        let exists = |path: &Path| on_disk.iter().any(|file| file == path);
        assert_eq!(
            search("claude", dirs(), Platform::Windows, None, exists),
            Some(PathBuf::from("npm").join("claude.cmd"))
        );
        // Unix takes the plain name.
        assert_eq!(
            search("claude", dirs(), Platform::Linux, None, exists),
            Some(PathBuf::from("npm").join("claude"))
        );
        assert_eq!(
            search("codex", dirs(), Platform::Windows, None, exists),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn finds_a_program_on_this_machine() {
        // `sh` is on every Unix PATH.
        let sh = find_executable("sh").expect("sh in PATH");
        assert!(is_executable(&sh));
        assert!(runs("sh"));
        assert!(runs(&sh.display().to_string()));
        assert!(!runs("glint-no-such-program-xyz"));
        assert!(!is_executable(Path::new("/")), "a folder is not a program");
        assert_eq!(resolve_executable(&sh), Some(sh));
    }

    /// npm installs a CLI on Windows as a `.cmd`: the agent is a program that `cmd` started, and
    /// ending `cmd` alone would leave it running.
    #[cfg(windows)]
    #[test]
    fn a_shim_ends_with_the_program_it_started() {
        use std::io::Read as _;
        let mut shim = command("cmd")
            .args(["/C", "ping", "-n", "600", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn_alone()
            .expect("cmd starts");
        let mut output = shim.stdout.take().expect("its output");
        output.read_exact(&mut [0]).expect("ping has started");
        kill_tree(&mut shim);
        shim.wait().expect("cmd ended");
        // Both of them hold the pipe, so it ends when both have.
        let (said, end) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            io::copy(&mut output, &mut io::sink()).ok();
            said.send(()).ok();
        });
        let ended = end.recv_timeout(crate::timing::HANG_GUARD);
        assert_eq!(ended, Ok(()), "ping outlived cmd");
    }

    /// Programs started on many threads at once each hold only their own three
    /// pipes. (Started with [`Command::spawn`] on macOS, a few in a thousand also
    /// held pipes of a program another thread was starting. No other system does that.)
    #[cfg(target_os = "macos")]
    #[test]
    fn programs_started_at_once_take_no_other_pipes() {
        // What a program lists in /dev/fd started on its own: its three pipes and
        // what `ls` opens to list them.
        let open_files = || {
            let output = command("/bin/sh")
                .args(["-c", "ls /dev/fd"])
                .output_alone()
                .expect("sh runs");
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .count()
        };
        let alone = open_files();
        let threads: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(move || {
                    (0..150)
                        .map(|_| open_files())
                        .filter(|&count| count != alone)
                        .count()
                })
            })
            .collect();
        let with_more: usize = threads
            .into_iter()
            .map(|thread| thread.join().expect("the thread ends"))
            .sum();
        assert_eq!(
            with_more, 0,
            "{with_more} of 1200 programs did not have {alone} open files"
        );
    }
}
