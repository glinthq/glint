//! One question to an agent with no chat: the prompt goes in, the reply's text comes back, and
//! nothing of it is kept as a session.
//!
//! Who answers ([`By`]):
//! - Claude Code runs as `claude -p --output-format json --model haiku` with no tools, no MCP
//!   servers and only the person's own settings; Codex as `codex exec` in its read-only
//!   sandbox. The prompt goes on stdin.
//! - Cursor and every added agent speak ACP: they are asked in a throwaway chat
//!   ([`crate::acp::ask`]) that changes nothing and is ended once it answered.
//! - A command of the person's own (`glint.git.messageCommand`) runs through the system's
//!   shell ([`glint_platform::Platform::command_shell`]), gets the prompt on stdin and
//!   prints the message.
//!
//! Everything starts through [`glint_platform::process::Spawn`] with the `PATH` an agent
//! gets in that folder ([`crate::program_path`]), and only in a folder the person trusts. A
//! run is ended after its time limit ("took too long"), when [`OneShot::stop`] is called,
//! or when the [`OneShot`] is dropped.
//!
//! [`commit_prompt`] builds the question for a commit message and [`clean_reply`] takes the
//! fences and quotes off what comes back.
//!
//! ```ignore
//! use glint_agent::one_shot::{Ask, OneShot, commit_prompt};
//! let prompt = commit_prompt(None, &subjects, &diff);
//! let shot = OneShot::start(Ask::new(Agent::Claude, "", folder, prompt), signal.clone());
//! loop {
//!     signal.wait().await;
//!     if let Some(result) = shot.result() { break result; }
//! }
//! ```

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use glint_platform::process::{Spawn as _, kill_tree};

use crate::acp::AcpAgent;
use crate::agent::Agent;
use crate::process::{NESTED_SESSION_VARS, Signal, find_agent};

/// What every agent is asked for a commit message, before the project's instructions, the
/// recent subjects and the diff.
pub const COMMIT_PROMPT: &str = "Write a git commit message for the changes below. The first line is a summary of at most 72 characters, in the imperative mood. If the change needs explaining, add a blank line and a short body. Reply with the message only.";

/// How much of the diff the agent is given, in bytes.
pub const DIFF_LIMIT: usize = 200_000;

/// How long a CLI may take before it is ended.
pub const TIME_LIMIT: Duration = Duration::from_secs(60);

/// How many of the branch's last subjects go into the prompt as examples.
pub const SUBJECTS: usize = 10;

/// The prompt for a commit message: [`COMMIT_PROMPT`], the project's instructions
/// (`glint.git.messageInstructions`) when it has any, the branch's last subjects as
/// examples of its style, and the diff, cut to its first [`DIFF_LIMIT`] bytes with a note
/// of what was cut.
pub fn commit_prompt(instructions: Option<&str>, subjects: &[String], diff: &[u8]) -> String {
    let mut prompt = String::from(COMMIT_PROMPT);
    if let Some(instructions) = instructions.map(str::trim).filter(|i| !i.is_empty()) {
        prompt.push_str("\n\nThe project's instructions for commit messages:\n");
        prompt.push_str(instructions);
    }
    let subjects: Vec<&str> = subjects
        .iter()
        .map(|subject| subject.trim())
        .filter(|subject| !subject.is_empty())
        .take(SUBJECTS)
        .collect();
    if !subjects.is_empty() {
        prompt.push_str("\n\nThe branch's last commit subjects, as examples of its style:\n");
        for subject in subjects {
            prompt.push_str("- ");
            prompt.push_str(subject);
            prompt.push('\n');
        }
    } else {
        prompt.push('\n');
    }
    prompt.push_str("\nThe changes:\n");
    if diff.len() > DIFF_LIMIT {
        // Cut on a character's edge: a lossy cut in the middle of one would add a
        // replacement character the diff never had.
        let kept = match std::str::from_utf8(&diff[..DIFF_LIMIT]) {
            Ok(text) => text.to_string(),
            Err(error) if error.error_len().is_none() => {
                String::from_utf8_lossy(&diff[..error.valid_up_to()]).into_owned()
            }
            Err(_) => String::from_utf8_lossy(&diff[..DIFF_LIMIT]).into_owned(),
        };
        prompt.push_str(&kept);
        prompt.push_str(&format!(
            "\n\n[The diff was cut: only its first {} of {} bytes are shown.]\n",
            kept.len(),
            diff.len()
        ));
    } else {
        prompt.push_str(&String::from_utf8_lossy(diff));
    }
    prompt
}

/// The reply as a message: the code fence or the quotes a model may put around it taken
/// off, and the blank lines around it.
pub fn clean_reply(text: &str) -> String {
    let mut text = text.trim();
    // A fenced block: ```, ```text, ~~~…
    for fence in ["```", "~~~"] {
        if let Some(rest) = text.strip_prefix(fence)
            && let Some(inner) = rest.trim_end().strip_suffix(fence)
        {
            // The fence's first line may name a language.
            text = match inner.split_once('\n') {
                Some((info, body)) if !info.trim().contains(' ') => body,
                _ => inner,
            }
            .trim();
            break;
        }
    }
    for (open, close) in [("\"", "\""), ("'", "'"), ("`", "`"), ("“", "”"), ("«", "»")] {
        if text.len() >= open.len() + close.len()
            && let Some(inner) = text.strip_prefix(open).and_then(|t| t.strip_suffix(close))
            && !inner.contains(open)
        {
            text = inner.trim();
            break;
        }
    }
    text.to_string()
}

/// The arguments for one question to `agent` (`None`: an agent that cannot be asked so).
/// The prompt comes on stdin.
pub fn args(agent: Agent) -> Option<Vec<String>> {
    let args: &[&str] = match agent {
        Agent::Claude => &[
            "-p",
            "--output-format",
            "json",
            "--model",
            "haiku",
            // No tools: the diff is all it needs, and nothing may change.
            "--tools",
            "",
            // No MCP server starts, nor the folder's own settings and hooks.
            "--strict-mcp-config",
            "--setting-sources",
            "user",
            "--disable-slash-commands",
            // Not a chat: nothing to keep or resume.
            "--no-session-persistence",
        ],
        Agent::Codex => &[
            "exec",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check",
            "--ephemeral",
            "--color",
            "never",
            // The prompt from stdin.
            "-",
        ],
        Agent::Cursor | Agent::Added(_) => return None,
    };
    Some(args.iter().map(|arg| arg.to_string()).collect())
}

/// Who answers a question.
#[derive(Clone, Debug)]
pub enum By {
    /// An agent Glint knows by its kind; `configured` is its path setting
    /// (`glint.agent.claudePath`, `codexPath`, `cursorPath`; empty: find it where it is
    /// usually installed). Cursor is asked in a throwaway chat; an added agent needs
    /// [`By::Acp`].
    Agent {
        /// Claude Code, Codex or Cursor.
        agent: Agent,
        /// Its path setting.
        configured: String,
    },
    /// An ACP agent, as a chat starts it, in a throwaway chat.
    Acp(AcpAgent),
    /// A command line of the person's own, run by the system's shell.
    Command(String),
}

/// One question.
#[derive(Clone, Debug)]
pub struct Ask {
    /// Who answers.
    pub by: By,
    /// The folder it runs in.
    pub cwd: PathBuf,
    /// The question.
    pub prompt: String,
    /// How long it may take ([`TIME_LIMIT`]).
    pub limit: Duration,
    /// The account it runs with (`None`: the agent's default profile).
    pub profile: Option<crate::Profile>,
}

impl Ask {
    /// A question to `agent` (its path setting `configured`), with the usual time limit.
    pub fn new(agent: Agent, configured: &str, cwd: PathBuf, prompt: String) -> Self {
        Self::by(
            By::Agent {
                agent,
                configured: configured.to_string(),
            },
            cwd,
            prompt,
        )
    }

    /// The same question, run with `profile`'s account.
    pub fn with_profile(mut self, profile: Option<crate::Profile>) -> Self {
        self.profile = profile;
        self
    }

    /// A question to an ACP agent, as a chat starts it.
    pub fn acp(agent: AcpAgent, cwd: PathBuf, prompt: String) -> Self {
        Self::by(By::Acp(agent), cwd, prompt)
    }

    /// A question to the command `line`, run by the system's shell.
    pub fn command(line: &str, cwd: PathBuf, prompt: String) -> Self {
        Self::by(By::Command(line.to_string()), cwd, prompt)
    }

    fn by(by: By, cwd: PathBuf, prompt: String) -> Self {
        Self {
            by,
            cwd,
            prompt,
            limit: TIME_LIMIT,
            profile: None,
        }
    }
}

/// Why a question got no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The reason, in the CLI's words where it gave some ("not signed in", "took too
    /// long").
    pub reason: String,
    /// The CLI is not signed in: Sign In helps.
    pub sign_in: bool,
}

impl Failure {
    fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            sign_in: false,
        }
    }

    /// A failure in the CLI's words: its last line (stderr may hold the prompt, and so the
    /// diff, before it), read as "not signed in" when that line says so.
    fn from_cli(reason: &str) -> Self {
        let line = reason
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("it ended without a reply");
        if signed_out(line) {
            return Self {
                reason: "not signed in".into(),
                sign_in: true,
            };
        }
        Self::new(line.trim_start_matches("Error:").trim())
    }
}

/// Whether a CLI's error line says it is not signed in, in the words Claude Code and Codex
/// use for it.
fn signed_out(line: &str) -> bool {
    let line = line.to_lowercase();
    [
        "not logged in",
        "please run /login",
        "run /login",
        "codex login",
        "invalid api key",
        "not signed in",
        "401 unauthorized",
        "authentication_error",
        "oauth token has expired",
    ]
    .iter()
    .any(|sign| line.contains(sign))
}

/// How a run ended.
pub type Outcome = Result<String, Failure>;

enum Message {
    Stop,
    OutputEnded,
}

/// A running question. Dropping it ends the CLI.
pub struct OneShot {
    control: Sender<Message>,
    result: Arc<Mutex<Option<Outcome>>>,
}

impl OneShot {
    /// Asks in the background; `signal` is notified once the answer (or the failure) is
    /// there.
    pub fn start(ask: Ask, signal: Arc<Signal>) -> Self {
        let (control, received) = mpsc::channel();
        let result = Arc::new(Mutex::new(None));
        let done = result.clone();
        let ended = control.clone();
        let spawned = std::thread::Builder::new()
            .name("glint-one-shot".into())
            .spawn(move || {
                let outcome = run(ask, received, ended);
                *done.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
                signal.notify();
            });
        if let Err(error) = spawned {
            *result.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(Err(Failure::new(format!("could not start: {error}"))));
        }
        Self { control, result }
    }

    /// Ends the CLI now. The result becomes a failure, "stopped", unless it was there
    /// already.
    pub fn stop(&self) {
        self.control.send(Message::Stop).ok();
    }

    /// The answer, once it is there: the reply's text ([`clean_reply`]), or why there is
    /// none.
    pub fn result(&self) -> Option<Outcome> {
        self.result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for OneShot {
    fn drop(&mut self) {
        self.control.send(Message::Stop).ok();
    }
}

/// Runs the question to its end, the limit or a stop.
fn run(ask: Ask, control: mpsc::Receiver<Message>, ended: Sender<Message>) -> Outcome {
    // The button is not offered in such a folder; this is the last word on it.
    if !crate::program_path::trusted(&ask.cwd) {
        return Err(Failure::new("the folder is not trusted"));
    }
    match ask.by.clone() {
        By::Agent {
            agent: Agent::Cursor,
            configured,
        } => run_acp(&AcpAgent::cursor(&configured), ask, control),
        By::Agent { agent, configured } => {
            let Some(args) = args(agent) else {
                return Err(Failure::new(format!("{} cannot write it", agent.product())));
            };
            let Some(program) = find_agent(agent, &configured) else {
                return Err(Failure::new(format!("{} was not found", agent.product())));
            };
            let mut command = glint_platform::command(&program);
            command.args(args);
            let (stdout, stderr, success) = run_process(command, false, ask, control, ended)?;
            reply(agent, &stdout, &stderr, success)
        }
        By::Acp(agent) => run_acp(&agent, ask, control),
        By::Command(line) => {
            let line = line.trim().to_string();
            if line.is_empty() {
                return Err(Failure::new("no command is set"));
            }
            let shell = glint_platform::Platform::native().command_shell();
            let mut command = glint_platform::command(shell.program);
            command.args(shell.args);
            // As written: `cmd.exe` reads its command line itself (a worktree's setup commands run
            // the same way).
            crate::worktree_setup::add_line(&mut command, &line);
            // Its own process group on macOS and Linux, so that Stop and the limit end
            // the program the shell started, not only the shell.
            crate::worktree_setup::in_own_group(&mut command);
            let (stdout, stderr, success) = run_process(command, true, ask, control, ended)?;
            if success {
                answered(&stdout)
            } else {
                // A command's own words, not read as a sign-in: it is no agent's CLI.
                Err(Failure::new(last_line(&stderr).unwrap_or("it failed")))
            }
        }
    }
}

/// Starts `command` in the folder with the prompt on stdin and waits for its output to
/// end, the limit or a stop: what it printed, its errors' tail, and whether it succeeded.
/// `group`: the command leads a process group of its own, which a stop ends whole.
fn run_process(
    mut command: Command,
    group: bool,
    ask: Ask,
    control: mpsc::Receiver<Message>,
    ended: Sender<Message>,
) -> Result<(String, String, bool), Failure> {
    crate::program_path::apply(&mut command, Some(&ask.cwd));
    command
        .current_dir(crate::paths::plain(&ask.cwd))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in NESTED_SESSION_VARS {
        command.env_remove(name);
    }
    // The account it runs with.
    let env = crate::profile::env(ask.profile.as_ref());
    crate::profile::make_folders(&env);
    command.envs(env);
    let mut child = command
        .spawn_alone()
        .map_err(|error| Failure::new(format!("could not start it: {error}")))?;
    // The prompt, then the end of the input: the CLI answers once it has read it all.
    let stdin = child.stdin.take();
    let prompt = ask.prompt;
    let writer = std::thread::spawn(move || {
        if let Some(mut stdin) = stdin
            && let Err(error) = stdin.write_all(prompt.as_bytes())
        {
            log::warn!("could not write: {error}");
        }
    });
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(mut stdout) = stdout
            && let Err(error) = stdout.read_to_end(&mut all)
        {
            log::warn!("could not read: {error}");
        }
        ended.send(Message::OutputEnded).ok();
        all
    });
    let stderr = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(mut stderr) = stderr
            && let Err(error) = stderr.read_to_end(&mut all)
        {
            log::warn!("could not read: {error}");
        }
        let tail = all.len().saturating_sub(4000);
        String::from_utf8_lossy(&all[tail..]).trim().to_string()
    });
    let stopped = match control.recv_timeout(ask.limit) {
        Ok(Message::OutputEnded) => None,
        // Stop, or the owner went away.
        Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => Some(Failure::new("stopped")),
        Err(RecvTimeoutError::Timeout) => Some(Failure::new("took too long")),
    };
    if let Some(failure) = stopped {
        // With what it started: behind npm's `.cmd` on Windows the CLI is a child of the
        // child, and a command's shell is the parent of the program (its group, on macOS
        // and Linux).
        if group && cfg!(unix) {
            glint_platform::process::end_group(child.id(), true);
        }
        kill_tree(&mut child);
        if let Err(error) = child.wait() {
            log::warn!("could not wait for a process: {error}");
        }
        return Err(failure);
    }
    let status = child.wait();
    if writer.join().is_err() {
        log::warn!("a background thread panicked");
    }
    let output = reader.join().unwrap_or_default();
    let stderr = errors.join().unwrap_or_default();
    let output = String::from_utf8_lossy(&output).into_owned();
    let success = status.as_ref().is_ok_and(|status| status.success());
    Ok((output, stderr, success))
}

/// Asks an ACP agent in a throwaway chat, ended by a stop or the limit.
fn run_acp(agent: &AcpAgent, ask: Ask, control: mpsc::Receiver<Message>) -> Outcome {
    let until = Instant::now() + ask.limit;
    let mut stopped = false;
    let ending = Box::new(move || {
        stopped = stopped
            || matches!(
                control.try_recv(),
                Ok(Message::Stop) | Err(TryRecvError::Disconnected)
            );
        if stopped {
            Some(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "stopped",
            ))
        } else if Instant::now() >= until {
            Some(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "took too long",
            ))
        } else {
            None
        }
    });
    match crate::acp::ask::ask(agent, &ask.cwd, &ask.prompt, ending) {
        Ok(text) => answered(&text),
        Err(error) => Err(acp_failure(agent, &error)),
    }
}

/// Why an ACP agent gave no answer, in the person's words.
fn acp_failure(agent: &AcpAgent, error: &std::io::Error) -> Failure {
    use std::io::ErrorKind;
    match error.kind() {
        // Only Cursor's sign-in is a command Glint can run for it; any other agent signs in
        // from a chat with it.
        ErrorKind::PermissionDenied if agent.is_cursor() => Failure {
            reason: "not signed in".into(),
            sign_in: true,
        },
        ErrorKind::PermissionDenied => Failure::new("not signed in: sign in from a chat with it"),
        ErrorKind::NotFound if agent.is_cursor() => {
            Failure::new(format!("{} was not found", agent.name))
        }
        ErrorKind::NotFound => Failure::new("it is not ready: start a chat with it once"),
        ErrorKind::Interrupted => Failure::new("stopped"),
        ErrorKind::TimedOut => Failure::new("took too long"),
        _ => {
            let words = error.to_string();
            if signed_out(&words) {
                Failure {
                    reason: "not signed in".into(),
                    sign_in: agent.is_cursor(),
                }
            } else {
                Failure::new(last_line(&words).unwrap_or("it ended without a reply"))
            }
        }
    }
}

/// The last line of `text` that says something.
fn last_line(text: &str) -> Option<&str> {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
}

/// The answer in what the CLI printed.
fn reply(agent: Agent, stdout: &str, stderr: &str, success: bool) -> Outcome {
    match agent {
        // One JSON object: `{"type":"result","is_error":false,"result":"…"}`.
        Agent::Claude => {
            let json = stdout
                .lines()
                .rev()
                .find_map(|line| serde_json::from_str::<serde_json::Value>(line.trim()).ok());
            match json {
                Some(json) => {
                    let text = json
                        .get("result")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let is_error = json
                        .get("is_error")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    if is_error || !success {
                        Err(Failure::from_cli(if text.is_empty() {
                            stderr
                        } else {
                            text
                        }))
                    } else {
                        answered(text)
                    }
                }
                None => Err(Failure::from_cli(if stderr.is_empty() {
                    stdout
                } else {
                    stderr
                })),
            }
        }
        // Codex prints its progress to stderr and only the last message to stdout.
        _ => {
            if success {
                answered(stdout)
            } else {
                Err(Failure::from_cli(stderr))
            }
        }
    }
}

fn answered(text: &str) -> Outcome {
    let text = clean_reply(text);
    if text.is_empty() {
        Err(Failure::new("the reply was empty"))
    } else {
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use {
        crate::fake::{self, Step},
        crate::test_chat::{Folder, wait_until_none_runs},
        glint_platform::timing::HANG_GUARD,
        serde_json::{Value, json},
        std::path::Path,
        std::time::Instant,
    };

    /// What a run came to, once it has ended.
    #[cfg(unix)]
    fn outcome(shot: &OneShot) -> Outcome {
        let until = Instant::now() + HANG_GUARD;
        loop {
            if let Some(result) = shot.result() {
                return result;
            }
            assert!(Instant::now() < until, "no result");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `question` for `agent`, played by `script`, in `dir`.
    #[cfg(unix)]
    fn question(agent: Agent, script: &Path, dir: &Path, question: &str) -> Ask {
        let program = script.display().to_string();
        Ask::new(agent, &program, dir.to_path_buf(), question.into())
    }

    fn signed_out() -> Failure {
        Failure {
            reason: "not signed in".into(),
            sign_in: true,
        }
    }

    /// Why a CLI gave no reply is the last line it printed, and only that line says that
    /// nobody is signed in: Codex's stderr repeats the question, and so the diff, before it.
    #[test]
    #[rustfmt::skip]
    fn a_cli_that_gave_no_reply_says_why() {
        let diff = "user\n@@ -401,7 +401,8 @@\n+fn authentication() { \"/login\" }\n";
        let gone = "error: stream disconnected before completion";
        let expired = r#"{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login"}"#;
        let empty = r#"{"type":"result","subtype":"success","is_error":false,"result":"\n"}"#;
        for (agent, stdout, stderr, success, why) in [
            (Agent::Codex, "", &format!("{diff}{gone}"), false, Failure::new(gone)),
            (Agent::Codex, "", &format!("{diff}ERROR: Not logged in. Run `codex login` first."), false, signed_out()),
            (Agent::Claude, expired, &String::new(), true, signed_out()),
            (Agent::Claude, empty, &String::new(), true, Failure::new("the reply was empty")),
        ] {
            assert_eq!(reply(agent, stdout, stderr, success), Err(why), "{stdout}{stderr}");
        }
    }

    /// Each CLI is asked once with the whole question on its stdin, may use no tool or change
    /// nothing, and its reply comes back.
    #[cfg(unix)]
    #[test]
    #[rustfmt::skip]
    fn a_cli_answers_one_question() {
        let json = r#"{"type":"result","subtype":"success","is_error":false,"result":"```\nParser: read tabs\n```"}"#;
        let lines = ["Add the parser", "", "It reads tabs now."];
        for (agent, said, args, answer) in [
            (Agent::Claude, &[json][..], "-p\n--output-format\njson\n--model\nhaiku\n--tools\n\n", "Parser: read tabs"),
            (Agent::Codex, &lines, "exec\n--sandbox\nread-only\n", "Add the parser\n\nIt reads tabs now."),
        ] {
            let dir = Folder::new("one-shot");
            let mut steps = vec![Step::ReadAll];
            steps.extend(said.iter().map(|line| Step::Say((*line).into())));
            let script = fake::write(&dir, &steps).expect("script");
            let ask = question(agent, &script, &dir, "Write it.\nThe changes:\n+one\n");
            let shot = OneShot::start(ask, Signal::new());
            assert_eq!(outcome(&shot), Ok(answer.to_string()));
            assert_eq!(fake::received(&dir), ["Write it.", "The changes:", "+one"]);
            assert!(fake::args(&dir).starts_with(args), "{agent:?}: {}", fake::args(&dir));
        }
    }

    /// Stop and the limit end a run that does not answer, with its program: a CLI's, and the
    /// chat of an ACP agent.
    #[cfg(unix)]
    #[test]
    fn a_run_ends_at_a_stop_and_at_its_limit() {
        for agent in [Agent::Claude, Agent::Cursor] {
            let dir = Folder::new("one-shot-ends");
            let never = Step::Wait("never".into());
            let script = if agent == Agent::Claude {
                fake::write(&dir, &[Step::ReadAll, never]).expect("script")
            } else {
                cursor_chat(&dir, false, vec![never])
            };
            let mut ask = question(agent, &script, &dir, "the question");
            let shot = OneShot::start(ask.clone(), Signal::new());
            // Stopped once it has read the question: it is at work.
            let until = Instant::now() + HANG_GUARD;
            let read = |line: &String| line.contains("the question");
            while !fake::received(&dir).iter().any(read) {
                assert!(Instant::now() < until, "{agent:?} never read the question");
                std::thread::sleep(Duration::from_millis(5));
            }
            shot.stop();
            let stopped = Err(Failure::new("stopped"));
            assert_eq!(outcome(&shot), stopped, "{agent:?}");
            ask.limit = Duration::from_millis(300);
            let shot = OneShot::start(ask, Signal::new());
            let late = Err(Failure::new("took too long"));
            assert_eq!(outcome(&shot), late, "{agent:?}");
            wait_until_none_runs(&script.display().to_string());
        }
    }

    /// A Cursor stand-in that answers a throwaway chat, numbering the host's requests from
    /// 1 as it makes them: `initialize`, `session/new`, (`session/set_mode`,)
    /// `session/prompt`.
    #[cfg(unix)]
    fn cursor_chat(dir: &Path, modes: bool, before_answer: Vec<Step>) -> PathBuf {
        let new = if modes {
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1","modes":{"currentModeId":"agent","availableModes":[{"id":"agent","name":"Agent"},{"id":"ask","name":"Ask"}]}}}"#
        } else {
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}"#
        };
        let prompt_id = if modes { 4 } else { 3 };
        let mut steps = vec![
            Step::ReadFor("\"method\":\"initialize\"".into()),
            Step::Say(format!(
                r#"{{"jsonrpc":"2.0","id":1,"result":{}}}"#,
                fake::acp::INITIALIZED
            )),
            Step::ReadFor("\"method\":\"session/new\"".into()),
            Step::Say(new.into()),
        ];
        if modes {
            steps.push(Step::ReadFor("\"method\":\"session/set_mode\"".into()));
            steps.push(Step::Say(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#.into()));
        }
        steps.push(Step::ReadFor("\"method\":\"session/prompt\"".into()));
        steps.extend(before_answer);
        for chunk in ["```\nParser: ", "read tabs\n```"] {
            steps.push(Step::Say(
                json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": chunk}}}})
                    .to_string(),
            ));
        }
        steps.push(Step::Say(format!(
            r#"{{"jsonrpc":"2.0","id":{prompt_id},"result":{{"stopReason":"end_turn"}}}}"#
        )));
        // Held open: the host ends it.
        steps.push(Step::Wait("never".into()));
        fake::write(dir, &steps).expect("script")
    }

    /// The lines the stand-in has read.
    #[cfg(unix)]
    fn received(dir: &Path) -> Vec<Value> {
        let lines = fake::received(dir);
        let lines = lines.iter().map(|line| serde_json::from_str(line));
        lines.collect::<Result<_, _>>().expect("JSON")
    }

    /// An ACP agent writes in a chat of its own without MCP servers, and is ended once it has
    /// answered.
    #[cfg(unix)]
    #[test]
    fn an_acp_agent_answers_in_a_throwaway_chat() {
        let dir = Folder::new("one-shot-acp");
        let script = cursor_chat(&dir, false, Vec::new());
        let ask = question(Agent::Cursor, &script, &dir, "Write it.\n+one");
        let shot = OneShot::start(ask, Signal::new());
        assert_eq!(outcome(&shot), Ok("Parser: read tabs".to_string()));
        assert_eq!(fake::args(&dir).trim(), "acp");
        let received = received(&dir);
        let methods: Vec<&Value> = received.iter().map(|line| &line["method"]).collect();
        assert_eq!(methods, ["initialize", "session/new", "session/prompt"]);
        assert_eq!(received[1]["params"]["mcpServers"], json!([]));
        let prompt = &received[2]["params"]["prompt"][0]["text"];
        assert_eq!(prompt, "Write it.\n+one");
        // Its last gate never opened.
        wait_until_none_runs(&script.display().to_string());
    }

    /// It is asked in its mode that changes nothing, and what it asks for is refused.
    #[cfg(unix)]
    #[test]
    fn an_acp_agent_may_change_nothing() {
        let dir = Folder::new("one-shot-acp-nothing");
        let asks = r#"{"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"t1","title":"Edit main.rs"},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]}}"#;
        let asks = [Step::Say(asks.into()), Step::ReadFor("\"id\":900".into())];
        let script = cursor_chat(&dir, true, asks.to_vec());
        let cursor = AcpAgent::cursor(&script.display().to_string());
        let shot = OneShot::start(
            Ask::acp(cursor, dir.to_path_buf(), "q".into()),
            Signal::new(),
        );
        assert_eq!(outcome(&shot), Ok("Parser: read tabs".to_string()));
        let received = received(&dir);
        let of = |key: &str, value: Value| {
            let found = received.iter().find(|line| line[key] == value);
            found.unwrap_or_else(|| panic!("no {value} in {received:?}"))
        };
        let mode = of("method", json!("session/set_mode"));
        assert_eq!(mode["params"]["modeId"], "ask");
        let answer = of("id", json!(900));
        assert_eq!(answer["result"]["outcome"]["outcome"], "cancelled");
    }

    /// Cursor signed out offers Glint's Sign In; an added agent signs in from a chat with it.
    #[cfg(unix)]
    #[test]
    fn an_acp_agent_signed_out() {
        let dir = Folder::new("one-shot-acp-signed-out");
        // Every `session/new` is refused for want of a sign-in, after Cursor's own too.
        let refused = r#"{"error":{"code":-32000,"message":"Authentication required"}}"#;
        let answers = [
            ("session/new", &[][..], refused),
            ("authenticate", &[], "{}"),
        ];
        let script = fake::acp::responder(&dir, fake::acp::INITIALIZED, &answers).expect("script");
        let ask = question(Agent::Cursor, &script, &dir, "q");
        let shot = OneShot::start(ask, Signal::new());
        assert_eq!(outcome(&shot), Err(signed_out()));
        let added = AcpAgent {
            id: "gemini".into(),
            name: "Gemini CLI".into(),
            start: crate::acp::Start::Launch(crate::acp::launch::Launch {
                program: script,
                launcher_args: Vec::new(),
                args: vec!["--experimental-acp".into()],
                env: Vec::new(),
                via: crate::acp::launch::Via::Command,
            }),
        };
        let shot = OneShot::start(
            Ask::acp(added, dir.to_path_buf(), "q".into()),
            Signal::new(),
        );
        let why = Failure::new("not signed in: sign in from a chat with it");
        assert_eq!(outcome(&shot), Err(why));
    }

    /// The person's own command runs through the shell, so a pipe works as they write it, in
    /// the folder, with the question on its stdin.
    #[cfg(unix)]
    #[test]
    fn a_command_answers() {
        let dir = Folder::new("one-shot-command");
        let line = "cat > got.txt; pwd > where.txt; printf '\"Docs: say hi\"\\n' | cat";
        let ask = Ask::command(line, dir.to_path_buf(), "the prompt\n+diff".into());
        let shot = OneShot::start(ask, Signal::new());
        assert_eq!(outcome(&shot), Ok("Docs: say hi".to_string()));
        let wrote = |name: &str| std::fs::read_to_string(dir.join(name)).expect("written");
        assert_eq!(wrote("got.txt"), "the prompt\n+diff");
        assert_eq!(
            std::fs::canonicalize(wrote("where.txt").trim()).expect("pwd"),
            std::fs::canonicalize(&*dir).expect("dir")
        );
    }

    /// A command that fails is told by its last line, also when its words look like a CLI's
    /// sign-in; one that runs past the limit is ended with what its shell started.
    #[cfg(unix)]
    #[test]
    fn a_failing_command_says_why() {
        let dir = Folder::new("one-shot-command-fails");
        let ask = |line: &str| Ask::command(line, dir.to_path_buf(), "q".into());
        for (line, why) in [
            (
                "cat >/dev/null; echo 'loading model' >&2; echo 'model not found: tiny' >&2; exit 3",
                "model not found: tiny",
            ),
            (
                "cat >/dev/null; echo 'Not logged in' >&2; exit 1",
                "Not logged in",
            ),
        ] {
            let shot = OneShot::start(ask(line), Signal::new());
            assert_eq!(outcome(&shot), Err(Failure::new(why)));
        }
        let marker = format!("glint-one-shot-{}", std::process::id());
        // Two commands, or the shell of a Mac becomes the sleep itself and loses the marker.
        let mut late = ask(&format!(
            "cat >/dev/null; sh -c 'sleep 300; : {marker}' | cat"
        ));
        late.limit = Duration::from_millis(300);
        let shot = OneShot::start(late, Signal::new());
        assert_eq!(outcome(&shot), Err(Failure::new("took too long")));
        wait_until_none_runs(&marker);
    }

    #[test]
    fn the_prompt_holds_the_style_and_the_diff() {
        let subjects: Vec<String> = (1..=12).map(|n| format!("Area: change {n}")).collect();
        let prompt = commit_prompt(
            Some("Subjects are `Area: what changed`"),
            &subjects,
            b"diff --git a/x b/x\n+new line\n",
        );
        assert!(prompt.starts_with(COMMIT_PROMPT), "{prompt}");
        let instructions = prompt
            .find("Subjects are `Area: what changed`")
            .expect("instructions");
        let first = prompt.find("- Area: change 1\n").expect("subjects");
        let diff = prompt
            .find("diff --git a/x b/x\n+new line\n")
            .expect("diff");
        assert!(instructions < first && first < diff, "{prompt}");
        // The last 10 subjects, no more.
        assert!(prompt.contains("- Area: change 10\n"));
        assert!(!prompt.contains("change 11"));
        // No instructions: none of their heading.
        let plain = commit_prompt(None, &[], b"+x\n");
        assert!(!plain.contains("instructions"), "{plain}");
        assert!(plain.ends_with("+x\n"));
    }

    #[test]
    fn a_long_diff_is_cut() {
        let diff = vec![b'a'; DIFF_LIMIT + 5_000];
        let prompt = commit_prompt(None, &[], &diff);
        let kept = prompt.matches('a').count();
        // "a" also stands in the words of the prompt and the note.
        assert!((DIFF_LIMIT..DIFF_LIMIT + 100).contains(&kept), "{kept}");
        assert!(
            prompt.contains("[The diff was cut: only its first 200000 of 205000 bytes are shown.]"),
            "{}",
            &prompt[prompt.len() - 200..]
        );
        // A cut through a character keeps whole characters.
        let mut diff = vec![b'a'; DIFF_LIMIT - 1];
        diff.extend("é".repeat(10).as_bytes());
        let prompt = commit_prompt(None, &[], &diff);
        assert!(!prompt.contains('\u{FFFD}'));
    }

    #[test]
    fn fences_are_taken_off() {
        assert_eq!(clean_reply("```\nFix it\n```"), "Fix it");
        assert_eq!(
            clean_reply("```text\nFix it\n\nWhy.\n```\n"),
            "Fix it\n\nWhy."
        );
        assert_eq!(clean_reply("\"Fix it\""), "Fix it");
        assert_eq!(clean_reply("`Fix it`"), "Fix it");
        assert_eq!(clean_reply("  Fix it\n"), "Fix it");
        // Quotes inside a message stay.
        assert_eq!(
            clean_reply("Say \"hi\" in the banner"),
            "Say \"hi\" in the banner"
        );
    }
}
