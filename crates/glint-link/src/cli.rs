//! The link helper: `glint --link-exec …` runs one request on a paired host and ends, the way `ssh`
//! runs one command. What a program there writes comes out on its stdout and stderr, its stdin goes
//! there, and the helper ends with the program's exit code; a host it cannot reach ends it with
//! 255, as `ssh` does, and a host with another Glint version with 254. So the code for machines
//! over SSH, which starts `ssh` as a program and reads its streams, carries a link unchanged.
//!
//! ```text
//! glint --link-exec --state <dir> --to <host key> [--at <address>]… [--port <n>] <request>
//! request: run [--session <id> [--max <n>]] [--cwd <folder>] [--env NAME=value]…
//!              -- <program> [<arg>…]
//!          read <path> | write <path> (bytes on stdin) | list <path>
//!          stat <path> (each file as JSON, with its size and time)
//!          mkdir <path> | rmdir <path> | isdir <path> (3: not there) | home
//!          sessions | endsession <id> | load
//! ```
//!
//! `run --session` runs the program in a session that outlives the helper: when the link breaks the
//! helper connects again and takes the output up where it stopped, and a helper started again with
//! the same id (Glint was closed) does the same. What it already wrote is kept in
//! `sessions/<id>.json` of the state folder, with when the link was lost and when it came back
//! ([`SessionState`]). Glint's chats set variables of the helper's own: with
//! [`LINK_NOTES`] it says between the program's lines where the session is, with
//! [`LINK_RESUME_AT`] it takes a session up from the place Glint names, and with [`LINK_ENDS`] it
//! ends the session when Glint does. `sessions` prints this Glint's sessions there, `load` one
//! reading of how busy the host is, each as JSON.
//!
//! `--state` is the link's folder: this Glint's key, and `hosts.json`, where each host was
//! last reached (tried first next time).

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::net::SocketAddr;
use std::num::ParseIntError;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use glint_platform::remote::{LINK_ENDS, LINK_NOTES, LINK_RESUME_AT, LinkNote};

use crate::client::{Event, Me, Run, Stdin};
use crate::keys::{Identity, PublicKey};
use crate::{DEFAULT_PORT, Error};

/// The first argument that makes Glint the link helper.
pub const FLAG: &str = "--link-exec";

/// The exit code for a host that could not be reached or refused this Glint (as `ssh`'s).
pub const UNREACHABLE: i32 = 255;

/// The exit code for a host that runs another version of Glint.
pub const VERSIONS_DIFFER: i32 = 254;

/// The exit code for a file or folder that is not there (`read`, `isdir`).
pub const MISSING: i32 = 3;

/// The file of the link's folder that remembers where each host was last reached.
pub const HOSTS_FILE: &str = "hosts.json";

/// The request of a helper run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Run a program.
    Run(Run),
    /// Print a file's bytes.
    Read(String),
    /// Write stdin into a file.
    Write(String),
    /// Print the files under a folder, a line each.
    List(String),
    /// Print the files under a folder with their sizes and times.
    Stat(String),
    /// Make a folder.
    MakeDir(String),
    /// Remove a folder.
    RemoveDir(String),
    /// Whether a folder is there.
    IsDir(String),
    /// Print the home folder.
    Home,
    /// Runs a program in a session that outlives the helper.
    Session {
        /// The session's id.
        id: String,
        /// The most sessions this Glint may keep running there (0: no limit).
        max: u32,
        /// The program.
        run: Run,
    },
    /// Prints this Glint's sessions there as JSON.
    Sessions,
    /// Ends a session there and removes its log.
    EndSession(String),
    /// Prints one reading of the host's load as JSON.
    Load,
}

/// A helper run's arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// The link's folder.
    pub state: PathBuf,
    /// The host's key.
    pub to: PublicKey,
    /// Addresses to try first.
    pub at: Vec<SocketAddr>,
    /// The port of hosts found by Tailscale.
    pub port: u16,
    /// What to do there.
    pub request: Request,
}

/// The helper's arguments for `request` (without [`FLAG`]): what a caller passes.
pub fn args(state: &Path, to: &str, at: &[String], request: &Request) -> Vec<OsString> {
    let mut out: Vec<OsString> = vec![
        FLAG.into(),
        "--state".into(),
        state.as_os_str().to_owned(),
        "--to".into(),
        to.into(),
    ];
    for address in at {
        out.push("--at".into());
        out.push(address.into());
    }
    let path_op = |name: &str, path: &str| -> Vec<OsString> { vec![name.into(), path.into()] };
    match request {
        Request::Run(run) | Request::Session { run, .. } => {
            out.push("run".into());
            if let Request::Session { id, max, .. } = request {
                out.push("--session".into());
                out.push(id.into());
                out.push("--max".into());
                out.push(max.to_string().into());
            }
            if let Some(cwd) = &run.cwd {
                out.push("--cwd".into());
                out.push(cwd.into());
            }
            for (name, value) in &run.env {
                out.push("--env".into());
                out.push(format!("{name}={value}").into());
            }
            out.push("--".into());
            out.push(run.program.clone().into());
            out.extend(run.args.iter().map(OsString::from));
        }
        Request::Read(path) => out.extend(path_op("read", path)),
        Request::Write(path) => out.extend(path_op("write", path)),
        Request::List(path) => out.extend(path_op("list", path)),
        Request::Stat(path) => out.extend(path_op("stat", path)),
        Request::MakeDir(path) => out.extend(path_op("mkdir", path)),
        Request::RemoveDir(path) => out.extend(path_op("rmdir", path)),
        Request::IsDir(path) => out.extend(path_op("isdir", path)),
        Request::Home => out.push("home".into()),
        Request::Sessions => out.push("sessions".into()),
        Request::EndSession(id) => out.extend(path_op("endsession", id)),
        Request::Load => out.push("load".into()),
    }
    out
}

/// What is wrong with the helper's arguments.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ArgsError {
    /// They end before a request.
    #[error("no request")]
    NoRequest,
    /// An option without its value.
    #[error("{0} needs a value")]
    NoValue(String),
    /// A request on a path without the path.
    #[error("{0} needs a path")]
    NoPath(String),
    /// `--to` is not a public key.
    #[error("not a key: {0}")]
    Key(String),
    /// `--port` is not a port.
    #[error("not a port: {text}")]
    Port {
        /// What was given.
        text: String,
        /// Why it is not one.
        #[source]
        source: ParseIntError,
    },
    /// `--max` is not a number.
    #[error("not a number: {text}")]
    Max {
        /// What was given.
        text: String,
        /// Why it is not one.
        #[source]
        source: ParseIntError,
    },
    /// `--session` is not a session's id.
    #[error("not a session id: {0}")]
    SessionId(String),
    /// An option `run` does not know.
    #[error("run does not take {0}")]
    RunOption(String),
    /// `run` without the `--` before its program.
    #[error("run needs -- and a program")]
    RunSeparator,
    /// `run` with nothing after `--`.
    #[error("run needs a program")]
    RunProgram,
    /// Not a request the helper knows.
    #[error("not a request: {0}")]
    Request(String),
    /// `--state` is missing.
    #[error("--state is needed")]
    NoState,
    /// `--to` is missing.
    #[error("--to is needed")]
    NoHost,
}

/// Reads the helper's arguments (after [`FLAG`]).
pub fn parse(args: &[String]) -> Result<Args, ArgsError> {
    let mut state = None;
    let mut to = None;
    let mut at = Vec::new();
    let mut port = DEFAULT_PORT;
    let mut rest = args.iter();
    let op = loop {
        let Some(arg) = rest.next() else {
            return Err(ArgsError::NoRequest);
        };
        let mut value = || {
            rest.next()
                .cloned()
                .ok_or_else(|| ArgsError::NoValue(arg.clone()))
        };
        match arg.as_str() {
            "--state" => state = Some(PathBuf::from(value()?)),
            "--to" => {
                let key = value()?;
                to = Some(PublicKey::from_hex(&key).ok_or(ArgsError::Key(key))?);
            }
            "--at" => {
                let address = value()?;
                // An address that does not parse (an old entry) is only not tried.
                if let Ok(address) = address.parse() {
                    at.push(address);
                }
            }
            "--port" => {
                let text = value()?;
                port = text
                    .parse()
                    .map_err(|source| ArgsError::Port { text, source })?;
            }
            op => break op.to_string(),
        }
    };
    let rest: Vec<String> = rest.cloned().collect();
    let path = |rest: &[String]| -> Result<String, ArgsError> {
        rest.first()
            .cloned()
            .ok_or_else(|| ArgsError::NoPath(op.clone()))
    };
    let request = match op.as_str() {
        "run" => {
            let mut run = Run::default();
            let mut session = None;
            let mut max = 0;
            let mut words = rest.into_iter();
            loop {
                match words.next().as_deref() {
                    Some("--session") => session = words.next(),
                    Some("--max") => {
                        let text = words.next().unwrap_or_default();
                        max = text
                            .parse()
                            .map_err(|source| ArgsError::Max { text, source })?;
                    }
                    Some("--cwd") => run.cwd = words.next(),
                    Some("--env") => {
                        let pair = words.next().unwrap_or_default();
                        let (name, value) = pair.split_once('=').unwrap_or((pair.as_str(), ""));
                        run.env.push((name.to_string(), value.to_string()));
                    }
                    Some("--") => break,
                    Some(other) => return Err(ArgsError::RunOption(other.to_string())),
                    None => return Err(ArgsError::RunSeparator),
                }
            }
            run.program = words.next().ok_or(ArgsError::RunProgram)?;
            run.args = words.collect();
            match session {
                Some(id) if crate::sessions::valid_id(&id) => Request::Session { id, max, run },
                Some(id) => return Err(ArgsError::SessionId(id)),
                None => Request::Run(run),
            }
        }
        "read" => Request::Read(path(&rest)?),
        "write" => Request::Write(path(&rest)?),
        "list" => Request::List(path(&rest)?),
        "stat" => Request::Stat(path(&rest)?),
        "mkdir" => Request::MakeDir(path(&rest)?),
        "rmdir" => Request::RemoveDir(path(&rest)?),
        "isdir" => Request::IsDir(path(&rest)?),
        "home" => Request::Home,
        "sessions" => Request::Sessions,
        "endsession" => Request::EndSession(path(&rest)?),
        "load" => Request::Load,
        other => return Err(ArgsError::Request(other.to_string())),
    };
    Ok(Args {
        state: state.ok_or(ArgsError::NoState)?,
        to: to.ok_or(ArgsError::NoHost)?,
        at,
        port,
        request,
    })
}

/// Runs the helper when the arguments ask for it: its exit code; `None` for another run of
/// the program. The first argument is the program itself.
pub fn main_if_asked(args: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let args: Vec<String> = args
        .into_iter()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if args.first().map(String::as_str) != Some(FLAG) {
        return None;
    }
    Some(match parse(&args[1..]) {
        Ok(args) => exec(&args),
        Err(error) => {
            eprintln!("glint --link-exec: {error}");
            2
        }
    })
}

/// Where each host was last reached, by its key.
fn read_hosts(state: &Path) -> HashMap<String, Vec<String>> {
    std::fs::read_to_string(state.join(HOSTS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Remembers that the host `key` answered at `address`.
fn remember(state: &Path, key: PublicKey, address: SocketAddr) {
    let mut hosts = read_hosts(state);
    let entry = hosts.entry(key.to_hex()).or_default();
    let address = address.to_string();
    if entry.first() == Some(&address) {
        return;
    }
    entry.retain(|known| *known != address);
    entry.insert(0, address);
    entry.truncate(4);
    let written = serde_json::to_string_pretty(&hosts)
        .map_err(std::io::Error::other)
        .and_then(|text| {
            // Another helper may write at the same time: each writes a whole file of its own
            // and moves it in place.
            let staged = state.join(format!("{HOSTS_FILE}.{}", std::process::id()));
            std::fs::write(&staged, text)?;
            std::fs::rename(&staged, state.join(HOSTS_FILE))
        });
    if let Err(error) = written {
        log::debug!("link: could not remember where the host was: {error}");
    }
}

fn fail(error: &Error) -> i32 {
    match error {
        // Only the version: the caller words it (`remote::Error::VersionsDiffer`).
        Error::VersionsDiffer(theirs) => eprintln!("{theirs}"),
        other => eprintln!("{other}"),
    }
    match error {
        Error::VersionsDiffer(_) => VERSIONS_DIFFER,
        Error::Failed(_) => 1,
        _ => UNREACHABLE,
    }
}

/// Runs one request and gives the exit code.
pub fn exec(args: &Args) -> i32 {
    let identity = match Identity::load_or_create(&args.state) {
        Ok(identity) => Arc::new(identity),
        Err(error) => {
            eprintln!("Glint's link key could not be read: {error}");
            return UNREACHABLE;
        }
    };
    let me = Me::new(identity, "");
    // Where it was last reached comes first, then the addresses the settings name.
    let mut remembered: Vec<SocketAddr> = read_hosts(&args.state)
        .remove(&args.to.to_hex())
        .unwrap_or_default()
        .iter()
        .filter_map(|address| address.parse().ok())
        .collect();
    for address in &args.at {
        if !remembered.contains(address) {
            remembered.push(*address);
        }
    }
    let tailscale = crate::find::tailscale_program();
    let mut session =
        match crate::find::locate(&me, args.to, &remembered, args.port, tailscale.as_deref()) {
            Ok(session) => session,
            Err(error) => {
                // A chat waits for its machine.
                if let (Request::Session { id, max, run }, Error::Unreachable(_)) =
                    (&args.request, &error)
                    && says_notes()
                {
                    return session_there(args, &me, None, id, *max, run.clone());
                }
                return fail(&error);
            }
        };
    remember(&args.state, args.to, session.address());
    let mut stdout = std::io::stdout();
    let done = match &args.request {
        Request::Run(run) => return run_there(session, run.clone()),
        Request::Session { id, max, run } => {
            return session_there(args, &me, Some(session), id, *max, run.clone());
        }
        Request::Sessions => session.sessions().and_then(|sessions| {
            let text = serde_json::to_string(&sessions).unwrap_or_default();
            writeln!(stdout, "{text}").map_err(output_error)
        }),
        Request::EndSession(id) => session.end_session(id).inspect(|()| {
            forget_session(&args.state, id);
        }),
        Request::Load => match session.watch().map(|readings| readings.recv()) {
            Ok(Ok(reading)) => {
                let text = serde_json::to_string(&reading).unwrap_or_default();
                writeln!(stdout, "{text}").map_err(output_error)
            }
            Ok(Err(_)) => Err(Error::Unreachable("The host stopped answering.".into())),
            Err(error) => Err(error),
        },
        Request::Read(path) => match session.read_file(path) {
            Ok(Some(bytes)) => stdout.write_all(&bytes).map_err(output_error),
            Ok(None) => return MISSING,
            Err(error) => Err(error),
        },
        Request::Write(path) => {
            let mut bytes = Vec::new();
            match std::io::stdin().read_to_end(&mut bytes) {
                Ok(_) => session.write_file(path, &bytes),
                Err(error) => Err(Error::Failed(format!("Could not read the file: {error}"))),
            }
        }
        Request::List(path) => session.list_files(path).and_then(|files| {
            files
                .iter()
                .try_for_each(|file| writeln!(stdout, "{file}"))
                .map_err(output_error)
        }),
        Request::Stat(path) => session.stat_files(path).and_then(|files| {
            files
                .iter()
                .map(|file| serde_json::to_string(file).unwrap_or_default())
                .try_for_each(|file| writeln!(stdout, "{file}"))
                .map_err(output_error)
        }),
        Request::MakeDir(path) => session.make_dir(path),
        Request::RemoveDir(path) => session.remove_dir(path),
        Request::IsDir(path) => match session.is_dir(path) {
            Ok(true) => Ok(()),
            Ok(false) => return MISSING,
            Err(error) => Err(error),
        },
        Request::Home => {
            let home = session.welcome().home.clone();
            writeln!(stdout, "{home}").map_err(output_error)
        }
    };
    stdout.flush().ok();
    match done {
        Ok(()) => 0,
        Err(error) => fail(&error),
    }
}

fn output_error(error: std::io::Error) -> Error {
    Error::Failed(format!("Could not write the output: {error}"))
}

/// Runs `run` there with this process's streams: stdin goes there, stdout and stderr come
/// back, and the program's exit code is the helper's.
fn run_there(session: crate::client::Session, run: Run) -> i32 {
    let running = match session.run(run) {
        Ok(running) => running,
        Err(error) => return fail(&error),
    };
    // Stdin is read by a thread of its own; its end ends the program's stdin.
    let input = running.input();
    let spawned = std::thread::Builder::new()
        .name("glint-link stdin".into())
        .spawn(move || {
            let mut stdin = std::io::stdin();
            let mut buffer = [0u8; 16 * 1024];
            loop {
                match stdin.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => input.write(&buffer[..read]),
                }
            }
            input.close();
        });
    if let Err(error) = spawned {
        eprintln!("Could not read stdin: {error}");
        running.close_stdin();
    }
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    loop {
        match running.events().recv() {
            Ok(Event::Stdout(bytes)) => {
                // A reader that went away (the chat closed) ends the program too.
                if stdout
                    .write_all(&bytes)
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    running.kill();
                }
            }
            Ok(Event::Stderr(bytes)) => {
                stderr.write_all(&bytes).and_then(|()| stderr.flush()).ok();
            }
            Ok(Event::Exited(code)) => return code.unwrap_or(1),
            Ok(Event::Lost(why)) => {
                eprintln!("{why}");
                return UNREACHABLE;
            }
            Ok(Event::Live | Event::Taken(_)) => {}
            Err(_) => return UNREACHABLE,
        }
    }
}

/// What a helper keeps of a session between its runs, in `sessions/<id>.json` of the state folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionState {
    /// How many bytes of its output this side wrote out: where it takes up again.
    pub from: u64,
    /// When the link to it was last lost (seconds since 1970), while it ran.
    #[serde(default)]
    pub away_since: Option<u64>,
    /// When the link came back after that and all that was kept was sent.
    #[serde(default)]
    pub back_at: Option<u64>,
}

/// The file a helper keeps session `id` in.
pub fn session_file(state: &Path, id: &str) -> PathBuf {
    state.join("sessions").join(format!("{id}.json"))
}

/// Record what the receiving window actually processed. A write to its pipe
/// can succeed even after the window stopped pumping events.
pub fn confirm_output(state: &Path, id: &str, through: u64) -> std::io::Result<()> {
    if !crate::sessions::valid_id(id) {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    let file = session_file(state, id).with_extension("seen");
    let staged = file.with_extension("seen.new");
    std::fs::write(&staged, through.to_string())?;
    std::fs::rename(staged, file)
}

/// What the helper kept of session `id`, if anything.
pub fn read_session(state: &Path, id: &str) -> Option<SessionState> {
    std::fs::read_to_string(session_file(state, id))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

fn write_session(state: &Path, id: &str, session: &SessionState) {
    let file = session_file(state, id);
    let written = serde_json::to_string(session)
        .map_err(std::io::Error::other)
        .and_then(|text| {
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let staged = file.with_extension("json.new");
            std::fs::write(&staged, text)?;
            std::fs::rename(&staged, &file)
        });
    if let Err(error) = written {
        log::debug!("link: could not keep where the session was: {error}");
    }
}

/// Removes what a helper kept of session `id`: it is over.
fn forget_session(state: &Path, id: &str) {
    let file = session_file(state, id);
    std::fs::remove_file(file.with_extension("seen")).ok();
    std::fs::remove_file(file).ok();
}

/// Whether Glint asked this helper for [`LinkNote`]s.
fn says_notes() -> bool {
    std::env::var_os(LINK_NOTES).is_some()
}

/// The input of a session across its links. A link that dies quietly takes what was written into it
/// along, so everything is kept until the host says it has it, and what it does not have is sent
/// again over the next link.
#[derive(Default)]
struct Held {
    /// Where input goes now: none while the link is down, or the host has not said yet what it has.
    to: Option<Stdin>,
    /// What the host has not said it has.
    pending: Vec<u8>,
    /// How many bytes the host had when `pending` began, once it has said so.
    base: Option<u64>,
    /// Whether this helper's stdin has ended.
    ended: bool,
}

impl Held {
    fn write(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        if let Some(to) = &self.to {
            to.write(bytes);
        }
    }

    fn end(&mut self) {
        self.ended = true;
        if let Some(to) = &self.to {
            to.close();
        }
    }

    /// The host has `input` bytes by now. `link` is where input goes: when that is a new link, it
    /// gets what the host does not have.
    fn taken(&mut self, input: u64, link: impl FnOnce() -> Stdin) {
        let since = input.saturating_sub(self.base.unwrap_or(input));
        let has = usize::try_from(since).unwrap_or(usize::MAX);
        self.pending.drain(..has.min(self.pending.len()));
        self.base = Some(input);
        if self.to.is_some() {
            return;
        }
        let to = link();
        for piece in self.pending.chunks(PIECE) {
            to.write(piece);
        }
        if self.ended {
            to.close();
        }
        self.to = Some(to);
    }
}

fn lock(held: &Mutex<Held>) -> MutexGuard<'_, Held> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How much input goes in one frame.
const PIECE: usize = 16 * 1024;

/// Reads this process's stdin into `held` until it ends. With `notes` its end means that the Glint
/// that started the helper is gone, closed or crashed: the agent there must not take that for the
/// end of its work, so the helper lets go of the session and ends, once it did what `last` asks.
fn read_input(held: &Mutex<Held>, notes: bool, last: Option<&Args>) {
    let mut stdin = std::io::stdin();
    let mut buffer = [0u8; PIECE];
    loop {
        match stdin.read(&mut buffer) {
            Ok(0) | Err(_) if notes => {
                if let Some(last) = last {
                    exec(last);
                }
                std::process::exit(UNREACHABLE)
            }
            Ok(0) | Err(_) => {
                lock(held).end();
                break;
            }
            Ok(read) => lock(held).write(&buffer[..read]),
        }
    }
}

/// This helper's stdout, and what it says there about the link.
struct Out {
    stdout: std::io::Stdout,
    /// Whether it says [`LinkNote`]s.
    notes: bool,
    /// With notes, a line the program has not ended yet: it waits here for its end, however long the
    /// link is down in the middle of it, so a note is always a line of its own.
    half: Vec<u8>,
}

impl Out {
    fn note(&mut self, note: LinkNote) -> std::io::Result<()> {
        if !self.notes {
            return Ok(());
        }
        writeln!(self.stdout, "{note}")?;
        self.stdout.flush()
    }

    /// Writes what the program wrote to stdout, up to `at` bytes of its output.
    fn write(&mut self, bytes: &[u8], at: u64) -> std::io::Result<()> {
        if self.notes {
            let lines = bytes
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |at| at + 1);
            let (lines, half) = bytes.split_at(lines);
            if !lines.is_empty() {
                self.stdout.write_all(&self.half)?;
                self.stdout.write_all(lines)?;
                self.half.clear();
                self.note(LinkNote::At(at - half.len() as u64))?;
            }
            self.half.extend_from_slice(half);
        } else {
            self.stdout.write_all(bytes)?;
        }
        self.stdout.flush()
    }

    /// The program wrote to stderr, up to `at` bytes of its output: that is a place too, unless the
    /// line that waits here would be behind it.
    fn passed(&mut self, at: u64) -> std::io::Result<()> {
        if self.half.is_empty() {
            self.note(LinkNote::At(at))
        } else {
            Ok(())
        }
    }

    /// The program ended: what it left without a line's end goes out too.
    fn finish(&mut self) -> std::io::Result<()> {
        self.stdout.write_all(&std::mem::take(&mut self.half))?;
        self.stdout.flush()
    }
}

/// How long the helper waits before it tries a lost host again, at most.
const RETRY_AT_MOST: Duration = Duration::from_secs(10);

/// Runs `run` in session `id` there, or takes it up again, and carries it to its end through
/// any number of broken links. `first` is the link that is there already.
fn session_there(
    args: &Args,
    me: &Me,
    first: Option<crate::client::Session>,
    id: &str,
    max: u32,
    run: Run,
) -> i32 {
    let kept = read_session(&args.state, id);
    let mut state = kept.clone().unwrap_or_default();
    // A session this helper has words of is only taken up, never started anew: its output
    // would not be the one counted.
    let mut start = kept.is_none() || state.from == 0;
    // Only a new blank task chat asks for unconfirmed output. Reconnecting
    // the same helper still starts at the last byte delivered to its pipe.
    let mut take_up = std::env::var_os("GLINT_LINK_RESUME_UNSEEN").is_some();
    if take_up {
        state.from = std::fs::read_to_string(session_file(&args.state, id).with_extension("seen"))
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            .min(state.from);
    }
    // A chat keeps the place itself, with what it made of the output up to there.
    if let Some(at) = std::env::var(LINK_RESUME_AT)
        .ok()
        .and_then(|at| at.parse().ok())
    {
        state.from = at;
        take_up = true;
    }
    if take_up {
        start = false;
    }
    let notes = says_notes();
    let mut session = first;
    let mut found = session.is_some();
    let input: Arc<Mutex<Held>> = Arc::default();
    {
        let input = Arc::clone(&input);
        let last = std::env::var_os(LINK_ENDS).map(|_| Args {
            request: Request::EndSession(id.to_string()),
            ..args.clone()
        });
        let spawned = std::thread::Builder::new()
            .name("glint-link stdin".into())
            .spawn(move || read_input(&input, notes, last.as_ref()));
        if let Err(error) = spawned {
            eprintln!("Could not read stdin: {error}");
        }
    }
    let mut stdout = Out {
        stdout: std::io::stdout(),
        notes,
        half: Vec::new(),
    };
    let mut stderr = std::io::stderr();
    let mut wait = Duration::from_secs(1);
    let mut away = false;
    loop {
        // The machine did not answer when the helper started: it is asked again after a while.
        let connected = if std::mem::replace(&mut found, true) {
            match session.take() {
                Some(session) => Ok(session),
                None => locate_again(args, me),
            }
        } else {
            Err(Error::Unreachable("The machine did not answer.".into()))
        };
        let attached = connected.and_then(|session| {
            session.attach(crate::client::Attach {
                session: id.to_string(),
                from: state.from,
                start,
                max,
                run: run.clone(),
                silent: Some(crate::client::SILENT),
            })
        });
        let running = match attached {
            Ok(Some(running)) => running,
            Ok(None) if start => {
                eprintln!("The session {id} could not start.");
                return 1;
            }
            Ok(None) if !take_up && kept.is_some() && state.away_since.is_none() => {
                // Words of a session the host no longer has (it was restarted): start anew.
                state = SessionState::default();
                start = true;
                continue;
            }
            Ok(None) => {
                stdout.note(LinkNote::Gone).ok();
                eprintln!("The agent's session there ended while this machine was away.");
                forget_session(&args.state, id);
                return UNREACHABLE;
            }
            Err(Error::Unreachable(why)) => {
                log::debug!("link: the host is away: {why}");
                if state.away_since.is_none() {
                    state.away_since = Some(crate::now_secs());
                    state.back_at = None;
                    write_session(&args.state, id, &state);
                }
                if !std::mem::replace(&mut away, true) && stdout.note(LinkNote::Away).is_err() {
                    return UNREACHABLE;
                }
                std::thread::sleep(wait);
                wait = (wait * 2).min(RETRY_AT_MOST);
                continue;
            }
            Err(error) => return fail(&error),
        };
        start = false;
        wait = Duration::from_secs(1);
        if stdout.note(LinkNote::On).is_err() {
            return UNREACHABLE;
        }
        let lost = loop {
            match running.events().recv() {
                Ok(Event::Stdout(bytes)) => {
                    state.from += bytes.len() as u64;
                    if stdout.write(&bytes, state.from).is_err() {
                        // Whoever read it is gone: the session goes on for the next one.
                        return UNREACHABLE;
                    }
                    write_session(&args.state, id, &state);
                }
                Ok(Event::Stderr(bytes)) => {
                    stderr.write_all(&bytes).and_then(|()| stderr.flush()).ok();
                    state.from += bytes.len() as u64;
                    if stdout.passed(state.from).is_err() {
                        return UNREACHABLE;
                    }
                    write_session(&args.state, id, &state);
                }
                Ok(Event::Live) => {
                    if state.away_since.is_some() && state.back_at.is_none() {
                        state.back_at = Some(crate::now_secs());
                        write_session(&args.state, id, &state);
                    }
                }
                Ok(Event::Taken(bytes)) => {
                    lock(&input).taken(bytes, || running.input());
                    if stdout.note(LinkNote::Took(bytes)).is_err() {
                        return UNREACHABLE;
                    }
                }
                Ok(Event::Exited(code)) => {
                    stdout.finish().ok();
                    running.confirm_end();
                    // Lets the confirmation go before the helper ends.
                    drop(running);
                    forget_session(&args.state, id);
                    std::thread::sleep(Duration::from_millis(100));
                    return code.unwrap_or(1);
                }
                Ok(Event::Lost(why)) => break why,
                Err(_) => break "The link ended.".to_string(),
            }
        };
        log::debug!("link: {lost}");
        lock(&input).to = None;
        state.away_since = Some(crate::now_secs());
        state.back_at = None;
        write_session(&args.state, id, &state);
        away = true;
        if stdout.note(LinkNote::Away).is_err() {
            return UNREACHABLE;
        }
    }
}

/// The host again, the way [`exec`] finds it.
fn locate_again(args: &Args, me: &Me) -> Result<crate::client::Session, Error> {
    let mut addresses: Vec<SocketAddr> = read_hosts(&args.state)
        .remove(&args.to.to_hex())
        .unwrap_or_default()
        .iter()
        .filter_map(|address| address.parse().ok())
        .collect();
    for address in &args.at {
        if !addresses.contains(address) {
            addresses.push(*address);
        }
    }
    let tailscale = crate::find::tailscale_program();
    let session = crate::find::locate(me, args.to, &addresses, args.port, tailscale.as_deref())?;
    remember(&args.state, args.to, session.address());
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Glint passes is what the helper reads.
    #[test]
    fn arguments_go_through() {
        let key = Identity::generate().expect("key").public();
        let run = Run {
            program: "claude".into(),
            args: vec!["-p".into(), "--".into(), "a b".into()],
            cwd: Some("C:\\work\\glint".into()),
            env: vec![("CLAUDE_CONFIG_DIR".into(), "C:\\p=1".into())],
        };
        let session = Request::Session {
            id: "chat-1".into(),
            max: 2,
            run: run.clone(),
        };
        let requests = [
            Request::Run(run),
            session,
            Request::Read("~/a b.txt".into()),
            Request::Write("task.md".into()),
            Request::List("tasks".into()),
            Request::MakeDir("made".into()),
            Request::RemoveDir("gone".into()),
            Request::IsDir("there".into()),
            Request::Home,
            Request::Sessions,
            Request::EndSession("chat-1".into()),
            Request::Load,
        ];
        for request in requests {
            let at = ["100.64.0.7:47107".into()];
            let written = args(Path::new("/state"), &key.to_hex(), &at, &request);
            let words: Vec<String> = written
                .iter()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let read = Args {
                state: "/state".into(),
                to: key,
                at: vec!["100.64.0.7:47107".parse().expect("an address")],
                port: DEFAULT_PORT,
                request,
            };
            assert_eq!(parse(&words), Ok(read), "{words:?}");
        }
    }

    /// The kinds of wrong arguments are told apart, and a number keeps why it is not one.
    #[test]
    fn wrong_arguments_say_which_and_why() {
        let refused = |words: &str| {
            let words: Vec<String> = words.split_whitespace().map(str::to_string).collect();
            parse(&words).expect_err("refused")
        };
        // 64 bytes, as a key has, with letters of two that no pair of digits ends between.
        let not_digits = format!("a{}a", "é".repeat(31));
        #[rustfmt::skip]
        let cases = [
            ("", "no request"),
            ("--to", "--to needs a value"),
            ("--to zz home", "not a key: zz"),
            (&format!("--to {not_digits} home"), &format!("not a key: {not_digits}")),
            ("--port 70000 home", "not a port: 70000"),
            ("home", "--state is needed"),
            ("--state /state home", "--to is needed"),
            ("read", "read needs a path"),
            ("run --max many -- git", "not a number: many"),
            ("run --session ../chat -- git", "not a session id: ../chat"),
            ("run --shell -- git", "run does not take --shell"),
            ("run git", "run does not take git"),
            ("run", "run needs -- and a program"),
            ("run --", "run needs a program"),
            ("dance", "not a request: dance"),
        ];
        for (words, says) in cases {
            assert_eq!(refused(words).to_string(), says, "{words}");
        }
        let port = refused("--port 70000 home");
        let ArgsError::Port { source, .. } = port else {
            panic!("{port:?}");
        };
        assert_eq!(*source.kind(), std::num::IntErrorKind::PosOverflow);
    }
}
