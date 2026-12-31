//! The host: a Glint that lets the Glints paired with it run programs and keep files on its
//! machine, as the signed-in user, in place of `sshd`.
//!
//! It listens on one TCP port. A connection that starts with [`crate::pairing::MAGIC`] is a
//! pairing; one that starts with a TLS record is a link, which the handshake refuses unless
//! the other side holds a key paired with this host. A link then says its Glint version
//! ([`Msg::Hello`]); a different one is told the host's and ends. After that each request is
//! answered in turn: files are read and written with `std::fs`, and a program is started
//! through [`glint_platform::process::Spawn`] with its streams carried as frames until it
//! ends, is killed, or the connection goes (which kills it too).
//!
//! The Glints paired with the host are kept in `clients.json` of its folder, beside its own
//! key. [`Host::disconnect`] forgets one and ends its connections and programs at once.

use std::collections::HashMap;
use std::io::{self, Write as _};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::keys::{Identity, PublicKey};
use crate::pairing::{self, Codes, PairInfo};
use crate::program::{News, Output, Program};
use crate::tls::{self, Channel};
use crate::wire::{FileInfo, Frame, Msg};

/// The file of the host's folder that lists the Glints paired with it.
pub const CLIENTS_FILE: &str = "clients.json";

/// What the host reads its time from: [`Instant::now`], or a test's clock.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// How often a connection that waits looks whether it was ended.
const POLL: Duration = Duration::from_millis(20);

/// How long a host that stops waits for its programs to end.
const LAST_PROGRAMS: Duration = Duration::from_secs(2);

/// How a host runs.
#[derive(Clone)]
pub struct HostConfig {
    /// Its folder: its key and the Glints paired with it.
    pub dir: PathBuf,
    /// The address it listens on: every interface unless a test says otherwise.
    pub bind: IpAddr,
    /// Its port (`glint.host.port`); 0: any free one (tests).
    pub port: u16,
    /// Its name, as the other Glint shows it ("Home PC").
    pub name: String,
    /// Where projects go there (`glint.host.folder`), as this machine writes paths.
    pub folder: String,
    /// Its system: `mac`, `windows` or `linux`.
    pub platform: String,
    /// Its Glint version.
    pub version: String,
    /// Whether it announces itself on the local network (mDNS).
    pub announce: bool,
    /// How long a code lives.
    pub code_lifetime: Duration,
    /// Its clock.
    pub clock: Clock,
    /// The `PATH` programs run with: the login shell's, as a terminal has it, so that an
    /// agent CLI and the tools it runs are found as in a terminal there. None: Glint's own.
    pub path: Option<std::ffi::OsString>,
    /// Makes [`HostConfig::path`] again when a program asked for is not on it: the other Glint may
    /// have installed it here a moment ago, into a folder no `PATH` had when the host started.
    pub path_again: Option<PathAgain>,
    /// The program that answers `Glint task` here: what a program started for a task gets as `GLINT`,
    /// whatever the other Glint sends, and what [`OWN_GLINT`] runs.
    pub glint: PathBuf,
    /// The secret a local Glint gives to stop this host ([`ask_to_stop`]): the window's
    /// Glint stops the one left running after Glint was closed, to host in its place.
    pub stop_token: Option<String>,
    /// Where sessions keep their output while the other Glint is away (`glint.host.sessionLog`).
    pub session_log: PathBuf,
    /// How large a session's log may grow before the session is ended.
    pub log_limit: u64,
    /// How often the host tells a watching Glint how busy it is.
    pub load_every: Duration,
    /// Whether it takes new tasks only when nobody has used it for
    /// [`IDLE_AFTER`] (`glint.host.onlyWhenIdle`); [`Host::set_only_when_idle`] changes it.
    pub only_when_idle: bool,
    /// What it reads its load and idle time from: this machine, or a test's stand-in.
    pub sensor: Sensor,
}

/// Makes the `PATH` of a host's programs from what is installed now. Blocking.
pub type PathAgain = Arc<dyn Fn() -> std::ffi::OsString + Send + Sync>;

/// The name another Glint runs this machine's own Glint by: it does not know where it is.
pub const OWN_GLINT: &str = "$GLINT";

/// `program` and `env` of a request with this machine's `glint` in place of the asking one's.
fn with_own_glint(
    glint: &Path,
    program: String,
    mut env: Vec<(String, String)>,
) -> (String, Vec<(String, String)>) {
    let own = program == OWN_GLINT;
    let glint = glint.display().to_string();
    if own || env.iter().any(|(name, _)| name == "GLINT_TASK") {
        env.retain(|(name, _)| name != "GLINT");
        env.push(("GLINT".into(), glint.clone()));
    }
    (if own { glint } else { program }, env)
}

/// How long nobody must have used a host before it takes new tasks with
/// `glint.host.onlyWhenIdle`: 10 minutes.
pub const IDLE_AFTER: Duration = Duration::from_secs(600);

/// How often a host tells a watching Glint how busy it is: every 10 seconds.
pub const LOAD_EVERY: Duration = Duration::from_secs(10);

/// What a host reads: its load, and the seconds since its last keyboard or mouse input
/// (none: unknown).
pub type Sensor = Arc<dyn Fn() -> (glint_platform::load::Load, Option<u64>) + Send + Sync>;

/// This machine's own load and idle time.
pub fn native_sensor() -> Sensor {
    let sampler = Mutex::new(glint_platform::load::Sampler::new());
    Arc::new(move || {
        let load = lock(&sampler).read();
        (load, glint_platform::load::idle_seconds())
    })
}

impl std::fmt::Debug for HostConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostConfig")
            .field("dir", &self.dir)
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl HostConfig {
    /// A host kept in `dir`, named `name`, with projects in `folder`, on this machine's
    /// system and version, on every interface at [`crate::DEFAULT_PORT`], announced.
    pub fn new(dir: PathBuf, name: impl Into<String>, folder: impl Into<String>) -> HostConfig {
        HostConfig {
            dir,
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: crate::DEFAULT_PORT,
            name: name.into(),
            folder: folder.into(),
            platform: platform_name(glint_platform::Platform::native()).into(),
            version: crate::VERSION.into(),
            announce: true,
            code_lifetime: pairing::CODE_LIFETIME,
            clock: Arc::new(Instant::now),
            path: None,
            path_again: None,
            glint: glint_platform::process::task_program(),
            stop_token: None,
            session_log: home().join("GlintWork").join(".glint-sessions"),
            log_limit: crate::sessions::LOG_LIMIT,
            load_every: LOAD_EVERY,
            only_when_idle: false,
            sensor: native_sensor(),
        }
    }
}

/// The stable name of a system, as a link says it.
pub fn platform_name(platform: glint_platform::Platform) -> &'static str {
    match platform {
        glint_platform::Platform::Mac => "mac",
        glint_platform::Platform::Windows => "windows",
        glint_platform::Platform::Linux => "linux",
    }
}

/// The system a link names.
pub fn platform_of(name: &str) -> Option<glint_platform::Platform> {
    match name {
        "mac" => Some(glint_platform::Platform::Mac),
        "windows" => Some(glint_platform::Platform::Windows),
        "linux" => Some(glint_platform::Platform::Linux),
        _ => None,
    }
}

/// A Glint paired with this host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    /// Its key.
    pub key: PublicKey,
    /// Its name ("Anna's MacBook Pro").
    pub name: String,
    /// Its system.
    #[serde(default)]
    pub platform: String,
    /// When it was paired (seconds since 1970).
    pub paired: u64,
    /// When it last connected (seconds since 1970).
    pub last_seen: u64,
}

/// What happened on the host, for its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent {
    /// A Glint paired with the code.
    Paired(Client),
    /// A wrong code was tried, with the tries left (0: a new code is needed).
    WrongCode {
        /// Tries left.
        left: u32,
    },
    /// A paired Glint connected.
    Connected(PublicKey),
    /// A paired Glint with another version connected, and was told to update.
    VersionsDiffer {
        /// Its key.
        key: PublicKey,
        /// Its version.
        theirs: String,
    },
    /// A program started or ended there.
    Running,
    /// A Glint was forgotten.
    Disconnected(PublicKey),
    /// A local Glint asked the host to stop ([`ask_to_stop`]), and it did.
    Stopped,
}

/// What a request to stop starts with.
pub const STOP_MAGIC: &[u8] = b"GLINT-STOP/1\n";

/// Asks the host on this machine's `port` to stop, with its secret `token`; `true` when it
/// said it did. Blocking, a few seconds at most.
pub fn ask_to_stop(port: u16, token: &str) -> bool {
    use std::io::Read as _;
    let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(2)) else {
        return false;
    };
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut request = STOP_MAGIC.to_vec();
    request.extend_from_slice(token.as_bytes());
    request.push(b'\n');
    if stream.write_all(&request).is_err() {
        return false;
    }
    let mut answer = [0u8; 2];
    stream.read_exact(&mut answer).is_ok() && &answer == b"ok"
}

/// A program running for a paired Glint.
struct Live {
    id: u64,
    key: PublicKey,
    program: String,
}

/// A connection of a paired Glint, and what ends it.
struct Open {
    key: PublicKey,
    end: Arc<AtomicBool>,
    socket: TcpStream,
}

impl Open {
    /// Ends it now, also in the middle of a file or when the other side reads nothing. (Windows
    /// does not give up a write that waits by then before the other side reads or is gone.)
    fn end(&self) {
        self.end.store(true, Ordering::SeqCst);
        self.socket.shutdown(Shutdown::Both).ok();
    }
}

struct Inner {
    config: HostConfig,
    /// The `PATH` programs run with now: the configured one, or what was made of it since.
    path: Mutex<Option<std::ffi::OsString>>,
    identity: Identity,
    port: u16,
    codes: Mutex<Codes>,
    clients: Mutex<Vec<Client>>,
    live: Mutex<Vec<Live>>,
    open: Mutex<HashMap<u64, Open>>,
    listeners: Mutex<Vec<Sender<HostEvent>>>,
    stopped: AtomicBool,
    next: AtomicU64,
    announcement: Mutex<Option<crate::find::Announcement>>,
    sessions: crate::sessions::Sessions,
    only_when_idle: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A running host. Dropping it stops it.
pub struct Host {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Host({}:{})", self.inner.config.bind, self.inner.port)
    }
}

impl Host {
    /// Starts hosting: reads (or makes) its key and the Glints paired with it, listens, and
    /// announces itself when `config.announce`.
    pub fn start(config: HostConfig) -> io::Result<Host> {
        let identity = Identity::load_or_create(&config.dir)?;
        let clients = read_clients(&config.dir);
        let listener = TcpListener::bind(SocketAddr::new(config.bind, config.port))?;
        let port = listener.local_addr()?.port();
        let inner = Arc::new(Inner {
            identity,
            port,
            codes: Mutex::new(Codes::default()),
            clients: Mutex::new(clients),
            live: Mutex::new(Vec::new()),
            open: Mutex::new(HashMap::new()),
            listeners: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            next: AtomicU64::new(1),
            announcement: Mutex::new(None),
            sessions: crate::sessions::Sessions::new(
                config.session_log.clone(),
                config.log_limit,
                config.name.clone(),
            ),
            only_when_idle: AtomicBool::new(config.only_when_idle),
            path: Mutex::new(config.path.clone()),
            config,
        });
        if inner.config.announce {
            match crate::find::announce(
                &inner.config.name,
                inner.identity.public(),
                port,
                &inner.config.version,
            ) {
                Ok(announcement) => *lock(&inner.announcement) = Some(announcement),
                Err(error) => log::warn!("link: could not announce the host: {error}"),
            }
        }
        let accepting = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("glint-link host".into())
            .spawn(move || accept(&accepting, &listener))?;
        Ok(Host { inner })
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.inner.port
    }

    /// Its public key.
    pub fn key(&self) -> PublicKey {
        self.inner.identity.public()
    }

    /// A new code in place of any other, and when it stops working.
    pub fn new_code(&self) -> io::Result<(String, Instant)> {
        let now = (self.inner.config.clock)();
        let code = lock(&self.inner.codes).renew(now, self.inner.config.code_lifetime)?;
        Ok((code.digits, code.expires))
    }

    /// The code it shows now and when it stops working, if one lives.
    pub fn code(&self) -> Option<(String, Instant)> {
        let now = (self.inner.config.clock)();
        lock(&self.inner.codes)
            .live(now)
            .map(|code| (code.digits, code.expires))
    }

    /// Throws the code away.
    pub fn clear_code(&self) {
        lock(&self.inner.codes).clear();
    }

    /// The Glints paired with it.
    pub fn clients(&self) -> Vec<Client> {
        lock(&self.inner.clients).clone()
    }

    /// The programs running for each paired Glint now: its key and the program's name.
    pub fn running(&self) -> Vec<(PublicKey, String)> {
        let mut running: Vec<(PublicKey, String)> = lock(&self.inner.live)
            .iter()
            .map(|live| (live.key, live.program.clone()))
            .collect();
        running.extend(self.inner.sessions.running());
        running
    }

    /// The sessions the Glint with `key` has here.
    pub fn sessions(&self, key: PublicKey) -> Vec<crate::wire::SessionInfo> {
        self.inner.sessions.list(key)
    }

    /// Takes new tasks only when nobody has used this machine for [`IDLE_AFTER`], or again
    /// whenever asked (`glint.host.onlyWhenIdle`).
    pub fn set_only_when_idle(&self, only: bool) {
        self.inner.only_when_idle.store(only, Ordering::SeqCst);
    }

    /// How busy it is now, as it tells the Glints that watch it.
    pub fn reading(&self) -> Msg {
        self.inner.reading()
    }

    /// Forgets the Glint with `key`: its key is no longer taken, and its connections and
    /// programs end now.
    pub fn disconnect(&self, key: PublicKey) {
        let removed = {
            let mut clients = lock(&self.inner.clients);
            let before = clients.len();
            clients.retain(|client| client.key != key);
            write_clients(&self.inner.config.dir, &clients);
            clients.len() != before
        };
        for open in lock(&self.inner.open).values() {
            if open.key == key {
                open.end();
            }
        }
        self.inner.sessions.end_all_of(key);
        if removed {
            self.inner.emit(HostEvent::Disconnected(key));
        }
    }

    /// What happens on the host from now on.
    pub fn subscribe(&self) -> Receiver<HostEvent> {
        let (sender, receiver) = mpsc::channel();
        lock(&self.inner.listeners).push(sender);
        receiver
    }

    /// Stops hosting: no new connections, every open one ends with its programs. It waits for them,
    /// a moment as a rule and 2 seconds at most.
    pub fn stop(&self) {
        self.inner.stop_all();
    }

    /// Whether it stopped (or was asked to stop by a local Glint).
    pub fn is_stopped(&self) -> bool {
        self.inner.stopped.load(Ordering::SeqCst)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Inner {
    /// The `PATH` that `program` runs with. One that is not on it may have been installed since the
    /// host started, so the folders are looked for once more.
    fn path_for(&self, program: &str) -> Option<std::ffi::OsString> {
        let path = lock(&self.path).clone();
        let named = Path::new(program).components().count() == 1;
        let Some(again) = self.config.path_again.as_ref().filter(|_| named) else {
            return path;
        };
        if find_program(program, Path::new(""), path.as_deref()).is_some() {
            return path;
        }
        let path = again();
        *lock(&self.path) = Some(path.clone());
        Some(path)
    }

    fn stop_all(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        for open in lock(&self.open).values() {
            open.end();
        }
        self.sessions.end_all();
        lock(&self.announcement).take();
        // Wakes the accepting thread so that it sees the flag.
        let wake = match self.config.bind {
            IpAddr::V4(address) if address.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(address) if address.is_unspecified() => {
                IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
            }
            other => other,
        };
        TcpStream::connect_timeout(&SocketAddr::new(wake, self.port), POLL * 10).ok();
        // Glint may be about to quit, and what its threads have not ended by then goes on.
        let deadline = Instant::now() + LAST_PROGRAMS;
        while !(lock(&self.open).is_empty() && self.sessions.are_quiet())
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn reading(&self) -> Msg {
        let (load, idle) = (self.config.sensor)();
        let in_use = self.only_when_idle.load(Ordering::SeqCst)
            && idle.is_some_and(|idle| idle < IDLE_AFTER.as_secs());
        Msg::Load {
            cpu: load.cpu.min(100),
            memory: load.memory.min(100),
            idle,
            in_use,
        }
    }

    fn emit(&self, event: HostEvent) {
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    fn knows(&self, key: &PublicKey) -> bool {
        lock(&self.clients).iter().any(|client| client.key == *key)
    }

    fn info(&self) -> PairInfo {
        PairInfo {
            key: self.identity.public(),
            name: self.config.name.clone(),
            platform: self.config.platform.clone(),
            folder: self.config.folder.clone(),
            home: home().display().to_string(),
            version: self.config.version.clone(),
        }
    }
}

/// The Glints paired with the host kept in `dir`.
pub fn read_clients(dir: &Path) -> Vec<Client> {
    std::fs::read_to_string(dir.join(CLIENTS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_clients(dir: &Path, clients: &[Client]) {
    let written = serde_json::to_string_pretty(clients)
        .map_err(io::Error::other)
        .and_then(|text| {
            std::fs::create_dir_all(dir)?;
            let staged = dir.join(format!("{CLIENTS_FILE}.new"));
            std::fs::write(&staged, text)?;
            std::fs::rename(&staged, dir.join(CLIENTS_FILE))
        });
    if let Err(error) = written {
        log::warn!("link: could not keep the paired machines: {error}");
    }
}

/// This user's home folder: where a relative path is taken from, as `ssh` does.
fn home() -> PathBuf {
    std::env::var_os(
        if glint_platform::Platform::native() == glint_platform::Platform::Windows {
            "USERPROFILE"
        } else {
            "HOME"
        },
    )
    .map(PathBuf::from)
    .unwrap_or_else(std::env::temp_dir)
}

/// `path` as the host takes it: `~/…` and a relative path are under the home folder.
fn resolve(path: &str) -> PathBuf {
    if path == "~" {
        return home();
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return home().join(rest);
    }
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        home().join(path)
    }
}

fn accept(inner: &Arc<Inner>, listener: &TcpListener) {
    for stream in listener.incoming() {
        if inner.stopped.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else { continue };
        let inner = Arc::clone(inner);
        let spawned = std::thread::Builder::new()
            .name("glint-link connection".into())
            .spawn(move || {
                if let Err(error) = serve(&inner, stream) {
                    log::debug!("link: a connection ended: {error}");
                }
            });
        if let Err(error) = spawned {
            log::warn!("link: could not take a connection: {error}");
        }
    }
}

/// One connection: a pairing or a link.
fn serve(inner: &Arc<Inner>, stream: TcpStream) -> io::Result<()> {
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(tls::HANDSHAKE))?;
    let mut first = [0u8; 1];
    if stream.peek(&mut first)? == 0 {
        return Ok(());
    }
    if first[0] == pairing::MAGIC[0] {
        // Both of the plain requests start with the same letters: the whole magic says
        // which.
        let mut magic = vec![0u8; pairing::MAGIC.len()];
        let deadline = Instant::now() + tls::HANDSHAKE;
        while stream.peek(&mut magic)? < magic.len() {
            if Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::sleep(POLL);
        }
        if magic == STOP_MAGIC {
            return serve_stop(inner, stream);
        }
        return serve_pairing(inner, stream);
    }
    let known: tls::Known = {
        let inner = Arc::clone(inner);
        Arc::new(move |key: &PublicKey| inner.knows(key))
    };
    let socket = stream.try_clone()?;
    let mut channel = Channel::new(tls::server(&inner.identity, known)?, stream)?;
    let Some(key) = channel.peer() else {
        return Ok(());
    };
    let id = inner.next.fetch_add(1, Ordering::SeqCst);
    let end = Arc::new(AtomicBool::new(false));
    lock(&inner.open).insert(
        id,
        Open {
            key,
            end: Arc::clone(&end),
            socket,
        },
    );
    // Disconnect, or the end of hosting, that came since the handshake did not find it there.
    if inner.stopped.load(Ordering::SeqCst) || !inner.knows(&key) {
        end.store(true, Ordering::SeqCst);
    }
    let served = serve_link(inner, &mut channel, key, &end);
    lock(&inner.open).remove(&id);
    channel.hang_up();
    served
}

/// A local Glint asks the host to stop: it does when the secret is its own.
fn serve_stop(inner: &Arc<Inner>, mut stream: TcpStream) -> io::Result<()> {
    use std::io::Read as _;
    if !stream.peer_addr()?.ip().is_loopback() {
        return Ok(());
    }
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while request.len() < STOP_MAGIC.len() + 256 {
        if stream.read(&mut byte)? == 0 || byte[0] == b'\n' && request.len() > STOP_MAGIC.len() {
            break;
        }
        request.push(byte[0]);
    }
    let token = request
        .get(STOP_MAGIC.len()..)
        .map(|token| String::from_utf8_lossy(token).into_owned());
    let Some(expected) = inner.config.stop_token.as_deref() else {
        return Ok(());
    };
    if token.as_deref() != Some(expected) {
        return Ok(());
    }
    stream.write_all(b"ok")?;
    stream.flush()?;
    inner.stop_all();
    inner.emit(HostEvent::Stopped);
    Ok(())
}

fn serve_pairing(inner: &Arc<Inner>, mut stream: TcpStream) -> io::Result<()> {
    let clock = Arc::clone(&inner.config.clock);
    let keep = |theirs: &PairInfo| {
        let now = crate::now_secs();
        let client = Client {
            key: theirs.key,
            name: theirs.name.clone(),
            platform: theirs.platform.clone(),
            paired: now,
            last_seen: now,
        };
        {
            let mut clients = lock(&inner.clients);
            // Pairing again replaces the entry of the same key. Two computers may share a
            // name ("MacBook Air"), so a name never pushes another out.
            clients.retain(|known| known.key != client.key);
            clients.push(client.clone());
            write_clients(&inner.config.dir, &clients);
        }
        inner.emit(HostEvent::Paired(client));
    };
    match pairing::host_side(&mut stream, &inner.info(), &inner.codes, &*clock, &keep) {
        Ok(_) => {}
        Err(Error::WrongCode(left)) => inner.emit(HostEvent::WrongCode { left }),
        Err(error) => log::debug!("link: a pairing failed: {error}"),
    }
    stream.shutdown(Shutdown::Both).ok();
    Ok(())
}

/// Waits for the next frame of a link while looking at `end` (Disconnect, stop).
fn next(channel: &mut Channel, end: &AtomicBool) -> io::Result<Option<Frame>> {
    loop {
        if end.load(Ordering::SeqCst) {
            return Ok(None);
        }
        if let Some(frame) = channel.recv(POLL * 10)? {
            return Ok(Some(frame));
        }
    }
}

fn serve_link(
    inner: &Arc<Inner>,
    channel: &mut Channel,
    key: PublicKey,
    end: &AtomicBool,
) -> io::Result<()> {
    let Some(frame) = next(channel, end)? else {
        return Ok(());
    };
    let Frame::Control(Msg::Hello { version }) = frame else {
        return Ok(());
    };
    if version != inner.config.version {
        channel.send(&Frame::Control(Msg::VersionsDiffer {
            version: inner.config.version.clone(),
        }))?;
        inner.emit(HostEvent::VersionsDiffer {
            key,
            theirs: version,
        });
        return Ok(());
    }
    {
        let mut clients = lock(&inner.clients);
        if let Some(client) = clients.iter_mut().find(|client| client.key == key) {
            client.last_seen = crate::now_secs();
        }
        write_clients(&inner.config.dir, &clients);
    }
    inner.emit(HostEvent::Connected(key));
    channel.send(&Frame::Control(Msg::Welcome {
        version: inner.config.version.clone(),
        name: inner.config.name.clone(),
        platform: inner.config.platform.clone(),
        folder: inner.config.folder.clone(),
        home: home().display().to_string(),
    }))?;
    while let Some(frame) = next(channel, end)? {
        let Frame::Control(request) = frame else {
            continue;
        };
        match request {
            Msg::Run {
                program,
                args,
                cwd,
                env,
            } => {
                let (program, env) = with_own_glint(&inner.config.glint, program, env);
                let live = inner.next.fetch_add(1, Ordering::SeqCst);
                lock(&inner.live).push(Live {
                    id: live,
                    key,
                    program: program_name(&program),
                });
                inner.emit(HostEvent::Running);
                let path = inner.path_for(&program);
                let ran = run(
                    channel,
                    &program,
                    &args,
                    cwd.as_deref(),
                    &env,
                    path.as_deref(),
                    end,
                );
                lock(&inner.live).retain(|running| running.id != live);
                inner.emit(HostEvent::Running);
                ran?;
                // A program has the connection to itself: it ends with it.
                return Ok(());
            }
            Msg::Attach {
                session,
                from,
                start,
                max,
                program,
                args,
                cwd,
                env,
            } => {
                let (program, env) = with_own_glint(&inner.config.glint, program, env);
                let path = inner.path_for(&program);
                let starting = crate::sessions::Start {
                    program: &program,
                    args: &args,
                    cwd: cwd.as_deref().map(resolve).unwrap_or_else(home),
                    env: &env,
                    login_path: path.as_deref(),
                };
                inner.emit(HostEvent::Running);
                let carried = inner
                    .sessions
                    .attach(channel, key, &session, from, start, max, starting, end);
                inner.emit(HostEvent::Running);
                carried?;
            }
            Msg::Sessions => {
                let sessions = inner.sessions.list(key);
                channel.send(&Frame::Control(Msg::SessionList { sessions }))?;
            }
            Msg::EndSession { session } => {
                inner.sessions.end(key, &session);
                inner.emit(HostEvent::Running);
                channel.send(&Frame::Control(Msg::Done))?;
            }
            Msg::Watch => loop {
                channel.send(&Frame::Control(inner.reading()))?;
                let due = Instant::now() + inner.config.load_every;
                while Instant::now() < due {
                    if end.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    // The watching side sends nothing; a frame or its end stops the watch.
                    if channel.recv(POLL * 5)?.is_some() {
                        return Ok(());
                    }
                }
            },
            Msg::Write { path } => {
                let body = match next(channel, end)? {
                    Some(Frame::Body(body)) => body,
                    _ => return Ok(()),
                };
                let answer = write_file(&resolve(&path), &body);
                channel.send(&Frame::Control(answer))?;
            }
            other => {
                let (answer, body) = answer(other);
                channel.send(&Frame::Control(answer))?;
                if let Some(body) = body {
                    channel.send(&Frame::Body(body))?;
                }
            }
        }
    }
    Ok(())
}

/// The name a program is listed by: its file's name without an extension.
pub(crate) fn program_name(program: &str) -> String {
    Path::new(program)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string())
}

fn failed(error: &io::Error) -> Msg {
    Msg::Failed {
        why: error.to_string(),
    }
}

fn write_file(path: &Path, body: &[u8]) -> Msg {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, body));
    match written {
        Ok(()) => Msg::Done,
        Err(error) => failed(&error),
    }
}

/// The answer to a file request, and the body that follows it.
fn answer(request: Msg) -> (Msg, Option<Vec<u8>>) {
    match request {
        Msg::Read { path } => {
            let path = resolve(&path);
            if !path.is_file() {
                return (Msg::Missing, None);
            }
            match std::fs::read(&path) {
                Ok(bytes) if bytes.len() > crate::wire::MAX_FRAME => (
                    Msg::Failed {
                        why: format!("{} is too large to send.", path.display()),
                    },
                    None,
                ),
                Ok(bytes) => (Msg::Done, Some(bytes)),
                Err(error) => (failed(&error), None),
            }
        }
        Msg::List { path } => {
            let root = resolve(&path);
            let mut files = Vec::new();
            if root.is_dir() {
                list(&root, "", &mut files);
            } else if let Some(name) = root.file_name()
                && root.is_file()
            {
                files.push(info(&root, name.to_string_lossy().into_owned()));
            }
            files.sort_by(|a, b| a.name.cmp(&b.name));
            (Msg::Files { files }, None)
        }
        Msg::MakeDir { path } => match std::fs::create_dir_all(resolve(&path)) {
            Ok(()) => (Msg::Done, None),
            Err(error) => (failed(&error), None),
        },
        Msg::RemoveDir { path } => match std::fs::remove_dir_all(resolve(&path)) {
            Ok(()) => (Msg::Done, None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Msg::Done, None),
            Err(error) => (failed(&error), None),
        },
        Msg::IsDir { path } => {
            if resolve(&path).is_dir() {
                (Msg::Done, None)
            } else {
                (Msg::Missing, None)
            }
        }
        other => (
            Msg::Failed {
                why: format!("Not a request: {other:?}"),
            },
            None,
        ),
    }
}

fn info(path: &Path, name: String) -> FileInfo {
    let meta = std::fs::metadata(path).ok();
    FileInfo {
        name,
        len: meta.as_ref().map_or(0, std::fs::Metadata::len),
        modified: meta
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|since| u64::try_from(since.as_nanos()).ok())
            .unwrap_or_default(),
    }
}

/// The files under `dir`, relative to the listed folder with `/`.
fn list(dir: &Path, prefix: &str, files: &mut Vec<FileInfo>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => list(&entry.path(), &relative, files),
            Ok(kind) if kind.is_file() => files.push(info(&entry.path(), relative)),
            // A link to a file counts as the file, as `find -type f` would not; one to a
            // folder is not followed.
            Ok(_) => {
                if entry.path().is_file() {
                    files.push(info(&entry.path(), relative));
                }
            }
            Err(_) => {}
        }
    }
}

/// The program `program` names on this machine, looked for in `cwd` when it is a path, else
/// in `login_path` (or Glint's own `PATH`).
pub(crate) fn find_program(
    program: &str,
    cwd: &Path,
    login_path: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.components().count() > 1 {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            cwd.join(path)
        };
        glint_platform::process::resolve_executable(&path)
    } else if let Some(login_path) = login_path {
        let pathext = std::env::var("PATHEXT").ok();
        glint_platform::process::search(
            program,
            std::env::split_paths(login_path),
            glint_platform::Platform::native(),
            pathext.as_deref(),
            glint_platform::is_executable,
        )
    } else {
        glint_platform::find_executable(program)
    }
}

/// Runs a program and carries its streams until it ends, is killed or the connection goes.
fn run(
    channel: &mut Channel,
    program: &str,
    args: &[String],
    cwd: Option<&str>,
    env: &[(String, String)],
    login_path: Option<&std::ffi::OsStr>,
    end: &AtomicBool,
) -> io::Result<()> {
    let folder = cwd.map(resolve).unwrap_or_else(home);
    let Some(path) = find_program(program, &folder, login_path) else {
        // As a shell says it: the program is not there, code 127.
        channel.send(&Frame::Stderr(
            format!("{program}: command not found\n").into_bytes(),
        ))?;
        channel.send(&Frame::Control(Msg::Exited { code: Some(127) }))?;
        return Ok(());
    };
    let mut command = glint_platform::command(&path);
    if let Some(login_path) = login_path {
        command.env("PATH", login_path);
    }
    command
        .args(args)
        .current_dir(&folder)
        .envs(env.iter().map(|(name, value)| (name, value)));
    let mut running = match Program::start(&mut command) {
        Ok(running) => running,
        Err(error) => {
            channel.send(&Frame::Stderr(format!("{program}: {error}\n").into_bytes()))?;
            channel.send(&Frame::Control(Msg::Exited { code: Some(126) }))?;
            return Ok(());
        }
    };
    loop {
        // What the program wrote goes out first.
        let wait = match running.news() {
            News::Wrote(pieces) => {
                for piece in pieces {
                    channel.send(&match piece {
                        Output::Stdout(bytes) => Frame::Stdout(bytes),
                        Output::Stderr(bytes) => Frame::Stderr(bytes),
                    })?;
                }
                Duration::ZERO
            }
            News::Nothing(wait) => wait,
            News::Ended(code) => return channel.send(&Frame::Control(Msg::Exited { code })),
        };
        if end.load(Ordering::SeqCst) {
            return Err(io::Error::other("the link was ended"));
        }
        match channel.recv(wait)? {
            Some(Frame::Stdin(bytes)) => running.feed(bytes),
            Some(Frame::Control(Msg::StdinClosed)) => running.close_input(),
            Some(Frame::Control(Msg::Kill)) => running.kill(),
            _ => {}
        }
    }
}
