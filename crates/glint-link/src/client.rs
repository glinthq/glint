//! The other Glint's side of a link: connecting to a paired host and asking it to run a
//! program or to read, write and list files.

use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use crate::Error;
use crate::keys::{Identity, PublicKey};
use crate::pairing::PairInfo;
use crate::tls::{self, Channel};
use crate::wire::{FileInfo, Frame, Msg};

/// How long a host may take to answer a connection.
pub const CONNECT: Duration = Duration::from_secs(5);

/// How long a file request may take.
const REQUEST: Duration = Duration::from_secs(120);

/// How often a running program's thread looks for input to send.
const POLL: Duration = Duration::from_millis(20);

/// How long a session's host may say nothing before its link counts as lost ([`Attach::silent`]).
pub const SILENT: Duration = Duration::from_secs(15);

/// In how many parts of that time the host is asked whether it is there.
const ASKED: u32 = 3;

/// This Glint, as it introduces itself to a host.
#[derive(Clone, Debug)]
pub struct Me {
    /// Its key.
    pub identity: Arc<Identity>,
    /// Its name ("Anna's MacBook Pro").
    pub name: String,
    /// Its system: `mac`, `windows` or `linux`.
    pub platform: String,
    /// Its Glint version.
    pub version: String,
}

impl Me {
    /// This Glint named `name`, on this machine's system and version.
    pub fn new(identity: Arc<Identity>, name: impl Into<String>) -> Me {
        Me {
            identity,
            name: name.into(),
            platform: crate::host::platform_name(glint_platform::Platform::native()).into(),
            version: crate::VERSION.into(),
        }
    }

    /// What it tells a host in pairing.
    pub fn info(&self) -> PairInfo {
        PairInfo {
            key: self.identity.public(),
            name: self.name.clone(),
            platform: self.platform.clone(),
            folder: String::new(),
            home: String::new(),
            version: self.version.clone(),
        }
    }

    /// Pairs with the host at `address` using `code` (see [`crate::pairing`]).
    pub fn pair(&self, address: SocketAddr, code: &str) -> Result<PairInfo, Error> {
        crate::pairing::pair(address, code, &self.info())
    }
}

/// What a host said about itself when a link opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    /// Its Glint version.
    pub version: String,
    /// Its name.
    pub name: String,
    /// Its system: `mac`, `windows` or `linux`.
    pub platform: String,
    /// Where its projects go.
    pub folder: String,
    /// Its home folder.
    pub home: String,
}

/// A program to run on the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    /// A name on the host's `PATH`, or its path there.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// The folder it runs in; none: the home folder.
    pub cwd: Option<String>,
    /// The variables it gets.
    pub env: Vec<(String, String)>,
}

/// An open link to a host.
pub struct Session {
    channel: Channel,
    welcome: Welcome,
    address: SocketAddr,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Session({} at {})", self.welcome.name, self.address)
    }
}

/// Whether an I/O error carries a TLS alert from the other side: it refused this Glint.
fn refused(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::UnexpectedEof
        || error.kind() == std::io::ErrorKind::ConnectionReset
        || error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            .is_some_and(|tls| matches!(tls, rustls::Error::AlertReceived(_)))
}

/// Opens a link to the host with key `host` at `address`. Blocking.
pub fn connect(me: &Me, address: SocketAddr, host: PublicKey) -> Result<Session, Error> {
    let socket = TcpStream::connect_timeout(&address, CONNECT)
        .map_err(|error| Error::Unreachable(format!("Nothing answers at {address}: {error}")))?;
    socket.set_nodelay(true).ok();
    let tls = tls::client(&me.identity, host)
        .map_err(|error| Error::Failed(format!("The link could not start: {error}")))?;
    let mut channel = Channel::new(tls, socket).map_err(|error| {
        Error::Unreachable(format!(
            "The machine at {address} is not the paired one: {error}"
        ))
    })?;
    let refuse = |error: std::io::Error| {
        if refused(&error) {
            Error::Refused(format!(
                "The machine at {address} does not know this one any more. Connect by code again."
            ))
        } else {
            Error::Unreachable(format!("The link to {address} broke: {error}"))
        }
    };
    channel
        .send(&Frame::Control(Msg::Hello {
            version: me.version.clone(),
        }))
        .map_err(refuse)?;
    match channel.recv(tls::HANDSHAKE).map_err(refuse)? {
        Some(Frame::Control(Msg::Welcome {
            version,
            name,
            platform,
            folder,
            home,
        })) => Ok(Session {
            channel,
            welcome: Welcome {
                version,
                name,
                platform,
                folder,
                home,
            },
            address,
        }),
        Some(Frame::Control(Msg::VersionsDiffer { version })) => {
            channel.close();
            Err(Error::VersionsDiffer(version))
        }
        Some(other) => Err(Error::Failed(format!(
            "The host answered out of turn: {other:?}"
        ))),
        None => Err(Error::Unreachable(format!(
            "The machine at {address} did not answer."
        ))),
    }
}

impl Session {
    /// What the host said about itself.
    pub fn welcome(&self) -> &Welcome {
        &self.welcome
    }

    /// The address it was reached at.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    fn lost(&self, error: &std::io::Error) -> Error {
        Error::Unreachable(format!("Lost {}: {error}", self.welcome.name))
    }

    fn answer(&mut self) -> Result<Frame, Error> {
        match self.channel.recv(REQUEST) {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => Err(Error::Unreachable(format!(
                "{} stopped answering.",
                self.welcome.name
            ))),
            Err(error) => Err(self.lost(&error)),
        }
    }

    fn ask(&mut self, request: Msg) -> Result<Msg, Error> {
        if let Err(error) = self.channel.send(&Frame::Control(request)) {
            return Err(self.lost(&error));
        }
        match self.answer()? {
            Frame::Control(Msg::Failed { why }) => Err(Error::Failed(why)),
            Frame::Control(msg) => Ok(msg),
            other => Err(Error::Failed(format!(
                "The host answered out of turn: {other:?}"
            ))),
        }
    }

    /// The bytes of the file `path` there; `None` when there is no such file.
    pub fn read_file(&mut self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        match self.ask(Msg::Read { path: path.into() })? {
            Msg::Missing => Ok(None),
            Msg::Done => match self.answer()? {
                Frame::Body(bytes) => Ok(Some(bytes)),
                other => Err(Error::Failed(format!(
                    "The host answered out of turn: {other:?}"
                ))),
            },
            other => Err(Error::Failed(format!("Unexpected answer: {other:?}"))),
        }
    }

    /// Writes `bytes` into the file `path` there, its folders made first.
    pub fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > crate::wire::MAX_FRAME {
            return Err(Error::Failed(format!("{path} is too large to send.")));
        }
        if let Err(error) = self
            .channel
            .send(&Frame::Control(Msg::Write { path: path.into() }))
            .and_then(|()| self.channel.send(&Frame::Body(bytes.to_vec())))
        {
            return Err(self.lost(&error));
        }
        match self.answer()? {
            Frame::Control(Msg::Done) => Ok(()),
            Frame::Control(Msg::Failed { why }) => Err(Error::Failed(why)),
            other => Err(Error::Failed(format!(
                "The host answered out of turn: {other:?}"
            ))),
        }
    }

    /// The files under the folder `path` there, relative to it with `/`, sorted; empty when
    /// there is no such folder.
    pub fn list_files(&mut self, path: &str) -> Result<Vec<String>, Error> {
        Ok(self.stat_files(path)?.into_iter().map(|f| f.name).collect())
    }

    /// [`Session::list_files`] with each file's size and time. For the path of a file: that file
    /// alone.
    pub fn stat_files(&mut self, path: &str) -> Result<Vec<FileInfo>, Error> {
        match self.ask(Msg::List { path: path.into() })? {
            Msg::Files { files } => Ok(files),
            other => Err(Error::Failed(format!("Unexpected answer: {other:?}"))),
        }
    }

    /// Makes the folder `path` there with the folders above it.
    pub fn make_dir(&mut self, path: &str) -> Result<(), Error> {
        self.ask(Msg::MakeDir { path: path.into() }).map(|_| ())
    }

    /// Removes the folder `path` there with what is in it; a missing one is no error.
    pub fn remove_dir(&mut self, path: &str) -> Result<(), Error> {
        self.ask(Msg::RemoveDir { path: path.into() }).map(|_| ())
    }

    /// Whether the folder `path` is there.
    pub fn is_dir(&mut self, path: &str) -> Result<bool, Error> {
        Ok(self.ask(Msg::IsDir { path: path.into() })? == Msg::Done)
    }

    /// Takes up the session `attach.session` there from `attach.from`, or starts it when there is
    /// none and `attach.start`. `None`: there is no such session.
    pub fn attach(mut self, attach: Attach) -> Result<Option<Running>, Error> {
        let session = attach.session.clone();
        let silent = attach.silent;
        match self.ask(Msg::Attach {
            session: attach.session,
            from: attach.from,
            start: attach.start,
            max: attach.max,
            program: attach.run.program,
            args: attach.run.args,
            cwd: attach.run.cwd,
            env: attach.run.env,
        })? {
            Msg::Done => {}
            Msg::Missing => return Ok(None),
            other => return Err(Error::Failed(format!("Unexpected answer: {other:?}"))),
        }
        if let Some(silent) = silent
            && let Err(error) = self.channel.give_up_after(silent)
        {
            return Err(self.lost(&error));
        }
        let (events, receiver) = mpsc::channel();
        let (input, inputs) = mpsc::channel();
        let name = self.welcome.name.clone();
        std::thread::Builder::new()
            .name("glint-link session".into())
            .spawn(move || {
                let session = Some((session.as_str(), silent));
                carry(self.channel, &name, session, &events, &inputs);
            })
            .map_err(|error| Error::Failed(format!("Could not start a thread: {error}")))?;
        Ok(Some(Running {
            events: receiver,
            input,
        }))
    }

    /// This Glint's sessions there.
    pub fn sessions(&mut self) -> Result<Vec<crate::wire::SessionInfo>, Error> {
        match self.ask(Msg::Sessions)? {
            Msg::SessionList { sessions } => Ok(sessions),
            other => Err(Error::Failed(format!("Unexpected answer: {other:?}"))),
        }
    }

    /// Ends the session `id` there if it runs, and removes its log.
    pub fn end_session(&mut self, id: &str) -> Result<(), Error> {
        self.ask(Msg::EndSession {
            session: id.to_string(),
        })
        .map(|_| ())
    }

    /// How busy the host is: one reading now and one every few seconds after, until the
    /// receiver is dropped or the link breaks (then the channel ends).
    pub fn watch(mut self) -> Result<Receiver<crate::wire::Msg>, Error> {
        if let Err(error) = self.channel.send(&Frame::Control(Msg::Watch)) {
            return Err(self.lost(&error));
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("glint-link watch".into())
            .spawn(move || {
                loop {
                    match self.channel.recv(POLL * 10) {
                        Ok(Some(Frame::Control(load @ Msg::Load { .. }))) => {
                            if sender.send(load).is_err() {
                                break;
                            }
                        }
                        // A dropped receiver is seen at the next reading.
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                self.channel.close();
            })
            .map_err(|error| Error::Failed(format!("Could not start a thread: {error}")))?;
        Ok(receiver)
    }

    /// Starts `run` there. The link is the program's from now on: it ends with it.
    pub fn run(mut self, run: Run) -> Result<Running, Error> {
        if let Err(error) = self.channel.send(&Frame::Control(Msg::Run {
            program: run.program,
            args: run.args,
            cwd: run.cwd,
            env: run.env,
        })) {
            return Err(self.lost(&error));
        }
        let (events, receiver) = mpsc::channel();
        let (input, inputs) = mpsc::channel();
        let name = self.welcome.name.clone();
        std::thread::Builder::new()
            .name("glint-link running".into())
            .spawn(move || carry(self.channel, &name, None, &events, &inputs))
            .map_err(|error| Error::Failed(format!("Could not start a thread: {error}")))?;
        Ok(Running {
            events: receiver,
            input,
        })
    }
}

/// After a session's end: once its holder says it has all of it ([`Running::confirm_end`]),
/// the host removes it. A holder that lets go first leaves it there.
fn confirm(channel: &mut Channel, session: &str, inputs: &Receiver<Input>) {
    loop {
        match inputs.recv() {
            Ok(Input::End) => {
                let asked = channel.send(&Frame::Control(Msg::EndSession {
                    session: session.to_string(),
                }));
                if asked.is_ok() {
                    channel.recv(REQUEST).ok();
                }
                return;
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

/// The thread of a running program: its input out, its output in. A session has its id, and how long
/// its host may say nothing.
fn carry(
    mut channel: Channel,
    name: &str,
    session: Option<(&str, Option<Duration>)>,
    events: &Sender<Event>,
    inputs: &Receiver<Input>,
) {
    let silent = session.and_then(|(_, silent)| silent);
    let mut heard = Instant::now();
    let mut asked = heard;
    loop {
        // One word at a time, with a look at what came in between: a program can end before it has
        // taken all it is sent.
        let mut wait = Duration::ZERO;
        let sent = match inputs.try_recv() {
            Ok(Input::Data(bytes)) => channel.send(&Frame::Stdin(bytes)),
            Ok(Input::Close) => channel.send(&Frame::Control(Msg::StdinClosed)),
            Ok(Input::Kill) => channel.send(&Frame::Control(Msg::Kill)),
            // Only after the end of a session, below.
            Ok(Input::End) => Ok(()),
            Err(TryRecvError::Empty) => {
                wait = POLL;
                Ok(())
            }
            // Nobody holds the program any more: closing the link ends it there.
            Err(TryRecvError::Disconnected) => break,
        };
        let sent = sent.and_then(|()| {
            let Some(silent) = silent else {
                return Ok(());
            };
            if heard.elapsed() >= silent {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "it stopped answering",
                ));
            }
            // A host that is heard need not be asked.
            if heard.max(asked).elapsed() >= silent / ASKED {
                asked = Instant::now();
                return channel.send(&Frame::Control(Msg::Ping));
            }
            Ok(())
        });
        let came = sent.and_then(|()| channel.recv(wait));
        if matches!(came, Ok(Some(_))) {
            heard = Instant::now();
        }
        match came {
            Ok(Some(Frame::Stdout(bytes))) => {
                events.send(Event::Stdout(bytes)).ok();
            }
            Ok(Some(Frame::Stderr(bytes))) => {
                events.send(Event::Stderr(bytes)).ok();
            }
            Ok(Some(Frame::Control(Msg::Exited { code }))) => {
                events.send(Event::Exited(code)).ok();
                if let Some((session, _)) = session {
                    confirm(&mut channel, session, inputs);
                }
                break;
            }
            Ok(Some(Frame::Control(Msg::Live))) => {
                events.send(Event::Live).ok();
            }
            Ok(Some(Frame::Control(Msg::Got { input }))) => {
                events.send(Event::Taken(input)).ok();
            }
            Ok(_) => {}
            Err(error) => {
                events
                    .send(Event::Lost(format!("Lost {name}: {error}")))
                    .ok();
                break;
            }
        }
    }
    channel.close();
}

/// What a running program does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// It wrote to stdout.
    Stdout(Vec<u8>),
    /// It wrote to stderr.
    Stderr(Vec<u8>),
    /// It ended, with its exit code (none: killed).
    Exited(Option<i32>),
    /// The link broke: the host is gone, and the program with it (a session's goes on).
    Lost(String),
    /// A session sent all it had kept: what follows is live.
    Live,
    /// How many bytes of input a session has taken since it started, by all links so far: first of
    /// all, and after each piece it is given.
    Taken(u64),
}

/// What [`Session::attach`] asks for: a session's id, where its output was left, and the program to
/// start when there is no such session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attach {
    /// The session's id ([`crate::sessions::valid_id`]).
    pub session: String,
    /// How many bytes of its output (stdout and stderr together) this side already has.
    pub from: u64,
    /// Whether to start `run` when there is no such session.
    pub start: bool,
    /// The most sessions this Glint may keep running there (0: no limit).
    pub max: u32,
    /// The program.
    pub run: Run,
    /// How long the host may say nothing before the link counts as lost: it is asked in between
    /// ([`SILENT`]). `None`: as long as the connection looks open.
    pub silent: Option<Duration>,
}

enum Input {
    Data(Vec<u8>),
    Close,
    Kill,
    End,
}

/// A program running on the host. Dropping it ends the link, which ends the program.
#[derive(Debug)]
pub struct Running {
    events: Receiver<Event>,
    input: Sender<Input>,
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::Data(bytes) => write!(f, "Data({})", bytes.len()),
            Input::Close => write!(f, "Close"),
            Input::Kill => write!(f, "Kill"),
            Input::End => write!(f, "End"),
        }
    }
}

/// A program that ran to its end on the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code (none: killed).
    pub code: Option<i32>,
    /// All it wrote to stdout.
    pub stdout: Vec<u8>,
    /// All it wrote to stderr.
    pub stderr: Vec<u8>,
}

/// The input side of a running program, which another thread can hold.
#[derive(Clone, Debug)]
pub struct Stdin(Sender<Input>);

impl Stdin {
    /// Gives the program `bytes` on stdin.
    pub fn write(&self, bytes: &[u8]) {
        self.0.send(Input::Data(bytes.to_vec())).ok();
    }

    /// Ends its stdin.
    pub fn close(&self) {
        self.0.send(Input::Close).ok();
    }
}

impl Running {
    /// What it does, in order.
    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    /// Its input, for another thread.
    pub fn input(&self) -> Stdin {
        Stdin(self.input.clone())
    }

    /// Gives it `bytes` on stdin.
    pub fn write(&self, bytes: &[u8]) {
        self.input.send(Input::Data(bytes.to_vec())).ok();
    }

    /// Ends its stdin.
    pub fn close_stdin(&self) {
        self.input.send(Input::Close).ok();
    }

    /// Ends it.
    pub fn kill(&self) {
        self.input.send(Input::Kill).ok();
    }

    /// After a session's [`Event::Exited`]: says this side has all of it, and the host
    /// removes it with its log.
    pub fn confirm_end(&self) {
        self.input.send(Input::End).ok();
    }

    /// Gives it `stdin` (then ends its stdin) and waits for it to end with all it wrote.
    pub fn output(self, stdin: &[u8]) -> Result<Ran, Error> {
        if !stdin.is_empty() {
            self.write(stdin);
        }
        self.close_stdin();
        let mut ran = Ran::default();
        loop {
            match self.events.recv() {
                Ok(Event::Stdout(bytes)) => ran.stdout.extend(bytes),
                Ok(Event::Stderr(bytes)) => ran.stderr.extend(bytes),
                Ok(Event::Exited(code)) => {
                    ran.code = code;
                    return Ok(ran);
                }
                Ok(Event::Lost(why)) => return Err(Error::Unreachable(why)),
                Ok(Event::Live | Event::Taken(_)) => {}
                Err(_) => return Err(Error::Unreachable("The link ended.".into())),
            }
        }
    }
}
