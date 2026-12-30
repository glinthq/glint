//! One language server session: `initialize`, the documents it reads, what
//! it asks of the client, and the requests Glint makes of it.
//!
//! [`Server::start`] returns at once; `initialize` runs on a thread. Until
//! the server answers it, documents opened and changed are queued (changes
//! as whole texts: the position encoding is not known yet) and feature
//! requests fail with [`Error::NotReady`]. Every request of the server gets an
//! answer: `workspace/configuration` from the settings given at the start,
//! registrations and progress tokens acknowledged, the rest refused.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use glint_text::{ChangeSet, Point, Rope};
use serde_json::{Value, json};

use crate::client::{Client, Error, Exit, Incoming, Responder, Response, Transport};
use crate::event::{Diagnostic, Event, Level, Progress, ServerId, ServerState, Severity};
use crate::position::Encoding;
use crate::rpc::ResponseError;
use crate::signal::{Events, lock};
use crate::uri;

/// How long a server may take to answer `initialize` (rust-analyzer loads
/// the workspace first; a cold `node` start is slow).
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(90);
/// Files larger than this are not read to place diagnostics of files that
/// are not open.
const MAX_READ: u64 = 8 << 20;

/// What a session needs to start.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The server's name for people (`rust-analyzer`, `TypeScript`).
    pub name: String,
    /// The workspace folder.
    pub root: PathBuf,
    /// `initializationOptions` (server-specific).
    pub initialization_options: Option<Value>,
    /// The settings answered to `workspace/configuration`, by section
    /// (`{"rust-analyzer": {…}, "python": {…}}`).
    pub settings: Value,
}

/// How a server wants documents synced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// Not at all.
    None,
    /// The whole text on every change.
    Full,
    /// Only what changed.
    Incremental,
}

/// What a server said it offers (the part Glint uses).
#[derive(Clone, Debug, PartialEq)]
pub struct Capabilities {
    /// How it counts columns.
    pub encoding: Encoding,
    /// How documents are synced.
    pub sync: Sync,
    /// Whether it wants `didOpen` / `didClose`.
    pub open_close: bool,
    /// Whether it wants `didSave`, and with the text.
    pub save: Option<bool>,
    /// Completion, with the characters that ask for it.
    pub completion: Option<CompletionCaps>,
    /// Hover.
    pub hover: bool,
    /// Go to definition.
    pub definition: bool,
    /// Find references.
    pub references: bool,
    /// Rename.
    pub rename: bool,
    /// Rename says first what would be renamed (`prepareRename`).
    pub prepare_rename: bool,
    /// Code actions (quick fixes, refactorings).
    pub code_actions: bool,
    /// Code actions come without their edits, given when resolved.
    pub code_action_resolve: bool,
    /// Commands it runs (`workspace/executeCommand`).
    pub commands: Vec<String>,
    /// Formats a whole document (`textDocument/formatting`).
    pub formatting: bool,
    /// Formats a range of a document (`textDocument/rangeFormatting`).
    pub range_formatting: bool,
    /// The server's own name and version, if it said.
    pub server_info: Option<String>,
}

/// A server's completion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionCaps {
    /// Characters that open completion as they are typed (`.`, `::`'s `:`).
    pub trigger_characters: Vec<String>,
    /// Whether items can be resolved (documentation filled in lazily).
    pub resolve: bool,
}

/// How a document is indented, sent with a formatting request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormattingOptions {
    /// The width of a tab, in spaces.
    pub tab_size: u32,
    /// Whether the document indents with spaces (else with tabs).
    pub insert_spaces: bool,
}

impl Capabilities {
    /// Reads the `capabilities` of an `initialize` answer, leniently: what
    /// does not parse counts as not offered.
    pub fn parse(result: &Value) -> Self {
        let caps = &result["capabilities"];
        let encoding = match caps["positionEncoding"].as_str() {
            Some("utf-8") => Encoding::Utf8,
            Some("utf-32") => Encoding::Utf32,
            _ => Encoding::Utf16,
        };
        let sync_kind = |v: &Value| match v.as_u64() {
            Some(0) => Sync::None,
            Some(1) => Sync::Full,
            Some(2) => Sync::Incremental,
            _ => Sync::None,
        };
        let (sync, open_close, save) = match &caps["textDocumentSync"] {
            Value::Number(_) => {
                let sync = sync_kind(&caps["textDocumentSync"]);
                (sync, sync != Sync::None, None)
            }
            Value::Object(options) => {
                let sync = options.get("change").map_or(Sync::None, sync_kind);
                let open_close = options
                    .get("openClose")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let save = match options.get("save") {
                    Some(Value::Bool(true)) => Some(false),
                    Some(Value::Object(save)) => Some(
                        save.get("includeText")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    ),
                    _ => None,
                };
                (sync, open_close, save)
            }
            _ => (Sync::None, false, None),
        };
        let offered = |v: &Value| match v {
            Value::Bool(b) => *b,
            Value::Object(_) => true,
            _ => false,
        };
        let completion = caps["completionProvider"]
            .as_object()
            .map(|options| CompletionCaps {
                trigger_characters: options
                    .get("triggerCharacters")
                    .and_then(Value::as_array)
                    .map(|chars| {
                        chars
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                resolve: options
                    .get("resolveProvider")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        let server_info =
            result["serverInfo"]["name"]
                .as_str()
                .map(|name| match result["serverInfo"]["version"].as_str() {
                    Some(version) => format!("{name} {version}"),
                    None => name.to_string(),
                });
        Capabilities {
            encoding,
            sync,
            open_close,
            save,
            completion,
            hover: offered(&caps["hoverProvider"]),
            definition: offered(&caps["definitionProvider"]),
            references: offered(&caps["referencesProvider"]),
            rename: offered(&caps["renameProvider"]),
            prepare_rename: caps["renameProvider"]["prepareProvider"]
                .as_bool()
                .unwrap_or(false),
            code_actions: offered(&caps["codeActionProvider"]),
            code_action_resolve: caps["codeActionProvider"]["resolveProvider"]
                .as_bool()
                .unwrap_or(false),
            commands: caps["executeCommandProvider"]["commands"]
                .as_array()
                .map(|commands| {
                    commands
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            formatting: offered(&caps["documentFormattingProvider"]),
            range_formatting: offered(&caps["documentRangeFormattingProvider"]),
            server_info,
        }
    }
}

/// A document as the server has it.
struct Doc {
    uri: String,
    version: i32,
    text: Rope,
}

struct Shared {
    id: ServerId,
    options: Options,
    client: Client,
    capabilities: Mutex<Option<Arc<Capabilities>>>,
    docs: Mutex<HashMap<PathBuf, Doc>>,
    events: Arc<Events<Event>>,
    stopping: AtomicBool,
    on_exit: Mutex<Option<OnExit>>,
    /// `workspace/applyEdit` requests waiting for the app, by id.
    apply_edits: Mutex<HashMap<u64, Responder>>,
    next_apply_edit: std::sync::atomic::AtomicU64,
}

/// Runs once when a session's connection ends: its id, how it ended, and
/// whether it crashed (ended on its own after it had started).
type OnExit = Box<dyn FnOnce(ServerId, Exit, bool) + Send>;

/// A running (or starting) server. Cheap to clone.
#[derive(Clone)]
pub struct Server {
    shared: Arc<Shared>,
}

impl Server {
    /// Starts a session over `transport`: `initialize` runs on a thread, and
    /// what happens is pushed to `events`. `on_exit` runs once when the
    /// connection ends, with whether it was asked to (`stop`) and whether it
    /// had started.
    pub fn start(
        id: ServerId,
        options: Options,
        transport: Transport,
        events: Arc<Events<Event>>,
        on_exit: impl FnOnce(ServerId, Exit, bool) + Send + 'static,
    ) -> Server {
        let cell: Arc<OnceLock<Weak<Shared>>> = Arc::new(OnceLock::new());
        let handler_cell = cell.clone();
        let client = Client::start(&options.name, transport, move |incoming| {
            // The handler may run before `start` returns: wait for the session.
            let Some(shared) = handler_cell.wait().upgrade() else {
                return;
            };
            shared.handle(incoming);
        });
        let shared = Arc::new(Shared {
            id,
            options,
            client,
            capabilities: Mutex::new(None),
            docs: Mutex::new(HashMap::new()),
            events,
            stopping: AtomicBool::new(false),
            on_exit: Mutex::new(Some(Box::new(on_exit))),
            apply_edits: Mutex::new(HashMap::new()),
            next_apply_edit: std::sync::atomic::AtomicU64::new(1),
        });
        cell.set(Arc::downgrade(&shared)).ok();
        shared.events.push(Event::State {
            server: id,
            state: ServerState::Starting,
        });
        let initializing = shared.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("glint-lsp-init".into())
            .spawn(move || initializing.initialize())
        {
            log::warn!("could not start a thread: {error}");
        }
        Server { shared }
    }

    /// Its id.
    pub fn id(&self) -> ServerId {
        self.shared.id
    }

    /// Its name for people.
    pub fn name(&self) -> &str {
        &self.shared.options.name
    }

    /// Its workspace folder.
    pub fn root(&self) -> &Path {
        &self.shared.options.root
    }

    /// What it offers, once it answered `initialize`.
    pub fn capabilities(&self) -> Option<Arc<Capabilities>> {
        lock(&self.shared.capabilities).clone()
    }

    /// Whether its connection ended.
    pub fn is_closed(&self) -> bool {
        self.shared.client.is_closed()
    }

    /// The connection (for requests this type has no method for).
    pub fn client(&self) -> &Client {
        &self.shared.client
    }

    /// Opens `path` (in `language`, an LSP language id) with `text`.
    pub fn did_open(&self, path: &Path, language: &str, text: &Rope) {
        let uri = uri::from_path(path);
        let mut docs = lock(&self.shared.docs);
        if docs.contains_key(path) {
            return;
        }
        self.shared.client.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": uri,
                "languageId": language,
                "version": 0,
                "text": text.to_string(),
            }}),
        );
        docs.insert(
            path.to_path_buf(),
            Doc {
                uri,
                version: 0,
                text: text.clone(),
            },
        );
    }

    /// `path` changed by `changes` (applied in order to the text the server
    /// has) into `after`. No changes: replaced as a whole (a reload).
    pub fn did_change(&self, path: &Path, changes: &[ChangeSet], after: &Rope) {
        let capabilities = self.capabilities();
        let mut docs = lock(&self.shared.docs);
        let Some(doc) = docs.get_mut(path) else {
            return;
        };
        let sync = capabilities.as_ref().map_or(Sync::Full, |caps| caps.sync);
        if sync == Sync::None {
            doc.text = after.clone();
            return;
        }
        let incremental = match &capabilities {
            // No changes: the text was replaced as a whole.
            _ if changes.is_empty() => None,
            Some(caps) if sync == Sync::Incremental => {
                content_changes(caps.encoding, &doc.text, changes, after)
            }
            // Before `initialize` was answered the encoding is not known:
            // the whole text is always right.
            _ => None,
        };
        let changes = incremental.unwrap_or_else(|| vec![json!({ "text": after.to_string() })]);
        doc.version += 1;
        doc.text = after.clone();
        self.shared.client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": doc.uri, "version": doc.version },
                "contentChanges": changes,
            }),
        );
    }

    /// `path` was saved.
    pub fn did_save(&self, path: &Path) {
        let save = self.capabilities().and_then(|caps| caps.save);
        let docs = lock(&self.shared.docs);
        let (Some(doc), Some(include_text)) = (docs.get(path), save) else {
            return;
        };
        let mut params = json!({ "textDocument": { "uri": doc.uri } });
        if include_text {
            params["text"] = Value::String(doc.text.to_string());
        }
        self.shared.client.notify("textDocument/didSave", params);
    }

    /// `path` was closed.
    pub fn did_close(&self, path: &Path) {
        let closed = lock(&self.shared.docs).remove(path);
        if let Some(doc) = closed {
            self.shared.client.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": doc.uri } }),
            );
        }
    }

    fn ready(&self, want: impl Fn(&Capabilities) -> bool) -> Result<Arc<Capabilities>, Error> {
        let caps = self.capabilities().ok_or(Error::NotReady)?;
        if self.is_closed() {
            return Err(Error::Exited);
        }
        if want(&caps) {
            Ok(caps)
        } else {
            Err(Error::Unsupported)
        }
    }

    fn position_params(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
        encoding: Encoding,
    ) -> Result<Value, Error> {
        let docs = lock(&self.shared.docs);
        let doc = docs.get(path).ok_or(Error::Unsupported)?;
        Ok(json!({
            "textDocument": { "uri": doc.uri },
            "position": encoding.position(text, offset),
        }))
    }

    /// Asks for completions at byte `offset` of `text` (the document's text
    /// now). `trigger`: the character typed that asked for them (`None`:
    /// asked for, ⌃Space or typing a word).
    pub fn completion(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
        trigger: Option<&str>,
        incomplete: bool,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.completion.is_some())?;
        let mut params = self.position_params(path, text, offset, caps.encoding)?;
        params["context"] = match trigger {
            _ if incomplete => json!({ "triggerKind": 3 }),
            Some(ch) => json!({ "triggerKind": 2, "triggerCharacter": ch }),
            None => json!({ "triggerKind": 1 }),
        };
        Ok((
            self.shared
                .client
                .request("textDocument/completion", params),
            caps.encoding,
        ))
    }

    /// Fills in the lazily computed parts of a completion item (its
    /// documentation), given back as the server sent it.
    pub fn resolve_completion(&self, item: Value) -> Result<Response<Value>, Error> {
        self.ready(|caps| caps.completion.as_ref().is_some_and(|c| c.resolve))?;
        Ok(self.shared.client.request("completionItem/resolve", item))
    }

    /// Asks what to show over byte `offset` of `text`.
    pub fn hover(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.hover)?;
        let params = self.position_params(path, text, offset, caps.encoding)?;
        Ok((
            self.shared.client.request("textDocument/hover", params),
            caps.encoding,
        ))
    }

    /// Asks where the symbol at byte `offset` of `text` is defined.
    pub fn definition(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.definition)?;
        let params = self.position_params(path, text, offset, caps.encoding)?;
        Ok((
            self.shared
                .client
                .request("textDocument/definition", params),
            caps.encoding,
        ))
    }

    /// Asks for the references to the symbol at byte `offset` of `text`, its
    /// declaration included.
    pub fn references(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.references)?;
        let mut params = self.position_params(path, text, offset, caps.encoding)?;
        params["context"] = json!({ "includeDeclaration": true });
        Ok((
            self.shared
                .client
                .request("textDocument/references", params),
            caps.encoding,
        ))
    }

    /// Asks what renaming at byte `offset` would rename (`prepareRename`;
    /// `Unsupported` when the server does not say beforehand).
    pub fn prepare_rename(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.rename && caps.prepare_rename)?;
        let params = self.position_params(path, text, offset, caps.encoding)?;
        Ok((
            self.shared
                .client
                .request("textDocument/prepareRename", params),
            caps.encoding,
        ))
    }

    /// Asks for the edits that rename the symbol at byte `offset` to
    /// `new_name` (a workspace edit: see [`crate::features::workspace_edit`]).
    pub fn rename(
        &self,
        path: &Path,
        text: &Rope,
        offset: usize,
        new_name: &str,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.rename)?;
        let mut params = self.position_params(path, text, offset, caps.encoding)?;
        params["newName"] = json!(new_name);
        Ok((
            self.shared.client.request("textDocument/rename", params),
            caps.encoding,
        ))
    }

    /// Asks for the code actions of bytes `range` of `text` (the caret, or the
    /// selection): quick fixes for `diagnostics` (as the server sent them,
    /// [`crate::Diagnostic::raw`]) and the refactorings there.
    pub fn code_actions(
        &self,
        path: &Path,
        text: &Rope,
        range: std::ops::Range<usize>,
        diagnostics: Vec<Value>,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.code_actions)?;
        let uri = {
            let docs = lock(&self.shared.docs);
            docs.get(path).ok_or(Error::Unsupported)?.uri.clone()
        };
        let params = json!({
            "textDocument": { "uri": uri },
            "range": caps.encoding.range(text, range),
            // Invoked: asked for (⌘.), not the lightbulb's automatic request.
            "context": { "diagnostics": diagnostics, "triggerKind": 1 },
        });
        Ok((
            self.shared
                .client
                .request("textDocument/codeAction", params),
            caps.encoding,
        ))
    }

    /// Asks for the edits that format the whole document at `path`:
    /// `TextEdit`s of its text as the server has it now, which is the
    /// document's (see [`crate::features::text_edits`]).
    pub fn formatting(
        &self,
        path: &Path,
        options: FormattingOptions,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.formatting)?;
        let uri = self.uri_of(path)?;
        let params = json!({
            "textDocument": { "uri": uri },
            "options": formatting_options(options),
        });
        Ok((
            self.shared
                .client
                .request("textDocument/formatting", params),
            caps.encoding,
        ))
    }

    /// Asks for the edits that format bytes `range` of `text` (the
    /// document's text now).
    pub fn range_formatting(
        &self,
        path: &Path,
        text: &Rope,
        range: std::ops::Range<usize>,
        options: FormattingOptions,
    ) -> Result<(Response<Value>, Encoding), Error> {
        let caps = self.ready(|caps| caps.range_formatting)?;
        let uri = self.uri_of(path)?;
        let params = json!({
            "textDocument": { "uri": uri },
            "range": caps.encoding.range(text, range),
            "options": formatting_options(options),
        });
        Ok((
            self.shared
                .client
                .request("textDocument/rangeFormatting", params),
            caps.encoding,
        ))
    }

    /// The uri the document at `path` was opened under.
    fn uri_of(&self, path: &Path) -> Result<String, Error> {
        let docs = lock(&self.shared.docs);
        Ok(docs.get(path).ok_or(Error::Unsupported)?.uri.clone())
    }

    /// Asks for the rest of a code action (its edit).
    pub fn resolve_code_action(&self, action: Value) -> Result<Response<Value>, Error> {
        self.ready(|caps| caps.code_action_resolve)?;
        Ok(self.shared.client.request("codeAction/resolve", action))
    }

    /// Asks the server to run a command (`{ command, arguments }`, from a
    /// code action); it may ask for edits meanwhile ([`Event::ApplyEdit`]).
    pub fn execute_command(&self, command: &Value) -> Result<Response<Value>, Error> {
        self.ready(|_| true)?;
        let params = json!({
            "command": command["command"],
            "arguments": command.get("arguments").cloned().unwrap_or(json!([])),
        });
        Ok(self
            .shared
            .client
            .request("workspace/executeCommand", params))
    }

    /// Answers the server's `workspace/applyEdit` `id`: made, or why not.
    pub fn answer_apply_edit(&self, id: u64, result: Result<(), impl std::fmt::Display>) {
        let Some(reply) = lock(&self.shared.apply_edits).remove(&id) else {
            return;
        };
        reply.ok(match result {
            Ok(()) => json!({ "applied": true }),
            Err(reason) => json!({ "applied": false, "failureReason": reason.to_string() }),
        });
    }

    /// The encoding the server counts columns in (UTF-16 before it said).
    pub fn encoding(&self) -> Encoding {
        self.capabilities()
            .map_or(Encoding::Utf16, |caps| caps.encoding)
    }

    /// Asks the server to leave (`shutdown`, `exit`), killing it if it does
    /// not within `grace`. Blocks: not on the UI thread.
    pub fn stop(&self, grace: Duration) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.client.shutdown(grace);
    }
}

/// The incremental `contentChanges` that take `before` through `changes`,
/// or `None` when they do not lead to `after` (a missed edit: then the whole
/// text is sent). Each change set's edits go back to front, so each range is
/// still right in the text the ones before it left.
fn content_changes(
    encoding: Encoding,
    before: &Rope,
    changes: &[ChangeSet],
    after: &Rope,
) -> Option<Vec<Value>> {
    let mut text = before.clone();
    let mut out = Vec::new();
    for set in changes {
        set.validate(&text).ok()?;
        for edit in set.edits().iter().rev() {
            out.push(json!({
                "range": encoding.range(&text, edit.range.clone()),
                "text": &*edit.text,
            }));
        }
        set.apply(&mut text);
    }
    // Comparing lengths is cheap and catches a missed edit; the texts
    // themselves are not compared on every keystroke.
    (text.len() == after.len()).then_some(out)
}

impl Shared {
    fn emit(&self, event: Event) {
        self.events.push(event);
    }

    fn initialize(self: Arc<Self>) {
        let root = &self.options.root;
        let root_uri = uri::from_path(root);
        let folder_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().into_owned());
        let mut params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "Glint", "version": env!("CARGO_PKG_VERSION") },
            "locale": "en",
            "rootPath": root.to_string_lossy(),
            "rootUri": root_uri,
            "workspaceFolders": [{ "uri": root_uri, "name": folder_name }],
            "capabilities": client_capabilities(),
        });
        if let Some(options) = &self.options.initialization_options {
            params["initializationOptions"] = options.clone();
        }
        let answer: Response<Value> = self.client.request_now("initialize", params);
        match answer.wait(INITIALIZE_TIMEOUT) {
            Ok(result) => {
                let caps = Capabilities::parse(&result);
                log::info!(
                    "{}: started ({})",
                    self.options.name,
                    caps.server_info.as_deref().unwrap_or("no version")
                );
                *lock(&self.capabilities) = Some(Arc::new(caps));
                self.client.notify_now("initialized", json!({}));
                let empty = self
                    .options
                    .settings
                    .as_object()
                    .is_none_or(|o| o.is_empty());
                if !empty {
                    self.client.notify_now(
                        "workspace/didChangeConfiguration",
                        json!({ "settings": self.options.settings }),
                    );
                }
                self.client.release();
                self.emit(Event::State {
                    server: self.id,
                    state: ServerState::Running,
                });
            }
            Err(error) => {
                // The end is reported by the reader thread (with stderr).
                if !self.client.is_closed() {
                    log::warn!("{}: initialize failed: {error}", self.options.name);
                    self.client.kill();
                }
            }
        }
    }

    fn handle(&self, incoming: Incoming) {
        match incoming {
            Incoming::Request {
                method,
                params,
                reply,
            } => match method.as_str() {
                "workspace/configuration" => reply.ok(self.configuration(&params)),
                "client/registerCapability"
                | "client/unregisterCapability"
                | "window/workDoneProgress/create"
                | "workspace/diagnostic/refresh"
                | "workspace/semanticTokens/refresh"
                | "workspace/inlayHint/refresh"
                | "workspace/inlineValue/refresh"
                | "workspace/codeLens/refresh"
                | "workspace/foldingRange/refresh" => reply.ok(Value::Null),
                "workspace/workspaceFolders" => {
                    let root = &self.options.root;
                    reply.ok(json!([{
                        "uri": uri::from_path(root),
                        "name": root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    }]))
                }
                "window/showMessageRequest" => {
                    self.show_message(&params);
                    reply.ok(Value::Null);
                }
                "window/showDocument" => reply.ok(json!({ "success": false })),
                "workspace/applyEdit" => {
                    let id = self.next_apply_edit.fetch_add(1, Ordering::SeqCst);
                    lock(&self.apply_edits).insert(id, reply);
                    self.emit(Event::ApplyEdit {
                        server: self.id,
                        id,
                        label: params["label"].as_str().map(str::to_string),
                        edit: params["edit"].clone(),
                    });
                }
                _ => {
                    log::debug!("{}: refused {method}", self.options.name);
                    reply.send(Err(ResponseError::new(
                        crate::rpc::codes::METHOD_NOT_FOUND,
                        format!("Glint does not handle {method}"),
                    )));
                }
            },
            Incoming::Notification { method, params } => match method.as_str() {
                "textDocument/publishDiagnostics" => self.diagnostics(params),
                "$/progress" => self.progress(&params),
                "window/showMessage" => self.show_message(&params),
                "window/logMessage" => {
                    log::debug!(
                        "{}: {}",
                        self.options.name,
                        params["message"].as_str().unwrap_or("")
                    );
                }
                _ => {}
            },
            Incoming::Closed(exit) => self.closed(exit),
        }
    }

    /// Answers `workspace/configuration`: each item's section of the
    /// settings, `null` when there is none.
    fn configuration(&self, params: &Value) -> Value {
        let items = params["items"].as_array().cloned().unwrap_or_default();
        Value::Array(
            items
                .iter()
                .map(|item| section(&self.options.settings, item["section"].as_str()))
                .collect(),
        )
    }

    fn show_message(&self, params: &Value) {
        let level = Level::from_lsp(params["type"].as_u64().unwrap_or(4));
        let text = params["message"].as_str().unwrap_or_default().to_string();
        if !text.is_empty() {
            self.emit(Event::Message {
                server: self.id,
                level,
                text,
            });
        }
    }

    fn progress(&self, params: &Value) {
        let token = match &params["token"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let value = &params["value"];
        let text = |key: &str| value[key].as_str().map(str::to_string);
        let progress = Progress {
            token,
            title: text("title"),
            message: text("message"),
            percentage: value["percentage"].as_u64().map(|p| p.min(100) as u32),
            done: value["kind"].as_str() == Some("end"),
        };
        if matches!(value["kind"].as_str(), Some("begin" | "report" | "end")) {
            self.emit(Event::Progress {
                server: self.id,
                progress,
            });
        }
    }

    fn diagnostics(&self, params: Value) {
        let Some(path) = params["uri"].as_str().and_then(uri::to_path) else {
            return;
        };
        let encoding = lock(&self.capabilities)
            .as_ref()
            .map_or(Encoding::Utf16, |caps| caps.encoding);
        // Placed in the text the server has; a file that is not open is read.
        let text = {
            let docs = lock(&self.docs);
            docs.get(&path)
                .or_else(|| {
                    docs.iter()
                        .find(|(open, _)| uri::same_path(open, &path))
                        .map(|(_, doc)| doc)
                })
                .map(|doc| doc.text.clone())
        }
        .or_else(|| read_text(&path));
        let items = params["diagnostics"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let diagnostics = items
            .iter()
            .filter_map(|item| diagnostic(item, encoding, text.as_ref()))
            .collect();
        self.emit(Event::Diagnostics {
            server: self.id,
            path,
            diagnostics,
        });
    }

    fn closed(&self, exit: Exit) {
        let expected = self.stopping.load(Ordering::SeqCst);
        let started = lock(&self.capabilities).is_some();
        let state = if expected {
            ServerState::Stopped
        } else {
            let mut message = match exit.code {
                Some(code) => format!("{} exited with code {code}", self.options.name),
                None => format!("{} stopped", self.options.name),
            };
            if let Some(last) = exit.stderr.lines().rev().find(|l| !l.trim().is_empty()) {
                message.push_str(": ");
                message.push_str(last.trim());
            }
            if started {
                ServerState::Crashed(message)
            } else {
                ServerState::Failed(message)
            }
        };
        self.emit(Event::State {
            server: self.id,
            state,
        });
        let on_exit = lock(&self.on_exit).take();
        if let Some(on_exit) = on_exit {
            on_exit(self.id, exit, started && !expected);
        }
    }
}

/// The value at dotted `section` of `settings` (`None`: all of them).
fn section(settings: &Value, section: Option<&str>) -> Value {
    let Some(section) = section.filter(|s| !s.is_empty()) else {
        return settings.clone();
    };
    // A section may be a key with dots itself ("python.analysis" set flat).
    if let Some(value) = settings.get(section) {
        return value.clone();
    }
    let mut value = settings;
    for part in section.split('.') {
        match value.get(part) {
            Some(next) => value = next,
            None => return Value::Null,
        }
    }
    value.clone()
}

/// A file's text, for placing what a server says about a file that is not
/// open.
pub fn read_text(path: &Path) -> Option<Rope> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_READ {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    Some(Rope::from_str(&text))
}

/// A point of `position` (a protocol `Position` as JSON): in `text` when
/// there is one, else its line and its column taken as bytes.
fn point(position: &Value, encoding: Encoding, text: Option<&Rope>) -> Option<Point> {
    let position: gen_lsp_types::Position = serde_json::from_value(position.clone()).ok()?;
    Some(match text {
        Some(text) => encoding.point(text, &position),
        None => Point::new(position.line as usize, position.character as usize),
    })
}

fn diagnostic(item: &Value, encoding: Encoding, text: Option<&Rope>) -> Option<Diagnostic> {
    let start = point(&item["range"]["start"], encoding, text)?;
    let end = point(&item["range"]["end"], encoding, text)?.max(start);
    let severity = match item["severity"].as_u64() {
        Some(2) => Severity::Warning,
        Some(3) => Severity::Info,
        Some(4) => Severity::Hint,
        _ => Severity::Error,
    };
    let message = match &item["message"] {
        Value::String(s) => s.clone(),
        Value::Object(markup) => markup
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    };
    let code = match &item["code"] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let tags: Vec<u64> = item["tags"]
        .as_array()
        .map(|tags| tags.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    Some(Diagnostic {
        range: start..end,
        severity,
        message,
        source: item["source"].as_str().map(str::to_string),
        code,
        unnecessary: tags.contains(&1),
        deprecated: tags.contains(&2),
        raw: item.clone(),
    })
}

/// `FormattingOptions` as the protocol writes them.
fn formatting_options(options: FormattingOptions) -> Value {
    json!({ "tabSize": options.tab_size, "insertSpaces": options.insert_spaces })
}

/// What Glint can do, as `initialize` says it. Only what is implemented is
/// declared: a declared capability is a promise.
fn client_capabilities() -> Value {
    json!({
        "general": {
            "positionEncodings": Encoding::offered(),
        },
        "workspace": {
            "configuration": true,
            "workspaceFolders": true,
            "applyEdit": true,
            "executeCommand": { "dynamicRegistration": false },
            "didChangeConfiguration": { "dynamicRegistration": false },
            // Text edits only: no files created, renamed or deleted.
            "workspaceEdit": {
                "documentChanges": true,
                "resourceOperations": [],
                "failureHandling": "abort",
            },
        },
        "window": {
            "workDoneProgress": true,
            "showMessage": { "messageActionItem": { "additionalPropertiesSupport": false } },
            "showDocument": { "support": false },
        },
        "textDocument": {
            "synchronization": {
                "dynamicRegistration": false,
                "willSave": false,
                "willSaveWaitUntil": false,
                "didSave": true,
            },
            "publishDiagnostics": {
                "relatedInformation": false,
                "versionSupport": true,
                "tagSupport": { "valueSet": [1, 2] },
                "codeDescriptionSupport": true,
                "dataSupport": true,
            },
            "completion": {
                "dynamicRegistration": false,
                "contextSupport": true,
                "completionItem": {
                    // Inserted with their tabstops (glint_text::snippet).
                    "snippetSupport": true,
                    "commitCharactersSupport": false,
                    "documentationFormat": ["markdown", "plaintext"],
                    "deprecatedSupport": true,
                    "preselectSupport": true,
                    "tagSupport": { "valueSet": [1] },
                    "insertReplaceSupport": true,
                    "resolveSupport": { "properties": ["documentation", "detail"] },
                    "labelDetailsSupport": true,
                    "insertTextModeSupport": { "valueSet": [1] },
                },
                "completionItemKind": { "valueSet": (1..=25).collect::<Vec<u32>>() },
                "completionList": { "itemDefaults": ["editRange", "insertTextFormat", "data"] },
            },
            "hover": {
                "dynamicRegistration": false,
                "contentFormat": ["markdown", "plaintext"],
            },
            "definition": {
                "dynamicRegistration": false,
                "linkSupport": true,
            },
            "references": { "dynamicRegistration": false },
            "formatting": { "dynamicRegistration": false },
            "rangeFormatting": { "dynamicRegistration": false },
            "rename": {
                "dynamicRegistration": false,
                "prepareSupport": true,
            },
            "codeAction": {
                "dynamicRegistration": false,
                "codeActionLiteralSupport": {
                    "codeActionKind": {
                        "valueSet": [
                            "", "quickfix", "refactor", "refactor.extract",
                            "refactor.inline", "refactor.rewrite", "source",
                            "source.organizeImports", "source.fixAll",
                        ],
                    },
                },
                "isPreferredSupport": true,
                "disabledSupport": true,
                "dataSupport": true,
                "resolveSupport": { "properties": ["edit"] },
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a server offers. What it does not name, or names in a shape of its own, is not
    /// offered: columns count in UTF-16 then, and a number for the sync means open and close too.
    #[test]
    fn capabilities_are_read_leniently() {
        let nothing = Capabilities {
            encoding: Encoding::Utf16,
            sync: Sync::None,
            open_close: false,
            save: None,
            completion: None,
            hover: false,
            definition: false,
            references: false,
            rename: false,
            prepare_rename: false,
            code_actions: false,
            code_action_resolve: false,
            commands: Vec::new(),
            formatting: false,
            range_formatting: false,
            server_info: None,
        };
        let bare = Capabilities {
            sync: Sync::Full,
            open_close: true,
            server_info: Some("fake".into()),
            ..nothing.clone()
        };
        let full = Capabilities {
            encoding: Encoding::Utf8,
            sync: Sync::Incremental,
            open_close: true,
            save: Some(false),
            completion: Some(CompletionCaps {
                trigger_characters: vec![".".into(), ":".into()],
                resolve: true,
            }),
            hover: true,
            definition: true,
            references: true,
            rename: true,
            prepare_rename: true,
            code_actions: true,
            code_action_resolve: true,
            commands: vec!["fake.organize".into()],
            formatting: true,
            range_formatting: true,
            server_info: Some("rust-analyzer 1.100.0".into()),
        };
        for (answer, want) in [
            (Value::Null, nothing),
            (
                json!({
                    "capabilities": {
                        "textDocumentSync": 1, "hoverProvider": false, "definitionProvider": "yes",
                        "documentFormattingProvider": false,
                    },
                    "serverInfo": { "name": "fake" },
                }),
                bare,
            ),
            (
                json!({
                    "capabilities": {
                        "positionEncoding": "utf-8",
                        "textDocumentSync": { "openClose": true, "change": 2, "save": { "includeText": false } },
                        "completionProvider": { "triggerCharacters": [".", ":"], "resolveProvider": true },
                        "hoverProvider": true,
                        "definitionProvider": {},
                        "referencesProvider": true,
                        "renameProvider": { "prepareProvider": true },
                        "codeActionProvider": { "resolveProvider": true },
                        "executeCommandProvider": { "commands": ["fake.organize"] },
                        "documentFormattingProvider": true,
                        "documentRangeFormattingProvider": { "rangesSupport": true },
                    },
                    "serverInfo": { "name": "rust-analyzer", "version": "1.100.0" },
                }),
                full,
            ),
        ] {
            assert_eq!(Capabilities::parse(&answer), want, "{answer}");
        }
    }

    #[test]
    fn sections_are_found_nested_or_flat() {
        let settings = json!({
            "rust-analyzer": { "check": { "command": "clippy" } },
            "python.analysis": { "typeCheckingMode": "basic" },
        });
        assert_eq!(
            section(&settings, Some("rust-analyzer.check.command")),
            json!("clippy")
        );
        assert_eq!(
            section(&settings, Some("python.analysis")),
            json!({ "typeCheckingMode": "basic" })
        );
        assert_eq!(section(&settings, Some("gopls")), Value::Null);
        assert_eq!(section(&settings, None), settings);
    }

    #[test]
    fn incremental_changes_go_back_to_front_in_each_set() {
        use crate::position::Encoding;
        let before = Rope::from_str("let a = 1;\nlet b = 2;\n");
        // One set with two edits (multi-cursor), then a second set.
        let one = ChangeSet::from_edits([(4..5, "alpha"), (15..16, "beta")]).expect("set");
        let mut middle = before.clone();
        one.apply(&mut middle);
        let two = ChangeSet::insert(0, "// x\n");
        let mut after = middle.clone();
        two.apply(&mut after);
        let changes = content_changes(Encoding::Utf16, &before, &[one.clone(), two], &after)
            .expect("changes");
        let ranges: Vec<Value> = changes.iter().map(|c| c["range"].clone()).collect();
        assert_eq!(
            ranges[0],
            json!({"start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 5}})
        );
        assert_eq!(
            ranges[1],
            json!({"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 5}})
        );
        assert_eq!(
            ranges[2],
            json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}})
        );
        // Changes that do not lead to `after`: the whole text instead.
        assert!(content_changes(Encoding::Utf16, &before, &[one], &after).is_none());
    }

    #[test]
    fn diagnostics_are_placed_in_the_text() {
        let text = Rope::from_str("let s = \"😀\"; x\n");
        let item = json!({
            "range": { "start": { "line": 0, "character": 13 }, "end": { "line": 0, "character": 14 } },
            "severity": 2,
            "code": 42,
            "source": "fake",
            "message": "unused",
            "tags": [1],
        });
        let d = diagnostic(&item, Encoding::Utf16, Some(&text)).expect("a diagnostic");
        assert_eq!(d.range, Point::new(0, 15)..Point::new(0, 16));
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(d.code.as_deref(), Some("42"));
        assert!(d.unnecessary && !d.deprecated);
        let unplaced = diagnostic(&item, Encoding::Utf16, None).expect("a diagnostic");
        assert_eq!(unplaced.range.start, Point::new(0, 13));
        assert!(diagnostic(&json!({"message": "no range"}), Encoding::Utf16, None).is_none());
    }
}
