//! Git's and ssh's questions, asked in Glint: an SSH key's passphrase, a
//! host's password, an HTTPS remote's user name and password, and whether to
//! trust a host seen for the first time.
//!
//! Git and ssh ask through a program they run with the question as its only
//! argument (`GIT_ASKPASS`, `SSH_ASKPASS`), which prints the answer. That
//! program is Glint itself: started with `GLINT_ASKPASS_PORT` and
//! `GLINT_ASKPASS_TOKEN` in its environment, it is not the IDE but the helper
//! ([`helper_main`]). The helper hands the question to the Glint that runs
//! git, over a local connection, and prints what the person answered there.
//! `SSH_ASKPASS_REQUIRE=force` makes ssh ask this way even when Glint was
//! started from a terminal: ssh would otherwise ask in that terminal, out of
//! sight, and git would wait.
//!
//! The connection is the loopback's, on a port the system picks, and each
//! question carries a token that only the git processes this Glint starts are
//! given: another program cannot ask in Glint's name. Nothing is kept: the
//! answer goes to the helper and is gone.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use serde_json::{Value, json};

const PORT_VAR: &str = "GLINT_ASKPASS_PORT";
const TOKEN_VAR: &str = "GLINT_ASKPASS_TOKEN";

/// The longest question a helper may send (a host key's is a few lines).
const LIMIT: u64 = 64 * 1024;

/// What a question asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A secret: a passphrase or a password, not shown as it is typed.
    Secret,
    /// A user name, shown as it is typed.
    Text,
    /// Yes or no: whether to trust a host seen for the first time.
    Confirm,
}

impl Kind {
    /// The kind of `prompt`, as git or ssh wrote it; `hint` is ssh's
    /// `SSH_ASKPASS_PROMPT` ("confirm" for a yes-or-no question).
    pub fn of(prompt: &str, hint: &str) -> Kind {
        let lower = prompt.to_lowercase();
        if hint == "confirm" || lower.contains("(yes/no") {
            Kind::Confirm
        } else if lower.trim_start().starts_with("username") {
            Kind::Text
        } else {
            Kind::Secret
        }
    }
}

/// A question, waiting for the person's answer.
pub struct Request {
    /// The question as git or ssh asked it ("Enter passphrase for key
    /// '/Users/me/.ssh/id_ed25519': ").
    pub prompt: String,
    /// What it asks for.
    pub kind: Kind,
    reply: Sender<Option<String>>,
}

impl Request {
    /// A question and where its answer goes (the listener makes them; tests
    /// and screenshots too).
    pub fn new(prompt: impl Into<String>, kind: Kind) -> (Request, Receiver<Option<String>>) {
        let (reply, answer) = crossbeam_channel::bounded(1);
        let request = Request {
            prompt: prompt.into(),
            kind,
            reply,
        };
        (request, answer)
    }

    /// Answers it; `None`: the person cancelled, and git or ssh gives up.
    /// (A request dropped unanswered is cancelled too.)
    pub fn answer(self, answer: Option<String>) {
        self.reply.send(answer).ok();
    }
}

/// The listener for the helpers' questions.
pub struct Server {
    port: u16,
    token: String,
}

impl Server {
    /// Listens on the loopback. Each question goes to `ask` (on the
    /// listener's own threads); whatever it answers goes back to the helper.
    pub fn start(ask: impl Fn(Request) + Send + Sync + 'static) -> io::Result<Server> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = token();
        let ask: Arc<dyn Fn(Request) + Send + Sync> = Arc::new(ask);
        let expected = token.clone();
        std::thread::Builder::new()
            .name("glint-askpass".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let (ask, expected) = (ask.clone(), expected.clone());
                    std::thread::spawn(move || {
                        if let Err(error) = serve(stream, &expected, &*ask) {
                            log::debug!("askpass: {error}");
                        }
                    });
                }
            })?;
        Ok(Server { port, token })
    }

    /// The environment git runs with, so that it and ssh ask here: `helper`
    /// is the program they run (this Glint's own executable).
    pub fn git_env(&self, helper: &Path) -> Vec<(OsString, OsString)> {
        vec![
            ("GIT_ASKPASS".into(), helper.into()),
            ("SSH_ASKPASS".into(), helper.into()),
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            (PORT_VAR.into(), self.port.to_string().into()),
            (TOKEN_VAR.into(), self.token.clone().into()),
        ]
    }
}

/// One helper's question: read it, check its token, ask, send the answer.
fn serve(stream: TcpStream, token: &str, ask: &dyn Fn(Request)) -> io::Result<()> {
    // The question comes at once; the answer takes as long as the person.
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(LIMIT)).read_line(&mut line)?;
    let message: Value = serde_json::from_str(&line).map_err(io::Error::other)?;
    if message["token"].as_str() != Some(token) {
        return Err(io::Error::other("a question without the token"));
    }
    let prompt = message["prompt"].as_str().unwrap_or_default();
    let hint = message["hint"].as_str().unwrap_or_default();
    let (request, answer) = Request::new(prompt, Kind::of(prompt, hint));
    ask(request);
    let answer = answer.recv().ok().flatten();
    writeln!(&stream, "{}", json!({ "answer": answer }))?;
    Ok(())
}

/// 128 bits no other program can guess: the standard library's hasher keys
/// come from the system's random source.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    (0..2u64)
        .map(|part| {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u64(part);
            hasher.write_u128(nanos);
            hasher.write_u32(std::process::id());
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

/// The environment of every git process ([`install`]ed at start; empty in
/// tests that do not ask).
static GIT_ENV: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

/// Makes every git process this Glint starts ask through `server`.
pub fn install(server: &Server, helper: &Path) {
    GIT_ENV.set(server.git_env(helper)).ok();
}

/// What git runs with so that its questions come here.
pub fn git_env() -> Vec<(OsString, OsString)> {
    GIT_ENV.get().cloned().unwrap_or_default()
}

/// When Glint was started as git's or ssh's askpass program: asks the Glint
/// that runs git, prints the answer and returns the exit code (0: answered;
/// 1: cancelled, or no Glint to ask). `None`: an ordinary start.
pub fn helper_main() -> Option<i32> {
    let port = std::env::var(PORT_VAR).ok()?;
    let token = std::env::var(TOKEN_VAR).ok()?;
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let hint = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    // ssh's notices ("Confirm user presence for key …") want no answer.
    if hint == "none" {
        return Some(0);
    }
    Some(match ask(&port, &token, &prompt, &hint) {
        Ok(Some(answer)) => {
            let mut out = io::stdout().lock();
            match writeln!(out, "{answer}").and_then(|()| out.flush()) {
                Ok(()) => 0,
                Err(_) => 1,
            }
        }
        Ok(None) => 1,
        Err(error) => {
            eprintln!("glint askpass: {error}");
            1
        }
    })
}

/// Asks the Glint listening on `port`.
fn ask(port: &str, token: &str, prompt: &str, hint: &str) -> io::Result<Option<String>> {
    let port: u16 = port.parse().map_err(io::Error::other)?;
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    writeln!(
        &stream,
        "{}",
        json!({ "token": token, "prompt": prompt, "hint": hint })
    )?;
    let mut line = String::new();
    BufReader::new((&stream).take(LIMIT)).read_line(&mut line)?;
    let reply: Value = serde_json::from_str(&line).map_err(io::Error::other)?;
    Ok(reply["answer"].as_str().map(str::to_string))
}

/// Starts the listener and has each question asked by `ask` (in the window in front).
pub fn init(ask: fn(Request, &mut gpui_kit::App), cx: &mut gpui_kit::App) {
    let (questions, incoming) = crossbeam_channel::unbounded::<Request>();
    let server = match Server::start(move |request| {
        questions.send(request).ok();
    }) {
        Ok(server) => server,
        Err(error) => {
            log::warn!("askpass: {error}");
            return;
        }
    };
    let helper = match std::env::current_exe() {
        Ok(helper) => helper,
        Err(error) => {
            log::warn!("askpass: no path to this executable: {error}");
            return;
        }
    };
    install(&server, &helper);
    cx.spawn(async move |cx| {
        loop {
            let incoming = incoming.clone();
            let next = cx
                .background_executor()
                .spawn(async move { incoming.recv() })
                .await;
            let Ok(request) = next else { break };
            cx.update(|cx| ask(request, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_are_told_apart() {
        let passphrase = "Enter passphrase for key '/Users/me/.ssh/id_ed25519': ";
        assert_eq!(Kind::of(passphrase, ""), Kind::Secret);
        assert_eq!(
            Kind::of("Password for 'https://me@example.com': ", ""),
            Kind::Secret
        );
        assert_eq!(Kind::of("me@example.com's password: ", ""), Kind::Secret);
        assert_eq!(
            Kind::of("Username for 'https://example.com': ", ""),
            Kind::Text
        );
        let host = "The authenticity of host 'example.com (1.2.3.4)' can't be established.\n\
                    ED25519 key fingerprint is SHA256:abc.\n\
                    Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(Kind::of(host, ""), Kind::Confirm);
        assert_eq!(Kind::of("Allow use of key?", "confirm"), Kind::Confirm);
    }

    /// A helper's question goes to the listener and its answer comes back; a question without
    /// the token, which no other program can guess, gets nothing.
    #[test]
    fn a_question_and_its_answer_go_round() {
        let server = Server::start(|request| {
            let answer = (request.kind == Kind::Secret).then(|| format!("for {}", request.prompt));
            request.answer(answer);
        })
        .expect("listen");
        let other = Server::start(|request| request.answer(None)).expect("listen");
        assert_eq!(server.token.len(), 32);
        assert_ne!(server.token, other.token);
        let port = server.port.to_string();
        let answer = ask(&port, &server.token, "Password: ", "").expect("asked");
        assert_eq!(answer.as_deref(), Some("for Password: "));
        let answer = ask(&port, &server.token, "Username: ", "").expect("asked");
        assert_eq!(answer, None, "cancelled");
        ask(&port, &other.token, "Password: ", "").unwrap_err();
        let env = server.git_env(Path::new("/opt/glint"));
        let value = |name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };
        assert_eq!(value("GIT_ASKPASS").as_deref(), Some("/opt/glint"));
        assert_eq!(value("SSH_ASKPASS").as_deref(), Some("/opt/glint"));
        assert_eq!(value("SSH_ASKPASS_REQUIRE").as_deref(), Some("force"));
        assert_eq!(value(PORT_VAR), Some(port));
    }
}
