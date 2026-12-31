//! Past sessions of an ACP agent for a project: listed with
//! `session/list` and read back with `session/load`, whose replay rebuilds
//! the conversation.
//!
//! The agent keeps its sessions itself and answers for them over the same
//! protocol a chat speaks, so each call here starts the agent, asks and lets
//! it go. That takes a second or so: callers run these off the UI thread.

use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_platform::process::{Spawn as _, kill_tree};
use serde_json::{Value, json};

use super::updates::recorded;
use super::{AUTH_REQUIRED, AcpAgent, Start, args, initialize_params};
use crate::agent::Agent;
use crate::effect::Effect;
use crate::history::{ChatFolder, SessionSummary, in_folder, newest_first};
use crate::paths;
use crate::process::ProgramError;
use crate::process::find_agent;
use crate::thread::Thread;

/// How long one answer may take (a long session replays for a while).
const PATIENCE: Duration = Duration::from_secs(30);

/// Pages of `session/list` asked for at most.
const PAGES: usize = 5;

/// Pages of each folder the search's listing of every session asks for at most
/// ([`list_every_in`]): an agent that names a new page after so many is not listed past them,
/// and that listing names not every session.
const EVERY_PAGE: usize = 1_000;

/// Says, between the lines an agent sends, whether a call should end now, and why (a
/// stop, a time limit): [`Call::open_ending`].
pub(super) type Ending = Box<dyn FnMut() -> Option<io::Error>>;

/// How long a call that can be ended waits at most for one answer, should its ending
/// never say so.
const ENDING_PATIENCE: Duration = Duration::from_secs(600);

/// How often a call that can be ended looks whether it should be.
const ENDING_POLL: Duration = Duration::from_millis(25);

/// An agent started for one question or two (the history's, and a commit message's
/// throwaway chat, see [`super::ask`]).
pub(super) struct Call {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next: u64,
    /// What `initialize` answered.
    capabilities: Value,
    auth_methods: Vec<String>,
    /// Cursor, which signs in with its stored sign-in when asked; any other
    /// agent's refusal for want of a sign-in lists nothing.
    cursor: bool,
    /// Whether to end before an answer comes ([`Call::open_ending`]).
    ending: Option<Ending>,
}

impl Call {
    /// Starts `agent` in `cwd`, as a chat starts it, and shakes hands.
    fn open(agent: &AcpAgent, cwd: &Path) -> io::Result<Self> {
        Self::open_ending(agent, cwd, None)
    }

    /// [`Call::open`], where `ending` may end any wait for an answer, the handshake's
    /// included, with its error.
    pub(super) fn open_ending(
        agent: &AcpAgent,
        cwd: &Path,
        ending: Option<Ending>,
    ) -> io::Result<Self> {
        // Not in a folder the person has not trusted, where it could run the folder's own
        // hooks and servers ([`super::starts_in`]).
        if !super::starts_in(cwd) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                ProgramError::Untrusted {
                    name: agent.name.clone(),
                },
            ));
        }
        let mut command = match &agent.start {
            Start::Cursor { configured } => {
                let path = find_agent(Agent::Cursor, configured).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        ProgramError::not_found(Agent::Cursor, configured),
                    )
                })?;
                let mut command = glint_platform::command(path);
                crate::program_path::apply(&mut command, Some(cwd));
                command.args(args(Agent::Cursor));
                command
            }
            Start::Launch(launch) => {
                let mut command = glint_platform::command(&launch.program);
                // Before the agent's own variables, as a chat starts it.
                crate::program_path::apply(&mut command, Some(cwd));
                command
                    .args(launch.all_args())
                    .envs(launch.env.iter().map(|(name, value)| (name, value)));
                command
            }
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let cwd = paths::plain(cwd);
        if cwd.is_dir() {
            command.current_dir(cwd);
        }
        let mut child = command.spawn_alone()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut call = Self {
            child,
            stdin,
            lines,
            next: 0,
            capabilities: Value::Null,
            auth_methods: Vec::new(),
            cursor: agent.is_cursor(),
            ending,
        };
        // What a chat's handshake says (a terminal for a sign-in included).
        let (init, _) = call.request("initialize", initialize_params())?;
        call.capabilities = init
            .get("agentCapabilities")
            .cloned()
            .unwrap_or(Value::Null);
        call.auth_methods = init
            .get("authMethods")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|method| method.get("type").and_then(Value::as_str) != Some("terminal"))
            .filter_map(|method| method.get("id").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        Ok(call)
    }

    fn send(&mut self, message: &Value) -> io::Result<()> {
        writeln!(self.stdin, "{message}")?;
        self.stdin.flush()
    }

    /// Asks `method` and waits for the answer; what the agent reported
    /// meanwhile (`session/update`s) comes with it.
    pub(super) fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> io::Result<(Value, Vec<Value>)> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        // A call that can be ended waits as long as its ending allows: a model's turn
        // takes longer than a listing.
        let patience = if self.ending.is_some() {
            ENDING_PATIENCE
        } else {
            PATIENCE
        };
        let deadline = Instant::now() + patience;
        let mut updates = Vec::new();
        loop {
            if let Some(ending) = self.ending.as_mut()
                && let Some(error) = ending()
            {
                return Err(error);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = if self.ending.is_some() {
                left.min(ENDING_POLL)
            } else {
                left
            };
            let line = match self.lines.recv_timeout(wait) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) if !left.is_zero() && wait < left => {
                    continue;
                }
                // The agent ended (a bad flag, a crash): not a wait that ran out.
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!("it ended before it answered {method}"),
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("no answer to {method}"),
                    ));
                }
            };
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match (
                message.get("method").and_then(Value::as_str),
                message.get("id"),
            ) {
                (Some("session/update"), None) => {
                    if let Some(update) = message.get("params").and_then(|p| p.get("update")) {
                        updates.push(update.clone());
                    }
                }
                // A permission is never given here: the call changes nothing (ACP's
                // answer for a request that was not granted).
                (Some("session/request_permission"), Some(asked_id)) => {
                    let refusal = json!({
                        "jsonrpc": "2.0",
                        "id": asked_id,
                        "result": { "outcome": { "outcome": "cancelled" } },
                    });
                    self.send(&refusal)?;
                }
                // Nothing here answers for the person.
                (Some(asked), Some(asked_id)) => {
                    let refusal = json!({
                        "jsonrpc": "2.0",
                        "id": asked_id,
                        "error": { "code": -32601, "message": format!("{asked} is not supported") },
                    });
                    self.send(&refusal)?;
                }
                (None, Some(answered)) if answered.as_u64() == Some(id) => {
                    if let Some(error) = message.get("error") {
                        let text = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("the request failed")
                            .to_string();
                        let kind =
                            if error.get("code").and_then(Value::as_i64) == Some(AUTH_REQUIRED) {
                                io::ErrorKind::PermissionDenied
                            } else {
                                io::ErrorKind::Other
                            };
                        return Err(io::Error::new(kind, text));
                    }
                    return Ok((
                        message.get("result").cloned().unwrap_or(Value::Null),
                        updates,
                    ));
                }
                _ => {}
            }
        }
    }

    /// [`Call::request`], once more after `authenticate` with Cursor's stored
    /// sign-in where it asks for one.
    pub(super) fn request_signed_in(
        &mut self,
        method: &str,
        params: Value,
    ) -> io::Result<(Value, Vec<Value>)> {
        match self.request(method, params.clone()) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied && self.cursor => {
                let Some(method_id) = self.auth_methods.first().cloned() else {
                    return Err(error);
                };
                self.request("authenticate", json!({ "methodId": method_id }))?;
                self.request(method, params)
            }
            answered => answered,
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        kill_tree(&mut self.child);
        if let Err(error) = self.child.wait() {
            log::warn!("could not wait for a process: {error}");
        }
    }
}

/// When a session was last touched, from its ISO 8601 `updatedAt`.
fn updated(session: &Value) -> Option<SystemTime> {
    let text = session.get("updatedAt").and_then(Value::as_str)?;
    let when = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    let millis = u64::try_from(when.timestamp_millis()).ok()?;
    Some(UNIX_EPOCH + Duration::from_millis(millis))
}

/// The sessions of a `session/list` answer as the history shows them.
pub(crate) fn summaries(agent: Agent, result: &Value) -> Vec<SessionSummary> {
    result
        .get("sessions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|session| {
            let id = session.get("sessionId").and_then(Value::as_str)?;
            let title = session
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or("Untitled chat");
            Some(SessionSummary {
                id: id.to_string(),
                title: title.lines().next().unwrap_or(title).to_string(),
                modified: updated(session).unwrap_or(UNIX_EPOCH),
                path: PathBuf::new(),
                agent,
                folder: PathBuf::new(),
                branch: None,
                profile: None,
                machine: None,
            })
        })
        .collect()
}

/// What [`list_offered_in`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    /// The sessions, newest first.
    pub sessions: Vec<SessionSummary>,
    /// The agent was not asked: it starts only in a folder the person trusts
    /// ([`super::starts_in`]). Chats says so, so no one takes it for having no chats.
    pub untrusted: bool,
    /// Why the agent could not list its sessions, in its own words, when it was asked and failed
    /// (not for want of being installed): Chats says so.
    pub error: Option<String>,
    /// It named every session the agent has of the folders: each folder was listed to its last
    /// page, none failed partway, and none was left out past the limit. Glint deletes the text it
    /// kept of a chat only such a listing leaves out.
    pub complete: bool,
    /// The agent may have older sessions than it gave: a folder's pages were left unasked, or
    /// sessions fell past the limit. The search asks for every one then.
    pub cut: bool,
    /// The agent answered and gives its sessions to no other app: it does not list them, or
    /// lists them and cannot load one.
    pub keeps_to_itself: bool,
}

/// `agent`'s sessions recorded for each of `folders` (the project and its
/// linked worktrees), newest first, at most `limit`, each knowing its folder.
/// One process answers for all of them, started in the first. One that lists its
/// sessions but cannot load them (`loadSession`) lists none: its rows could not
/// be opened. Empty when the agent is not there or does not answer.
pub fn list_offered_in(agent: &AcpAgent, folders: &[ChatFolder], limit: usize) -> Listed {
    listed_in(agent, folders, limit, PAGES)
}

/// Every session `agent` has recorded for each of `folders`, as [`list_offered_in`] lists them but
/// past any limit and up to a thousand pages of each folder: the search by text asks for them all
/// where a list's answer was cut, page after page until the agent says there is no more. A page
/// with no session that names another is no end, and an empty cursor names no page. A cursor it was
/// asked with before (cursors that go round), or a page past the thousandth, ends a folder's list
/// there: the listing is then not [`complete`](Listed::complete).
pub fn list_every_in(agent: &AcpAgent, folders: &[ChatFolder]) -> Listed {
    listed_in(agent, folders, usize::MAX, EVERY_PAGE)
}

/// `agent`'s sessions of `folders`, newest first, at most `limit`, asking at most `pages`
/// pages of each folder.
fn listed_in(agent: &AcpAgent, folders: &[ChatFolder], limit: usize, pages: usize) -> Listed {
    let who = agent.agent();
    let Some(first) = folders.first() else {
        return Listed::default();
    };
    // The folders as other programs name them (see [`paths::plain`]): the
    // agent is started in one and asked about each by that name.
    let first = &paths::plain(&first.path);
    // The agent is not started in a folder the person has not trusted: it is not asked. One
    // that is not installed has no chats to hold back, and says nothing, as anywhere.
    if !super::starts_in(first) {
        let installed = match &agent.start {
            Start::Cursor { configured } => find_agent(Agent::Cursor, configured).is_some(),
            // Found already: its launch is known only once its program is there.
            Start::Launch(_) => true,
        };
        return Listed {
            untrusted: installed,
            ..Listed::default()
        };
    }
    // Every folder was listed to its last page: no page failed, none was left unasked.
    let mut whole = false;
    // A folder's pages were left unasked: it has older sessions than were listed.
    let mut cut = false;
    let mut keeps_to_itself = false;
    let mut listed = || -> io::Result<Vec<SessionSummary>> {
        let mut call = Call::open(agent, first)?;
        let listable = call
            .capabilities
            .get("sessionCapabilities")
            .and_then(|session| session.get("list"))
            .is_some_and(|list| !list.is_null());
        let loadable = call
            .capabilities
            .get("loadSession")
            .and_then(Value::as_bool)
            == Some(true);
        if !listable || (!loadable && !agent.is_cursor()) {
            keeps_to_itself = true;
            return Ok(Vec::new());
        }
        let mut all = Vec::new();
        whole = true;
        for (index, folder) in folders.iter().enumerate() {
            let cwd = paths::plain(&folder.path);
            let mut found = Vec::new();
            let mut cursor: Option<String> = None;
            // The cursors asked with: one named again would go round for ever.
            let mut asked = HashSet::new();
            for _ in 0..pages {
                let mut params = json!({ "cwd": cwd });
                if let Some(cursor) = &cursor {
                    params["cursor"] = json!(cursor);
                }
                let result = match call.request_signed_in("session/list", params) {
                    Ok((result, _)) => result,
                    // A worktree the agent cannot list leaves the others listed.
                    Err(error) if index > 0 => {
                        log::debug!(
                            "{}: could not list the sessions of {}: {error}",
                            agent.id,
                            cwd.display()
                        );
                        whole = false;
                        break;
                    }
                    Err(error) => return Err(error),
                };
                found.extend(summaries(who, &result));
                // An empty cursor names no page: some agents end their list with one. A page
                // with no session that names another is no end (an agent may leave out the
                // sessions of other folders after it paged).
                cursor = result
                    .get("nextCursor")
                    .and_then(Value::as_str)
                    .filter(|next| !next.is_empty())
                    .map(str::to_string);
                let Some(next) = &cursor else {
                    break;
                };
                if found.len() >= limit || !asked.insert(next.clone()) {
                    break;
                }
            }
            // Pages were left (unasked, or named again): the older sessions were not listed.
            if cursor.is_some() {
                whole = false;
                cut = true;
            }
            all.extend(in_folder(found, folder));
        }
        Ok(all)
    };
    let mut failed = None;
    let mut complete = false;
    let sessions = match listed() {
        Ok(all) => {
            let mut sessions = newest_first(all, usize::MAX);
            // Those past the limit are left out.
            let past = sessions.len() > limit;
            complete = whole && !past;
            cut |= past;
            sessions.truncate(limit);
            sessions
        }
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                log::debug!("{}: could not list sessions: {error}", agent.id);
                failed = Some(error.to_string());
            }
            Vec::new()
        }
    };
    Listed {
        sessions,
        untrusted: false,
        error: failed,
        complete,
        cut,
        keeps_to_itself,
    }
}

/// Reads Cursor's session `id` back as a conversation ([`load_for`]);
/// `program` is its path setting.
pub fn load(agent: Agent, program: &str, id: &str, cwd: &Path) -> io::Result<Thread> {
    match agent {
        Agent::Cursor => load_for(&AcpAgent::cursor(program), id, cwd),
        other => Err(io::Error::other(format!(
            "{} is read back with the way it starts",
            other.product()
        ))),
    }
}

/// Reads the session `id` of `agent` back as a conversation (the next
/// message continues it).
pub fn load_for(agent: &AcpAgent, id: &str, cwd: &Path) -> io::Result<Thread> {
    // The folder as other programs name it (see [`paths::plain`]): the agent
    // is started in it and asked about it by that name.
    let cwd = &paths::plain(cwd);
    let mut call = Call::open(agent, cwd)?;
    if call
        .capabilities
        .get("loadSession")
        .and_then(Value::as_bool)
        != Some(true)
    {
        // Unsupported: the chat says it in its own words.
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{} cannot load an earlier session", agent.name),
        ));
    }
    let (_, updates) = call.request_signed_in(
        "session/load",
        json!({ "sessionId": id, "cwd": cwd, "mcpServers": [] }),
    )?;
    Ok(rebuilt(agent.agent(), id, &updates, cwd))
}

/// A replayed session (`session`) as a conversation: idle, nothing pending, with the fork cursors
/// the replay named.
pub(crate) fn rebuilt(agent: Agent, session: &str, updates: &[Value], cwd: &Path) -> Thread {
    let now = Instant::now();
    let mut thread = Thread::with_agent(agent);
    for effect in recorded(updates, cwd) {
        match effect {
            Effect::Message(message) => thread.apply(message, now),
            Effect::Denied(id) => thread.deny_tool(&id),
            Effect::Revise(id, input) => thread.revise_tool(&id, input),
            Effect::Retool(id, name, input) => thread.retool_tool(&id, name, input),
            Effect::Point {
                at,
                before_message: true,
            } => thread.add_mark_before_next(session, &at),
            Effect::Point { at, .. } => {
                let after = thread.last_entry();
                thread.add_mark(after, session, &at);
            }
            Effect::Joined => thread.last_message_joined(),
        }
    }
    thread.loaded(now);
    thread
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::fake::{self, acp::INITIALIZED, acp::responder};
    use crate::test_chat::Folder;
    use crate::thread::EntryKind;
    use crate::tools;

    /// What the agent was sent.
    fn sent(dir: &Path) -> Vec<Value> {
        fake::received(dir)
            .iter()
            .map(|line| serde_json::from_str(line).expect("JSON"))
            .collect()
    }

    /// The methods the agent was asked, in order.
    fn asked(dir: &Path) -> Vec<String> {
        sent(dir)
            .iter()
            .filter_map(|message| message["method"].as_str().map(str::to_string))
            .collect()
    }

    /// Cursor, played by `script`.
    fn cursor(script: &Path) -> AcpAgent {
        AcpAgent::cursor(&script.display().to_string())
    }

    /// An added agent started by `script`, as a chat starts it.
    fn added(script: &Path) -> AcpAgent {
        AcpAgent {
            id: "gemini".into(),
            name: "Gemini CLI".into(),
            start: Start::Launch(crate::acp::launch::Launch {
                program: script.to_path_buf(),
                launcher_args: Vec::new(),
                args: vec!["--acp".into()],
                env: Vec::new(),
                via: crate::acp::launch::Via::Command,
            }),
        }
    }

    /// An ACP agent lists the sessions of the project folder and of each linked worktree, in one
    /// process, newest first; each row knows its folder and branch, and has the first line of its
    /// title.
    #[test]
    fn sessions_of_every_worktree() {
        let dir = Folder::new("acp-worktrees");
        let project = dir.join("project");
        let worktree = project.join(".glint").join("worktrees").join("fix-it");
        std::fs::create_dir_all(&worktree).unwrap();
        let in_worktree = format!(r#"session/list","params":{{"cwd":"{}"#, worktree.display());
        #[rustfmt::skip]
        let script = responder(&dir, INITIALIZED, &[
            (&in_worktree, &[], r#"{"sessions":[
                {"sessionId":"w1","cwd":"wt","title":"Fix the caret\nand more","updatedAt":"2026-11-24T11:18:03.207Z"}]}"#),
            ("session/list", &[], r#"{"sessions":[
                {"sessionId":"p1","cwd":"p","title":"Explain the keymap","updatedAt":"2026-11-20T09:00:00.000Z"},
                {"sessionId":"p2","cwd":"p","updatedAt":"2026-11-21T00:00:00Z"}]}"#),
        ])
        .unwrap();
        let folders = [
            ChatFolder::project(&project),
            ChatFolder::worktree(&worktree, "glint/fix-it"),
        ];
        let listed = list_offered_in(&cursor(&script), &folders, 10);
        let rows: Vec<_> = listed
            .sessions
            .iter()
            .map(|row| (&*row.id, &*row.title, &*row.folder, row.branch.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("w1", "Fix the caret", &*worktree, Some("glint/fix-it")),
                ("p2", "Untitled chat", &*project, None),
                ("p1", "Explain the keymap", &*project, None),
            ]
        );
        assert_eq!(
            listed.sessions[0].modified,
            UNIX_EPOCH + Duration::from_millis(1_795_519_083_207)
        );
        assert_eq!(asked(&dir), ["initialize", "session/list", "session/list"]);
        let sent = sent(&dir);
        // Its handshake says what a chat's does.
        assert_eq!(sent[0]["params"], initialize_params());
        let of: Vec<Value> = sent[1..]
            .iter()
            .map(|line| line["params"]["cwd"].clone())
            .collect();
        assert_eq!(of, [json!(project), json!(worktree)]);
    }

    /// An agent that lists its sessions and loads them is listed, its rows its own; one that does
    /// not has no rows. Only Cursor is told to use its stored sign-in, and asked once more then:
    /// never again and again. One that is not installed has no chats, which is no error.
    #[test]
    fn whose_sessions_are_listed() {
        const LISTS: &str = r#"{"list":{}}"#;
        const ONE: &str = r#"{"sessions":[{"sessionId":"g-1","cwd":"/p","title":"Fix the parser","updatedAt":"2026-11-27T10:00:00Z"}]}"#;
        const SIGNED_OUT: &str = r#"{"error":{"code":-32000,"message":"Authentication required"}}"#;
        const BROKEN: &str = r#"{"error":{"code":-32603,"message":"broken"}}"#;
        let refused = Some("Authentication required");
        // An agent, whether it loads a session, what it does with sessions, its answer; its
        // rows, its error, and what it was asked after the handshake.
        #[rustfmt::skip]
        let rows = [
            ("added", true, LISTS, ONE, 1, None, &["session/list"][..]),
            ("added", false, LISTS, ONE, 0, None, &[]),
            ("added", true, LISTS, SIGNED_OUT, 0, refused, &["session/list"]),
            ("cursor", true, LISTS, SIGNED_OUT, 0, refused, &["session/list", "authenticate", "session/list"]),
            ("cursor", true, LISTS, BROKEN, 0, Some("broken"), &["session/list"]),
            ("cursor", true, "{}", ONE, 0, None, &[]),
        ];
        for (index, (who, loads, sessions, answer, count, error, methods)) in
            rows.into_iter().enumerate()
        {
            let dir = Folder::new(&format!("acp-listed-{index}"));
            let initialized = format!(
                r#"{{"protocolVersion":1,"agentCapabilities":{{"loadSession":{loads},"sessionCapabilities":{sessions}}},"authMethods":[{{"id":"google","name":"Log in with Google"}}]}}"#
            );
            let answers: [(&str, &[&str], &str); 2] =
                [("session/list", &[], answer), ("authenticate", &[], "{}")];
            let script = responder(&dir, &initialized, &answers).unwrap();
            let agent = if who == "cursor" {
                cursor(&script)
            } else {
                added(&script)
            };
            let listed = list_offered_in(&agent, &[ChatFolder::project(&dir)], 10);
            let row = format!("row {index}, {who}");
            assert_eq!(
                (listed.sessions.len(), listed.error.as_deref()),
                (count, error),
                "{row}"
            );
            assert!(listed.sessions.iter().all(|one| one.agent == agent.agent()));
            // Neither asked for them nor refused: it does not give them.
            assert_eq!(listed.keeps_to_itself, methods.is_empty(), "{row}");
            assert_eq!(asked(&dir)[1..], *methods, "{row}");
            if !loads {
                let Err(error) = load_for(&agent, "g-1", &dir) else {
                    panic!("it loads nothing");
                };
                let said = "Gemini CLI cannot load an earlier session";
                assert_eq!(error.to_string(), said);
            }
        }
        let missing = AcpAgent::cursor("/nonexistent/cursor-agent");
        let listed = list_offered_in(&missing, &[ChatFolder::project(Path::new("/tmp"))], 10);
        assert_eq!((listed.sessions, listed.error), (Vec::new(), None));
    }

    #[test]
    fn a_session_is_read_back_from_its_replay() {
        let dir = Folder::new("acp-load");
        let script = responder(
            &dir,
            INITIALIZED,
            &[(
                "session/load",
                &[
                    r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Read main.rs"}}"#,
                    r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":" and explain it"}}"#,
                    r#"{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Reading it first."}}"#,
                    r#"{"sessionUpdate":"tool_call","toolCallId":"replay-0-1","title":"Read main.rs","kind":"read","status":"pending","rawInput":{"path":"main.rs"},"locations":[{"path":"main.rs"}]}"#,
                    r#"{"sessionUpdate":"tool_call_update","toolCallId":"replay-0-1","status":"completed"}"#,
                    r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"It prints hello."}}"#,
                    r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Thanks"}}"#,
                    r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"You're welcome."}}"#,
                ],
                r#"{"modes":null}"#,
            )],
        )
        .unwrap();
        let thread = load(Agent::Cursor, &script.display().to_string(), "s-1", &dir).unwrap();
        assert_eq!(thread.agent(), Agent::Cursor);
        assert!(!thread.is_running());
        let shown: Vec<String> = thread
            .entries()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } => Some(format!("user: {text}")),
                EntryKind::Text { text, .. } => Some(format!("text: {text}")),
                EntryKind::Thinking { .. } => Some("thinking".into()),
                EntryKind::Tool(tool) => {
                    Some(format!("tool: {}", tools::describe(tool, Some(&dir)).title))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            shown,
            [
                "user: Read main.rs and explain it",
                "thinking",
                "tool: Read main.rs",
                "text: It prints hello.",
                "user: Thanks",
                "text: You're welcome."
            ]
        );
        let load: Value = serde_json::from_str(&fake::received(&dir)[1]).unwrap();
        assert_eq!(load["method"], "session/load");
        assert_eq!(load["params"]["sessionId"], "s-1");
        assert_eq!(load["params"]["mcpServers"], json!([]));
    }

    /// A replay's fork cursors are kept where they come — after what was said so far, or just
    /// before the person's next message — so a chat read back goes back to a message the agent
    /// named a cursor before; a cursor no fork starts from is not kept.
    #[test]
    fn a_replay_keeps_its_fork_cursors() {
        use crate::thread::EntryId;
        let updates: Vec<Value> = [
            r#"{"sessionUpdate":"cursor_update","cursorId":"c-0","capabilities":{"fork":{}},"anchor":{"type":"user_message","position":"before"}}"#,
            r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"first"}}"#,
            r#"{"sessionUpdate":"agent_message_chunk","messageId":"am-1","content":{"type":"text","text":"One."}}"#,
            r#"{"sessionUpdate":"cursor_update","cursorId":"c-1","capabilities":{"fork":{}},"anchor":{"type":"agent_message","messageId":"am-1","position":"after"}}"#,
            r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"second"}}"#,
            r#"{"sessionUpdate":"agent_message_chunk","messageId":"am-2","content":{"type":"text","text":"Two."}}"#,
            r#"{"sessionUpdate":"cursor_update","cursorId":"c-2","capabilities":{"fork":{}},"anchor":{"type":"user_message","position":"before"}}"#,
            r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"third"}}"#,
            r#"{"sessionUpdate":"agent_message_chunk","messageId":"am-3","content":{"type":"text","text":"Three."}}"#,
            r#"{"sessionUpdate":"cursor_update","cursorId":"c-x","anchor":{"type":"agent_message","messageId":"am-3","position":"after"}}"#,
        ]
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
        let thread = rebuilt(Agent::Cursor, "s-1", &updates, Path::new("/p"));
        let messages: Vec<EntryId> = thread
            .entries()
            .iter()
            .filter(|entry| matches!(entry.kind, EntryKind::User { .. }))
            .map(|entry| entry.id)
            .collect();
        let [first, second, third] = messages[..] else {
            panic!("three messages: {:?}", thread.entries())
        };
        assert_eq!(thread.mark_for(Some(first)), Some(("s-1", "c-0")));
        assert_eq!(thread.mark_for(Some(second)), Some(("s-1", "c-1")));
        assert_eq!(thread.mark_for(Some(third)), Some(("s-1", "c-2")));
        assert_eq!(thread.mark_for(None), None, "c-x does not fork");
    }

    /// A listing says whether it named every session the agent has of its folders (Glint deletes
    /// the text it kept of a chat that only such a listing leaves out), and whether it was cut, the
    /// agent having older ones than it gave. A list asks for five pages of a folder and for so many
    /// sessions, the search for every page. An empty page that names another is no end, an empty
    /// cursor names no page, and one asked with before ends the list there.
    #[test]
    fn a_listing_says_whether_it_named_every_session() {
        /// The cursor a page is asked with, the days of its sessions, and the page it names.
        type Page = (&'static str, &'static [u32], Option<&'static str>);
        const SEVEN: &[Page] = &[
            ("", &[7], Some("c2")),
            ("c2", &[6], Some("c3")),
            ("c3", &[5], Some("c4")),
            ("c4", &[4], Some("c5")),
            ("c5", &[3], Some("c6")),
            ("c6", &[2], Some("c7")),
            ("c7", &[1], None),
        ];
        const EMPTY: &[Page] = &[("", &[], Some("c2")), ("c2", &[1], None)];
        const BLANK: &[Page] = &[("", &[1], Some(""))];
        const AGAIN: &[Page] = &[("", &[1], Some("c2")), ("c2", &[1], Some("c2"))];
        const ROUND: &[Page] = &[
            ("", &[3], Some("c2")),
            ("c2", &[2], Some("c3")),
            ("c3", &[1], Some("c2")),
        ];
        const THREE: &[Page] = &[("", &[4, 5, 6], None)];
        let answer = |days: &[u32], next: Option<&str>| {
            let sessions: Vec<Value> = days
                .iter()
                .map(|day| {
                    json!({ "sessionId": day.to_string(), "cwd": "p",
                        "updatedAt": format!("2026-11-{day:02}T10:00:00Z") })
                })
                .collect();
            let mut answer = json!({ "sessions": sessions });
            if let Some(next) = next {
                answer["nextCursor"] = json!(next);
            }
            answer.to_string()
        };
        // The sessions named, whether they are every one, whether the listing was cut.
        let named = |listed: Listed| {
            let ids = listed.sessions.iter().map(|row| row.id.clone());
            (
                ids.collect::<Vec<_>>().join(" "),
                listed.complete,
                listed.cut,
            )
        };
        // What is asked for: so many sessions, or every one as the search does.
        let (list, search) = (Some(10), None);
        #[rustfmt::skip]
        let rows = [
            ("pages past a list's", SEVEN, list, ("7 6 5 4 3", false, true), 5),
            ("pages past a list's", SEVEN, search, ("7 6 5 4 3 2 1", true, false), 7),
            ("an empty page", EMPTY, list, ("1", true, false), 2),
            ("an empty page", EMPTY, search, ("1", true, false), 2),
            ("an empty cursor", BLANK, search, ("1", true, false), 1),
            ("the same cursor again", AGAIN, list, ("1", false, true), 2),
            ("cursors going round", ROUND, search, ("3 2 1", false, true), 3),
            ("more than it is asked for", THREE, Some(2), ("6 5", false, true), 1),
            ("as many as it is asked for", THREE, Some(3), ("6 5 4", true, false), 1),
        ];
        for (index, (what, pages, limit, (ids, complete, cut), count)) in
            rows.into_iter().enumerate()
        {
            let dir = Folder::new(&format!("acp-pages-{index}"));
            // The stand-in takes the first answer that fits: the page of no cursor comes last.
            let answers: Vec<(String, String)> = pages
                .iter()
                .rev()
                .map(|(cursor, days, next)| {
                    let method = match *cursor {
                        "" => "session/list".to_string(),
                        cursor => format!(r#"session/list"*"cursor":"{cursor}"#),
                    };
                    (method, answer(days, *next))
                })
                .collect();
            let answers: Vec<(&str, &[&str], &str)> = answers
                .iter()
                .map(|(method, result)| (&**method, &[][..], &**result))
                .collect();
            let agent = cursor(&responder(&dir, INITIALIZED, &answers).unwrap());
            let folders = [ChatFolder::project(&dir)];
            let listed = match limit {
                Some(limit) => list_offered_in(&agent, &folders, limit),
                None => list_every_in(&agent, &folders),
            };
            let row = format!("{what}, limit {limit:?}");
            assert_eq!(named(listed), (ids.to_string(), complete, cut), "{row}");
            assert_eq!(asked(&dir).len() - 1, count, "{row}");
        }

        // A worktree the agent could not list: the project's sessions, not every one. One that
        // could not list the project named nothing for sure.
        let dir = Folder::new("acp-pages-worktree");
        let project = dir.join("project");
        let worktree = project.join(".glint").join("worktrees").join("fix-it");
        std::fs::create_dir_all(&worktree).unwrap();
        let in_worktree = format!(r#"session/list","params":{{"cwd":"{}"#, worktree.display());
        let one = answer(&[7], None);
        let answers: [(&str, &[&str], &str); 2] = [
            (
                &in_worktree,
                &[],
                r#"{"error":{"code":-32000,"message":"broken"}}"#,
            ),
            ("session/list", &[], &one),
        ];
        let agent = cursor(&responder(&dir, INITIALIZED, &answers).unwrap());
        let folders = [
            ChatFolder::project(&project),
            ChatFolder::worktree(&worktree, "glint/fix-it"),
        ];
        let listed = list_offered_in(&agent, &folders, 10);
        assert_eq!(named(listed), ("7".to_string(), false, false));
        let agent = cursor(&responder(&dir, INITIALIZED, &[]).unwrap());
        let listed = list_offered_in(&agent, &folders, 10);
        assert_eq!(named(listed), (String::new(), false, false));
    }
}
