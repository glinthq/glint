//! Sessions: programs a host runs for a paired Glint that go on when the connection goes.
//!
//! A program started by [`Msg::Run`](crate::wire::Msg::Run) belongs to its connection and
//! ends with it. One started by [`Msg::Attach`](crate::wire::Msg::Attach) belongs to the
//! host: a thread of its own (the *keeper*) owns the process, writes all it prints to a log
//! file, and gives it what a connection sends. A connection only reads that log, from the
//! byte the other Glint already has, and goes on reading as it grows; when the connection
//! drops, the program does not notice. Its stdin stays open with nothing coming, so an agent
//! that asks for permission waits for an answer.
//!
//! The log is a list of entries, each one byte for the stream (stdout or stderr), a `u32`
//! big-endian length and the bytes. An offset counts the bytes of the streams only, in the
//! order they came, so the other side counts what it got the same way and a replay starts
//! inside an entry when it has to.
//!
//! A session is removed, with its log, when the other Glint says it has the whole of it
//! ([`Sessions::end`]), when that Glint is forgotten, or when the host stops.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::keys::PublicKey;
use crate::program::{News, Output, Program};
use crate::tls::Channel;
use crate::wire::{Frame, Msg, SessionInfo};

/// How large a session's log may grow before the session is ended: 200 MB.
pub const LOG_LIMIT: u64 = 200 * 1000 * 1000;

/// How often a waiting reader looks again.
const POLL: Duration = Duration::from_millis(20);

/// How many entries of a log a reader sends before it looks whether it is to end.
const ENTRIES: usize = 64;

const STDOUT: u8 = 1;
const STDERR: u8 = 2;

/// Why a host did not start a session. The other Glint gets its text.
#[derive(Debug, thiserror::Error)]
enum StartError {
    /// The Glint asking already has as many running as it may.
    #[error("{host} already runs {max} agents for this machine.")]
    TooMany { host: String, max: u32 },
    /// The folder of the logs could not be made.
    #[error("Could not make {}: {source}", path.display())]
    Folder { path: PathBuf, source: io::Error },
    /// The log could not be made.
    #[error("Could not write {}: {source}", path.display())]
    Log { path: PathBuf, source: io::Error },
    /// The program did not start.
    #[error("{program}: {source}")]
    Program { program: String, source: io::Error },
    /// Its keeper's thread did not start.
    #[error("Could not start a thread: {0}")]
    Thread(#[source] io::Error),
}

/// What a connection asks a session's keeper to do.
enum Control {
    Stdin(Vec<u8>),
    CloseStdin,
    Kill,
}

/// What the keeper has written so far.
#[derive(Clone, Copy, Debug, Default)]
struct Written {
    /// Bytes of the log file, entries' heads included.
    file: u64,
    /// Bytes of output (the offsets the other side counts).
    output: u64,
    /// The exit code once it ended: `Some(None)` when it was killed.
    exited: Option<Option<i32>>,
}

/// What a session was given on stdin.
#[derive(Clone, Copy, Debug, Default)]
struct Given {
    /// How many bytes, by all connections so far.
    bytes: u64,
    /// The number of the connection that carries it now. An older one's words may still be on their
    /// way when the other Glint has connected again and says them anew: they do not count any more.
    connection: u64,
}

/// One session.
struct Session {
    id: String,
    key: PublicKey,
    program: String,
    log: PathBuf,
    written: Mutex<Written>,
    given: Mutex<Given>,
    control: Mutex<Option<Sender<Control>>>,
    /// Set when the session is removed: its keeper kills the program.
    gone: AtomicBool,
}

impl Session {
    fn written(&self) -> Written {
        *lock(&self.written)
    }

    fn send(&self, control: Control) {
        if let Some(sender) = lock(&self.control).as_ref() {
            sender.send(control).ok();
        }
    }

    /// Makes a new connection the one that carries the session: its number, and how many bytes of
    /// input came before it.
    fn take_over(&self) -> Given {
        let mut given = lock(&self.given);
        given.connection += 1;
        *given
    }

    /// Gives the program `bytes` from connection number `connection`: how many it has now, or `None`
    /// when another connection carries the session by now.
    fn give(&self, connection: u64, bytes: Vec<u8>) -> Option<u64> {
        let mut given = lock(&self.given);
        if given.connection != connection {
            return None;
        }
        given.bytes += bytes.len() as u64;
        self.send(Control::Stdin(bytes));
        Some(given.bytes)
    }

    fn info(&self) -> SessionInfo {
        let written = self.written();
        SessionInfo {
            id: self.id.clone(),
            program: self.program.clone(),
            exited: written.exited,
            logged: written.output,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What starting a session needs to know.
pub(crate) struct Start<'a> {
    /// The program, as [`Msg::Run`] names it.
    pub(crate) program: &'a str,
    /// Its arguments.
    pub(crate) args: &'a [String],
    /// Its folder, already resolved.
    pub(crate) cwd: PathBuf,
    /// The variables it gets.
    pub(crate) env: &'a [(String, String)],
    /// The `PATH` it runs with, if not Glint's own.
    pub(crate) login_path: Option<&'a std::ffi::OsStr>,
}

/// The sessions of a host.
pub(crate) struct Sessions {
    dir: PathBuf,
    limit: u64,
    host: String,
    all: Mutex<HashMap<(PublicKey, String), Arc<Session>>>,
    /// Every keeper holds it too while its program runs, also after the session is removed.
    keepers: Arc<()>,
}

/// Whether `id` can name a session (and its log file).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

impl Sessions {
    /// Sessions whose logs go under `dir`, each ended when its log passes `limit` bytes, on
    /// the host named `host`.
    pub(crate) fn new(dir: PathBuf, limit: u64, host: String) -> Sessions {
        Sessions {
            dir,
            limit,
            host,
            all: Mutex::new(HashMap::new()),
            keepers: Arc::new(()),
        }
    }

    /// The sessions of the Glint with `key`.
    pub(crate) fn list(&self, key: PublicKey) -> Vec<SessionInfo> {
        let mut sessions: Vec<SessionInfo> = lock(&self.all)
            .values()
            .filter(|session| session.key == key)
            .map(|session| session.info())
            .collect();
        sessions.sort_by(|a, b| a.id.cmp(&b.id));
        sessions
    }

    /// The programs running in sessions: each one's Glint and the program's name.
    pub(crate) fn running(&self) -> Vec<(PublicKey, String)> {
        lock(&self.all)
            .values()
            .filter(|session| session.written().exited.is_none())
            .map(|session| (session.key, session.program.clone()))
            .collect()
    }

    fn find(&self, key: PublicKey, id: &str) -> Option<Arc<Session>> {
        lock(&self.all).get(&(key, id.to_string())).cloned()
    }

    /// Ends the session `id` of `key` if it runs, and removes it and its log.
    pub(crate) fn end(&self, key: PublicKey, id: &str) {
        let session = lock(&self.all).remove(&(key, id.to_string()));
        if let Some(session) = session {
            remove(&session);
        }
    }

    /// Ends and removes every session of `key` (Disconnect).
    pub(crate) fn end_all_of(&self, key: PublicKey) {
        let gone: Vec<Arc<Session>> = {
            let mut all = lock(&self.all);
            let ids: Vec<_> = all.keys().filter(|(k, _)| *k == key).cloned().collect();
            ids.into_iter().filter_map(|id| all.remove(&id)).collect()
        };
        for session in gone {
            remove(&session);
        }
        std::fs::remove_dir_all(self.dir.join(folder_of(key))).ok();
    }

    /// Ends and removes every session (the host stops).
    pub(crate) fn end_all(&self) {
        let gone: Vec<Arc<Session>> = lock(&self.all).drain().map(|(_, s)| s).collect();
        for session in gone {
            remove(&session);
        }
    }

    /// Whether no program runs any more, not even one of a session that was removed.
    pub(crate) fn are_quiet(&self) -> bool {
        Arc::strong_count(&self.keepers) == 1
    }

    /// Starts a session `id` for `key`: refused when `key` already has `max` running.
    fn start(
        &self,
        key: PublicKey,
        id: &str,
        max: u32,
        start: &Start<'_>,
    ) -> Result<Arc<Session>, StartError> {
        if max > 0 {
            let running = lock(&self.all)
                .values()
                .filter(|session| session.key == key && session.written().exited.is_none())
                .count();
            if running >= max as usize {
                return Err(StartError::TooMany {
                    host: self.host.clone(),
                    max,
                });
            }
        }
        let folder = self.dir.join(folder_of(key));
        std::fs::create_dir_all(&folder).map_err(|source| StartError::Folder {
            path: folder.clone(),
            source,
        })?;
        let log = folder.join(format!("{id}.log"));
        let file = File::create(&log).map_err(|source| StartError::Log {
            path: log.clone(),
            source,
        })?;
        let session = Arc::new(Session {
            id: id.to_string(),
            key,
            program: crate::host::program_name(start.program),
            log,
            written: Mutex::new(Written::default()),
            given: Mutex::new(Given::default()),
            control: Mutex::new(None),
            gone: AtomicBool::new(false),
        });
        let Some(path) = crate::host::find_program(start.program, &start.cwd, start.login_path)
        else {
            // As a shell says it: the program is not there, code 127.
            let mut keeper = Keeper::new(Arc::clone(&session), file, self.limit, self.host.clone());
            keeper.append(
                STDERR,
                format!("{}: command not found\n", start.program).as_bytes(),
            );
            keeper.exit(Some(127));
            lock(&self.all).insert((key, id.to_string()), Arc::clone(&session));
            return Ok(session);
        };
        let mut command = glint_platform::command(&path);
        if let Some(login_path) = start.login_path {
            command.env("PATH", login_path);
        }
        command
            .args(start.args)
            .current_dir(&start.cwd)
            .envs(start.env.iter().map(|(name, value)| (name, value)));
        let program = Program::start(&mut command).map_err(|source| StartError::Program {
            program: start.program.to_string(),
            source,
        })?;
        let (control, controls) = mpsc::channel();
        *lock(&session.control) = Some(control);
        let keeper = Keeper::new(Arc::clone(&session), file, self.limit, self.host.clone());
        let running = Arc::clone(&self.keepers);
        std::thread::Builder::new()
            .name("glint-link session".into())
            .spawn(move || {
                keeper.keep(program, &controls);
                drop(running);
            })
            .map_err(StartError::Thread)?;
        lock(&self.all).insert((key, id.to_string()), Arc::clone(&session));
        Ok(session)
    }

    /// Serves [`Msg::Attach`] on `channel`: starts or finds the session and carries it until
    /// it ends (then `Ok`, and the connection takes its next request) or the connection
    /// goes (an error; the session goes on).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn attach(
        &self,
        channel: &mut Channel,
        key: PublicKey,
        id: &str,
        from: u64,
        start: bool,
        max: u32,
        starting: Start<'_>,
        end: &AtomicBool,
    ) -> io::Result<()> {
        if !valid_id(id) {
            return channel.send(&Frame::Control(Msg::Failed {
                why: format!("Not a session id: {id:?}"),
            }));
        }
        let session = match self.find(key, id) {
            Some(session) => session,
            None if !start => return channel.send(&Frame::Control(Msg::Missing)),
            None => match self.start(key, id, max, &starting) {
                Ok(session) => session,
                Err(error) => {
                    return channel.send(&Frame::Control(Msg::Failed {
                        why: error.to_string(),
                    }));
                }
            },
        };
        let carried = channel
            .send(&Frame::Control(Msg::Done))
            .and_then(|()| read_along(&session, channel, from, end));
        // Disconnect may have ended this Glint's sessions just before this one was there.
        if end.load(Ordering::SeqCst) {
            self.end(key, id);
        }
        carried
    }
}

/// The log folder of the Glint with `key`.
fn folder_of(key: PublicKey) -> String {
    key.to_hex().chars().take(16).collect()
}

fn remove(session: &Session) {
    session.gone.store(true, Ordering::SeqCst);
    session.send(Control::Kill);
    lock(&session.control).take();
    std::fs::remove_file(&session.log).ok();
}

/// Sends `session`'s output from `from` on, then what comes, until it ends or the
/// connection goes; passes on what the connection sends.
fn read_along(
    session: &Session,
    channel: &mut Channel,
    from: u64,
    end: &AtomicBool,
) -> io::Result<()> {
    let given = session.take_over();
    channel.send(&Frame::Control(Msg::Got { input: given.bytes }))?;
    let mut file = File::open(&session.log)?;
    // Where the reader is, in the file and in the output.
    let mut at_file = 0u64;
    let mut at_output = 0u64;
    // What was there when it came: the rest is live, however fast the program goes on.
    let kept = session.written().file;
    let mut live = false;
    loop {
        let written = session.written();
        let mut idle = true;
        for _ in 0..ENTRIES {
            if at_file >= written.file {
                break;
            }
            file.seek(SeekFrom::Start(at_file))?;
            let mut head = [0u8; 5];
            file.read_exact(&mut head)?;
            let length = u64::from(u32::from_be_bytes([head[1], head[2], head[3], head[4]]));
            let mut bytes = vec![0u8; usize::try_from(length).unwrap_or(usize::MAX)];
            file.read_exact(&mut bytes)?;
            at_file += 5 + length;
            let skip = from.saturating_sub(at_output).min(length);
            at_output += length;
            if skip < length {
                let part = bytes.split_off(usize::try_from(skip).unwrap_or(0));
                channel.send(&match head[0] {
                    STDERR => Frame::Stderr(part),
                    _ => Frame::Stdout(part),
                })?;
            }
            idle = false;
        }
        if !live && at_file >= kept {
            channel.send(&Frame::Control(Msg::Live))?;
            live = true;
        }
        if let Some(code) = written.exited
            && at_file >= written.file
        {
            return channel.send(&Frame::Control(Msg::Exited { code }));
        }
        if end.load(Ordering::SeqCst) || session.gone.load(Ordering::SeqCst) {
            return Err(io::Error::other("the link was ended"));
        }
        match channel.recv(if idle { POLL } else { Duration::ZERO })? {
            Some(Frame::Stdin(bytes)) => {
                let Some(input) = session.give(given.connection, bytes) else {
                    return Err(io::Error::other("another connection carries the session"));
                };
                channel.send(&Frame::Control(Msg::Got { input }))?;
            }
            Some(Frame::Control(Msg::Ping)) => {
                let input = lock(&session.given).bytes;
                channel.send(&Frame::Control(Msg::Got { input }))?;
            }
            Some(Frame::Control(Msg::StdinClosed)) => session.send(Control::CloseStdin),
            Some(Frame::Control(Msg::Kill)) => session.send(Control::Kill),
            _ => {}
        }
    }
}

/// A log's limit as people say it: "200 MB".
pub fn size_text(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{} MB", bytes / 1_000_000)
    } else {
        format!("{bytes} bytes")
    }
}

/// Owns a session's program and writes its log.
struct Keeper {
    session: Arc<Session>,
    file: File,
    limit: u64,
    host: String,
    /// Set once the log passed its limit and the program was told to end.
    over: bool,
}

impl Keeper {
    fn new(session: Arc<Session>, file: File, limit: u64, host: String) -> Keeper {
        Keeper {
            session,
            file,
            limit,
            host,
            over: false,
        }
    }

    /// Adds an entry to the log; past the limit, says why the session ends instead.
    fn append(&mut self, stream: u8, bytes: &[u8]) {
        if self.over || bytes.is_empty() {
            return;
        }
        let mut entry = Vec::with_capacity(bytes.len() + 5);
        entry.push(stream);
        entry.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
        entry.extend_from_slice(bytes);
        if let Err(error) = self.file.write_all(&entry).and_then(|()| self.file.flush()) {
            log::warn!("link: could not keep a session's output: {error}");
            return;
        }
        let file = {
            let mut written = lock(&self.session.written);
            written.file += entry.len() as u64;
            written.output += bytes.len() as u64;
            written.file
        };
        if file > self.limit {
            let note = format!(
                "Stopped on {}: the log passed {} while you were away.\n",
                self.host,
                size_text(self.limit)
            );
            let mut entry = vec![STDERR];
            entry.extend_from_slice(&u32::try_from(note.len()).unwrap_or(0).to_be_bytes());
            entry.extend_from_slice(note.as_bytes());
            if self
                .file
                .write_all(&entry)
                .and_then(|()| self.file.flush())
                .is_ok()
            {
                let mut written = lock(&self.session.written);
                written.file += entry.len() as u64;
                written.output += note.len() as u64;
            }
            self.over = true;
        }
    }

    fn exit(&mut self, code: Option<i32>) {
        lock(&self.session.written).exited = Some(code);
    }

    fn keep(mut self, mut program: Program, controls: &Receiver<Control>) {
        let code = loop {
            let wait = match program.news() {
                News::Wrote(pieces) => {
                    for piece in pieces {
                        match piece {
                            Output::Stdout(bytes) => self.append(STDOUT, &bytes),
                            Output::Stderr(bytes) => self.append(STDERR, &bytes),
                        }
                    }
                    Duration::ZERO
                }
                News::Nothing(wait) => wait,
                News::Ended(code) => break code,
            };
            if self.over || self.session.gone.load(Ordering::SeqCst) {
                program.kill();
            }
            match controls.recv_timeout(wait) {
                Ok(Control::Stdin(bytes)) => program.feed(bytes),
                Ok(Control::CloseStdin) => program.close_input(),
                Ok(Control::Kill) => program.kill(),
                Err(RecvTimeoutError::Timeout) => {}
                // Nobody can send any more (the session was removed): only its end is waited for.
                Err(RecvTimeoutError::Disconnected) => std::thread::sleep(wait),
            }
        };
        self.exit(code);
        if self.session.gone.load(Ordering::SeqCst) {
            std::fs::remove_file(&self.session.log).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an older connection still brings after the other Glint has connected again is not given
    /// to the program a second time.
    #[test]
    fn an_older_connections_words_do_not_count() {
        let (control, controls) = mpsc::channel();
        let session = Session {
            id: "chat".into(),
            key: crate::keys::Identity::generate().expect("a key").public(),
            program: "agent".into(),
            log: PathBuf::new(),
            written: Mutex::new(Written::default()),
            given: Mutex::new(Given::default()),
            control: Mutex::new(Some(control)),
            gone: AtomicBool::new(false),
        };
        let first = session.take_over();
        assert_eq!(session.give(first.connection, b"one".to_vec()), Some(3));
        let second = session.take_over();
        assert_eq!(second.bytes, 3);
        assert_eq!(session.give(first.connection, b"two".to_vec()), None);
        assert_eq!(session.give(second.connection, b"two".to_vec()), Some(6));
        let given: Vec<Vec<u8>> = controls
            .try_iter()
            .map(|control| match control {
                Control::Stdin(bytes) => bytes,
                Control::CloseStdin | Control::Kill => panic!("only input was given"),
            })
            .collect();
        assert_eq!(given, [b"one", b"two"]);
    }

    /// A session whose program writes faster than its link carries goes live once the other side
    /// has what was there when it came.
    #[test]
    fn a_session_that_never_rests_goes_live() {
        const KEPT: usize = 1000;
        let (mut here, mut there) = crate::tls::tests::link();
        let folder = glint_platform::temp::run_dir("glint-link-live");
        std::fs::create_dir_all(&folder).expect("the folder");
        let log = folder.join("chat.log");
        let file = File::create(&log).expect("the log");
        let session = Arc::new(Session {
            id: "chat".into(),
            key: there.peer().expect("the other side's key"),
            program: "busy".into(),
            log,
            written: Mutex::new(Written::default()),
            given: Mutex::new(Given::default()),
            control: Mutex::new(None),
            gone: AtomicBool::new(false),
        });
        let mut keeper = Keeper::new(Arc::clone(&session), file, LOG_LIMIT, "PC".into());
        let piece = [7; 16 * 1024];
        for _ in 0..KEPT {
            keeper.append(STDOUT, &piece);
        }
        let end = AtomicBool::new(false);
        let (came, last) = std::thread::scope(|scope| {
            scope.spawn(|| read_along(&session, &mut there, 0, &end).expect_err("ended"));
            let mut next = || here.recv(glint_platform::timing::HANG_GUARD);
            let first = next();
            assert!(
                matches!(first, Ok(Some(Frame::Control(Msg::Got { input: 0 })))),
                "{first:?}"
            );
            let mut last = next();
            // The reader has seen by now how much there is.
            scope.spawn(|| {
                while !end.load(Ordering::SeqCst) {
                    keeper.append(STDOUT, &piece);
                }
            });
            let mut came = 0;
            while matches!(last, Ok(Some(Frame::Stdout(_)))) && came < KEPT + ENTRIES {
                came += 1;
                last = next();
            }
            end.store(true, Ordering::SeqCst);
            (came, last)
        });
        std::fs::remove_dir_all(&folder).ok();
        let live = matches!(last, Ok(Some(Frame::Control(Msg::Live))));
        assert!(live, "not live after {came} pieces");
        assert!(came >= KEPT, "live after {came} pieces");
    }
}
