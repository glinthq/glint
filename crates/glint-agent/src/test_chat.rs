//! What the tests of this crate share: a folder of a test's own, a chat with a stand-in agent
//! ([`crate::fake`]) that works in one, and a step as the chat shows it.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::effect::Effect;
use crate::thread::{Thread, ToolCall};
use crate::tools::{self, DiffKind, DiffLine, Todo, ToolBody};
#[cfg(unix)]
use {
    crate::acp::launch::{Launch, Via},
    crate::agent::Agent,
    crate::fake::{self, Step},
    crate::session::Session,
    crate::thread::EntryKind,
    glint_platform::timing::HANG_GUARD,
    serde_json::Value,
    std::ops::DerefMut,
    std::time::Duration,
};

/// A folder of the test's own, empty, and gone with this value.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new(name: &str) -> Self {
        let path = glint_platform::temp::run_dir(&format!("glint-agent-{name}"));
        std::fs::create_dir_all(&path).expect("the test's folder");
        Self(path)
    }
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Applies what an agent's words came to, as a session does.
pub(crate) fn apply(thread: &mut Thread, effects: Vec<Effect>) {
    for effect in effects {
        match effect {
            Effect::Message(message) => thread.apply(message, Instant::now()),
            Effect::Denied(id) => thread.deny_tool(&id),
            Effect::Revise(id, input) => thread.revise_tool(&id, input),
            Effect::Retool(id, name, input) => thread.retool_tool(&id, name, input),
            Effect::Point { at, .. } => {
                let after = thread.last_entry();
                thread.add_mark(after, "test", &at);
            }
            Effect::Joined => thread.last_message_joined(),
        }
    }
}

/// A step as a chat in `root` shows it: its tool and state, its words, and what it opens to.
pub(crate) fn step(tool: &ToolCall, root: &Path) -> String {
    let view = tools::describe(tool, Some(root));
    let line = |line: &DiffLine| match line.kind {
        DiffKind::Added => format!("+{}", line.text),
        DiffKind::Removed => format!("-{}", line.text),
        DiffKind::Context => format!(" {}", line.text),
        DiffKind::Gap => "…".into(),
    };
    let todo = |todo: &Todo| format!("{} ({:?})", todo.text, todo.state);
    let body = match &view.body {
        ToolBody::None => String::new(),
        ToolBody::Command { command, output } => format!("$ {command} > {output}"),
        ToolBody::Diff(lines) => lines.iter().map(line).collect::<Vec<_>>().join("/"),
        ToolBody::Todos(todos) => todos.iter().map(todo).collect::<Vec<_>>().join("/"),
        ToolBody::Text(text) => text.clone(),
        other => format!("{other:?}"),
    };
    let state = format!("{} {:?}", tool.name, tool.status);
    let mut parts = vec![state, view.title, view.detail.unwrap_or_default(), body];
    parts.retain(|part| !part.is_empty());
    parts.join(" | ")
}

/// Waits until no program runs with `words` in its command line: what was ended has ended.
#[cfg(unix)]
pub(crate) fn wait_until_none_runs(words: &str) {
    use glint_platform::process::Spawn as _;
    let deadline = Instant::now() + HANG_GUARD;
    let runs = || {
        let found = glint_platform::command("pgrep")
            .args(["-f", words])
            .output_alone()
            .expect("pgrep");
        // 1 says that none runs, a higher number that it could not look.
        let code = found.status.code();
        assert!(matches!(code, Some(0 | 1)), "pgrep: {found:?}");
        code == Some(0)
    };
    while runs() {
        assert!(Instant::now() < deadline, "{words} was left running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A program of the test's own in `dir`: the shell script `script`.
#[cfg(unix)]
pub(crate) fn program(dir: &Path, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("stand-in");
    std::fs::write(&path, format!("#!/bin/sh\n{script}")).expect("the script");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&path, runs).expect("made to run");
    path
}

/// A chat with a stand-in agent in a folder of its own, where the stand-in keeps what it was
/// started with and what it read.
#[cfg(unix)]
pub(crate) struct Chat {
    session: Session,
    pub(crate) dir: Folder,
}

#[cfg(unix)]
impl Chat {
    /// A chat with `agent`, played by a script that does `steps`. `name` names the folder.
    pub(crate) fn new(agent: Agent, name: &str, steps: &[Step]) -> Self {
        Self::start(agent, name, steps, Session::with_agent)
    }

    /// The same for a chat opened from the past, which goes on in the session `id`.
    pub(crate) fn resumed(agent: Agent, name: &str, steps: &[Step], id: &str) -> Self {
        Self::start(agent, name, steps, |agent, dir, program| {
            Session::resumed_with(agent, dir, program, id, Thread::new())
        })
    }

    /// The chat `session`, whose stand-in keeps its lines in `dir`.
    pub(crate) fn of(session: Session, dir: Folder) -> Self {
        Self { session, dir }
    }

    /// The chat and the folder of its stand-in, each by itself.
    pub(crate) fn apart(self) -> (Session, Folder) {
        (self.session, self.dir)
    }

    fn start(
        agent: Agent,
        name: &str,
        steps: &[Step],
        open: impl FnOnce(Agent, &Path, &str) -> Session,
    ) -> Self {
        let dir = Folder::new(name);
        let program = fake::write(&dir, steps).expect("the script");
        let mut session = open(agent, &dir, &program.display().to_string());
        if matches!(agent, Agent::Added(_)) {
            // Its launch names its program: no setting does.
            session.set_launch(Launch {
                program,
                launcher_args: Vec::new(),
                args: vec!["--acp".into()],
                env: vec![("AGENT_KEY".into(), "k-1".into())],
                via: Via::Command,
            });
        }
        Self { session, dir }
    }

    /// The person writes `text`.
    pub(crate) fn say(&mut self, text: &str) {
        self.session.send(text, &[], Instant::now());
    }

    /// The person writes `text`, and the turn runs to its end.
    pub(crate) fn turn(&mut self, text: &str) {
        self.say(text);
        self.until("the turn's end", |chat| !chat.thread().is_running());
    }

    /// Takes in what the agent says, and sends what the queue has due as a host does, until
    /// `done` holds.
    pub(crate) fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + HANG_GUARD;
        while !done(self) && Instant::now() < deadline {
            self.session.pump(Instant::now());
            self.session.send_due(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done(self), "{what}: the stand-in did not get there");
    }

    /// The lines the stand-in has read.
    pub(crate) fn read(&self) -> Vec<Value> {
        fake::received(&self.dir)
            .iter()
            .map(|line| serde_json::from_str(line).expect("JSON"))
            .collect()
    }

    /// The lines the stand-in has read, once there are `count`.
    pub(crate) fn lines(&mut self, count: usize) -> Vec<Value> {
        self.until("a line", |chat| fake::received(&chat.dir).len() >= count);
        self.read()
    }

    /// What the host has sent, in order: each request's method, and `(answer)` for an answer.
    pub(crate) fn methods(&self) -> Vec<String> {
        let method = |line: &Value| line["method"].as_str().unwrap_or("(answer)").to_owned();
        self.read().iter().map(method).collect()
    }

    /// The conversation as it stands: the person's messages, one steered into a running turn
    /// with `+ `, what the agent said with `· `, notes with `! `, and `end` where a turn ended,
    /// with why when that is said nowhere else.
    pub(crate) fn told(&self) -> Vec<String> {
        let thread = self.session.thread();
        let entries = thread.entries().iter();
        entries
            .filter_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } if thread.is_steered(entry.id) => {
                    Some(format!("+ {text}"))
                }
                EntryKind::User { text, .. } => Some(text.clone()),
                EntryKind::Text { text, .. } => Some(format!("· {text}")),
                EntryKind::Notice { text, .. } => Some(format!("! {text}")),
                EntryKind::TurnEnd(end) => Some(match end.error.as_deref() {
                    None | Some("") => "end".into(),
                    Some(why) => format!("end: {why}"),
                }),
                _ => None,
            })
            .collect()
    }
}

#[cfg(unix)]
impl Deref for Chat {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.session
    }
}

#[cfg(unix)]
impl DerefMut for Chat {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}
