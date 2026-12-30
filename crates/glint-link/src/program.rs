//! A program the host runs for a paired Glint, held by its connection ([`crate::host`]) or by its
//! session ([`crate::sessions`]).
//!
//! The holder asks for its news, passes them on, and looks in between whether the program is to end:
//! the other Glint says so (Stop), the host does (Disconnect), or the link is lost. So nothing here
//! waits for the program, which may write without a pause, leave its input unread, or close its
//! output and go on. It ends when its holder lets go of it, with what it started. What a program that
//! ended by itself left behind goes on, as it does after a command in a terminal.

use std::io::{self, Read, Write as _};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use glint_platform::process::Spawn as _;

/// How many pieces of its output wait for the holder at most, and how many the holder gets at a
/// time. A program that writes faster than they are passed on waits, as it does in a terminal.
const PIECES: usize = 64;

/// How often the holder looks for news when there are none.
const LOOK: Duration = Duration::from_millis(20);

/// How long a program's streams are read on after it was told to end. Something it started that left
/// its group, as a daemon does, can hold them open for ever.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// A piece of what a program wrote.
pub(crate) enum Output {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
}

/// What a program did since its holder asked the last time.
pub(crate) enum News {
    /// It wrote this, and maybe more: ask again after a look at the rest.
    Wrote(Vec<Output>),
    /// Nothing. Ask again in that time.
    Nothing(Duration),
    /// It ended, with its exit code (none: killed). What it wrote was given before.
    Ended(Option<i32>),
}

/// A running program.
pub(crate) struct Program {
    child: Child,
    /// What it writes: closed when both its streams are over.
    output: Receiver<Output>,
    /// Whether nothing more is read from it.
    silent: bool,
    /// What it is given to read, until its stdin is closed.
    input: Option<Sender<Vec<u8>>>,
    /// How long the next look waits once it is silent.
    pause: Duration,
    /// When it was told to end.
    killed: Option<Instant>,
    ended: bool,
}

impl Program {
    /// Starts the program of `command`.
    pub(crate) fn start(command: &mut Command) -> io::Result<Program> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        in_own_group(command);
        let mut child = command.spawn_alone()?;
        let (to, output) = mpsc::sync_channel(PIECES);
        if let Some(stdout) = child.stdout.take() {
            pump(stdout, to.clone(), Output::Stdout);
        }
        if let Some(stderr) = child.stderr.take() {
            pump(stderr, to, Output::Stderr);
        }
        let input = child.stdin.take().map(feeder);
        Ok(Program {
            child,
            output,
            silent: false,
            input,
            pause: Duration::from_millis(1),
            killed: None,
            ended: false,
        })
    }

    /// What it did since the last time.
    pub(crate) fn news(&mut self) -> News {
        let mut pieces = Vec::new();
        while pieces.len() < PIECES && !self.silent {
            match self.output.try_recv() {
                Ok(piece) => pieces.push(piece),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.silent = true,
            }
        }
        self.silent |= self.killed.is_some_and(|at| at.elapsed() >= LAST_WORDS);
        if !pieces.is_empty() {
            return News::Wrote(pieces);
        }
        if !self.silent {
            return News::Nothing(LOOK);
        }
        match self.child.try_wait() {
            // A program ends right after its streams as a rule. One that closed them goes on.
            Ok(None) => {
                let pause = self.pause;
                self.pause = (pause * 2).min(LOOK);
                News::Nothing(pause)
            }
            status => {
                self.ended = true;
                News::Ended(status.ok().flatten().and_then(|status| status.code()))
            }
        }
    }

    /// Gives it `bytes` on stdin.
    pub(crate) fn feed(&self, bytes: Vec<u8>) {
        if let Some(input) = &self.input {
            input.send(bytes).ok();
        }
    }

    /// Ends its stdin, after what it was given.
    pub(crate) fn close_input(&mut self) {
        self.input = None;
    }

    /// Ends it with what it started. Its last news still come.
    pub(crate) fn kill(&mut self) {
        // Its process id is another program's sooner or later once it has ended.
        if self.killed.is_none() && !self.ended {
            glint_platform::process::end_group(self.child.id(), true);
            self.child.kill().ok();
            self.killed = Some(Instant::now());
        }
    }
}

impl Drop for Program {
    /// Nobody holds it any more: it ends, and is gone after this. A host that stops counts on that.
    fn drop(&mut self) {
        if !self.ended {
            self.kill();
            // One that this user may not kill (`sudo`) finds its streams closed. Nobody reads them
            // any more: it would wait for that for ever.
            self.input = None;
            self.output = mpsc::channel().1;
            self.child.wait().ok();
        }
    }
}

/// Reads one of a program's streams on a thread of its own.
fn pump(
    mut from: impl Read + Send + 'static,
    to: SyncSender<Output>,
    piece: fn(Vec<u8>) -> Output,
) {
    let spawned = std::thread::Builder::new()
        .name("glint-link pipe".into())
        .spawn(move || {
            let mut buffer = [0u8; 16 * 1024];
            loop {
                match from.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if to.send(piece(buffer[..read].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    if let Err(error) = spawned {
        log::warn!("link: could not read a program's output: {error}");
    }
}

/// Writes a program's stdin on a thread of its own: a program that does not read it must not hold
/// up its output.
fn feeder(mut stdin: ChildStdin) -> Sender<Vec<u8>> {
    let (input, inputs) = mpsc::channel::<Vec<u8>>();
    let spawned = std::thread::Builder::new()
        .name("glint-link stdin".into())
        .spawn(move || {
            while let Ok(bytes) = inputs.recv() {
                if stdin
                    .write_all(&bytes)
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
    if let Err(error) = spawned {
        log::warn!("link: could not feed a program: {error}");
    }
    input
}

/// On macOS and Linux a program leads a process group of its own, so that what it started ends with
/// it: killing `sh` alone leaves the program that it runs. Windows ends the whole tree.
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
