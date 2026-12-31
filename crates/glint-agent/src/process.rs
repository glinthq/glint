//! An agent's child process: found, spawned and pumped off the UI thread.
//!
//! [`Process::start`] (Claude Code) and [`Process::launch`] (any line-based
//! CLI, with its own parser) return at once. A manager thread finds the binary
//! (a GUI app's `PATH` rarely has it), spawns it, writes the lines sent to it
//! and reports what it prints as [`ProcessEvent`]s; the [`Signal`] wakes
//! whoever waits for them.
//!
//! Finding a CLI ([`find_agent`]) follows each system: `PATH` as the system
//! itself reads it (on Windows `claude` is `claude.exe` or npm's
//! `claude.cmd`), then the folders its installers use there
//! ([`install_candidates`]).

use std::collections::VecDeque;
use std::future::Future;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use glint_platform::Platform;
use glint_platform::process::{
    Spawn as _, find_executable, is_executable, kill_tree, resolve_executable,
};
use glint_platform::remote::{LINK_RESUME_AT, LinkNote};

use crate::agent::Agent;
use crate::paths;
use crate::protocol::{self, Incoming};

pub use crate::launch::{FolderArgs, Launch, ProgramError, UntrustedArgs};

/// A coalescing wake-up flag between the process threads and the UI.
#[derive(Default)]
pub struct Signal {
    state: Mutex<SignalState>,
}

#[derive(Default)]
struct SignalState {
    pending: bool,
    waker: Option<Waker>,
}

impl Signal {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, SignalState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks the signal pending and wakes the waiting task, if any.
    pub fn notify(&self) {
        let waker = {
            let mut state = self.lock();
            state.pending = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Resolves once the signal was notified since the last completed wait.
    pub fn wait(self: &Arc<Self>) -> Wait {
        Wait(self.clone())
    }

    /// Notifies the signal once `delay` has passed, on the clock of the machine (a chat that was
    /// just brought up to date waits for the next frame). One thread serves every signal: it sleeps
    /// until the earliest of them is due.
    pub fn notify_after(self: &Arc<Self>, delay: Duration) {
        static WAKER: std::sync::OnceLock<Option<Sender<Due>>> = std::sync::OnceLock::new();
        let sender = WAKER.get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<Due>();
            std::thread::Builder::new()
                .name("glint-signal-timer".into())
                .spawn(move || {
                    let mut due: Vec<Due> = Vec::new();
                    loop {
                        let next = due.iter().map(|(at, _)| *at).min();
                        let received = match next {
                            Some(at) => {
                                receiver.recv_timeout(at.saturating_duration_since(Instant::now()))
                            }
                            None => receiver
                                .recv()
                                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                        };
                        match received {
                            Ok(item) => due.push(item),
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                        let now = Instant::now();
                        due.retain(|(at, signal)| {
                            let ripe = *at <= now;
                            if ripe {
                                signal.notify();
                            }
                            !ripe
                        });
                    }
                })
                .ok()
                .map(|_| sender)
        });
        match sender {
            Some(sender) if sender.send((Instant::now() + delay, self.clone())).is_ok() => {}
            // No thread to wait on: it is due now.
            _ => self.notify(),
        }
    }
}

/// A signal to notify, and when (see [`Signal::notify_after`]).
type Due = (Instant, Arc<Signal>);

/// The future of [`Signal::wait`].
pub struct Wait(Arc<Signal>);

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = self.0.lock();
        if std::mem::take(&mut state.pending) {
            Poll::Ready(())
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

/// How to run the CLI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpawnOptions {
    /// The configured binary (`glint.agent.claudePath`); empty: find `claude`.
    pub program: String,
    /// The project root: the CLI reads its settings and `CLAUDE.md` from here.
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    /// Continue this session (its transcript is on disk).
    pub resume: Option<String>,
    /// Start a session of its own from `resume`'s conversation, leaving that one as it is
    /// (`--fork-session`).
    pub fork_session: bool,
    /// Take `resume`'s conversation only up to this entry of its transcript
    /// (`--resume-session-at`): a chat that went back to a message starts from the entry before it.
    pub resume_at: Option<String>,
    /// How hard the model thinks: `low`, `medium`, `high`, `xhigh`, `max`
    /// (none: the CLI's own setting).
    pub effort: Option<String>,
    /// Ultracode asked for, on or off (the CLI's `ultracode` setting, for this session only);
    /// `None`: the CLI's own settings decide.
    pub ultracode: Option<bool>,
    /// Fast mode: faster output where the model has it (the CLI's `fastMode`
    /// setting, for this session only).
    pub fast: bool,
    /// The git worktree the chat works in: the CLI is told, with Glint's other instructions.
    pub worktree: Option<crate::worktree::ChatWorktree>,
    /// What a project's main chat, or a chat it started, is told besides: read as the CLI is
    /// started, and put after Glint's other instructions.
    pub told: Option<crate::main_chat::Told>,
    /// Permission rules the person chose Always Allow for in this chat
    /// (`Bash(cargo test:*)`), given again to each later start. The CLI keeps them in
    /// the folder's `.claude/settings.local.json`, which it does not load in a folder
    /// the person has not trusted.
    pub allowed: Vec<String>,
    /// Folders the person chose Always Allow for in this chat, as [`SpawnOptions::allowed`].
    pub allowed_dirs: Vec<String>,
    /// Deny rules: the MCP tools switched off (`mcp__<name>__<tool>`).
    pub denied: Vec<String>,
    /// The account it runs with: its folder is `CLAUDE_CONFIG_DIR`. `None`: the default profile,
    /// which keeps an inherited one.
    pub profile: Option<crate::Profile>,
    /// Another machine the CLI runs on, over SSH; `None`: this one.
    pub remote: Option<crate::remote::Remote>,
}

impl SpawnOptions {
    /// The flag settings' `permissions`: the rules allowed in this chat, its folders, and
    /// the MCP tools denied. Sent whole, at start and to a running CLI, so that one change
    /// keeps the others.
    pub fn permissions(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut permissions = serde_json::Map::new();
        if !self.allowed.is_empty() {
            permissions.insert("allow".into(), serde_json::json!(self.allowed));
        }
        if !self.denied.is_empty() {
            permissions.insert("deny".into(), serde_json::json!(self.denied));
        }
        if !self.allowed_dirs.is_empty() {
            permissions.insert(
                "additionalDirectories".into(),
                serde_json::json!(self.allowed_dirs),
            );
        }
        permissions
    }

    /// The arguments after the program.
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // Tool permissions are asked over this same pipe.
            "--permission-prompt-tool",
            "stdio",
            // Files it mentions come as links the chat opens; and where it
            // works, when that is a worktree.
            "--append-system-prompt",
        ]
        .map(String::from)
        .to_vec();
        let instructions = crate::worktree::instructions(self.worktree.as_ref());
        args.push(match self.remote {
            // The program there may be npm's `claude.cmd`, which takes no line break in an
            // argument.
            Some(_) => instructions
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            None => instructions,
        });
        if let Some(model) = self
            .model
            .as_deref()
            .filter(|m| !m.is_empty() && *m != "default")
        {
            args.extend(["--model".into(), model.into()]);
        }
        if let Some(mode) = self.permission_mode.as_deref().filter(|m| !m.is_empty()) {
            args.extend(["--permission-mode".into(), mode.into()]);
        }
        if let Some(effort) = self.effort.as_deref().filter(|e| !e.is_empty()) {
            args.extend(["--effort".into(), effort.into()]);
        }
        // Flag settings, which load in any folder: fast mode, ultracode, and the rules the
        // person allowed in this chat.
        let mut settings = serde_json::Map::new();
        if self.fast {
            settings.insert("fastMode".into(), true.into());
        }
        // Not `--effort ultracode`, which also sets the effort.
        if let Some(ultracode) = self.ultracode {
            settings.insert("ultracode".into(), ultracode.into());
        }
        let permissions = self.permissions();
        if !permissions.is_empty() {
            settings.insert("permissions".into(), serde_json::Value::Object(permissions));
        }
        if !settings.is_empty() {
            args.extend([
                "--settings".into(),
                serde_json::Value::Object(settings).to_string(),
            ]);
        }
        if let Some(session) = self.resume.as_deref().filter(|s| !s.is_empty()) {
            args.extend(["--resume".into(), session.into()]);
            if self.fork_session {
                args.push("--fork-session".into());
            }
            if let Some(at) = self.resume_at.as_deref().filter(|at| !at.is_empty()) {
                args.extend(["--resume-session-at".into(), at.into()]);
            }
        }
        args
    }
}

/// Puts `more` after what `args` append to Claude Code's instructions.
fn tell(args: &mut [String], more: &str) {
    let instructions = args
        .iter()
        .position(|arg| arg == "--append-system-prompt")
        .and_then(|at| args.get_mut(at + 1));
    if let Some(instructions) = instructions.filter(|_| !more.is_empty()) {
        instructions.push_str("\n\n");
        instructions.push_str(more);
    }
}

/// Moves instructions of more than one line out of `args` when `program` is a batch file, as
/// npm's `claude.cmd` on Windows is: Windows passes a batch file no line break, and only about
/// 8,000 characters. Claude Code reads them from the file this gives instead, to be removed once
/// it has ended. `None`: the arguments go as they are.
fn instructions_in_a_file(program: &Path, args: &mut [String]) -> std::io::Result<Option<PathBuf>> {
    let is_batch = program.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
    });
    let Some(at) = args
        .iter()
        .position(|arg| arg == "--append-system-prompt")
        .filter(|_| is_batch)
    else {
        return Ok(None);
    };
    let Some(text) = args.get(at + 1).filter(|text| text.contains(['\r', '\n'])) else {
        return Ok(None);
    };
    let file = crate::untrusted::instructions_file(text)?;
    args[at] = "--append-system-prompt-file".to_owned();
    args[at + 1] = file.to_string_lossy().into_owned();
    Ok(Some(file))
}

/// Claude Code's arguments with every server of `folder`'s `.mcp.json` named in the flag settings'
/// `disabledMcpjsonServers`: in `-p` mode Claude Code starts every one of them, in a folder nobody
/// trusted too, and one named like the person's own replaces it. Glint gives the allowed ones
/// itself, over stdin. The key goes into the one `--settings` (fast mode's), never a second one.
pub fn project_servers_off(folder: &Path, args: &mut Vec<String>) {
    let names = crate::mcp::project_names(folder);
    if !names.is_empty() {
        merge_flag_settings(args, serde_json::json!({ "disabledMcpjsonServers": names }));
    }
}

/// `args` with `settings` merged into the value of its `--settings`, or a `--settings`
/// added when it has none.
pub fn merge_flag_settings(args: &mut Vec<String>, settings: serde_json::Value) {
    let serde_json::Value::Object(settings) = settings else {
        return;
    };
    if let Some(index) = args.iter().position(|arg| arg == "--settings")
        && let Some(value) = args.get_mut(index + 1)
        && let Ok(serde_json::Value::Object(mut existing)) =
            serde_json::from_str::<serde_json::Value>(value)
    {
        existing.extend(settings);
        *value = serde_json::Value::Object(existing).to_string();
        return;
    }
    args.extend([
        "--settings".into(),
        serde_json::Value::Object(settings).to_string(),
    ]);
}

/// What the process did. `M` is a parsed line of its output.
#[derive(Clone, Debug, PartialEq)]
pub enum ProcessEvent<M = Incoming> {
    Message(M),
    /// It could not be started (not installed, bad path).
    Failed(String),
    /// It ended; `stderr` is the end of what it wrote there.
    Exited {
        code: Option<i32>,
        stderr: String,
    },
    /// The link's helper said how the session on another machine stands, between the lines of the
    /// agent there ([`crate::remote::Remote::chat`]).
    Link(LinkNote),
}

/// The writer reports completion only after both the line and its flush.
/// A queued line dropped on EOF must wake the waiter as a failure too.
pub struct WriteReceipt {
    signal: Arc<Signal>,
    written: std::sync::atomic::AtomicBool,
}

pub(crate) struct Report(Arc<WriteReceipt>);
impl Report {
    pub(crate) fn pair() -> (Self, Arc<WriteReceipt>) {
        let receipt = Arc::new(WriteReceipt {
            signal: Signal::new(),
            written: std::sync::atomic::AtomicBool::new(false),
        });
        (Self(receipt.clone()), receipt)
    }

    // Keep a reported line together, including its terminator. A guard
    // dropped before this point still wakes the caller with a failed write.
    fn write(self, input: Option<&mut impl Write>, mut line: String) {
        line.push('\n');
        let written = input.is_some_and(|input| {
            input
                .write_all(line.as_bytes())
                .and_then(|()| input.flush())
                .is_ok()
        });
        self.0
            .written
            .store(written, std::sync::atomic::Ordering::Release);
    }
}
impl Drop for Report {
    fn drop(&mut self) {
        self.0.signal.notify();
    }
}

impl WriteReceipt {
    /// Wait once, off the UI thread. This confirms writing to the pipe,
    /// not an acknowledgement by the agent.
    pub async fn written(&self) -> bool {
        self.signal.wait().await;
        self.written.load(std::sync::atomic::Ordering::Acquire)
    }
}

enum Command_ {
    Line(String),
    /// The rest of lines another machine got a part of.
    Bytes(Vec<u8>),
    /// A line made as it is written, on the process's thread: it reads files.
    Made(Box<dyn FnOnce() -> String + Send>),
    /// A question stays pending until the writer has flushed this line.
    Reported(String, Report),
    /// stdout reached its end.
    Eof,
    Kill,
}

struct Queue<M> {
    events: Mutex<VecDeque<ProcessEvent<M>>>,
    /// The child ended, or never started.
    over: AtomicBool,
}

impl<M> Default for Queue<M> {
    fn default() -> Self {
        Self {
            events: Mutex::new(VecDeque::new()),
            over: AtomicBool::new(false),
        }
    }
}

impl<M> Queue<M> {
    fn push(&self, event: ProcessEvent<M>, signal: &Signal) {
        if matches!(event, ProcessEvent::Exited { .. } | ProcessEvent::Failed(_)) {
            self.over.store(true, Ordering::Release);
        }
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(event);
        signal.notify();
    }
}

/// A running (or starting) CLI. Dropping it kills the child.
pub struct Process<M = Incoming> {
    commands: Sender<Command_>,
    queue: Arc<Queue<M>>,
    /// Dropping it only ends the child's input: the child knows what to do then.
    winds_up: bool,
}

/// Variables that mark a shell as running inside another Claude Code session;
/// inherited, they make the child use that session's (unusable) credentials.
pub(crate) const NESTED_SESSION_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SIMPLE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_AGENT_SDK_VERSION",
    "AI_AGENT",
];

/// What Claude Code is started with so that it keeps checkpoints of the files its Write and Edit
/// tools change, which put them back when a chat goes back to a message in the project's folder.
/// The CLI keeps them on its own only when a person runs it; a program that starts it turns them
/// on.
pub const CHECKPOINTS: &[(&str, &str)] = &[("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true")];

/// The variables Claude Code gets on another machine: `task` are those of its task there.
pub(crate) fn remote_env(
    remote: &crate::remote::Remote,
    profile: Option<&crate::Profile>,
    task: &[(String, String)],
) -> Vec<(String, String)> {
    CHECKPOINTS
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .chain(remote.profile_env(profile))
        .chain(task.iter().cloned())
        .collect()
}

impl Process {
    /// A new empty task view needs the output the old window had not processed.
    pub(crate) fn take_up(options: SpawnOptions, signal: Arc<Signal>) -> Option<Self> {
        let remote = options.remote.as_ref()?;
        let mut launch = remote.launch(
            Agent::Claude,
            options.args(),
            remote.profile_env(options.profile.as_ref()),
        );
        launch
            .env
            .push(("GLINT_LINK_RESUME_UNSEEN".into(), "1".into()));
        Some(Self::launch(launch, protocol::parse, signal))
    }

    /// Takes up the Claude Code that runs in the session of `options.remote`, from the place `at` in
    /// what it writes: that is where the chat is. None is started when the session is gone.
    pub(crate) fn take_up_at(options: SpawnOptions, at: u64, signal: Arc<Signal>) -> Option<Self> {
        let remote = options.remote.as_ref()?;
        let env = remote_env(remote, options.profile.as_ref(), &[]);
        let mut launch = remote.launch(Agent::Claude, options.args(), env);
        launch.env.push((LINK_RESUME_AT.into(), at.to_string()));
        Some(Self::launch(launch, protocol::parse, signal))
    }

    /// Starts Claude Code in the background; events arrive through `signal`.
    pub fn start(options: SpawnOptions, signal: Arc<Signal>) -> Self {
        Self::start_with_env(options, signal, &[], None)
    }

    pub(crate) fn start_with_env(
        options: SpawnOptions,
        signal: Arc<Signal>,
        env: &[(String, String)],
        after: Option<JoinHandle<()>>,
    ) -> Self {
        if let Some(remote) = &options.remote {
            // There: the same arguments, the checkpoints and the profile's folder of that
            // machine; nothing of this machine's folder is read for it.
            let env = remote_env(remote, options.profile.as_ref(), env);
            return Self::launch(
                remote
                    .launch(Agent::Claude, options.args(), env)
                    .after(after),
                protocol::parse,
                signal,
            );
        }
        let configured = options.program.clone();
        let told = options.told.clone();
        Self::launch(
            Launch {
                program: Box::new(move || {
                    find_program(&configured)
                        .ok_or_else(|| ProgramError::not_found(Agent::Claude, &configured))
                }),
                args: options.args(),
                env: CHECKPOINTS
                    .iter()
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .chain(crate::profile::env(options.profile.as_ref()))
                    .chain(env.iter().cloned())
                    .collect(),
                cwd: options.cwd,
                without_env: NESTED_SESSION_VARS,
                // A CLI started by another program shows no trust prompt: in a folder the
                // person has not trusted it would run the folder's `.claude/settings.json`
                // hooks, `env` and `apiKeyHelper` and its `.mcp.json` servers.
                untrusted_args: Some(crate::untrusted::claude_start),
                folder_args: Some(Box::new(move |folder, args| {
                    if let Some(told) = told {
                        tell(args, &told.text());
                    }
                    project_servers_off(folder, args);
                })),
            },
            protocol::parse,
            signal,
        )
    }
}

impl<M: Send + 'static> Process<M> {
    /// Starts a CLI in the background; each line it prints goes through
    /// `parse` (a line that does not parse is skipped), and events arrive
    /// through `signal`.
    pub fn launch(
        launch: Launch,
        parse: fn(&str) -> Result<M, protocol::LineError>,
        signal: Arc<Signal>,
    ) -> Self {
        let (commands, received) = mpsc::channel();
        let queue = Arc::new(Queue::default());
        let thread_queue = queue.clone();
        let eof = commands.clone();
        let told = signal.clone();
        let spawned = std::thread::Builder::new()
            .name("glint-agent".into())
            .spawn(move || {
                let queue = thread_queue;
                let Launch {
                    program,
                    args,
                    env,
                    cwd,
                    without_env,
                    untrusted_args,
                    folder_args,
                } = launch;
                let mut args = args;
                if let Some(folder_args) = folder_args {
                    folder_args(&cwd, &mut args);
                }
                let program = match program() {
                    Ok(program) => program,
                    Err(why) => {
                        queue.push(ProcessEvent::Failed(why.to_string()), &signal);
                        return;
                    }
                };
                // Its files go with this thread, once the CLI has ended (or failed to start).
                let mut leftovers = crate::untrusted::Leftovers::default();
                match instructions_in_a_file(&program, &mut args) {
                    Ok(file) => leftovers.0.extend(file),
                    Err(error) => {
                        queue.push(
                            ProcessEvent::Failed(format!(
                                "Could not start {}: its instructions were not written: {error}",
                                program.display()
                            )),
                            &signal,
                        );
                        return;
                    }
                }
                // No console window on Windows, where the app has none of
                // its own for the CLI to share.
                let mut command = glint_platform::command(&program);
                // What the CLI runs (`node` for an npm install, the person's
                // tools for its commands) is found as in a terminal: the
                // `PATH` the app gives for the chat's folder.
                crate::program_path::apply(&mut command, Some(&cwd));
                command.args(args);
                // Asked here, off the UI thread: the app's answer reads files.
                if let Some(untrusted_args) = untrusted_args
                    && !crate::program_path::trusted(&cwd)
                {
                    let start = untrusted_args(&cwd, &env);
                    command.args(start.args);
                    leftovers.0.extend(start.files);
                }
                command
                    .current_dir(paths::plain(&cwd))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                for name in without_env {
                    command.env_remove(name);
                }
                // A profile's folder is made on its first use.
                crate::profile::make_folders(&env);
                command.envs(env);
                let mut child = match command.spawn_alone() {
                    Ok(child) => child,
                    Err(error) => {
                        queue.push(
                            ProcessEvent::Failed(format!(
                                "Could not start {}: {error}",
                                program.display()
                            )),
                            &signal,
                        );
                        return;
                    }
                };
                let mut stdin = child.stdin.take();
                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                let reader = stdout.map(|stdout| {
                    let queue = queue.clone();
                    let signal = signal.clone();
                    std::thread::spawn(move || {
                        for line in BufReader::new(stdout).lines() {
                            let Ok(line) = line else { break };
                            if line.trim().is_empty() {
                                continue;
                            }
                            if let Some(note) = LinkNote::parse(&line) {
                                queue.push(ProcessEvent::Link(note), &signal);
                                continue;
                            }
                            match parse(&line) {
                                Ok(message) => queue.push(ProcessEvent::Message(message), &signal),
                                // Not ours: a shell banner, a stray print.
                                Err(error) => log::debug!("agent: skipped a line ({error})"),
                            }
                        }
                        eof.send(Command_::Eof).ok();
                    })
                });
                let stderr_tail = stderr.map(|mut stderr| {
                    std::thread::spawn(move || {
                        let mut all = Vec::new();
                        if let Err(error) = stderr.read_to_end(&mut all) {
                            log::warn!("could not read: {error}");
                        }
                        let tail = all.len().saturating_sub(2000);
                        String::from_utf8_lossy(&all[tail..]).trim().to_string()
                    })
                });
                // Write what is sent until the child or its owner goes away.
                loop {
                    let bytes = match received.recv() {
                        Ok(Command_::Line(line)) => with_end(line),
                        Ok(Command_::Made(make)) => with_end(make()),
                        Ok(Command_::Bytes(bytes)) => bytes,
                        Ok(Command_::Eof) => break,
                        Ok(Command_::Reported(line, report)) => {
                            report.write(stdin.as_mut(), line);
                            continue;
                        }
                        Ok(Command_::Kill) | Err(_) => {
                            // With what it started: behind npm's `.cmd` on
                            // Windows the CLI itself is a child of the child.
                            kill_tree(&mut child);
                            break;
                        }
                    };
                    let written = stdin.as_mut().is_some_and(|stdin| {
                        stdin.write_all(&bytes).and_then(|()| stdin.flush()).is_ok()
                    });
                    if !written {
                        log::debug!("agent: the CLI no longer reads its input");
                    }
                }
                drop(received);
                drop(stdin);
                let code = wait(&mut child);
                if let Some(reader) = reader
                    && reader.join().is_err()
                {
                    log::warn!("a background thread panicked");
                }
                let stderr = stderr_tail
                    .and_then(|thread| thread.join().ok())
                    .unwrap_or_default();
                queue.push(ProcessEvent::Exited { code, stderr }, &signal);
            });
        if let Err(error) = spawned {
            let why = format!("The agent did not start: {error}");
            queue.push(ProcessEvent::Failed(why), &told);
        }
        Self {
            commands,
            queue,
            winds_up: false,
        }
    }

    /// A child that ends by itself, and in order, once its input does.
    pub(crate) fn winding_up(self) -> Self {
        let mut process = self;
        process.winds_up = true;
        process
    }

    /// Lets go of the child, as a drop does. Returns what waits for its end, for so long at most.
    pub(crate) fn ended(self) -> impl FnOnce(Duration) + Send + 'static {
        let queue = self.queue.clone();
        drop(self);
        move |limit| {
            let deadline = Instant::now() + limit;
            while !queue.over.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// Sends one line (a message in the CLI's protocol).
    pub fn send(&self, line: String) {
        self.try_send(line, None);
    }

    /// Sends the end of what another machine got a part of, line ends and all.
    pub(crate) fn send_bytes(&self, bytes: Vec<u8>) {
        self.commands.send(Command_::Bytes(bytes)).ok();
    }

    /// Sends the line `make` gives, made on the process's own thread, after the lines sent
    /// before it: for one that reads files, which the UI thread must not.
    pub fn send_made(&self, make: impl FnOnce() -> String + Send + 'static) {
        self.commands.send(Command_::Made(Box::new(make))).ok();
    }

    /// Whether the process thread accepted a line. A delayed decision
    /// must not consume a request if this thread is already gone.
    pub(crate) fn try_send(&self, line: String, report: Option<Report>) -> bool {
        let command = match report {
            Some(report) => Command_::Reported(line, report),
            None => Command_::Line(line),
        };
        self.commands.send(command).is_ok()
    }

    /// Ends the child now (with what it started); its exit comes as an
    /// event, as any exit does.
    pub fn kill(&self) {
        self.commands.send(Command_::Kill).ok();
    }

    /// How many events wait for the next [`Self::drain`].
    pub fn waiting(&self) -> usize {
        self.queue
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Everything that happened since the last call.
    pub fn drain(&self) -> Vec<ProcessEvent<M>> {
        self.queue
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }
}

impl<M> Drop for Process<M> {
    fn drop(&mut self) {
        let last = match self.winds_up {
            true => Command_::Eof,
            false => Command_::Kill,
        };
        self.commands.send(last).ok();
    }
}

/// `line` as it goes to a program's stdin.
fn with_end(mut line: String) -> Vec<u8> {
    line.push('\n');
    line.into_bytes()
}

fn wait(child: &mut Child) -> Option<i32> {
    child.wait().ok().and_then(|status| status.code())
}

/// The folders of a Windows account that installers put a CLI under, as the
/// environment names them. They are values, so the places to look on Windows
/// can be listed (and tested) on any machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsFolders {
    /// `%USERPROFILE%`: the home folder (`C:\Users\me`).
    pub user_profile: Option<PathBuf>,
    /// `%APPDATA%`: the account's application data
    /// (`C:\Users\me\AppData\Roaming`), where npm keeps the commands of
    /// `npm install -g`.
    pub app_data: Option<PathBuf>,
    /// `%LOCALAPPDATA%`: this machine's application data
    /// (`C:\Users\me\AppData\Local`).
    pub local_app_data: Option<PathBuf>,
}

impl WindowsFolders {
    /// The folders as this process's environment names them. Only Windows
    /// sets these variables: elsewhere every folder is unknown.
    pub fn from_env() -> Self {
        let folder = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            user_profile: folder("USERPROFILE"),
            app_data: folder("APPDATA"),
            local_app_data: folder("LOCALAPPDATA"),
        }
    }
}

/// Where `agent`'s installers put its CLI on `platform`, the likeliest first.
/// [`find_agent`] looks here when `PATH` does not have it: an app started from
/// the Dock or a desktop menu does not see what a shell profile adds to
/// `PATH`, nor what an installer added after the app started.
///
/// `home` is the home folder. `windows` names the folders of a Windows
/// account and is read for [`Platform::Windows`] only, where its
/// `%USERPROFILE%` stands for `home` when it is known.
pub fn install_candidates(
    agent: Agent,
    platform: Platform,
    home: Option<&Path>,
    windows: &WindowsFolders,
) -> Vec<PathBuf> {
    /// A file below a folder that may be unknown. Named part by part, so the
    /// path is joined with the separator of the system this runs on.
    fn below(folder: Option<&Path>, parts: &[&str]) -> Option<PathBuf> {
        let mut path = folder?.to_path_buf();
        path.extend(parts);
        Some(path)
    }
    let fixed = |path: &str| Some(PathBuf::from(path));
    let candidates: Vec<Option<PathBuf>> = match (platform, agent) {
        // An added agent is no CLI of Glint's: it runs as `launch` finds it.
        (_, Agent::Added(_)) => Vec::new(),
        (Platform::Mac, Agent::Claude) => vec![
            below(home, &[".local", "bin", "claude"]),
            below(home, &[".claude", "local", "claude"]),
            fixed("/opt/homebrew/bin/claude"),
            fixed("/usr/local/bin/claude"),
            below(home, &[".npm-global", "bin", "claude"]),
            below(home, &[".bun", "bin", "claude"]),
        ],
        (Platform::Mac, Agent::Codex) => vec![
            fixed("/opt/homebrew/bin/codex"),
            fixed("/usr/local/bin/codex"),
            below(home, &[".local", "bin", "codex"]),
            below(home, &[".npm-global", "bin", "codex"]),
            below(home, &[".bun", "bin", "codex"]),
            // The Codex and ChatGPT apps carry one inside their bundles.
            fixed("/Applications/Codex.app/Contents/Resources/codex"),
            fixed("/Applications/ChatGPT.app/Contents/Resources/codex"),
        ],
        // Cursor's installer links its agent as `cursor-agent` and as `agent`
        // in `~/.local/bin`, on macOS and Linux alike. Grok Build, Cursor's
        // CLI under its new name since 2026-11-30, links `agent` there too,
        // and `cursor-agent` where that name is free.
        (Platform::Mac | Platform::Linux, Agent::Cursor) => vec![
            below(home, &[".local", "bin", "cursor-agent"]),
            below(home, &[".local", "bin", "agent"]),
        ],
        // Linux: the installers' `~/.local/bin`, npm's and bun's folders, and
        // where a distribution's packages go. No Homebrew, no app bundles.
        (Platform::Linux, Agent::Claude) => vec![
            below(home, &[".local", "bin", "claude"]),
            below(home, &[".claude", "local", "claude"]),
            below(home, &[".npm-global", "bin", "claude"]),
            below(home, &[".bun", "bin", "claude"]),
            fixed("/usr/local/bin/claude"),
            fixed("/usr/bin/claude"),
        ],
        (Platform::Linux, Agent::Codex) => vec![
            below(home, &[".local", "bin", "codex"]),
            below(home, &[".npm-global", "bin", "codex"]),
            below(home, &[".bun", "bin", "codex"]),
            fixed("/usr/local/bin/codex"),
            fixed("/usr/bin/codex"),
        ],
        (Platform::Windows, agent) => {
            let profile = windows.user_profile.as_deref().or(home);
            let roaming = windows.app_data.as_deref();
            let local = windows.local_app_data.as_deref();
            match agent {
                Agent::Claude => vec![
                    // Its own installer.
                    below(profile, &[".local", "bin", "claude.exe"]),
                    // npm writes a `.cmd` (beside a shell script of the bare
                    // name, which Windows cannot start).
                    below(roaming, &["npm", "claude.cmd"]),
                    below(profile, &[".bun", "bin", "claude.exe"]),
                ],
                Agent::Codex => vec![
                    below(roaming, &["npm", "codex.cmd"]),
                    below(profile, &[".bun", "bin", "codex.exe"]),
                ],
                // Cursor's installer keeps its launchers in one folder, under
                // both names, as a program or as a script. Grok Build (Cursor's
                // CLI under its new name) puts `agent.exe` in its own folder and
                // makes no `cursor-agent`; it speaks ACP as `agent acp` and
                // signs in with the same Cursor account.
                Agent::Cursor => vec![
                    below(local, &["cursor-agent", "cursor-agent.exe"]),
                    below(local, &["cursor-agent", "cursor-agent.cmd"]),
                    below(local, &["cursor-agent", "agent.exe"]),
                    below(local, &["cursor-agent", "agent.cmd"]),
                    below(profile, &[".grok", "bin", "agent.exe"]),
                ],
                Agent::Added(_) => Vec::new(),
            }
        }
    };
    candidates.into_iter().flatten().collect()
}

/// Finds a CLI: `configured` when it is set (a path, or a name to look up in
/// `PATH`), else `name` in `PATH`, then the usual install places
/// (`candidates`), and last the login shell's `PATH` as the app gives it
/// ([`crate::program_path`]).
fn find_named(
    configured: &str,
    name: &str,
    candidates: impl FnOnce() -> Vec<PathBuf>,
) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let path = match paths::home_relative(configured, Platform::native()) {
            Some(rest) => dirs::home_dir()?.join(rest),
            None => PathBuf::from(configured),
        };
        // Both lookups name a file the system can start: on Windows they add
        // the extension a bare `claude` lacks, and pass over the shell script
        // of that name npm leaves beside `claude.cmd`.
        return if path.components().count() > 1 {
            resolve_executable(&path)
        } else {
            find_executable(configured)
        };
    }
    find_executable(name)
        .or_else(|| {
            candidates()
                .into_iter()
                .find(|candidate| is_executable(candidate))
        })
        .or_else(|| crate::program_path::find(name))
}

/// Finds Claude Code (`claude`); `configured` is `glint.agent.claudePath`.
pub fn find_program(configured: &str) -> Option<PathBuf> {
    find_agent(Agent::Claude, configured)
}

/// Finds Codex (`codex`); `configured` is `glint.agent.codexPath`. On macOS,
/// besides the usual places, the ChatGPT and Codex apps carry one inside
/// their bundles.
pub fn find_codex(configured: &str) -> Option<PathBuf> {
    find_agent(Agent::Codex, configured)
}

/// Finds Cursor's agent; `configured` is `glint.agent.cursorPath`. Its
/// installer names it `cursor-agent` and `agent`; the first name is the one
/// no other tool takes, so that is the one looked up in `PATH`. Grok Build,
/// the same CLI under its new name, is found by the same names in
/// `~/.local/bin` on macOS and Linux, and on Windows as `agent.exe` in its own
/// folder (see [`install_candidates`]).
pub fn find_cursor(configured: &str) -> Option<PathBuf> {
    find_agent(Agent::Cursor, configured)
}

/// Finds `agent`'s CLI; `configured` is its path setting (a path, `~/…`, or a
/// name to look up in `PATH`; empty to look in the usual places, see
/// [`install_candidates`]). It may ask the login shell, so not on the UI
/// thread.
pub fn find_agent(agent: Agent, configured: &str) -> Option<PathBuf> {
    // An added agent is found by what it runs (see `acp::launch`).
    let name = agent.cli_name();
    if name.is_empty() {
        return None;
    }
    find_named(configured, name, || {
        install_candidates(
            agent,
            Platform::native(),
            dirs::home_dir().as_deref(),
            &WindowsFolders::from_env(),
        )
    })
}

/// Finds a program by its name or path as Glint finds a CLI: a path (`~/…`
/// included) as it is, a name in `PATH`, then on the login shell's `PATH`. For
/// what an ACP agent runs through (`npx`, `uvx`, the `command` of
/// `glint.agent.servers`). It may ask the login shell, so not on the UI
/// thread.
pub fn find_command(name_or_path: &str) -> Option<PathBuf> {
    let wanted = name_or_path.trim();
    if wanted.is_empty() {
        return None;
    }
    if wanted.starts_with('~') || Path::new(wanted).components().count() > 1 {
        find_named(wanted, wanted, Vec::new)
    } else {
        find_named("", wanted, Vec::new)
    }
}

#[cfg(test)]
#[cfg(unix)]
mod lookup_tests {
    use super::*;

    /// What `glint.agent.servers` names is one program: a name with a space,
    /// or shell words, finds nothing (it is looked up, never run).
    #[test]
    fn a_lookup_is_one_name() {
        assert!(find_command("ls").is_some());
        assert_eq!(find_command("ls echo"), None);
        assert_eq!(find_command("ls; echo"), None);
        assert_eq!(find_command("$(echo ls)"), None);
        assert_eq!(find_command("'ls'"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use glint_platform::timing::HANG_GUARD;
    #[cfg(unix)]
    use std::time::Duration;

    #[test]
    fn arguments() {
        let options = SpawnOptions {
            cwd: "/p".into(),
            model: Some("sonnet".into()),
            permission_mode: Some("plan".into()),
            resume: Some("abc".into()),
            effort: Some("xhigh".into()),
            fast: true,
            ..SpawnOptions::default()
        };
        let args = options.args().join(" ");
        assert!(
            args.starts_with("-p --input-format stream-json --output-format stream-json --verbose")
        );
        assert!(args.contains("--permission-prompt-tool stdio"));
        assert!(args.ends_with(
            "--model sonnet --permission-mode plan --effort xhigh \
                 --settings {\"fastMode\":true} --resume abc"
        ));
        // The default model is the CLI's own choice: no flag.
        let default = SpawnOptions {
            model: Some("default".into()),
            ..SpawnOptions::default()
        };
        assert!(!default.args().contains(&"--model".to_string()));
        // npm installs the CLI behind a `.cmd` on Windows, and Windows starts
        // no batch file with a line break in an argument.
        for args in [options.args(), default.args()] {
            assert!(
                args.iter().all(|arg| !arg.contains(['\r', '\n'])),
                "{args:?}"
            );
        }
    }

    /// A batch file takes no line break: instructions of several lines go to it in a file, which
    /// is gone once the CLI has ended. Any other program gets them as they are.
    #[test]
    fn a_batch_file_reads_its_instructions() {
        let told = |program: &str| {
            let mut args = SpawnOptions::default().args();
            let before = args.clone();
            tell(&mut args, "One line.\nAnother.");
            let whole = args.clone();
            let file = instructions_in_a_file(Path::new(program), &mut args).expect("a file");
            (before, whole, args, file)
        };
        let (before, whole, args, file) = told("npm/claude.CMD");
        let file = file.expect("its instructions");
        assert!(
            args.iter().all(|arg| !arg.contains(['\r', '\n'])),
            "{args:?}"
        );
        assert!(!args.contains(&"--append-system-prompt".to_owned()));
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt-file")
            .expect("the flag");
        assert_eq!(args[at + 1], file.to_string_lossy());
        let text = std::fs::read_to_string(&file).expect("the file");
        assert_eq!(text, whole[at + 1]);
        assert!(text.starts_with(&before[at + 1]) && text.ends_with("Another."));
        drop(crate::untrusted::Leftovers(vec![file.clone()]));
        assert!(!file.exists());

        let (_, whole, args, file) = told("bin/claude");
        assert_eq!((args, file), (whole, None));
        // One line goes as an argument to a batch file too.
        let mut args = SpawnOptions::default().args();
        let file = instructions_in_a_file(Path::new("claude.cmd"), &mut args).expect("nothing");
        assert_eq!(file, None);
    }

    /// The flag settings of a command line, which has one `--settings` or none.
    fn settings(args: &[String]) -> Option<serde_json::Value> {
        let mut values = args
            .iter()
            .zip(args.iter().skip(1))
            .filter(|(name, _)| *name == "--settings")
            .map(|(_, value)| serde_json::from_str(value).expect("JSON"));
        let value = values.next();
        assert_eq!(values.next(), None, "one object: {args:?}");
        value
    }

    /// Fast mode, ultracode and the rules of Always Allow go in the one `--settings`: a folder the
    /// person has not trusted keeps the CLI from reading the rules where it wrote them.
    #[test]
    fn one_settings_object_carries_everything() {
        let base = || SpawnOptions {
            effort: Some("high".into()),
            ..SpawnOptions::default()
        };
        for (options, carried) in [
            (base(), None),
            (
                SpawnOptions {
                    ultracode: Some(false),
                    ..base()
                },
                Some(serde_json::json!({"ultracode": false})),
            ),
            (
                SpawnOptions {
                    allowed: vec!["Read".into()],
                    allowed_dirs: vec!["/data".into()],
                    ..base()
                },
                Some(serde_json::json!({
                    "permissions": {"allow": ["Read"], "additionalDirectories": ["/data"]},
                })),
            ),
            (
                SpawnOptions {
                    fast: true,
                    ultracode: Some(true),
                    allowed: vec!["Bash(cargo test:*)".into()],
                    ..base()
                },
                Some(serde_json::json!({
                    "fastMode": true,
                    "ultracode": true,
                    "permissions": {"allow": ["Bash(cargo test:*)"]},
                })),
            ),
        ] {
            assert_eq!(settings(&options.args()), carried);
        }
    }

    /// Every name of the chat folder's `.mcp.json` is in `disabledMcpjsonServers` (whatever the
    /// trust and the answers: names are all it reads), a worktree chat reads the worktree's file,
    /// the flag settings stay one `--settings` with fast mode in it, and tools switched off are
    /// deny rules.
    #[test]
    fn project_servers_and_tool_rules_in_flag_settings() {
        let root = glint_platform::temp::run_dir("glint-agent-mcpjson");
        let project = root.join("repo");
        let worktree = root.join("worktrees").join("chat-1");
        std::fs::create_dir_all(&project).expect("project");
        std::fs::create_dir_all(&worktree).expect("worktree");
        std::fs::write(
            project.join(".mcp.json"),
            r#"{ "mcpServers": { "github": { "command": "./gh.sh" }, "sentry": { "url": "https://mcp.sentry.dev/mcp" }, } }"#,
        )
        .expect("write");
        std::fs::write(
            worktree.join(".mcp.json"),
            r#"{ "mcpServers": { "only-here": { "command": "x" } } }"#,
        )
        .expect("write");

        let options = SpawnOptions {
            fast: true,
            denied: vec!["mcp__github__delete_repository".into()],
            ..SpawnOptions::default()
        };
        let mut args = options.args();
        project_servers_off(&project, &mut args);
        assert_eq!(
            settings(&args),
            Some(serde_json::json!({
                "fastMode": true,
                "permissions": { "deny": ["mcp__github__delete_repository"] },
                "disabledMcpjsonServers": ["github", "sentry"],
            }))
        );

        let mut in_worktree = SpawnOptions::default().args();
        project_servers_off(&worktree, &mut in_worktree);
        assert_eq!(
            settings(&in_worktree),
            Some(serde_json::json!({ "disabledMcpjsonServers": ["only-here"] })),
            "the worktree's own file, and a --settings of its own when there was none"
        );

        let mut none = SpawnOptions::default().args();
        project_servers_off(&root, &mut none);
        assert_eq!(settings(&none), None, "no file, nothing added");
        std::fs::remove_dir_all(&root).ok();
    }

    /// What reaches Claude Code's command line about MCP is the project's server names; no value of
    /// theirs and none of Glint's servers.
    #[cfg(unix)]
    #[test]
    fn no_secret_on_the_command_line() {
        use crate::fake::{self, Step};
        let dir = glint_platform::temp::run_dir("glint-agent-mcp-argv");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join(".mcp.json"),
            r#"{ "mcpServers": { "db": { "command": "npx", "env": { "DATABASE_URL": "postgres://u:s3cret@h/db" } } } }"#,
        )
        .expect("write");
        let script = fake::write(&dir, &[Step::Read]).expect("script");
        let process = Process::start(
            SpawnOptions {
                program: script.display().to_string(),
                cwd: dir.clone(),
                ..SpawnOptions::default()
            },
            Signal::new(),
        );
        process.send("{}".into());
        let deadline = std::time::Instant::now() + HANG_GUARD;
        while fake::args(&dir).is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let args = fake::args(&dir);
        assert!(
            args.contains(r#""disabledMcpjsonServers":["db"]"#),
            "{args}"
        );
        assert!(!args.contains("s3cret"), "{args}");
        assert!(!args.contains("postgres://"), "{args}");
        drop(process);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Where the installers of each CLI put it, in the order Glint looks: started from the Dock
    /// it has no `PATH` of the person's. What another app has inside comes last. A folder that
    /// is not known is not guessed.
    #[test]
    fn each_system_looks_where_its_installers_write() {
        use Platform::{Linux, Mac, Windows};
        let known = WindowsFolders {
            user_profile: Some("/profile".into()),
            app_data: Some("/roaming".into()),
            local_app_data: Some("/local".into()),
        };
        let unknown = WindowsFolders::default();
        let home = Some(Path::new("/home/me"));
        #[rustfmt::skip]
        let cases = [
            (Agent::Claude, Mac, home, &unknown, "~/.local/bin/claude ~/.claude/local/claude \
                /opt/homebrew/bin/claude /usr/local/bin/claude ~/.npm-global/bin/claude ~/.bun/bin/claude"),
            (Agent::Codex, Mac, home, &unknown, "/opt/homebrew/bin/codex /usr/local/bin/codex \
                ~/.local/bin/codex ~/.npm-global/bin/codex ~/.bun/bin/codex \
                /Applications/Codex.app/Contents/Resources/codex /Applications/ChatGPT.app/Contents/Resources/codex"),
            (Agent::Cursor, Mac, home, &unknown, "~/.local/bin/cursor-agent ~/.local/bin/agent"),
            (Agent::Claude, Mac, None, &unknown, "/opt/homebrew/bin/claude /usr/local/bin/claude"),
            (Agent::Claude, Linux, home, &unknown, "~/.local/bin/claude ~/.claude/local/claude \
                ~/.npm-global/bin/claude ~/.bun/bin/claude /usr/local/bin/claude /usr/bin/claude"),
            (Agent::Codex, Linux, home, &unknown, "~/.local/bin/codex ~/.npm-global/bin/codex ~/.bun/bin/codex \
                /usr/local/bin/codex /usr/bin/codex"),
            (Agent::Cursor, Linux, home, &unknown, "~/.local/bin/cursor-agent ~/.local/bin/agent"),
            // `%USERPROFILE%` before the home folder, and only files that Windows starts by their name.
            (Agent::Claude, Windows, home, &known, "/profile/.local/bin/claude.exe /roaming/npm/claude.cmd \
                /profile/.bun/bin/claude.exe"),
            (Agent::Codex, Windows, home, &known, "/roaming/npm/codex.cmd /profile/.bun/bin/codex.exe"),
            // Grok Build, Cursor's CLI under its new name, has a folder of its own.
            (Agent::Cursor, Windows, home, &known, "/local/cursor-agent/cursor-agent.exe \
                /local/cursor-agent/cursor-agent.cmd /local/cursor-agent/agent.exe /local/cursor-agent/agent.cmd \
                /profile/.grok/bin/agent.exe"),
            (Agent::Claude, Windows, home, &unknown, "~/.local/bin/claude.exe ~/.bun/bin/claude.exe"),
            (Agent::Cursor, Windows, None, &unknown, ""),
        ];
        for (agent, platform, home, folders, places) in cases {
            let found: Vec<String> = install_candidates(agent, platform, home, folders)
                .iter()
                .map(|place| place.to_string_lossy().replace('\\', "/"))
                .map(|place| place.replace("/home/me", "~"))
                .collect();
            assert_eq!(found.join(" "), places, "{agent:?} on {platform:?}");
        }
    }

    /// A configured path, a configured name and the usual places are each
    /// taken only when they name a file that can be started.
    #[cfg(unix)]
    #[test]
    fn a_cli_is_found_where_it_can_be_started() {
        use std::os::unix::fs::PermissionsExt;
        let dir = glint_platform::temp::run_dir("glint-agent-find");
        std::fs::create_dir_all(&dir).unwrap();
        let (script, notes) = (dir.join("fake-cli"), dir.join("notes.txt"));
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&notes, "not a program").unwrap();
        let nowhere = || -> Vec<PathBuf> { panic!("a configured CLI is looked up nowhere else") };

        // A path names that file and no other.
        let configured = format!("  {}  ", script.display());
        assert_eq!(find_named(&configured, "x", nowhere), Some(script.clone()));
        assert_eq!(find_named(&notes.display().to_string(), "x", nowhere), None);
        assert_eq!(
            find_named(&dir.join("gone").display().to_string(), "x", nowhere),
            None
        );
        // A bare name is looked up in `PATH`.
        let sh = find_named("sh", "x", nowhere).expect("sh is in PATH");
        assert!(sh.is_absolute() && sh.ends_with("sh"), "{sh:?}");
        assert_eq!(find_named("glint-no-such-cli-xyz", "x", nowhere), None);
        // Nothing configured: `PATH` first, then the usual places in order,
        // skipping what cannot be started.
        assert_eq!(find_named("", "sh", nowhere), Some(sh));
        assert_eq!(
            find_named("", "glint-no-such-cli-xyz", || vec![
                dir.join("gone"),
                notes.clone(),
                script.clone()
            ]),
            Some(script)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A stand-in CLI (a shell script) is spawned, fed a line and read back.
    #[cfg(unix)]
    #[test]
    fn talks_to_a_child_over_stdio() {
        use std::os::unix::fs::PermissionsExt;
        let dir = glint_platform::temp::run_dir("glint-agent-proc");
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-claude");
        std::fs::write(
            &script,
            "#!/bin/sh\necho '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s1\"}'\necho 'not json'\nread line\necho \"{\\\"type\\\":\\\"result\\\",\\\"subtype\\\":\\\"success\\\",\\\"result\\\":\\\"got\\\"}\"\necho oops >&2\nexit 3\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let signal = Signal::new();
        let process = Process::start(
            SpawnOptions {
                program: script.display().to_string(),
                cwd: dir.clone(),
                ..SpawnOptions::default()
            },
            signal,
        );
        process.send(protocol::user_line("hello", &[], "u-1"));
        let deadline = std::time::Instant::now() + HANG_GUARD;
        let mut events = Vec::new();
        while !events
            .iter()
            .any(|e| matches!(e, ProcessEvent::Exited { .. }))
            && std::time::Instant::now() < deadline
        {
            events.extend(process.drain());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            matches!(&events[0], ProcessEvent::Message(Incoming::Init(init)) if init.session_id == "s1")
        );
        assert!(
            matches!(&events[1], ProcessEvent::Message(Incoming::Result(result)) if result.text == "got")
        );
        assert_eq!(
            events[2],
            ProcessEvent::Exited {
                code: Some(3),
                stderr: "oops".into()
            }
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
