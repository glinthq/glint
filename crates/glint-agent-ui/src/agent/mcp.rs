//! Glint's MCP servers in a chat: the person's list as the app keeps it for every chat
//! ([`McpConfig`]), and what one chat gives its agent ([`given`]).
//!
//! The app builds the list from `glint.mcp.servers`, reads each entry's `${secret:…}`
//! from the system keychain and finds the programs the local servers run (the login
//! shell may be asked, so not on the UI thread). A chat then resolves the variables for
//! its own folder and hands the servers over in its agent's form, which needs nothing
//! slow, so a worktree chat's servers follow it into the worktree before its first
//! message.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glint_agent::Agent;
use glint_agent::mcp::handover::{self, AgentKind, Given, NotGiven};
use glint_agent::mcp::resolve::{self, Variables};
use glint_agent::mcp::status::{Scope, ServerStatus, State};
use glint_agent::mcp::{self, McpServer, Origin, SignIn, Transport};
use glint_settings::settings::{McpServerSettings, McpSignIn, McpTransport};
use gpui_kit::{App, AppContext as _, Global};

/// The person's MCP servers and what a chat needs to give them, for every chat of the
/// app. The app sets it again as the settings or the keychain change ([`set_config`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct McpConfig {
    /// `glint.mcp.servers`' entries that are on, in their order, variables unresolved.
    pub servers: Vec<McpServer>,
    /// The secrets read from the keychain: `(server's name, secret's name)` → value.
    pub secrets: BTreeMap<(String, String), String>,
    /// Each local server's `command` as written → the program found for it (`None`:
    /// not found). A command with a variable in it is not here: it is found when the
    /// chat resolves it.
    pub found: BTreeMap<String, Option<PathBuf>>,
    /// The `${env:NAME}` variables the servers use, as the person's terminal has them
    /// (`None`: not set). A name not here is read from Glint's own environment.
    pub env: BTreeMap<String, Option<String>>,
    /// Secrets, programs or variables are still being read: a chat waits for them
    /// rather than say a secret "is not set" that is only not read yet.
    pub loading: bool,
    /// `glint.mcp.projectServers`: a project's `.mcp.json` is read.
    pub project_servers: bool,
    /// The entries of `glint.mcp.servers` that are off (`enabled: false`), for the
    /// window: they go to no agent.
    pub disabled: Vec<McpServer>,
    /// Each entry's `from` (`"import:claude-code"`), by name.
    pub from: BTreeMap<String, String>,
    /// The servers installed connectors give, by name: the extension's id.
    pub store: BTreeMap<String, String>,
    /// Quiet notes about the list: a partial entry no installed connector takes
    /// ("linear: no installed connector gives this server").
    pub notes: Vec<String>,
    /// Glint's own sign-ins: every chat hands them to its agent.
    pub sign_ins: handover::SignIns,
}

impl McpConfig {
    /// `name` as the person's terminal has it.
    pub fn env_var(&self, name: &str) -> Option<String> {
        match self.env.get(name) {
            Some(value) => value.clone(),
            None => std::env::var(name).ok(),
        }
    }
}

impl Global for McpConfig {}

/// Keeps the list for every chat; the chats hand it over again.
pub fn set_config(config: McpConfig, cx: &mut App) {
    if cx.try_global::<McpConfig>() != Some(&config) {
        cx.set_global(config);
    }
}

/// The list kept for every chat (empty before the app set one).
pub fn config(cx: &App) -> McpConfig {
    cx.try_global::<McpConfig>().cloned().unwrap_or_default()
}

/// One entry of `glint.mcp.servers` as a server of Glint's list; `None` when it is off.
/// A partial entry, which only changes a connector's server, is none
/// ([`changes`]).
pub fn from_settings(name: &str, entry: &McpServerSettings) -> Option<McpServer> {
    if !entry.enabled || entry.is_partial() {
        return None;
    }
    let transport = match entry.transport() {
        McpTransport::Stdio => Transport::Stdio,
        McpTransport::Http => Transport::Http,
        McpTransport::Sse => Transport::Sse,
    };
    Some(McpServer {
        name: name.to_owned(),
        origin: Origin::Yours,
        transport,
        command: entry.command.clone(),
        args: entry.args.clone(),
        env: entry.env.clone(),
        url: entry.url.clone(),
        headers: entry.headers.clone(),
        sign_in: entry.sign_in.map(|sign_in| match sign_in {
            McpSignIn::Oauth => SignIn::Oauth,
            McpSignIn::Token => SignIn::Token,
            McpSignIn::None => SignIn::None,
        }),
        disabled_tools: entry.disabled_tools.clone(),
        headers_helper: None,
    })
}

/// What a partial entry of `glint.mcp.servers` changes of a connector's server.
pub fn changes(entry: &McpServerSettings) -> handover::Changes {
    handover::Changes {
        enabled: entry.enabled,
        disabled_tools: entry.disabled_tools.clone(),
        env: entry.env.clone(),
        headers: entry.headers.clone(),
        sign_in: entry.sign_in.map(|sign_in| match sign_in {
            McpSignIn::Oauth => SignIn::Oauth,
            McpSignIn::Token => SignIn::Token,
            McpSignIn::None => SignIn::None,
        }),
    }
}

/// A partial entry as a server with nothing but its changes: what its `${secret:…}`
/// names are read from.
pub fn from_partial(name: &str, entry: &McpServerSettings) -> McpServer {
    changes(entry).over(&McpServer::remote(name, Transport::Http, ""))
}

/// The `${secret:NAME}` names `server` uses, where a secret may be (`env`, `headers`,
/// `url`): what the app reads from the keychain for it.
pub fn secret_names(server: &McpServer) -> Vec<String> {
    let texts = server
        .env
        .values()
        .chain(server.headers.values())
        .chain(server.url.iter());
    names_after("${secret:", texts)
}

/// The `${env:NAME}` names `server` uses anywhere (a default after `:-` left out): what
/// the app asks the login shell for.
pub fn env_names(server: &McpServer) -> Vec<String> {
    let texts = server
        .command
        .iter()
        .chain(server.args.iter())
        .chain(server.env.values())
        .chain(server.headers.values())
        .chain(server.url.iter());
    names_after("${env:", texts)
        .into_iter()
        .map(|name| match name.split_once(":-") {
            Some((name, _)) => name.to_owned(),
            None => name,
        })
        .collect()
}

/// What stands between `opening` and `}` in `texts`, each once.
fn names_after<'a>(opening: &str, texts: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut names = Vec::new();
    for text in texts {
        let mut rest = text.as_str();
        while let Some(start) = rest.find(opening) {
            let after = &rest[start + opening.len()..];
            let Some(end) = after.find('}') else {
                break;
            };
            let name = after[..end].to_owned();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
            rest = &after[end + 1..];
        }
    }
    names
}

/// The local servers' commands to look for: those with no variable in them.
pub fn commands_to_find(servers: &[McpServer]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for server in servers {
        if let Some(command) = &server.command
            && !command.contains("${")
            && !out.contains(command)
        {
            out.push(command.clone());
        }
    }
    out
}

/// The form `agent` takes the servers in. An ACP agent's remote transports are checked
/// by its client against the capabilities it reports, so both are allowed here.
pub fn agent_kind(agent: Agent) -> AgentKind {
    match agent {
        Agent::Claude => AgentKind::ClaudeCode,
        Agent::Codex => AgentKind::Codex,
        Agent::Cursor | Agent::Added(_) => AgentKind::Acp {
            name: agent.product().to_owned(),
            http: true,
            sse: true,
        },
    }
}

/// What a chat in `folder` with `agent` gives it: the person's servers and the project's
/// allowed ones, less those switched off for the chat ([`ChatServers`]), each
/// variable resolved (`${workspaceFolder}` is `folder`), named as every agent names
/// them, in the agent's form; the rest with why. `env` is Glint's environment.
pub fn given(
    config: &McpConfig,
    chat: &ChatServers,
    folder: &Path,
    agent: Agent,
    env: &dyn Fn(&str) -> Option<String>,
) -> Given {
    let servers = handover::chat_servers(&config.servers, &chat.allowed, &chat.off);
    let secret = |server: &str, name: &str| {
        config
            .secrets
            .get(&(server.to_owned(), name.to_owned()))
            .cloned()
    };
    let vars = Variables {
        workspace_folder: folder,
        env,
        secret: &secret,
    };
    let mut problems = Vec::new();
    let mut resolved = Vec::new();
    for server in &servers {
        match resolve::resolve(server, &vars) {
            Ok(server) => resolved.push(server),
            Err(problem) => problems.push(problem),
        }
    }
    let (named, more) = mcp::name_all(resolved);
    problems.extend(more);
    let find = |command: &str| match config.found.get(command) {
        Some(found) => found.clone(),
        // A command with a variable resolved to a path: looking at the path is quick.
        // A bare name was not looked for and is not guessed at.
        None if Path::new(command).components().count() > 1 => {
            glint_agent::process::find_command(command)
        }
        None => None,
    };
    let kind = agent_kind(agent);
    let mut out = handover::hand_over(&named, &kind, &find);
    out.servers = handover::with_sign_ins(out.servers, &kind, &config.sign_ins);
    let not_given = problems.into_iter().map(|problem| NotGiven {
        server: problem.server,
        reason: problem.message,
        needs: None,
    });
    out.not_given.splice(0..0, not_given);
    out
}

// ----- one chat: its switches and its project's servers -----

/// What one chat adds to the person's list and takes away from it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatServers {
    /// The project's servers the person allowed, as read from the chat folder's
    /// `.mcp.json`.
    pub allowed: Vec<McpServer>,
    /// Servers switched off for this chat, by their name in Glint's list.
    pub off: Vec<String>,
}

/// A project's servers, as read from the chat folder's `.mcp.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectServers {
    /// The folder the file was read in (the chat's: the project, or its worktree).
    pub folder: PathBuf,
    /// Its servers, by name, the variables in Glint's form; `origin` is the project.
    pub servers: Vec<McpServer>,
    /// Why the file, or an entry of it, is not used.
    pub problems: Vec<String>,
}

/// Reads `folder`'s `.mcp.json` (`None`: it has none). Reads a file: not on the UI thread.
pub fn read_project(folder: &Path) -> Option<ProjectServers> {
    let file = glint_settings::settings::mcp_json::read_folder(folder)?;
    let servers = file
        .servers
        .iter()
        .filter_map(|(name, entry)| {
            let mut server = from_settings(name, entry)?;
            server.origin = Origin::Project;
            Some(server)
        })
        .collect();
    let problems = file
        .problems
        .iter()
        .map(|problem| problem.message.clone())
        .collect();
    Some(ProjectServers {
        folder: folder.to_path_buf(),
        servers,
        problems,
    })
}

/// The person's answer about one project server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectChoice {
    /// Not answered, or the entry changed since: "Waiting for your answer".
    Waiting,
    /// Allow.
    Allowed,
    /// Don't Allow: "Not allowed".
    NotAllowed,
}

/// The whole entry as the answer keeps it: any change to it asks again.
pub fn entry_value(server: &McpServer) -> serde_json::Value {
    serde_json::json!({
        "type": match server.transport {
            Transport::Stdio => "stdio",
            Transport::Http => "http",
            Transport::Sse => "sse",
        },
        "command": server.command,
        "args": server.args,
        "env": server.env,
        "url": server.url,
        "headers": server.headers,
    })
}

/// The answer kept for `server` of the project at `project`.
pub fn choice(kept: &Kept, project: &Path, server: &McpServer) -> ProjectChoice {
    let answer = kept
        .projects
        .get(&project_key(project))
        .and_then(|answers| answers.get(&server.name));
    match answer {
        Some(answer) if answer.entry == entry_value(server) => {
            if answer.allowed {
                ProjectChoice::Allowed
            } else {
                ProjectChoice::NotAllowed
            }
        }
        _ => ProjectChoice::Waiting,
    }
}

fn project_key(project: &Path) -> String {
    project.to_string_lossy().into_owned()
}

/// What Glint keeps about MCP servers between runs, in `<data>/mcp-servers.json`: the
/// answers about each project's servers, and the last tools and sign-in report of each
/// server, so the window shows them with no chat open.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    /// Project folder → server name → the answer.
    #[serde(default)]
    pub projects: BTreeMap<String, BTreeMap<String, ProjectAnswer>>,
    /// Server name → its tools as an agent last listed them.
    #[serde(default)]
    pub tools: BTreeMap<String, KeptTools>,
    /// Server name → the agent that last said it needs a sign-in.
    #[serde(default, rename = "needsSignIn")]
    pub needs_sign_in: BTreeMap<String, KeptSignIn>,
}

/// An answer about a project server, and the entry it was given for.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectAnswer {
    /// Allow (`true`) or Don't Allow.
    pub allowed: bool,
    /// The entry as it was read ([`entry_value`]).
    pub entry: serde_json::Value,
}

/// A server's tools, as an agent last listed them.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeptTools {
    /// Each tool's name and what it does.
    pub tools: Vec<(String, Option<String>)>,
    /// When they were read, in seconds since 1970.
    pub read: u64,
}

/// A server an agent last reported as needing a sign-in.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeptSignIn {
    /// The agent's name ("Claude Code", "Codex").
    pub agent: String,
    /// When, in seconds since 1970.
    pub at: u64,
}

impl Kept {
    /// Keeps the person's answer about `server` of the project at `project`.
    pub fn answer(&mut self, project: &Path, server: &McpServer, allowed: bool) {
        self.projects
            .entry(project_key(project))
            .or_default()
            .insert(
                server.name.clone(),
                ProjectAnswer {
                    allowed,
                    entry: entry_value(server),
                },
            );
    }

    /// Forgets every answer about the project at `project`.
    pub fn reset_project(&mut self, project: &Path) {
        self.projects.remove(&project_key(project));
    }

    /// Keeps what an agent reported about Glint's servers: their tools, and which need a
    /// sign-in (a connected one no longer does).
    pub fn report(&mut self, agent: &str, statuses: &[ServerStatus], now: u64) {
        for status in statuses.iter().filter(|s| s.scope == Scope::Glint) {
            match status.state {
                State::Connected => {
                    self.needs_sign_in.remove(&status.name);
                    if !status.tools.is_empty() {
                        let tools: Vec<_> = status
                            .tools
                            .iter()
                            .map(|tool| (tool.name.clone(), tool.description.clone()))
                            .collect();
                        // The same list again is no news: it is not written again.
                        let known = self
                            .tools
                            .get(&status.name)
                            .is_some_and(|kept| kept.tools == tools);
                        if !known {
                            self.tools
                                .insert(status.name.clone(), KeptTools { tools, read: now });
                        }
                    }
                }
                // Said again by the same agent: no news.
                State::NeedsSignIn
                    if self
                        .needs_sign_in
                        .get(&status.name)
                        .is_some_and(|kept| kept.agent == agent) => {}
                State::NeedsSignIn => {
                    self.needs_sign_in.insert(
                        status.name.clone(),
                        KeptSignIn {
                            agent: agent.to_owned(),
                            at: now,
                        },
                    );
                }
                _ => {}
            }
        }
    }
}

// ----- Glint's own sign-ins -----

pub use glint_agent::mcp::oauth::Status as SignInStatus;

/// Starts a sign-in: the server's name and URL.
pub type SignInAction = Box<dyn Fn(&str, &str, &mut App)>;

/// Acts on the sign-in of a canonical address (Cancel, Sign Out).
pub type AddressAction = Box<dyn Fn(&str, &mut App)>;

/// What the app does for a sign-in: Glint's flow, its Cancel, Sign Out. Set once by the
/// app ([`set_sign_in_actions`]); a chat and the window call them through
/// [`start_sign_in`], [`cancel_sign_in`] and [`sign_out`].
pub struct SignInActions {
    /// Signs in to the server (its name in the list, its address).
    pub sign_in: SignInAction,
    /// Stops the sign-in running for the canonical address.
    pub cancel: AddressAction,
    /// Signs out of the canonical address.
    pub sign_out: AddressAction,
}

/// Where Glint's sign-ins stand, for every chat and the window. The app keeps it.
#[derive(Clone, Default)]
pub struct McpSignIns {
    /// Canonical address → where its sign-in stands, for every server Glint signed in
    /// to, is signing in to, or lost the sign-in of.
    pub statuses: BTreeMap<String, SignInStatus>,
    /// Canonical address → why its last sign-in failed ("the page was closed.").
    pub errors: BTreeMap<String, String>,
    /// Canonical addresses whose sign-in could not be kept fresh: their card says
    /// "needs you to sign in again".
    pub lost: Vec<String>,
    /// A hash of each `Authorization` header Glint handed out ([`header_hash`]) → when its
    /// token expires (seconds since 1970): an ACP chat holding an old one learns when it
    /// ran out. Hashes, so no token is kept here.
    pub expiries: BTreeMap<u64, u64>,
    actions: Option<std::rc::Rc<SignInActions>>,
}

/// Where a sign-in stands, as a row says it in `locale`.
pub fn sign_in_label(status: SignInStatus, locale: glint_l10n::Locale) -> String {
    match status {
        SignInStatus::SignedIn => glint_l10n::tr!(locale, "Signed in"),
        SignInStatus::NeedsSignIn => glint_l10n::tr!(locale, "Needs sign-in"),
        SignInStatus::SigningIn => glint_l10n::tr!(locale, "Signing in…"),
    }
    .to_owned()
}

/// The key of [`McpSignIns::expiries`] for `header`.
pub fn header_hash(header: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut hasher = DefaultHasher::new();
    header.hash(&mut hasher);
    hasher.finish()
}

impl McpSignIns {
    /// Whether the token in `header` has expired at `now` (seconds since 1970). A header
    /// with no known expiry has not.
    pub fn header_expired(&self, header: &str, now: u64) -> bool {
        self.expiries
            .get(&header_hash(header))
            .is_some_and(|expires| now >= *expires)
    }
}

impl Global for McpSignIns {}

/// The sign-ins as they stand.
pub fn sign_ins(cx: &App) -> McpSignIns {
    cx.try_global::<McpSignIns>().cloned().unwrap_or_default()
}

/// Changes the sign-ins (the app, as a sign-in, a refresh or a sign-out goes); chats
/// and the window are drawn again.
pub fn update_sign_ins(cx: &mut App, change: impl FnOnce(&mut McpSignIns)) {
    let mut sign_ins = sign_ins(cx);
    change(&mut sign_ins);
    cx.set_global(sign_ins);
    cx.refresh_windows();
}

/// Sets what Sign In, Cancel and Sign Out do.
pub fn set_sign_in_actions(actions: SignInActions, cx: &mut App) {
    update_sign_ins(cx, |sign_ins| {
        sign_ins.actions = Some(std::rc::Rc::new(actions));
    });
}

/// The canonical address of a remote server that may sign in through Glint: remote, with
/// no token of its own.
pub fn sign_in_address(server: &McpServer) -> Option<String> {
    if !server.transport.is_remote() || handover::has_token(server) {
        return None;
    }
    server
        .url
        .as_deref()
        .and_then(glint_agent::mcp::oauth::canonical_url)
}

/// Where `server`'s Glint sign-in stands: known for its address, else **Needs sign-in**
/// for a server that signs in with OAuth (`signIn: "oauth"`) or that an agent reported
/// as needing one (`reported`). `None`: not a server Glint signs in to.
pub fn sign_in_status(server: &McpServer, reported: bool, cx: &App) -> Option<SignInStatus> {
    let address = sign_in_address(server)?;
    match sign_ins(cx).statuses.get(&address) {
        Some(status) => Some(*status),
        None if reported || server.sign_in == Some(SignIn::Oauth) => {
            Some(SignInStatus::NeedsSignIn)
        }
        None => None,
    }
}

/// Starts Glint's sign-in to `server` (Sign In anywhere).
pub fn start_sign_in(server: &McpServer, cx: &mut App) {
    let Some(url) = server.url.clone() else {
        return;
    };
    if let Some(actions) = sign_ins(cx).actions {
        (actions.sign_in)(&server.name, &url, cx);
    }
}

/// Stops the sign-in running for `address` (Cancel).
pub fn cancel_sign_in(address: &str, cx: &mut App) {
    if let Some(actions) = sign_ins(cx).actions {
        (actions.cancel)(address, cx);
    }
}

/// Signs out of `address` (Sign Out).
pub fn sign_out(address: &str, cx: &mut App) {
    if let Some(actions) = sign_ins(cx).actions {
        (actions.sign_out)(address, cx);
    }
}

/// [`Kept`] for every chat and the window, and where it is saved.
#[derive(Clone, Debug, Default)]
pub struct McpKept {
    /// What is kept.
    pub kept: Kept,
    /// The file (`None`: nothing is saved, in tests).
    pub path: Option<PathBuf>,
    /// Counts the changes, so an older save never lands over a newer one.
    generation: u64,
}

impl Global for McpKept {}

/// Reads what was kept at `path` (the app calls it once, at its start).
pub fn load_kept(path: Option<PathBuf>, cx: &mut App) {
    let kept = path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    cx.set_global(McpKept {
        kept,
        path,
        generation: 0,
    });
}

/// Writes `text` to `path` unless a newer state (a higher `generation`) was written
/// already: writes run on pool threads and may end in any order. Written beside the file
/// and renamed over it, so a crash leaves the last whole file.
fn save_kept(path: &Path, text: &str, generation: u64) {
    static WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let mut written = WRITTEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if generation <= *written {
        return;
    }
    if let Some(dir) = path.parent()
        && let Err(error) = std::fs::create_dir_all(dir)
    {
        log::warn!("could not create {:?}: {error}", dir);
    }
    let temporary = path.with_extension("json.tmp");
    let saved = std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, path));
    match saved {
        Ok(()) => *written = generation,
        Err(error) => log::warn!("MCP servers: could not save {}: {error}", path.display()),
    }
}

/// Whether `url` is a web page Glint may open in the browser (`http`, `https`).
pub fn is_web_page(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// What is kept now.
pub fn kept(cx: &App) -> Kept {
    cx.try_global::<McpKept>()
        .map(|kept| kept.kept.clone())
        .unwrap_or_default()
}

/// Changes what is kept, and saves it when it changed.
pub fn update_kept(cx: &mut App, change: impl FnOnce(&mut Kept)) {
    let mut global = cx.try_global::<McpKept>().cloned().unwrap_or_default();
    let before = global.kept.clone();
    change(&mut global.kept);
    if global.kept == before {
        return;
    }
    global.generation += 1;
    if let Some(path) = global.path.clone()
        && let Ok(text) = serde_json::to_string_pretty(&global.kept)
    {
        let generation = global.generation;
        cx.background_spawn(async move { save_kept(&path, &text, generation) })
            .detach();
    }
    cx.set_global(global);
}

/// Seconds since 1970, now.
pub fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

// ----- what the menu, the window and the cards say -----

/// What a server runs or where it connects: "npx -y @scope/server", "https://…", "runs
/// scripts/mcp.js from this project".
pub fn runs(server: &McpServer) -> String {
    match server.transport {
        Transport::Stdio => {
            let mut words = vec![server.command.clone().unwrap_or_default()];
            words.extend(server.args.iter().cloned());
            let line = words.join(" ");
            let local = server
                .command
                .as_deref()
                .is_some_and(|command| command.starts_with("./") || command.starts_with("../"));
            if server.origin == Origin::Project && local {
                format!("runs {line} from this project")
            } else {
                line
            }
        }
        _ => server.url.clone().unwrap_or_default(),
    }
}

/// The environment variables a server reads: "Reads DATABASE_URL".
pub fn reads(server: &McpServer) -> Option<String> {
    let names = env_names(server);
    (!names.is_empty()).then(|| format!("Reads {}", names.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ACP agent reports nothing about its servers, so a chat's rows say "Given to <agent>" and
    /// never claim "Connected".
    #[test]
    fn acp_rows_claim_nothing() {
        let given = glint_agent::mcp::status::given(&["linear".to_owned()]);
        let labels: Vec<_> = given.iter().map(|status| status.label("Cursor")).collect();
        assert_eq!(labels, ["Given to Cursor"]);
    }

    /// The person's servers reach a chat resolved for its folder, with the secret from the
    /// keychain and the program found. One whose runtime or whose secret is missing is not
    /// given, and says why.
    #[test]
    fn which_mcp_servers_a_chat_is_given() {
        let mut github = McpServer::remote("github", Transport::Http, "https://api.example/mcp");
        let token = "Bearer ${secret:token}".to_owned();
        github.headers.insert("Authorization".into(), token);
        let mut files = McpServer::local("files", "npx", &["-y", "fs", "${workspaceFolder}"]);
        files.env.insert("HOME_DIR".into(), "${env:HOME}".into());
        let npx = Some(PathBuf::from("/usr/bin/npx"));
        let mut config = McpConfig {
            servers: vec![github, files, McpServer::local("db", "uvx", &["pg-mcp"])],
            secrets: BTreeMap::from([(("github".into(), "token".into()), "abc".into())]),
            found: BTreeMap::from([("npx".into(), npx), ("uvx".into(), None)]),
            ..McpConfig::default()
        };
        let env = |name: &str| (name == "HOME").then(|| "/home/me".to_owned());
        let given = |config: &McpConfig| {
            let (none, folder) = (ChatServers::default(), Path::new("/work/tree"));
            let given = given(config, &none, folder, Agent::Claude, &env);
            let left_out = |one: &NotGiven| format!("{}: {}", one.server, one.reason);
            let not_given: Vec<String> = given.not_given.iter().map(left_out).collect();
            (given.servers, not_given)
        };

        let (servers, not_given) = given(&config);
        let names: Vec<&str> = servers.iter().map(|server| server.name.as_str()).collect();
        assert_eq!(names, ["github", "files"]);
        assert_eq!(servers[0].headers["Authorization"], "Bearer abc");
        assert_eq!(servers[1].args[2], "/work/tree");
        assert_eq!(servers[1].env["HOME_DIR"], "/home/me");
        assert_eq!(not_given, ["db: Needs uv"]);

        config.secrets.clear();
        let (servers, not_given) = given(&config);
        assert_eq!(servers.len(), 1, "only the files' one");
        assert_eq!(
            not_given,
            ["github: github: token is not set", "db: Needs uv"]
        );
    }

    #[test]
    fn from_the_settings() {
        let entry: McpServerSettings = serde_json::from_value(serde_json::json!({
            "url": "https://x/mcp",
            "headers": { "Authorization": "Bearer ${secret:token}", "X": "${secret:other}" },
        }))
        .unwrap_or_default();
        let server = from_settings("x", &entry);
        assert_eq!(server.as_ref().map(|s| s.transport), Some(Transport::Http));
        assert_eq!(
            server.as_ref().map(secret_names),
            Some(vec!["token".to_owned(), "other".to_owned()])
        );
        let off = McpServerSettings {
            enabled: false,
            ..entry
        };
        assert_eq!(from_settings("x", &off), None);
        assert_eq!(
            commands_to_find(&[
                McpServer::local("a", "npx", &[]),
                McpServer::local("b", "${env:HOME}/bin/x", &[]),
                McpServer::local("c", "npx", &[]),
            ]),
            ["npx"]
        );
        let mut local = McpServer::local("a", "${env:HOME}/x", &["${env:LEVEL:-info}"]);
        local.env.insert("K".into(), "${env:HOME}".into());
        assert_eq!(env_names(&local), ["HOME", "LEVEL"]);
        let config = McpConfig {
            env: BTreeMap::from([("GLINT_NOT_SET".into(), Some("from the shell".into()))]),
            ..McpConfig::default()
        };
        assert_eq!(
            config.env_var("GLINT_NOT_SET").as_deref(),
            Some("from the shell")
        );
    }
}
