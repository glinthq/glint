//! What a running instance holds: its resources, its memory limiter, the call it is in
//! and how much of that call's time it has used.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use wasmtime::UpdateDeadline;
use wasmtime::component::ResourceTable;

use crate::clock::TICK;
use crate::limits::{MemoryLimiter, Stopping};
use crate::{ExtensionInfo, HostInner, Level};

/// What every instance of one extension shares, from its first call to Glint's end.
pub(crate) struct Context {
    pub(crate) host: Arc<HostInner>,
    pub(crate) info: ExtensionInfo,
    /// The folders its downloads were given in, as `download` returned them: a
    /// `command` hook may run a program inside one.
    pub(crate) downloads: Mutex<Vec<PathBuf>>,
}

impl Context {
    pub(crate) fn log(&self, level: Level, message: &str) {
        self.host.services.log(&self.info.id, level, message);
    }

    /// Refuses a host call: the extension's log says so, and the caller returns
    /// `message` (or nothing) to the extension.
    pub(crate) fn refuse(&self, message: &str) {
        self.log(Level::Warning, message);
    }

    pub(crate) fn remember_download(&self, folder: PathBuf) {
        let mut downloads = self
            .downloads
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !downloads.contains(&folder) {
            downloads.push(folder);
        }
    }

    pub(crate) fn download_folders(&self) -> Vec<PathBuf> {
        self.downloads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// What kind of call an instance is in: it decides what the host functions allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Instantiating: the component's own start-up code.
    Start,
    /// A language-server hook.
    Hook,
    /// A command.
    Command,
    /// A projection of the data the person allowed for one panel.
    Panel,
    /// Drawing a file's picture.
    Draw,
    /// An edit of an editable view after its first picture.
    Edit,
    /// A pointer that moves over an editable view.
    Move,
}

/// The call an instance is in, and its time.
struct Call {
    kind: Kind,
    /// The clock's ticks when it began.
    start: u64,
    /// Ticks spent waiting for the person or a download.
    uncounted: u64,
    /// Ticks of its own running it may use.
    budget: u64,
}

/// A line of output on its way to the log.
#[derive(Default)]
pub(crate) struct LineBuffer {
    bytes: Vec<u8>,
}

/// A line longer than this goes to the log in parts.
const LONGEST_LINE: usize = 16 * 1024;

/// The data of a running instance's store.
pub(crate) struct State {
    pub(crate) context: Arc<Context>,
    pub(crate) table: ResourceTable,
    pub(crate) limiter: MemoryLimiter,
    pub(crate) stdout: LineBuffer,
    pub(crate) stderr: LineBuffer,
    /// The origin of the guest's monotonic clock.
    pub(crate) started: Instant,
    /// The documents the running command was given or edited, as the app spells them: it
    /// may edit these.
    pub(crate) documents: Vec<PathBuf>,
    /// The project's files the running command read, spelled with the project's folder as
    /// the app gave it, each with a mark of its text: it may edit these too.
    pub(crate) files: HashMap<PathBuf, u64>,
    /// Belongs to the instance, so losing the instance forgets every tab at once.
    pub(crate) sessions: HashMap<u64, String>,
    call: Call,
}

impl State {
    pub(crate) fn new(context: Arc<Context>) -> Self {
        let memory = context.host.limits.memory;
        Self {
            context,
            table: ResourceTable::new(),
            limiter: MemoryLimiter::new(memory),
            stdout: LineBuffer::default(),
            stderr: LineBuffer::default(),
            started: Instant::now(),
            documents: Vec::new(),
            files: HashMap::new(),
            sessions: HashMap::new(),
            call: Call {
                kind: Kind::Start,
                start: 0,
                uncounted: 0,
                budget: 1,
            },
        }
    }

    /// Starts a call of `kind` that may run for `budget` ticks. What the call before it was
    /// given is not this one's.
    pub(crate) fn begin(&mut self, kind: Kind, budget: u64) {
        self.documents.clear();
        self.files.clear();
        self.call = Call {
            kind,
            start: self.context.host.clock.now(),
            uncounted: 0,
            budget,
        };
    }

    pub(crate) fn kind(&self) -> Kind {
        self.call.kind
    }

    fn used(&self) -> u64 {
        self.context
            .host
            .clock
            .now()
            .saturating_sub(self.call.start)
            .saturating_sub(self.call.uncounted)
    }

    /// What wasmtime does when the epoch reaches the instance's deadline: the call
    /// goes on until its own running has used its budget, and is stopped then. After
    /// a wait for the person or a download, the deadline is set afresh from what is
    /// left.
    pub(crate) fn deadline(&self) -> wasmtime::Result<UpdateDeadline> {
        let used = self.used();
        if used >= self.call.budget {
            return Err(wasmtime::Error::new(Stopping::Time));
        }
        Ok(UpdateDeadline::Continue(self.call.budget - used))
    }

    /// The time left of the call's budget.
    pub(crate) fn time_left(&self) -> Duration {
        let ticks = self.call.budget.saturating_sub(self.used());
        TICK.saturating_mul(u32::try_from(ticks).unwrap_or(u32::MAX))
    }

    /// Runs `wait` (a wait for the person or for a download) without counting its
    /// time against the call, and without the clock ticking for it.
    pub(crate) fn uncounted<T>(&mut self, wait: impl FnOnce(&Context) -> T) -> T {
        let clock = &self.context.host.clock;
        let before = clock.now();
        let result = {
            let _paused = clock.paused();
            wait(&self.context)
        };
        let waited = clock.now().saturating_sub(before);
        self.call.uncounted = self.call.uncounted.saturating_add(waited);
        result
    }

    /// Sends what is left of the output to the log, at the end of a call.
    pub(crate) fn flush_output(&mut self) {
        let context = self.context.clone();
        self.stdout.flush(&context, Level::Info);
        self.stderr.flush(&context, Level::Warning);
    }
}

impl LineBuffer {
    /// Adds output, and sends each whole line to the log.
    pub(crate) fn write(&mut self, context: &Context, level: Level, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        while let Some(end) = self.bytes.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.bytes.drain(..=end).collect();
            send(context, level, &line[..line.len() - 1]);
        }
        while self.bytes.len() > LONGEST_LINE {
            let part: Vec<u8> = self.bytes.drain(..LONGEST_LINE).collect();
            send(context, level, &part);
        }
    }

    fn flush(&mut self, context: &Context, level: Level) {
        if !self.bytes.is_empty() {
            let rest = std::mem::take(&mut self.bytes);
            send(context, level, &rest);
        }
    }
}

fn send(context: &Context, level: Level, line: &[u8]) {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    context.log(level, &String::from_utf8_lossy(line));
}
