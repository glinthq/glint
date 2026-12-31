//! Signing in to Claude Code (or Cursor's agent) from the IDE.
//!
//! The CLI owns the account: `claude auth login` (`cursor-agent login`) opens
//! the browser, waits for the sign-in there and stores the credentials itself. This module only runs
//! that command off the UI thread and reports how it goes — the page's address
//! (to reopen it), success or the CLI's error. If the browser can't hand the
//! result back by itself, its page shows a code; [`Login::submit_code`] passes
//! it on. Nothing here sees a password or a token.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Stdio;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use glint_platform::process::{Spawn as _, kill_tree};
use serde_json::Value;

use crate::agent::Agent;
use crate::process::{NESTED_SESSION_VARS, ProgramError, Signal, find_agent, find_program};

/// Which account to sign in with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoginMethod {
    /// A Claude subscription (Pro, Max, Team, Enterprise).
    #[default]
    Claude,
    /// The Anthropic Console (API usage billing).
    Console,
}

impl LoginMethod {
    /// `claude auth login`'s flag for it.
    fn flag(self) -> &'static str {
        match self {
            LoginMethod::Claude => "--claudeai",
            LoginMethod::Console => "--console",
        }
    }
}

/// What `claude auth status` says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthStatus {
    /// Credentials are stored. They may still have expired or been revoked:
    /// only a request tells.
    pub logged_in: bool,
    /// `claude.ai`, `api_key`, `third_party`, …
    pub method: String,
    pub email: Option<String>,
    /// `pro`, `max`, `team`, …
    pub subscription: Option<String>,
}

/// Parses the JSON of `claude auth status --json`.
pub fn parse_status(json: &str) -> Option<AuthStatus> {
    let value: Value = serde_json::from_str(json).ok()?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    Some(AuthStatus {
        logged_in: value.get("loggedIn")?.as_bool()?,
        method: text("authMethod").unwrap_or_default(),
        email: text("email"),
        subscription: text("subscriptionType"),
    })
}

/// Asks the CLI whether it is signed in. Blocking (the CLI takes a moment to
/// start): call it off the UI thread. `None` when the CLI is missing or its
/// answer can't be read.
pub fn status(program: &str) -> Option<AuthStatus> {
    status_as(program, None)
}

/// [`status`] of `profile`'s account (`None`: the default profile).
pub fn status_as(program: &str, profile: Option<&crate::Profile>) -> Option<AuthStatus> {
    let program = find_program(program)?;
    let mut command = glint_platform::command(program);
    // A CLI npm installed runs under `node`, which the login shell's `PATH` has.
    crate::program_path::apply(&mut command, None);
    command
        .args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    for name in NESTED_SESSION_VARS {
        command.env_remove(name);
    }
    command.envs(crate::profile::env(profile));
    let output = command.output_alone().ok()?;
    parse_status(&String::from_utf8_lossy(&output.stdout))
}

/// Why a sign-out did not happen.
#[derive(Debug, thiserror::Error)]
pub enum SignOutError {
    #[error("{} was not found", .0.product())]
    NotFound(Agent),
    #[error("Could not start {}: {source}", path.display())]
    Start {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    /// The CLI ran and said no: its last line.
    #[error("{0}")]
    Refused(String),
}

/// Signs `agent`'s account of `profile` out (`claude auth logout`, `codex logout`): only that
/// profile's folder loses it. Blocking: call it off the UI thread.
pub fn sign_out(
    agent: Agent,
    program: &str,
    profile: Option<&crate::Profile>,
) -> Result<(), SignOutError> {
    let path = find_agent(agent, program).ok_or(SignOutError::NotFound(agent))?;
    let mut command = glint_platform::command(&path);
    crate::program_path::apply(&mut command, None);
    match agent {
        Agent::Claude => command.args(["auth", "logout"]),
        _ => command.arg("logout"),
    };
    command.stdin(Stdio::null());
    for name in NESTED_SESSION_VARS {
        command.env_remove(name);
    }
    command.envs(crate::profile::env(profile));
    let output = command
        .output_alone()
        .map_err(|source| SignOutError::Start { path, source })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(SignOutError::Refused(
            last_line(&String::from_utf8_lossy(&output.stderr))
                .unwrap_or("it failed")
                .to_string(),
        ))
    }
}

/// Who Codex says is signed in for `profile` (`codex login status`): its line ("Logged in using
/// ChatGPT"), or `Some(None)` when it says no one is. `None`: Codex is missing or did not answer.
/// Blocking.
pub fn codex_status_as(program: &str, profile: Option<&crate::Profile>) -> Option<Option<String>> {
    let path = find_agent(Agent::Codex, program)?;
    let mut command = glint_platform::command(&path);
    crate::program_path::apply(&mut command, None);
    command.args(["login", "status"]).stdin(Stdio::null());
    command.envs(crate::profile::env(profile));
    let output = command.output_alone().ok()?;
    // Codex writes it to stderr in some versions, stdout in others.
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let line = last_line(&text)?.to_string();
    if !output.status.success() || line.to_lowercase().contains("not logged in") {
        return Some(None);
    }
    Some(Some(line))
}

/// [`status_as`] on another machine: `claude auth status --json` there, with the profile's folder
/// there. Blocking: it goes over SSH. `None` when the CLI is missing there or the machine did not
/// answer.
pub fn status_there(
    remote: &crate::remote::Remote,
    profile: Option<&crate::Profile>,
) -> Option<AuthStatus> {
    let command = remote.command(
        Agent::Claude,
        &["auth".into(), "status".into(), "--json".into()],
        &remote.profile_env(profile),
    );
    let output = remote.machine.run(&command).ok()?;
    parse_status(&String::from_utf8_lossy(&output.stdout))
}

/// [`codex_status_as`] on another machine. Blocking.
pub fn codex_status_there(
    remote: &crate::remote::Remote,
    profile: Option<&crate::Profile>,
) -> Option<Option<String>> {
    let command = remote.command(
        Agent::Codex,
        &["login".into(), "status".into()],
        &remote.profile_env(profile),
    );
    match remote.machine.run(&command) {
        Ok(output) => {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let line = last_line(&text)?.to_string();
            if line.to_lowercase().contains("not logged in") {
                return Some(None);
            }
            Some(Some(line))
        }
        // It ran and said no: not signed in.
        Err(glint_platform::remote::Error::Failed { code, .. }) if code != Some(127) => Some(None),
        Err(_) => None,
    }
}

/// The last line of `text` that says something.
fn last_line(text: &str) -> Option<&str> {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
}

/// How a sign-in is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginEvent {
    /// The sign-in page (the CLI has opened it; this is for opening it again).
    Url(String),
    /// The one-time code that the person types on the page: Codex's sign-in on another machine
    /// shows one, because the page cannot come back to that machine by itself.
    Code(String),
    /// Signed in: the CLI stored the credentials.
    Succeeded,
    /// It didn't work; the text says why.
    Failed(String),
}

enum LoginCommand {
    Code(String),
    Eof,
    Cancel,
}

/// Why a sign-in's command cannot run.
#[derive(Debug, thiserror::Error)]
enum PrepareError {
    #[error(transparent)]
    Program(#[from] ProgramError),
    /// An added agent has no sign-in command of its own.
    #[error("{} signs in by the methods it lists.", .0.product())]
    ListsMethods(Agent),
}

/// What makes a sign-in's command: the program and its arguments, or why it cannot run.
type Prepare =
    Box<dyn FnOnce() -> Result<(std::process::Command, std::path::PathBuf), PrepareError> + Send>;

/// A running `claude auth login` (or `cursor-agent login`). Dropping it
/// cancels the sign-in.
pub struct Login {
    commands: Sender<LoginCommand>,
    events: Arc<Mutex<VecDeque<LoginEvent>>>,
}

/// The address in "If the browser didn't open, visit: <url>".
fn url_in(line: &str) -> Option<String> {
    // Codex prints its address in colour.
    let line = crate::worktree_setup::strip_escapes(line);
    let start = line.find("https://").or_else(|| line.find("http://"))?;
    let url = line[start..].split_whitespace().next()?;
    // Cursor's prints its query escaped for HTML.
    Some(url.replace("&amp;", "&"))
}

/// The one-time code that `codex login --device-auth` prints on a line of its own ("ABCD-12345").
fn device_code_in(line: &str) -> Option<String> {
    let line = crate::worktree_setup::strip_escapes(line);
    let code = line.trim();
    let (first, second) = code.split_once('-')?;
    let part = |part: &str| {
        (4..=6).contains(&part.len())
            && part
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    };
    (part(first) && part(second)).then(|| code.to_owned())
}

impl Login {
    /// Starts signing in to Claude Code; events arrive through `signal`.
    pub fn start(program: &str, method: LoginMethod, signal: Arc<Signal>) -> Self {
        Self::start_for(Agent::Claude, program, method, signal)
    }

    /// Starts signing in to `agent` with its own command (`program` is its
    /// path setting; `method` is Claude's choice of account). Codex signs in
    /// through its server instead (see [`crate::codex`]).
    pub fn start_for(
        agent: Agent,
        program: &str,
        method: LoginMethod,
        signal: Arc<Signal>,
    ) -> Self {
        Self::start_as(agent, program, method, None, signal)
    }

    /// [`Login::start_for`] into `profile`'s folder (`None`: the default profile): the account is
    /// stored there, and no other profile's changes.
    pub fn start_as(
        agent: Agent,
        program: &str,
        method: LoginMethod,
        profile: Option<&crate::Profile>,
        signal: Arc<Signal>,
    ) -> Self {
        let env = crate::profile::env(profile);
        let program = program.to_string();
        let prepare: Prepare = Box::new(move || {
            let Some(path) = find_agent(agent, &program) else {
                // Claude Code's sign-in always tells how to install it.
                let configured = if agent == Agent::Claude { "" } else { &program };
                return Err(ProgramError::not_found(agent, configured).into());
            };
            let mut command = glint_platform::command(&path);
            // For no folder: the login shell's `PATH` (see `status`).
            crate::program_path::apply(&mut command, None);
            match agent {
                // Codex's own sign-in opens the browser too (a chat signs in through its server
                // instead; the Agent Profiles page runs this).
                Agent::Cursor | Agent::Codex => {
                    command.arg("login");
                }
                Agent::Claude => {
                    command.args(["auth", "login", method.flag()]);
                }
                // An added agent has no CLI of Glint's to find (so it does
                // not get here): it signs in by the methods it lists.
                Agent::Added(_) => return Err(PrepareError::ListsMethods(agent)),
            }
            crate::profile::make_folders(&env);
            command.envs(env);
            Ok((command, path))
        });
        Self::start_with(prepare, signal)
    }

    /// Starts signing in to `agent` on another machine: `claude auth login` (or Codex's
    /// `login --device-auth`) runs there, into the profile's folder there. The page's address
    /// comes back here, to open in this machine's browser. Claude's page shows a code that goes
    /// there through [`Login::submit_code`]; Codex's asks for the code of [`LoginEvent::Code`].
    pub fn start_there(
        agent: Agent,
        remote: &crate::remote::Remote,
        method: LoginMethod,
        profile: Option<&crate::Profile>,
        signal: Arc<Signal>,
    ) -> Self {
        let args: Vec<String> = match agent {
            Agent::Claude => vec!["auth".into(), "login".into(), method.flag().into()],
            // Codex's ordinary sign-in waits for the browser on an address of its own machine,
            // which this machine's browser does not reach.
            Agent::Codex => vec!["login".into(), "--device-auth".into()],
            _ => vec!["login".into()],
        };
        let launch = remote.launch(agent, args, remote.profile_env(profile));
        let (find, args, cwd) = (launch.program, launch.args, launch.cwd);
        let prepare: Prepare = Box::new(move || {
            let path = find()?;
            let mut command = glint_platform::command(&path);
            command.args(&args).current_dir(&cwd);
            Ok((command, path))
        });
        Self::start_with(prepare, signal)
    }

    /// Runs the sign-in command `prepare` makes, off the UI thread.
    fn start_with(prepare: Prepare, signal: Arc<Signal>) -> Self {
        let (commands, received) = mpsc::channel();
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let queue = events.clone();
        let eof = commands.clone();
        let (unstarted, told) = (events.clone(), signal.clone());
        let spawned = std::thread::Builder::new()
            .name("glint-agent-login".into())
            .spawn(move || {
                let push = |event: LoginEvent| {
                    queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push_back(event);
                    signal.notify();
                };
                let (mut command, path) = match prepare() {
                    Ok(prepared) => prepared,
                    Err(why) => {
                        push(LoginEvent::Failed(why.to_string()));
                        return;
                    }
                };
                command
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                for name in NESTED_SESSION_VARS {
                    command.env_remove(name);
                }
                let mut child = match command.spawn_alone() {
                    Ok(child) => child,
                    Err(error) => {
                        push(LoginEvent::Failed(format!(
                            "Could not start {}: {error}",
                            path.display()
                        )));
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
                        // The last thing printed is a prompt without a line
                        // end; the address comes on a full line before it.
                        for line in BufReader::new(stdout).lines() {
                            let Ok(line) = line else { break };
                            let event = url_in(&line)
                                .map(LoginEvent::Url)
                                .or_else(|| device_code_in(&line).map(LoginEvent::Code));
                            if let Some(event) = event {
                                queue
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .push_back(event);
                                signal.notify();
                            }
                        }
                        eof.send(LoginCommand::Eof).ok();
                    })
                });
                let errors = stderr.map(|mut stderr| {
                    std::thread::spawn(move || {
                        let mut all = String::new();
                        if let Err(error) = stderr.read_to_string(&mut all) {
                            log::warn!("could not read: {error}");
                        }
                        all
                    })
                });
                let mut cancelled = false;
                loop {
                    match received.recv() {
                        Ok(LoginCommand::Code(code)) => {
                            if let Some(stdin) = stdin.as_mut()
                                && let Err(error) =
                                    writeln!(stdin, "{code}").and_then(|()| stdin.flush())
                            {
                                log::warn!("could not pass the code to the sign-in: {error}");
                            }
                        }
                        Ok(LoginCommand::Eof) => break,
                        Ok(LoginCommand::Cancel) | Err(_) => {
                            cancelled = true;
                            // With what it started (behind npm's `.cmd` on
                            // Windows the CLI is a child of the child).
                            kill_tree(&mut child);
                            break;
                        }
                    }
                }
                drop(stdin);
                let code = child.wait().ok().and_then(|status| status.code());
                if let Some(reader) = reader
                    && reader.join().is_err()
                {
                    log::warn!("a background thread panicked");
                }
                let errors = errors
                    .and_then(|thread| thread.join().ok())
                    .unwrap_or_default();
                if cancelled {
                    return;
                }
                if code == Some(0) {
                    push(LoginEvent::Succeeded);
                } else {
                    // "Login failed: <why>" is the CLI's own sentence.
                    let why = errors
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    push(LoginEvent::Failed(if why.is_empty() {
                        "The sign-in did not finish.".into()
                    } else {
                        why
                    }));
                }
            });
        if let Err(error) = spawned {
            unstarted
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push_back(LoginEvent::Failed(format!(
                    "The sign-in did not start: {error}"
                )));
            told.notify();
        }
        Self { commands, events }
    }

    /// Passes on the code the sign-in page shows when the browser could not
    /// return by itself.
    pub fn submit_code(&self, code: &str) {
        let code = code.trim();
        if !code.is_empty() {
            self.commands
                .send(LoginCommand::Code(code.to_string()))
                .ok();
        }
    }

    /// What happened since the last call.
    pub fn drain(&self) -> Vec<LoginEvent> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.commands.send(LoginCommand::Cancel).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // For the tests with a stand-in CLI, which is a shell script.
    #[cfg(unix)]
    use {
        crate::test_chat::{self, Folder},
        std::path::Path,
        std::time::{Duration, Instant},
    };

    #[test]
    fn status_json() {
        let status = parse_status(
            r#"{"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "email": "me@example.com", "orgId": "x", "subscriptionType": "team"}"#,
        )
        .unwrap();
        assert!(status.logged_in);
        assert_eq!(status.method, "claude.ai");
        assert_eq!(status.email.as_deref(), Some("me@example.com"));
        assert_eq!(status.subscription.as_deref(), Some("team"));
        let out = parse_status(r#"{"loggedIn": false, "authMethod": "none"}"#).unwrap();
        assert!(!out.logged_in && out.email.is_none());
        assert!(parse_status("Not logged in").is_none());
        assert!(parse_status("{}").is_none());
    }

    #[test]
    fn the_sign_in_address_is_found() {
        assert_eq!(
            url_in(
                "If the browser didn't open, visit: https://claude.com/cai/oauth/authorize?code=true&client_id=abc"
            ),
            Some("https://claude.com/cai/oauth/authorize?code=true&client_id=abc".into())
        );
        assert_eq!(url_in("Opening browser to sign in…"), None);
        // Cursor's link comes escaped for HTML.
        assert_eq!(
            url_in("https://cursor.com/loginDeepControl?challenge=x&amp;uuid=y&amp;mode=login")
                .as_deref(),
            Some("https://cursor.com/loginDeepControl?challenge=x&uuid=y&mode=login")
        );
        // Codex prints its own in colour, and the code to type on a line of its own.
        assert_eq!(
            url_in("   \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m").as_deref(),
            Some("https://auth.openai.com/codex/device")
        );
        assert_eq!(
            device_code_in("   \u{1b}[94mABCD-12345\u{1b}[0m").as_deref(),
            Some("ABCD-12345")
        );
        for other in ["2. Enter this one-time code", "one-time", "AB-CD", "-", ""] {
            assert_eq!(device_code_in(other), None, "{other}");
        }
    }

    #[cfg(unix)]
    fn wait(login: &Login, done: impl Fn(&[LoginEvent]) -> bool) -> Vec<LoginEvent> {
        let deadline = Instant::now() + glint_platform::timing::HANG_GUARD;
        let mut events = Vec::new();
        while !done(&events) && Instant::now() < deadline {
            events.extend(login.drain());
            std::thread::sleep(Duration::from_millis(5));
        }
        events
    }

    /// The stand-in prints what the CLI prints, takes a pasted code and exits 0.
    #[cfg(unix)]
    #[test]
    fn a_sign_in_with_a_pasted_code() {
        let dir = Folder::new("auth-code");
        let script = test_chat::program(
            &dir,
            "[ \"$1 $2 $3\" = 'auth login --claudeai' ] || exit 9\necho 'Opening browser to sign in…'\necho \"If the browser didn't open, visit: https://example.com/oauth?x=1\"\nprintf 'Paste code here if prompted > '\nread code\n[ \"$code\" = 'abc#state' ] || { echo 'Login failed: bad code' >&2; exit 1; }\necho 'Login successful.'\n",
        );
        let login = Login::start(
            &script.display().to_string(),
            LoginMethod::Claude,
            Signal::new(),
        );
        let events = wait(&login, |events| !events.is_empty());
        assert_eq!(
            events,
            [LoginEvent::Url("https://example.com/oauth?x=1".into())]
        );
        login.submit_code("  abc#state \n");
        let events = wait(&login, |events| !events.is_empty());
        assert_eq!(events, [LoginEvent::Succeeded]);
    }

    /// A sign-in that fails says why, in the CLI's words or because there is none; a
    /// cancelled one ends its CLI and says nothing more.
    #[cfg(unix)]
    #[test]
    fn a_failed_sign_in_says_why_and_a_cancelled_one_says_nothing() {
        let start = |program: &Path| {
            let program = program.display().to_string();
            Login::start(&program, LoginMethod::Console, Signal::new())
        };
        let dir = Folder::new("auth-fails");
        let denied = "Login failed: The authorization was denied";
        let refuses = test_chat::program(&dir, &format!("echo '{denied}' >&2\nexit 1\n"));
        let events = wait(&start(&refuses), |events| !events.is_empty());
        assert_eq!(events, [LoginEvent::Failed(denied.into())]);
        let events = wait(&start(&dir.join("nowhere")), |events| !events.is_empty());
        assert!(matches!(&events[..], [LoginEvent::Failed(text)] if text.contains("not found")));

        let dir = Folder::new("auth-cancel");
        let waits =
            "echo 'visit: https://example.com/oauth'\nread code\necho 'Login successful.'\n";
        let waits = test_chat::program(&dir, waits);
        let login = start(&waits);
        assert_eq!(wait(&login, |events| !events.is_empty()).len(), 1);
        let events = login.events.clone();
        drop(login);
        test_chat::wait_until_none_runs(&waits.display().to_string());
        // The sign-in's own threads have ended too: nobody else holds its events.
        let deadline = Instant::now() + glint_platform::timing::HANG_GUARD;
        while Arc::strong_count(&events) > 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(Arc::strong_count(&events), 1);
        assert!(events.lock().unwrap().is_empty(), "no event after a cancel");
    }
}
