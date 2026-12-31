//! The sparkle that has an agent write the commit message from the diff, in the Git tool's message
//! field and in a worktree chat's Merge and Pull Request cards.
//!
//! Any agent in Glint can write it, or a command of the person's own ([`Author`]). The app
//! says who may write ([`use_settings`]: `glint.git.messageAgent`, `glint.git.messageCommand`,
//! the agents' paths, `glint.git.messageInstructions`, as a folder's settings have them); the
//! installed CLIs are looked up off the UI thread and kept, and looked up again when the paths
//! change ([`settings_changed`]). [`offer`] says what the sparkle shows: nothing (`off`),
//! dimmed with a reason, or ready with who will write. A [`Writer`] runs one question at a
//! time through [`glint_agent::one_shot`]: dropping it, or [`Writer::stop`], ends it.
//!
//! ```ignore
//! use glint_git_ui::git::write_message::{self, Offer, Scope, Writer};
//! write_message::use_settings(|folder, cx| my_settings(folder, cx), cx);
//! if let Offer::Ready(agent) = write_message::offer(folder, has_changes, trusted, cx) {
//!     self.writer.start(agent, repo, Scope::StagedFirst, |this| &mut this.writer, done, cx);
//! }
//! ```

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_agent::Agent;
use glint_agent::one_shot::{self, Ask, Failure, OneShot, Outcome};
use glint_agent::process::{Signal, find_agent};
use glint_l10n::tr;
use glint_project::git::{GitError, Repository};
use glint_settings::settings::MessageAgent;
use glint_ui::{IconButton, IconName};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Global, IntoElement, ParentElement, SharedString,
    Styled, Subscription, Task, Window, div,
};

/// What the app says about writing messages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// `glint.git.messageAgent`.
    pub agent: MessageAgent,
    /// `glint.git.messageCommand`.
    pub command: Option<String>,
    /// `glint.agent.claudePath` (empty: the usual places).
    pub claude_path: String,
    /// `glint.agent.codexPath` (empty: the usual places).
    pub codex_path: String,
    /// `glint.agent.cursorPath` (empty: the usual places).
    pub cursor_path: String,
    /// `glint.git.messageInstructions`.
    pub instructions: Option<String>,
}

impl Settings {
    /// `glint.git.messageCommand`, when it says something.
    fn command(&self) -> Option<&str> {
        self.command
            .as_deref()
            .map(str::trim)
            .filter(|line| !line.is_empty())
    }
}

/// Which of the built-in agents are installed (an added agent is there while it is listed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    /// Claude Code.
    pub claude: bool,
    /// Codex.
    pub codex: bool,
    /// Cursor's agent.
    pub cursor: bool,
}

/// Who writes a message: an agent of Glint's, or the person's own command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    /// Claude Code, Codex, Cursor or an added agent.
    Agent(Agent),
    /// `glint.git.messageCommand`, as written.
    Command(String),
}

impl Author {
    /// How a toast names it: the agent's product ("Cursor"), or the command's first word in
    /// backticks ("`llm`").
    pub fn name(&self) -> String {
        match self {
            Author::Agent(agent) => agent.product().to_string(),
            // The program, past any `NAME=value` before it.
            Author::Command(line) => {
                let first = line
                    .split_whitespace()
                    .find(|word| !word.contains('='))
                    .unwrap_or("command");
                format!("`{first}`")
            }
        }
    }

    /// The id a failure's Sign In passes ([`SIGN_IN_COMMAND`]): the agents whose sign-in
    /// Glint can run in a terminal.
    pub fn sign_in_id(&self) -> Option<&'static str> {
        match self {
            Author::Agent(agent @ (Agent::Claude | Agent::Codex | Agent::Cursor)) => {
                Some(agent.as_str())
            }
            _ => None,
        }
    }
}

/// The settings of a folder (`None`: the person's own).
type Resolve = Arc<dyn Fn(Option<&Path>, &App) -> Settings>;

#[derive(Default)]
struct State {
    resolve: Option<Resolve>,
    /// The paths the CLIs were looked up for.
    looked_up: (String, String, String),
    /// For `looked_up`; `None` while they are looked up.
    installed: Option<Installed>,
    /// The CLIs are being looked up for `looked_up`.
    looking: bool,
    /// The lookup, kept here so that it ends with the app: a detached one would come back
    /// to an app that is gone.
    _lookup: Option<Task<()>>,
    /// The agent of the chat that sent a message last.
    last_chat: Option<Agent>,
    /// Each folder's settings, as `resolve` gave them: a project's own file is read from
    /// disk, and the sparkle asks on every frame. Emptied when the settings change.
    folders: RefCell<HashMap<PathBuf, Settings>>,
}

impl Global for State {}

/// Takes the app's settings, as `resolve` gives them for a folder, and looks the CLIs up.
pub fn use_settings(resolve: impl Fn(Option<&Path>, &App) -> Settings + 'static, cx: &mut App) {
    let state = cx.default_global::<State>();
    state.resolve = Some(Arc::new(resolve));
    // Looked up again, whatever was known.
    state.installed = None;
    state.looking = false;
    settings_changed(cx);
}

/// The settings for `folder` (`None`: the person's own).
fn settings(folder: Option<&Path>, cx: &App) -> Settings {
    let Some(state) = cx.try_global::<State>() else {
        return Settings::default();
    };
    let Some(resolve) = state.resolve.clone() else {
        return Settings::default();
    };
    let Some(folder) = folder else {
        return resolve(None, cx);
    };
    if let Some(known) = state.folders.borrow().get(folder) {
        return known.clone();
    }
    let found = resolve(Some(folder), cx);
    state
        .folders
        .borrow_mut()
        .insert(folder.to_path_buf(), found.clone());
    found
}

/// The settings changed: when an agent's path did, the CLIs are looked up again, off the UI
/// thread, and the windows drawn again once it is known.
pub fn settings_changed(cx: &mut App) {
    if let Some(state) = cx.try_global::<State>() {
        state.folders.borrow_mut().clear();
    }
    let settings = settings(None, cx);
    let paths = (
        settings.claude_path,
        settings.codex_path,
        settings.cursor_path,
    );
    let state = cx.default_global::<State>();
    // Known, or being looked up, for these paths.
    if state.looked_up == paths && (state.installed.is_some() || state.looking) {
        return;
    }
    state.looked_up = paths.clone();
    state.installed = None;
    state.looking = true;
    let lookup = cx.spawn(async move |cx| {
        let (claude, codex, cursor) = paths.clone();
        let found = cx
            .background_spawn(async move {
                Installed {
                    claude: find_agent(Agent::Claude, &claude).is_some(),
                    codex: find_agent(Agent::Codex, &codex).is_some(),
                    cursor: find_agent(Agent::Cursor, &cursor).is_some(),
                }
            })
            .await;
        cx.update(|cx| {
            let state = cx.default_global::<State>();
            // A later change looks again; this answer is for older paths.
            if state.looked_up == paths {
                state.installed = Some(found);
                state.looking = false;
            }
            cx.refresh_windows();
        });
    });
    cx.default_global::<State>()._lookup = Some(lookup);
}

/// Notes that a chat with `agent` sent a message: `auto` writes with its agent next.
pub fn chat_used(agent: Agent, cx: &mut App) {
    cx.default_global::<State>().last_chat = Some(agent);
}

/// The built-in agents `auto` falls back to, in order.
const FIRST_INSTALLED: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Cursor];

/// Who writes, or why no one can: `setting`'s agent, if `has` it (installed, or listed for an
/// added one; `find` finds an added agent by its id); `command` for `command`; for `auto` the
/// command when it is set, else the agent of the chat used last, else the first installed of
/// Claude Code, Codex and Cursor. `off` is the caller's ([`Offer::Hidden`]).
pub fn choose(
    setting: &MessageAgent,
    last_chat: Option<Agent>,
    has: &dyn Fn(Agent) -> bool,
    command: Option<&str>,
    find: &dyn Fn(&str) -> Option<Agent>,
) -> Result<Author, Why> {
    let named = |agent: Agent| {
        if has(agent) {
            Ok(Author::Agent(agent))
        } else {
            Err(Why::NoAgent(Some(agent)))
        }
    };
    match setting {
        MessageAgent::Off => Err(Why::NoAgent(None)),
        MessageAgent::Claude => named(Agent::Claude),
        MessageAgent::Codex => named(Agent::Codex),
        MessageAgent::Cursor => named(Agent::Cursor),
        MessageAgent::Command => command
            .map(|line| Author::Command(line.to_string()))
            .ok_or(Why::NoCommand),
        MessageAgent::Added(id) => match find(id) {
            Some(agent) => named(agent),
            None => Err(Why::NotListed(id.clone())),
        },
        MessageAgent::Auto => {
            if let Some(line) = command {
                return Ok(Author::Command(line.to_string()));
            }
            last_chat
                .filter(|agent| has(*agent))
                .or_else(|| FIRST_INSTALLED.into_iter().find(|agent| has(*agent)))
                .map(Author::Agent)
                .ok_or(Why::NoAgent(None))
        }
    }
}

/// What the sparkle shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// No sparkle: `glint.git.messageAgent` is `off`.
    Hidden,
    /// Dimmed, with the reason on hover.
    Dimmed(Why),
    /// Ready: this one writes.
    Ready(Author),
}

/// Why the sparkle is dimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// Nothing to commit.
    NoChanges,
    /// The agent the setting names is not installed (`Some`), or, for `auto`, none of
    /// Claude Code, Codex and Cursor is (`None`).
    NoAgent(Option<Agent>),
    /// The setting names an added agent that is not among the person's agents.
    NotListed(String),
    /// The setting is `command`, and `glint.git.messageCommand` is not set.
    NoCommand,
    /// The CLIs are still being looked for.
    Looking,
    /// The person has not trusted the folder.
    Untrusted,
}

impl Why {
    /// The reason, as the tooltip says it.
    pub fn text(&self, cx: &App) -> SharedString {
        let locale = glint_ui::locale(cx);
        match self {
            Why::NoChanges => tr!(locale, "No changes to describe").into(),
            Why::NoAgent(None) => tr!(
                locale,
                "Install Claude Code, Codex or Cursor to write messages"
            )
            .into(),
            Why::NoAgent(Some(agent)) => tr!(
                locale,
                "Install {agent} to write messages",
                agent = agent.product()
            )
            .into(),
            Why::NotListed(id) => tr!(
                locale,
                "Add {agent} to your agents first",
                agent = id.as_str()
            )
            .into(),
            Why::NoCommand => tr!(locale, "Set glint.git.messageCommand first").into(),
            Why::Looking => tr!(locale, "Looking for agents…").into(),
            Why::Untrusted => tr!(locale, "Trust this folder first").into(),
        }
    }
}

/// What the sparkle of a field shows: `has_changes` (there is something to commit) and
/// `trusted` (the person trusts the folder) come from the field's owner, and the agent is
/// `folder`'s setting. Whether the CLIs are installed is looked up for the person's own
/// paths to them.
pub fn offer(folder: &Path, has_changes: bool, trusted: bool, cx: &App) -> Offer {
    let state = cx.try_global::<State>();
    let settings = settings(Some(folder), cx);
    if settings.agent == MessageAgent::Off {
        return Offer::Hidden;
    }
    if !has_changes {
        return Offer::Dimmed(Why::NoChanges);
    }
    let command = settings.command();
    // A command and an added agent need no lookup: they are not waited for.
    let needs_agents = !(matches!(
        settings.agent,
        MessageAgent::Command | MessageAgent::Added(_)
    ) || (settings.agent == MessageAgent::Auto && command.is_some()));
    let installed = state.and_then(|s| s.installed);
    if needs_agents && installed.is_none() {
        return Offer::Dimmed(Why::Looking);
    }
    let installed = installed.unwrap_or_default();
    let has = |agent: Agent| match agent {
        Agent::Claude => installed.claude,
        Agent::Codex => installed.codex,
        Agent::Cursor => installed.cursor,
        Agent::Added(_) => glint_tools::agents::is_listed(agent, cx),
    };
    let find = |id: &str| glint_tools::agents::find(id, cx);
    let last_chat = state.and_then(|s| s.last_chat);
    let author = match choose(&settings.agent, last_chat, &has, command, &find) {
        Ok(author) => author,
        Err(why) => return Offer::Dimmed(why),
    };
    if !trusted {
        return Offer::Dimmed(Why::Untrusted);
    }
    Offer::Ready(author)
}

/// Which changes a message describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// What is staged, or every change when nothing is (the Git tool: Commit then commits
    /// them all).
    StagedFirst,
    /// Every uncommitted change (a worktree's Merge and Pull Request cards commit them all).
    All,
    /// What the second of two commits changed since the first: a worktree on another machine, whose
    /// uncommitted changes are here as a commit.
    Between(String, String),
}

/// The changes `scope` describes, as a diff: files git does not track yet are added as new
/// files.
pub fn changes(repo: &Repository, scope: Scope) -> Result<Vec<u8>, GitError> {
    let git = |args: &[&str]| repo.run(args);
    const PLAIN: [&str; 2] = ["--no-color", "--no-ext-diff"];
    if let Scope::Between(from, to) = &scope {
        return git(&["diff", PLAIN[0], PLAIN[1], from, to, "--"]);
    }
    if scope == Scope::StagedFirst {
        let staged = git(&["diff", "--cached", PLAIN[0], PLAIN[1]])?;
        if !staged.is_empty() {
            return Ok(staged);
        }
    }
    // A repository with no commit yet has no HEAD: its staged files are the change.
    let mut diff = match git(&["diff", "HEAD", PLAIN[0], PLAIN[1]]) {
        Ok(diff) => diff,
        Err(_) => git(&["diff", "--cached", PLAIN[0], PLAIN[1]])?,
    };
    let untracked = git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    for path in untracked.split(|byte| *byte == 0).filter(|p| !p.is_empty()) {
        let name = String::from_utf8_lossy(path).into_owned();
        diff.extend_from_slice(
            format!("diff --git a/{name} b/{name}\nnew file\n--- /dev/null\n+++ b/{name}\n")
                .as_bytes(),
        );
        // Only a regular file small enough for the prompt is read: a link is never
        // followed (it may point out of the project), and a pipe or a device would block.
        let path = repo.work_dir().join(&name);
        let text = std::fs::symlink_metadata(&path)
            .ok()
            .filter(|meta| meta.is_file() && meta.len() <= one_shot::DIFF_LIMIT as u64)
            .and_then(|_| std::fs::read(&path).ok())
            .filter(|bytes| !bytes.contains(&0));
        match text {
            Some(bytes) => {
                for line in String::from_utf8_lossy(&bytes).lines() {
                    diff.push(b'+');
                    diff.extend_from_slice(line.as_bytes());
                    diff.push(b'\n');
                }
            }
            None => diff.extend_from_slice(b"(binary or large file)\n"),
        }
        if diff.len() > one_shot::DIFF_LIMIT {
            break;
        }
    }
    Ok(diff)
}

/// The branch's last subjects, newest first.
pub fn subjects(repo: &Repository) -> Vec<String> {
    repo.log(one_shot::SUBJECTS)
        .map(|log| log.into_iter().map(|commit| commit.summary).collect())
        .unwrap_or_default()
}

/// The prompt for `repo`'s changes in `scope`, with the project's instructions.
pub fn prompt(
    repo: &Repository,
    scope: Scope,
    instructions: Option<&str>,
) -> Result<String, GitError> {
    let diff = changes(repo, scope)?;
    Ok(one_shot::commit_prompt(
        instructions,
        &subjects(repo),
        &diff,
    ))
}

/// One message being written, at most, for a field.
#[derive(Default)]
pub struct Writer {
    job: Option<Job>,
}

struct Job {
    /// Dropping it ends the CLI.
    _task: Task<()>,
    /// What watches the field for the person's typing, which stops the writing.
    _watch: Option<Subscription>,
}

/// What [`Writer::start`]'s owner hears when the message is written, or not: who wrote and
/// how it went.
pub type Done<V> = fn(&mut V, Author, Outcome, &mut Window, &mut Context<V>);

impl Writer {
    /// Whether a message is being written.
    pub fn is_writing(&self) -> bool {
        self.job.is_some()
    }

    /// Stops the writing, if any: the CLI ends and the field stays as it was. Whether one
    /// was stopped.
    pub fn stop(&mut self) -> bool {
        self.job.take().is_some()
    }

    /// Keeps `watch` (a subscription to the field that stops the writing when the person
    /// types) for as long as this message is written.
    pub fn watch(&mut self, watch: Subscription) {
        if let Some(job) = &mut self.job {
            job._watch = Some(watch);
        }
    }

    /// Has `author` write a message for the changes in `scope` of the repository `open`
    /// opens (off the UI thread), in `folder`. `writer` finds this writer in its owner;
    /// `done` gets the outcome, unless the writing was stopped.
    #[allow(clippy::too_many_arguments)]
    pub fn start<V: 'static>(
        &mut self,
        author: Author,
        folder: PathBuf,
        open: impl FnOnce() -> anyhow::Result<Arc<Repository>> + Send + 'static,
        scope: Scope,
        writer: fn(&mut V) -> &mut Writer,
        done: Done<V>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let settings = settings(Some(&folder), cx);
        let by = asker(&author, &settings, cx);
        let instructions = settings.instructions;
        let task = cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_spawn(async move {
                    let failed = |reason| Failure {
                        reason,
                        sign_in: false,
                    };
                    let repo = open().map_err(|error| failed(error.to_string()))?;
                    let prompt = prompt(&repo, scope, instructions.as_deref())
                        .map_err(|error| failed(error.to_string()))?;
                    let cwd = repo.work_dir().to_path_buf();
                    let ask = ask_of(by, cwd, prompt)?;
                    run_one_shot(ask).await
                })
                .await;
            this.update_in(cx, |view, window, cx| {
                // Stopped, or another one started: not this one's to say.
                if writer(view).job.take().is_none() {
                    return;
                }
                done(view, author, outcome, window, cx);
                cx.notify();
            })
            .ok();
        });
        self.job = Some(Job {
            _task: task,
            _watch: None,
        });
        cx.notify();
    }
}

/// How `author` is asked, as the UI thread finds it: its path setting, or an added agent's
/// preparation (New Task asks the same way).
pub fn asker(author: &Author, settings: &Settings, cx: &App) -> Asker {
    match author {
        Author::Command(line) => Asker::Command(line.clone()),
        Author::Agent(Agent::Claude) => Asker::Agent(Agent::Claude, settings.claude_path.clone()),
        Author::Agent(Agent::Codex) => Asker::Agent(Agent::Codex, settings.codex_path.clone()),
        Author::Agent(Agent::Cursor) => Asker::Agent(Agent::Cursor, settings.cursor_path.clone()),
        // An added agent starts as its chat starts it; how is found off this thread.
        Author::Agent(agent @ Agent::Added(_)) => {
            Asker::Added(glint_tools::agents::preparation(*agent, cx))
        }
    }
}

/// The question `prompt` to whom `by` names, run in `cwd`; off the UI thread.
pub fn ask_of(by: Asker, cwd: PathBuf, prompt: String) -> Result<Ask, Failure> {
    let failed = |reason| Failure {
        reason,
        sign_in: false,
    };
    Ok(match by {
        Asker::Agent(agent, configured) => Ask::new(agent, &configured, cwd, prompt),
        Asker::Command(line) => Ask::command(&line, cwd, prompt),
        Asker::Added(None) => {
            return Err(failed("it is not among your agents".into()));
        }
        // Only an agent that is there, as Past Chats starts one: nothing is downloaded or
        // fetched for a one-shot question; a chat does that.
        Asker::Added(Some(preparation)) => match preparation.launch_if_there() {
            Some(launch) => Ask::acp(preparation.acp_agent(launch), cwd, prompt),
            None => {
                return Err(failed("it is not ready: start a chat with it once".into()));
            }
        },
    })
}

/// Runs `ask` to its end. Dropping the future ends the CLI.
pub async fn run_one_shot(ask: Ask) -> Outcome {
    let signal = Signal::new();
    let shot = OneShot::start(ask, signal.clone());
    loop {
        if let Some(outcome) = shot.result() {
            return outcome;
        }
        signal.wait().await;
    }
}

/// The settings a one-shot question needs for `folder` (its agents' paths).
pub fn settings_for(folder: Option<&Path>, cx: &App) -> Settings {
    settings(folder, cx)
}

/// How the writer is asked, as the UI thread found it.
pub enum Asker {
    /// A built-in agent and its path setting.
    Agent(Agent, String),
    /// An added agent's preparation (`None`: no longer listed).
    Added(Option<glint_tools::agents::Preparation>),
    /// The person's command.
    Command(String),
}

/// The toast when `author` could not write: "Claude Code could not write the message: not
/// signed in", "`llm` could not write the message: model not found".
pub fn failure_text(author: &Author, reason: &str, cx: &App) -> String {
    tr!(
        glint_ui::locale(cx),
        "{agent} could not write the message: {reason}",
        agent = author.name(),
        reason = reason
    )
}

/// The command of a failure's Sign In button; its argument is the agent's id (`claude`,
/// `codex`, `cursor`, [`Author::sign_in_id`]). The window runs [`sign_in_command`] in a
/// terminal.
pub const SIGN_IN_COMMAND: &str = "glint.git.signInMessageAgent";

/// The command a failure's Sign In runs in a terminal for the agent `id` (`claude`,
/// `codex`, `cursor`): the agent's own sign-in.
pub fn sign_in_command(id: &str) -> &'static str {
    if id == Agent::Codex.as_str() {
        "codex login"
    } else if id == Agent::Cursor.as_str() {
        "cursor-agent login"
    } else {
        "claude auth login"
    }
}

/// Puts `text` into a field so that Undo brings back what it held, with the caret at its
/// end. A one-line field takes the message's first line.
#[macro_export]
#[doc(hidden)]
macro_rules! __fill_message_field {
    ($state:expr, $text:expr, $one_line:expr, $window:expr, $cx:expr) => {{
        let text: String = if $one_line {
            $text.lines().next().unwrap_or_default().to_string()
        } else {
            $text.to_string()
        };
        let line = glint_platform::num::saturate::<u32>(text.lines().count().saturating_sub(1));
        let line = if text.ends_with('\n') { line + 1 } else { line };
        $state.update($cx, |state, cx| {
            state.replace_all(text, $window, cx);
            state.set_cursor_position(
                gpui_kit::base::input::Position {
                    line,
                    character: u32::MAX,
                },
                $window,
                cx,
            );
        });
    }};
}
pub use crate::__fill_message_field as fill_field;

/// The sparkle at the right end of a message field: dimmed with its reason, a spinner
/// that stops the writing while it writes, or the sparkle that starts it. `on_click`
/// starts or stops; with no agent installed a click opens Claude Code's install page.
pub fn sparkle(
    id: &'static str,
    offer: &Offer,
    writing: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let locale = glint_ui::locale(cx);
    let key = glint_ui::command_key_text("glint.git.generateCommitMessage", cx).unwrap_or_default();
    if writing {
        // A spinner says it is working; the stop button beside it is a real button, like
        // the chat composer's stop.
        let stop = tr!(locale, "Stop Writing (Esc)").to_string();
        return Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(glint_ui::spinner(
                    gpui_kit::px(14.),
                    glint_theme::theme(cx).text.muted,
                    cx,
                ))
                .child(
                    IconButton::new(id, IconName::Square)
                        .tooltip(stop)
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_click(window, cx)
                        }),
                )
                .into_any_element(),
        );
    }
    match offer {
        Offer::Hidden => None,
        // With no agent installed the button stays enabled: its tooltip says why, and a
        // click opens the install page, which is the next step: the named agent's, or
        // Claude Code's.
        Offer::Dimmed(why @ Why::NoAgent(named)) => {
            let page = named
                .filter(|agent| agent.is_built_in())
                .unwrap_or(Agent::Claude)
                .install_url();
            Some(
                IconButton::new(id, IconName::Sparkles)
                    .tooltip(why.text(cx))
                    .on_click(move |_, _, cx| cx.open_url(page))
                    .into_any_element(),
            )
        }
        Offer::Dimmed(why) => Some(
            IconButton::new(id, IconName::Sparkles)
                .disabled(true)
                .tooltip(why.text(cx))
                .into_any_element(),
        ),
        Offer::Ready(_) => {
            let tip = if key.is_empty() {
                tr!(locale, "Write a Commit Message").to_string()
            } else {
                tr!(locale, "Write a Commit Message ({key})", key = key)
            };
            Some(
                IconButton::new(id, IconName::Sparkles)
                    .tooltip(tip)
                    .on_click(move |_, window, cx| on_click(window, cx))
                    .into_any_element(),
            )
        }
    }
}

/// "Writing…", in faint text, beside a field while its message is written.
pub fn writing_label(cx: &App) -> AnyElement {
    let t = glint_theme::theme(cx);
    div()
        .text_xs()
        .text_color(t.text.faint)
        .child(SharedString::from(tr!(glint_ui::locale(cx), "Writing…")))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent comes from the field's own folder, and a change of settings is seen.
    #[gpui_kit::test]
    fn each_folder_has_its_own_agent(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        let quiet = Rc::new(RefCell::new(MessageAgent::Off));
        cx.update(|cx| {
            let quiet = quiet.clone();
            use_settings(
                move |folder, _| Settings {
                    agent: if folder == Some(Path::new("/quiet")) {
                        quiet.borrow().clone()
                    } else {
                        MessageAgent::Claude
                    },
                    ..Settings::default()
                },
                cx,
            )
        });
        let shown = |folder: &str, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| offer(Path::new(folder), true, true, cx)) != Offer::Hidden
        };
        assert!(!shown("/quiet", cx));
        assert!(shown("/other", cx));
        *quiet.borrow_mut() = MessageAgent::Claude;
        assert!(!shown("/quiet", cx), "kept until the settings change");
        cx.update(settings_changed);
        assert!(shown("/quiet", cx));
    }

    #[cfg(unix)]
    #[test]
    fn untracked_files_are_read_only_when_regular_and_small() {
        use glint_tools::test_support::{TempDir, git_options, init_repo, write};

        let tmp = TempDir::new("write-message-untracked").expect("temp");
        let outside = TempDir::new("write-message-outside").expect("outside");
        init_repo(tmp.path()).expect("init");
        write(tmp.path(), "small.txt", "hello there\n").expect("small");
        let big = "x".repeat(one_shot::DIFF_LIMIT + 1);
        write(tmp.path(), "big.txt", &big).expect("big");
        write(outside.path(), "secret.txt", "a secret outside\n").expect("secret");
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), tmp.path().join("link"))
            .expect("link");

        let repo = Repository::discover_with(tmp.path(), git_options())
            .expect("git")
            .expect("a repository");
        let diff = String::from_utf8(changes(&repo, Scope::All).expect("changes")).expect("utf-8");

        assert!(diff.contains("+hello there"), "{diff}");
        assert!(
            !diff.contains("a secret outside"),
            "a link was followed: {diff}"
        );
        assert!(!diff.contains("xxxxxxxx"), "a large file was read");
        assert!(
            diff.contains("b/big.txt") && diff.contains("b/link"),
            "{diff}"
        );
    }

    /// Who writes, by the setting, the last chat's agent and the command; and how a toast names
    /// them. Claude Code and Codex are installed, Cursor is not, and "gemini" is among the person's
    /// agents.
    #[test]
    fn the_setting_says_who_writes() {
        use MessageAgent as Set;

        let gemini = Agent::Added(glint_agent::agent::Added::new("gemini", "Gemini CLI"));
        let has = |agent: Agent| [Agent::Claude, Agent::Codex, gemini].contains(&agent);
        let find = |id: &str| (id == "gemini").then_some(gemini);
        let agent = |agent| Ok(Author::Agent(agent));
        let command = |line: &str| Ok(Author::Command(line.into()));
        let added = |id: &str| Set::Added(id.into());
        for (setting, last_chat, line, writes) in [
            // `auto`: the command, else the last chat's agent, else the first installed.
            (
                Set::Auto,
                Some(Agent::Codex),
                Some("llm -m tiny"),
                command("llm -m tiny"),
            ),
            (Set::Auto, Some(Agent::Codex), None, agent(Agent::Codex)),
            (Set::Auto, Some(gemini), None, agent(gemini)),
            (Set::Auto, Some(Agent::Cursor), None, agent(Agent::Claude)),
            (Set::Auto, None, None, agent(Agent::Claude)),
            // The one the setting names, whatever the chat and the command are.
            (
                Set::Claude,
                Some(Agent::Codex),
                Some("llm"),
                agent(Agent::Claude),
            ),
            (Set::Codex, None, None, agent(Agent::Codex)),
            (added("gemini"), Some(Agent::Codex), None, agent(gemini)),
            (
                Set::Command,
                Some(Agent::Codex),
                Some("ollama run x"),
                command("ollama run x"),
            ),
            // And why nobody does.
            (
                Set::Cursor,
                Some(Agent::Codex),
                None,
                Err(Why::NoAgent(Some(Agent::Cursor))),
            ),
            (
                added("opencode"),
                None,
                None,
                Err(Why::NotListed("opencode".into())),
            ),
            (Set::Command, Some(Agent::Codex), None, Err(Why::NoCommand)),
        ] {
            let chosen = choose(&setting, last_chat, &has, line, &find);
            assert_eq!(chosen, writes, "{setting:?}, {last_chat:?}, {line:?}");
        }
        let auto = |installed: &[Agent]| {
            let has = |agent: Agent| installed.contains(&agent);
            choose(&Set::Auto, None, &has, None, &find)
        };
        assert_eq!(auto(&[Agent::Cursor]), agent(Agent::Cursor));
        assert_eq!(auto(&[]), Err(Why::NoAgent(None)));

        // The name in a toast, and whose sign-in Glint can run.
        for (author, name, sign_in) in [
            (Author::Agent(Agent::Cursor), "Cursor", Some("cursor")),
            (Author::Agent(gemini), "Gemini CLI", None),
            (Author::Command("llm -m tiny".into()), "`llm`", None),
            (
                Author::Command("OLLAMA_HOST=x ollama run y".into()),
                "`ollama`",
                None,
            ),
        ] {
            assert_eq!(
                (author.name().as_str(), author.sign_in_id()),
                (name, sign_in)
            );
        }
        assert_eq!(sign_in_command("cursor"), "cursor-agent login");
    }
}
