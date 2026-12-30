//! A small HTTP/1.1 server on `127.0.0.1` for the tests of the registry and
//! of downloads: each request is answered by a function of its path, and the
//! server counts what it was asked.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glint_platform::timing::HANG_GUARD;

/// Holds an answer until the test opens it.
#[derive(Clone, Default)]
pub(crate) struct Gate(Arc<AtomicBool>);

impl Gate {
    pub fn open(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Waits until the gate is open (one never opened, until the test has long ended).
    pub fn pass(&self) {
        let deadline = Instant::now() + HANG_GUARD;
        while !self.0.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// What the server answers to one request.
pub(crate) struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Whether the size of the body is said before it.
    pub announced: bool,
    /// After this many bytes of the body the server sends no more until the gate is open (a
    /// download that stalls).
    pub held: Option<(usize, Gate)>,
}

impl Reply {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
            announced: true,
            held: None,
        }
    }

    pub fn status(status: u16) -> Self {
        Self {
            status,
            ..Self::ok(Vec::new())
        }
    }

    pub fn redirect(to: &str) -> Self {
        Self {
            headers: vec![("Location".into(), to.into())],
            ..Self::status(302)
        }
    }

    pub fn unannounced(mut self) -> Self {
        self.announced = false;
        self
    }

    pub fn held(mut self, after: usize, gate: &Gate) -> Self {
        self.held = Some((after, gate.clone()));
        self
    }
}

type Route = dyn Fn(&str) -> Reply + Send + Sync;

/// A running server; it stops with the test process.
pub(crate) struct Server {
    pub base: String,
    requests: Arc<AtomicUsize>,
    paths: Arc<Mutex<Vec<String>>>,
    authorizations: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Serves `route` on a free port of `127.0.0.1`.
    pub fn start(route: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let requests = Arc::new(AtomicUsize::new(0));
        let paths = Arc::new(Mutex::new(Vec::new()));
        let authorizations = Arc::new(Mutex::new(Vec::new()));
        let route: Arc<Route> = Arc::new(route);
        let (counter, seen, said) = (requests.clone(), paths.clone(), authorizations.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (route, counter, seen, said) =
                    (route.clone(), counter.clone(), seen.clone(), said.clone());
                std::thread::spawn(move || serve(stream, &*route, &counter, &seen, &said));
            }
        });
        Self {
            base,
            requests,
            paths,
            authorizations,
        }
    }

    /// The address of `path` on this server.
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// How many requests it was sent.
    pub fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    /// The paths it was asked for, in order.
    pub fn paths(&self) -> Vec<String> {
        self.paths
            .lock()
            .map(|paths| paths.clone())
            .unwrap_or_default()
    }

    /// The `Authorization` headers it was sent, in order (a request without one leaves
    /// nothing).
    pub fn authorizations(&self) -> Vec<String> {
        self.authorizations
            .lock()
            .map(|said| said.clone())
            .unwrap_or_default()
    }
}

fn serve(
    stream: TcpStream,
    route: &Route,
    counter: &AtomicUsize,
    seen: &Mutex<Vec<String>>,
    said: &Mutex<Vec<String>>,
) {
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    // The rest of the request's head.
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) if line == "\r\n" || line == "\n" => break,
            Ok(_) => {
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("authorization")
                    && let Ok(mut said) = said.lock()
                {
                    said.push(value.trim().to_string());
                }
            }
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    counter.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut paths) = seen.lock() {
        paths.push(path.clone());
    }
    let reply = route(&path);
    let mut stream = stream;
    let mut head = format!("HTTP/1.1 {} X\r\nConnection: close\r\n", reply.status);
    if reply.announced {
        head.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
    }
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    // A test may hang up before the reply ends (that is what a held one is for), so a
    // failed write is expected and says nothing.
    let mut rest = &reply.body[..];
    if let Some((after, gate)) = &reply.held {
        let (first, last) = rest.split_at(*after);
        stream.write_all(first).ok();
        stream.flush().ok();
        gate.pass();
        rest = last;
    }
    stream.write_all(rest).ok();
    stream.flush().ok();
}
