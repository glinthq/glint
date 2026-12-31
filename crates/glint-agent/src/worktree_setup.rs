//! Running a worktree's setup (or cleanup) commands: one after another in a folder, each through
//! the system's shell, with the `PATH` an agent gets there; their output as it comes; and a stop
//! that ends what each command started.
//!
//! The commands are the project's own (`.cursor/worktrees.json`, `glint.agent.worktreeSetup`),
//! so the caller runs them only in a folder the person trusts.
//!
//! ```no_run
//! use glint_agent::worktree_setup::{SetupEvent, SetupJob, SetupRun};
//! # let (folder, project, worktree) = (std::path::PathBuf::new(), std::path::PathBuf::new(), std::path::PathBuf::new());
//! let run = SetupRun::start(SetupJob::new(vec!["npm ci".into()], folder, project, worktree));
//! while let Ok(event) = run.events().recv() {
//!     if let SetupEvent::Ended(end) = event {
//!         println!("{end:?}");
//!         break;
//!     }
//! }
//! ```

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use glint_platform::Platform;
use glint_platform::error::Shared;
use glint_platform::process::Spawn as _;

/// How many lines of output a setup keeps; older ones are counted, not kept.
pub const KEPT_LINES: usize = 5_000;

/// How long a command's output is still read after the command ended, while a program it
/// left running holds the output open. Past it the setup goes on without that program's
/// further words, rather than waiting for a server that never ends.
const TRAILING_OUTPUT: Duration = Duration::from_secs(2);

/// How long the programs of a stopped command have to end after the polite signal,
/// before they are ended by force.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// What to run, and where.
#[derive(Clone, Debug)]
pub struct SetupJob {
    /// Each is one command line, run in order.
    pub commands: Vec<String>,
    /// Where they run: the chat's folder in the worktree.
    pub folder: PathBuf,
    /// The project's repository folder (`ROOT_WORKTREE_PATH`, Grok Build's name).
    pub project: PathBuf,
    /// The worktree's own folder.
    pub worktree: PathBuf,
    /// The `PATH` they get. `None`: the one an agent started in `folder` gets
    /// (`program_path`), else this process's own.
    pub path: Option<OsString>,
    /// The system whose shell runs them.
    pub platform: Platform,
}

impl SetupJob {
    /// A job on this system, with an agent's `PATH` for `folder`.
    pub fn new(
        commands: Vec<String>,
        folder: PathBuf,
        project: PathBuf,
        worktree: PathBuf,
    ) -> Self {
        Self {
            commands,
            folder,
            project,
            worktree,
            path: None,
            platform: Platform::native(),
        }
    }

    /// The variables the commands get besides this process's own: Grok Build's, and the
    /// names Orca, Conductor and T3 Code give their scripts, so theirs work unchanged.
    pub fn variables(&self) -> Vec<(&'static str, OsString)> {
        let project = plain(&self.project);
        let worktree = plain(&self.worktree);
        let name = self
            .worktree
            .file_name()
            .map(OsString::from)
            .unwrap_or_default();
        vec![
            ("ROOT_WORKTREE_PATH", project.clone()),
            ("ORCA_ROOT_PATH", project.clone()),
            ("ORCA_WORKTREE_PATH", worktree.clone()),
            ("CONDUCTOR_ROOT_PATH", project.clone()),
            ("CONDUCTOR_WORKSPACE_PATH", worktree.clone()),
            ("CONDUCTOR_WORKSPACE_NAME", name),
            ("T3CODE_PROJECT_ROOT", project),
            ("T3CODE_WORKTREE_PATH", worktree),
        ]
    }
}

/// A path in the system's own form: on Windows without the `\\?\` prefix that a
/// canonical path carries, which `cmd.exe` and most scripts do not take.
fn plain(path: &Path) -> OsString {
    let text = path.as_os_str().to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => OsString::from(rest),
        _ => path.as_os_str().to_owned(),
    }
}

/// What a running setup says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupEvent {
    /// The command at this index started.
    Started(usize),
    /// Lines of output, without escape sequences, in the order they came.
    Output(Vec<String>),
    /// The setup ended; nothing comes after this.
    Ended(SetupEnd),
}

/// How a setup ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupEnd {
    /// Every command ran and succeeded.
    Done,
    /// The command at `index` exited with `code` (`None`: ended by a signal); the rest
    /// did not run.
    Failed {
        /// Which command.
        index: usize,
        /// Its exit code.
        code: Option<i32>,
    },
    /// The command at `index` could not be started: why.
    CouldNotStart {
        /// Which command.
        index: usize,
        /// The system's own error.
        error: Shared<std::io::Error>,
    },
    /// Stopped while the command at `index` ran; the rest did not run.
    Stopped {
        /// Which command.
        index: usize,
    },
}

/// What a stop needs: whether it was asked, and the running command's process.
#[derive(Default)]
struct Control {
    stopped: AtomicBool,
    /// The running command's id (0: none). On macOS and Linux it leads a process group.
    pid: AtomicU32,
}

impl Control {
    /// Ends the running command and what it started: politely first, then by force.
    fn end_running(control: &Arc<Self>) {
        let pid = control.pid.load(Ordering::SeqCst);
        if pid == 0 {
            return;
        }
        let control = control.clone();
        // Ending a group runs a program and waits for it: never on the caller's thread,
        // which may be the UI's.
        std::thread::spawn(move || {
            glint_platform::process::end_group(pid, false);
            std::thread::sleep(STOP_GRACE);
            if control.pid.load(Ordering::SeqCst) == pid
                || glint_platform::process::group_alive(pid)
            {
                glint_platform::process::end_group(pid, true);
            }
        });
    }
}

/// A setup that runs on a thread of its own. Dropping it stops it.
pub struct SetupRun {
    control: Arc<Control>,
    events: Receiver<SetupEvent>,
}

impl SetupRun {
    /// Starts running `job`'s commands.
    pub fn start(job: SetupJob) -> Self {
        let control = Arc::new(Control::default());
        let (sender, events) = mpsc::channel();
        let thread_control = control.clone();
        std::thread::Builder::new()
            .name("worktree-setup".into())
            .spawn(move || {
                let end = run_all(&job, &thread_control, &sender);
                sender.send(SetupEvent::Ended(end)).ok();
            })
            .map_err(|err| log::warn!("worktree setup: no thread: {err}"))
            .ok();
        SetupRun { control, events }
    }

    /// What it says, as it comes; the channel closes after [`SetupEvent::Ended`].
    pub fn events(&self) -> &Receiver<SetupEvent> {
        &self.events
    }

    /// Ends the running command with the programs it started; the rest do not run.
    pub fn stop(&self) {
        if !self.control.stopped.swap(true, Ordering::SeqCst) {
            Control::end_running(&self.control);
        }
    }

    /// A handle that stops this run from elsewhere (the chat's Stop while the events are
    /// read on another thread).
    pub fn stopper(&self) -> SetupStopper {
        SetupStopper {
            control: self.control.clone(),
        }
    }
}

impl Drop for SetupRun {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Stops a [`SetupRun`] ([`SetupRun::stopper`]).
#[derive(Clone)]
pub struct SetupStopper {
    control: Arc<Control>,
}

impl SetupStopper {
    /// [`SetupRun::stop`].
    pub fn stop(&self) {
        if !self.control.stopped.swap(true, Ordering::SeqCst) {
            Control::end_running(&self.control);
        }
    }
}

fn run_all(job: &SetupJob, control: &Arc<Control>, events: &Sender<SetupEvent>) -> SetupEnd {
    let path = job
        .path
        .clone()
        .or_else(|| crate::program_path::for_folder(Some(&job.folder)));
    for (index, line) in job.commands.iter().enumerate() {
        if control.stopped.load(Ordering::SeqCst) {
            return SetupEnd::Stopped { index };
        }
        events.send(SetupEvent::Started(index)).ok();
        match run_one(job, line, path.as_ref(), control, events) {
            Err(error) => {
                return SetupEnd::CouldNotStart {
                    index,
                    error: error.into(),
                };
            }
            Ok(_) if control.stopped.load(Ordering::SeqCst) => {
                return SetupEnd::Stopped { index };
            }
            Ok(Some(0)) => {}
            Ok(code) => return SetupEnd::Failed { index, code },
        }
    }
    SetupEnd::Done
}

/// Runs one command line to its end: its exit code, `None` when a signal ended it.
fn run_one(
    job: &SetupJob,
    line: &str,
    path: Option<&OsString>,
    control: &Arc<Control>,
    events: &Sender<SetupEvent>,
) -> std::io::Result<Option<i32>> {
    let shell = job.platform.command_shell();
    let mut command = glint_platform::command(shell.program);
    command.args(shell.args);
    add_line(&mut command, line);
    command.current_dir(&job.folder).stdin(Stdio::null());
    for (name, value) in job.variables() {
        command.env(name, value);
    }
    if let Some(path) = path {
        command.env("PATH", path);
    }
    in_own_group(&mut command);
    // Output and errors share one pipe, so they arrive in the order they were written.
    let (mut reader, writer) = std::io::pipe()?;
    let error_writer = writer.try_clone()?;
    command.stdout(writer).stderr(error_writer);
    let mut child = command.spawn_alone()?;
    // The writers went to the child; ours must close, or the pipe never ends.
    drop(command);
    control.pid.store(child.id(), Ordering::SeqCst);
    if control.stopped.load(Ordering::SeqCst) {
        Control::end_running(control);
    }
    let (done_sender, done) = mpsc::channel::<()>();
    let lines_out = events.clone();
    let reading = std::thread::spawn(move || {
        let mut splitter = LineSplitter::default();
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let lines = splitter.push(&buffer[..read]);
                    if !lines.is_empty() {
                        lines_out.send(SetupEvent::Output(lines)).ok();
                    }
                }
            }
        }
        if let Some(last) = splitter.finish() {
            lines_out.send(SetupEvent::Output(vec![last])).ok();
        }
        done_sender.send(()).ok();
    });
    let status = child.wait();
    control.pid.store(0, Ordering::SeqCst);
    // A program the command left running may hold the pipe: read what comes for a moment.
    if done.recv_timeout(TRAILING_OUTPUT).is_ok() && reading.join().is_err() {
        log::warn!("a background thread panicked");
    }
    Ok(status?.code())
}

/// Adds the command line as the shell's last argument, as written: `cmd.exe` reads its
/// command line itself, so it must get the line without the quoting other programs need.
pub(crate) fn add_line(command: &mut std::process::Command, line: &str) {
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

/// On macOS and Linux the command leads a process group of its own, so that Stop ends
/// what it started too (`npm` under `sh` outlives `sh` alone). Windows ends the tree.
pub(crate) fn in_own_group(command: &mut std::process::Command) {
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

/// Bytes of output into lines without escape sequences. A carriage return alone starts
/// the line again, as a terminal shows a progress bar: only its last state is kept.
#[derive(Default)]
pub struct LineSplitter {
    pending: Vec<u8>,
}

/// The most bytes of one unfinished line kept before it is cut.
const PENDING_LIMIT: usize = 64 * 1024;

impl LineSplitter {
    /// Takes the next bytes and gives the lines they end.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut lines = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            lines.push(clean_line(&line[..line.len() - 1]));
        }
        // A progress bar redrawn with `\r` alone keeps only its last state; output with no
        // line ends at all is cut into lines, so memory stays bounded.
        if self.pending.len() > PENDING_LIMIT {
            if let Some(start) = self.pending.iter().rposition(|byte| *byte == b'\r') {
                self.pending.drain(..start);
            }
            if self.pending.len() > PENDING_LIMIT {
                let line = std::mem::take(&mut self.pending);
                lines.push(clean_line(&line));
            }
        }
        lines
    }

    /// What came after the last line end, once the output is over.
    pub fn finish(&mut self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let line = std::mem::take(&mut self.pending);
        Some(clean_line(&line))
    }
}

fn clean_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_suffix('\r').unwrap_or(&text);
    let text = text.rsplit('\r').next().unwrap_or(text);
    strip_escapes(text)
}

/// `text` without terminal escape sequences: colors and cursor moves (`ESC [ … letter`),
/// titles and links (`ESC ] … BEL` or `ESC ] … ESC \`), and two-character ones (`ESC x`).
pub fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if c == '\u{9b}' {
                // The one-character CSI.
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
                continue;
            }
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A setup's output as the step keeps it: the last [`KEPT_LINES`] lines, and how many
/// came before them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupLog {
    lines: VecDeque<String>,
    dropped: usize,
}

impl SetupLog {
    /// Adds lines at the end, letting the oldest go past [`KEPT_LINES`].
    pub fn extend(&mut self, lines: impl IntoIterator<Item = String>) {
        for line in lines {
            if self.lines.len() == KEPT_LINES {
                self.lines.pop_front();
                self.dropped += 1;
            }
            self.lines.push_back(line);
        }
    }

    /// The lines kept, oldest first.
    pub fn lines(&self) -> impl ExactSizeIterator<Item = &str> + '_ {
        self.lines.iter().map(String::as_str)
    }

    /// How many lines came before the kept ones.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// The last `n` lines, and how many lines came before them, kept or not.
    pub fn tail(&self, n: usize) -> (Vec<&str>, usize) {
        let skip = self.lines.len().saturating_sub(n);
        (
            self.lines.iter().skip(skip).map(String::as_str).collect(),
            self.dropped + skip,
        )
    }

    /// Every line, as one text (Copy).
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether nothing was written.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.dropped == 0
    }
}

/// Shares a [`SetupLog`] between the thread that reads a run and the one that shows it.
pub type SharedLog = Arc<Mutex<SetupLog>>;

/// Locks a [`SharedLog`], a poisoned one included.
pub fn lock(log: &SharedLog) -> std::sync::MutexGuard<'_, SetupLog> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::test_chat::{Folder, wait_until_none_runs};

    /// Output with no line ends is kept within bounds: a `\r` progress bar keeps only its
    /// last state, and anything else is cut into lines.
    #[test]
    fn an_endless_line_is_bounded() {
        let mut splitter = LineSplitter::default();
        for step in 0..20_000 {
            assert!(
                splitter
                    .push(format!("\rprogress {step}").as_bytes())
                    .is_empty()
            );
        }
        assert!(splitter.pending.len() <= PENDING_LIMIT);
        assert_eq!(splitter.finish().as_deref(), Some("progress 19999"));
        let lines = splitter.push(&vec![b'x'; PENDING_LIMIT * 3]);
        assert!(!lines.is_empty());
        assert!(splitter.pending.len() <= PENDING_LIMIT);
    }

    /// Long enough for any machine; nothing is asserted while it runs.
    const HANG_GUARD: Duration = Duration::from_secs(60);

    /// A folder with a project and a worktree of it, and the setup of `commands` there.
    fn setup(name: &str, commands: &[&str]) -> (Folder, SetupJob) {
        let dir = Folder::new(&format!("setup-{name}"));
        let project = dir.join("project");
        let worktree = dir.join("worktrees").join("fix-the-caret");
        std::fs::create_dir_all(&project).expect("project");
        std::fs::create_dir_all(&worktree).expect("worktree");
        let job = SetupJob {
            commands: commands.iter().map(|c| (*c).to_owned()).collect(),
            folder: worktree.clone(),
            project,
            worktree,
            path: std::env::var_os("PATH"),
            platform: Platform::native(),
        };
        (dir, job)
    }

    /// The commands that started, the output's lines, and the end.
    fn finish(run: &SetupRun) -> (Vec<usize>, Vec<String>, SetupEnd) {
        let (mut started, mut lines) = (Vec::new(), Vec::new());
        loop {
            let event = run.events().recv_timeout(HANG_GUARD);
            match event.expect("the setup ends") {
                SetupEvent::Started(index) => started.push(index),
                SetupEvent::Output(more) => lines.extend(more),
                SetupEvent::Ended(end) => return (started, lines, end),
            }
        }
    }

    /// The commands run one after another in the worktree, with the `PATH` they are given and
    /// the variables that say where they are, under the names of other tools too.
    #[test]
    fn commands_run_in_order_with_their_folder_path_and_variables() {
        let names = [
            "ROOT_WORKTREE_PATH",
            "ORCA_ROOT_PATH",
            "ORCA_WORKTREE_PATH",
            "CONDUCTOR_ROOT_PATH",
            "CONDUCTOR_WORKSPACE_PATH",
            "CONDUCTOR_WORKSPACE_NAME",
            "T3CODE_PROJECT_ROOT",
            "T3CODE_WORKTREE_PATH",
        ];
        let print = names.map(|name| format!("echo \"${name}\"")).join("; ");
        let (_dir, mut job) = setup("variables", &["pwd", "echo \"$PATH\"", &print]);
        let given = std::env::var("PATH").unwrap_or_default();
        job.path = Some(OsString::from(format!("/glint-test-bin:{given}")));
        let (project, worktree) = (job.project.clone(), job.worktree.clone());
        let (started, lines, end) = finish(&SetupRun::start(job));
        assert_eq!((started, end), (vec![0, 1, 2], SetupEnd::Done));
        let folder = std::fs::canonicalize(&lines[0]).expect("pwd");
        assert_eq!(folder, std::fs::canonicalize(&worktree).expect("worktree"));
        assert!(lines[1].starts_with("/glint-test-bin:"), "{}", lines[1]);
        let (p, w) = (
            project.display().to_string(),
            worktree.display().to_string(),
        );
        assert_eq!(lines[2..], [&p, &p, &w, &p, &w, "fix-the-caret", &p, &w]);
    }

    /// What the card shows of a setup, and how it ends: both streams in their order, without
    /// the terminal's escapes and with the last state of a progress line; end of file for a
    /// command that asks; nothing after the first failure.
    #[test]
    #[rustfmt::skip]
    fn what_commands_print_and_how_they_end() {
        let failed = SetupEnd::Failed { index: 1, code: Some(3) };
        for (commands, shown, ended) in [
            (&["echo one; echo two >&2; echo three; echo four >&2"][..], &["one", "two", "three", "four"][..], SetupEnd::Done),
            (&["if read answer; then echo \"got $answer\"; else echo eof; fi"], &["eof"], SetupEnd::Done),
            (&["echo ran-one", "echo ran-two; exit 3", "echo ran-three"], &["ran-one", "ran-two"], failed),
            (&[r"printf '\033[1;32madded\033[0m 12 packages\n\033]0;title\007done\n50%%\r100%%\n\033[2K\033[1Gok\n'"],
                &["added 12 packages", "done", "100%", "ok"], SetupEnd::Done),
        ] {
            let (_dir, job) = setup("rows", commands);
            let (_, lines, end) = finish(&SetupRun::start(job));
            assert_eq!((lines, end), (shown.iter().map(ToString::to_string).collect(), ended), "{commands:?}");
        }
        let (dir, mut job) = setup("no-folder", &["echo hi"]);
        job.folder = dir.join("missing");
        let (_, lines, end) = finish(&SetupRun::start(job));
        assert!(matches!(end, SetupEnd::CouldNotStart { index: 0, .. }), "{end:?}");
        assert!(lines.is_empty());
    }

    /// Stop ends the command and what it started, and no other runs.
    #[test]
    fn stop_ends_it_and_its_children() {
        let marker = format!("glint-setup-stop-{}", std::process::id());
        // Two commands, or the shell of a Mac becomes the sleep itself and loses the marker.
        let first = format!("sh -c 'sleep 300; : {marker}' & echo ready; wait");
        let (_dir, job) = setup("stop", &[&first, "echo never"]);
        let run = SetupRun::start(job);
        loop {
            match run.events().recv_timeout(HANG_GUARD).expect("output") {
                SetupEvent::Output(lines) if lines.iter().any(|line| line == "ready") => break,
                SetupEvent::Ended(end) => panic!("ended before the stop: {end:?}"),
                _ => {}
            }
        }
        run.stop();
        let (started, lines, end) = finish(&run);
        assert_eq!(end, SetupEnd::Stopped { index: 0 });
        assert!(started.is_empty() && lines.is_empty(), "{lines:?}");
        // The group's end reaches the sleep too, perhaps a moment after `sh` took its own.
        wait_until_none_runs(&marker);
    }

    /// Of a long output the end is kept, where the error is.
    #[test]
    fn long_output_keeps_its_end() {
        let (_dir, job) = setup("long", &["seq 1 6000"]);
        let (_, lines, end) = finish(&SetupRun::start(job));
        assert_eq!(end, SetupEnd::Done);
        let mut log = SetupLog::default();
        log.extend(lines);
        assert_eq!(log.lines().len(), KEPT_LINES);
        assert_eq!(log.dropped(), 1000);
        assert_eq!(log.lines().next(), Some("1001"));
        assert_eq!(log.lines().last(), Some("6000"));
        let (tail, before) = log.tail(20);
        assert_eq!(tail.first(), Some(&"5981"));
        assert_eq!(before, 5980);
    }
}
