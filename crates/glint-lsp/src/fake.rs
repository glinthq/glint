//! A stand-in language server for tests and screenshots.
//!
//! It runs in-process on a thread, over a pair of pipes, and speaks the
//! protocol as a real server does: it keeps the documents it is sent
//! (applying incremental changes in the encoding it negotiated, so a test
//! sees exactly the text a server would), publishes diagnostics by a fixed
//! rule, and answers completion, hover and definition from the text.
//!
//! - Diagnostics: `FIXME` is a warning, `error!` an error.
//! - Completion: [`FakeOptions::completions`], each replacing the word
//!   before the caret.
//! - Hover: the word under the position, as a code block and a sentence.
//! - Definition: the first `fn <word>`, `def <word>` or `function <word>` of
//!   the document, else the word's first occurrence.
//! - References: every whole-word occurrence of the word in the documents it
//!   has and in the other source files of the workspace folder (read from
//!   the disk, as a real server indexes them); rename replaces them all (one
//!   text document edit per file), and `prepareRename` gives the word, or
//!   nothing off a word.
//! - Code actions: for a `FIXME` problem, the preferred quick fix "Change
//!   FIXME to TODO" (with its edit); on a word, "Uppercase `word`", a
//!   refactoring whose edit comes when resolved; and "Add a header comment",
//!   whose command (`fake.addHeader`) asks the client to apply the edit
//!   (`workspace/applyEdit`).
//! - Formatting ([`FakeOptions::formatting`]): each line loses its trailing
//!   spaces, and its leading tabs become `tabSize` spaces when the options
//!   say `insertSpaces`; one edit per changed line. Range formatting does the
//!   same to the lines the range touches.

use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use glint_platform::num::saturate;
use glint_text::{Rope, RopeExt};
use serde_json::{Value, json};

use crate::catalog::{Located, Missing, Origin, ServerSettings, ServerSpec};
use crate::client::Transport;
use crate::framing;
use crate::manager::{Launcher, SystemLauncher};
use crate::position::Encoding;
use crate::rpc::{Message, RequestId, ResponseError, codes};
use crate::signal::lock;

/// One completion the stand-in offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeCompletion {
    /// Its label (and text).
    pub label: String,
    /// Its `CompletionItemKind` (2 method, 3 function, 5 field, 6 variable, …).
    pub kind: u32,
    /// Its detail (a signature).
    pub detail: String,
    /// Its documentation (given when resolved).
    pub documentation: String,
}

impl FakeCompletion {
    /// A completion.
    pub fn new(label: &str, kind: u32, detail: &str, documentation: &str) -> Self {
        Self {
            label: label.into(),
            kind,
            detail: detail.into(),
            documentation: documentation.into(),
        }
    }
}

/// A gate a test opens when it is ready for the stand-in to go on. Clones share
/// one gate.
///
/// A test that has to see the client before the server has answered holds the
/// answer behind a gate rather than a pause: a pause is a window that a busy
/// machine misses, a gate waits for the test however slow it runs.
#[derive(Clone, Debug, Default)]
pub struct Gate {
    open: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    /// A closed gate.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the gate: whoever waits at it goes on, and so does whoever comes
    /// later.
    pub fn open(&self) {
        let (open, opened) = &*self.open;
        *lock(open) = true;
        opened.notify_all();
    }

    /// Waits until the gate is open.
    fn wait(&self) {
        let (open, opened) = &*self.open;
        let mut is_open = lock(open);
        while !*is_open {
            is_open = opened
                .wait(is_open)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

/// Answers the stand-in holds back until the test lets each one go, in any order: a server that
/// answers late and out of order. Clones share one list.
///
/// A held request is answered from the document as it was when the request came, as a
/// busy server does; edits that come meanwhile still reach the document at once.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// The methods whose answers are held.
    methods: Vec<String>,
    inner: Arc<Mutex<HeldInner>>,
}

#[derive(Debug, Default)]
struct HeldInner {
    /// Answers not sent yet, oldest first: the request's id, its method, the answer.
    answers: Vec<(RequestId, String, Message)>,
    /// The stand-in's end of the pipe to the client, shared with its thread.
    writer: Option<Arc<Mutex<std::io::PipeWriter>>>,
}

impl Held {
    /// Holds the answers to requests of `methods`.
    pub fn new(methods: &[&str]) -> Self {
        Self {
            methods: methods.iter().map(|m| m.to_string()).collect(),
            inner: Arc::default(),
        }
    }

    /// The ids and methods of the answers held now, oldest first.
    pub fn waiting(&self) -> Vec<(RequestId, String)> {
        lock(&self.inner)
            .answers
            .iter()
            .map(|(id, method, _)| (id.clone(), method.clone()))
            .collect()
    }

    /// Sends the held answer at `index` of [`Held::waiting`]. Returns its id.
    pub fn release(&self, index: usize) -> Option<RequestId> {
        let mut inner = lock(&self.inner);
        if index >= inner.answers.len() {
            return None;
        }
        let (id, _, answer) = inner.answers.remove(index);
        if let Some(writer) = &inner.writer {
            let mut writer = lock(writer);
            framing::write_message(&mut *writer, &answer.to_bytes()).ok();
            writer.flush().ok();
        }
        Some(id)
    }

    fn holds(&self, method: &str) -> bool {
        self.methods.iter().any(|m| m == method)
    }
}

/// How the stand-in behaves.
#[derive(Clone, Debug)]
pub struct FakeOptions {
    /// Its name (`serverInfo`).
    pub name: String,
    /// The encoding it picks (`None`: the client's first offer).
    pub encoding: Option<Encoding>,
    /// Incremental sync (else the whole text on every change).
    pub incremental: bool,
    /// Its completions.
    pub completions: Vec<FakeCompletion>,
    /// Characters that ask for completion.
    pub trigger_characters: Vec<String>,
    /// What hovering a word says (Markdown), by word; others get a generic
    /// sentence.
    pub hovers: Vec<(String, String)>,
    /// Asks `workspace/configuration` for section `fake` after starting.
    pub ask_configuration: bool,
    /// Reports some indexing progress after starting.
    pub progress: bool,
    /// Ends abruptly (as if it crashed) when it receives this method.
    pub crash_on: Option<String>,
    /// A pause before each answer (a slow server). A test that has to see the
    /// client before an answer comes holds it behind a [`Gate`] instead.
    pub delay: Duration,
    /// Offers formatting, whole documents and ranges.
    pub formatting: bool,
    /// Holds the answer to `initialize` until this gate opens (a server that
    /// takes its time to start). Messages that come meanwhile wait in the pipe,
    /// in their order.
    pub hold_initialize: Option<Gate>,
    /// Words whose definition is the top of another file, which need not exist:
    /// the TypeScript server answers so for an import it cannot resolve.
    pub definition_files: Vec<(String, PathBuf)>,
    /// Answers held back until the test sends them, in the order it chooses.
    pub held: Option<Held>,
}

impl Default for FakeOptions {
    fn default() -> Self {
        Self {
            name: "fake-ls".into(),
            encoding: None,
            incremental: true,
            completions: vec![
                FakeCompletion::new(
                    "push",
                    2,
                    "fn push(&mut self, value: T)",
                    "Appends an element to the back of a collection.",
                ),
                FakeCompletion::new(
                    "pop",
                    2,
                    "fn pop(&mut self) -> Option<T>",
                    "Removes the last element and returns it.",
                ),
                FakeCompletion::new(
                    "len",
                    2,
                    "fn len(&self) -> usize",
                    "Returns the number of elements.",
                ),
                FakeCompletion::new(
                    "is_empty",
                    2,
                    "fn is_empty(&self) -> bool",
                    "Returns `true` if there are no elements.",
                ),
                FakeCompletion::new(
                    "capacity",
                    2,
                    "fn capacity(&self) -> usize",
                    "Returns the total number of elements the vector can hold without reallocating.",
                ),
                FakeCompletion::new(
                    "iter",
                    2,
                    "fn iter(&self) -> Iter<'_, T>",
                    "Returns an iterator over the slice.",
                ),
            ],
            trigger_characters: vec![".".into()],
            hovers: Vec::new(),
            ask_configuration: false,
            progress: false,
            crash_on: None,
            delay: Duration::ZERO,
            formatting: true,
            hold_initialize: None,
            definition_files: Vec::new(),
            held: None,
        }
    }
}

#[derive(Default)]
struct FakeState {
    docs: HashMap<String, String>,
    /// The workspace folder (`rootUri`).
    root: Option<std::path::PathBuf>,
    received: Vec<String>,
    configuration: Option<Value>,
    initialize: Option<Value>,
    /// The client's answer to its `workspace/applyEdit`.
    apply_edit: Option<Value>,
    /// The `options` of the last formatting request.
    formatting_options: Option<Value>,
    /// The ids the client cancelled (`$/cancelRequest`), in order.
    cancelled: Vec<Value>,
    /// The stand-in's end of the pipe to the client while it runs, shared with its thread.
    writer: Option<Arc<Mutex<std::io::PipeWriter>>>,
}

/// A handle on a running stand-in: what it was sent.
#[derive(Clone, Default)]
pub struct FakeServer {
    state: Arc<Mutex<FakeState>>,
}

impl FakeServer {
    /// Starts a stand-in on a thread; the returned transport is the client's
    /// end of its pipes.
    pub fn start(options: FakeOptions) -> std::io::Result<(FakeServer, Transport)> {
        let (client_read, server_write) = std::io::pipe()?;
        let (server_read, client_write) = std::io::pipe()?;
        let server = FakeServer::default();
        let state = server.state.clone();
        let writer = Arc::new(Mutex::new(server_write));
        if let Some(held) = &options.held {
            lock(&held.inner).writer = Some(writer.clone());
        }
        lock(&state).writer = Some(writer.clone());
        std::thread::Builder::new()
            .name("glint-lsp-fake".into())
            .spawn(move || {
                let mut run = Run {
                    options,
                    state,
                    writer,
                    encoding: Encoding::Utf16,
                    shutdown: false,
                };
                run.serve(BufReader::new(server_read));
                // The pipe closes with the server, as a program's does.
                lock(&run.state).writer = None;
                if let Some(held) = &run.options.held {
                    let ended = |writer: &mut Arc<_>| Arc::ptr_eq(writer, &run.writer);
                    lock(&held.inner).writer.take_if(ended);
                }
            })?;
        Ok((server, Transport::pipes(client_read, client_write)))
    }

    /// Reports work of the stand-in's own (`$/progress`): a piece named `title` begins, or with
    /// none the one that began ends. One piece at a time, as `token` is always the same.
    pub fn works(&self, title: Option<&str>) {
        let value = match title {
            Some(title) => json!({ "kind": "begin", "title": title, "percentage": 0 }),
            None => json!({ "kind": "end" }),
        };
        let message = Message::Notification {
            method: "$/progress".into(),
            params: json!({ "token": "work", "value": value }),
        };
        let writer = lock(&self.state).writer.clone();
        if let Some(writer) = writer {
            let mut writer = lock(&writer);
            framing::write_message(&mut *writer, &message.to_bytes()).ok();
            writer.flush().ok();
        }
    }

    /// The text of the document at `path` as the stand-in has it.
    pub fn text(&self, path: &Path) -> Option<String> {
        lock(&self.state)
            .docs
            .get(&crate::uri::from_path(path))
            .cloned()
    }

    /// The methods it received, in order.
    pub fn received(&self) -> Vec<String> {
        lock(&self.state).received.clone()
    }

    /// The client's answer to its `workspace/configuration`.
    pub fn configuration(&self) -> Option<Value> {
        lock(&self.state).configuration.clone()
    }

    /// The params of the `initialize` it got.
    pub fn initialize_params(&self) -> Option<Value> {
        lock(&self.state).initialize.clone()
    }

    /// The client's answer to its `workspace/applyEdit`.
    pub fn apply_edit_answer(&self) -> Option<Value> {
        lock(&self.state).apply_edit.clone()
    }

    /// The `options` of the last formatting request it got.
    pub fn formatting_options(&self) -> Option<Value> {
        lock(&self.state).formatting_options.clone()
    }

    /// The ids of the requests the client cancelled, in the order it did.
    pub fn cancelled(&self) -> Vec<Value> {
        lock(&self.state).cancelled.clone()
    }
}

struct Run {
    options: FakeOptions,
    state: Arc<Mutex<FakeState>>,
    /// Shared with [`Held`], which writes the answers it held from the test's thread.
    writer: Arc<Mutex<std::io::PipeWriter>>,
    encoding: Encoding,
    shutdown: bool,
}

impl Run {
    fn send(&mut self, message: Message) {
        let mut writer = lock(&self.writer);
        framing::write_message(&mut *writer, &message.to_bytes()).ok();
        writer.flush().ok();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(Message::Notification {
            method: method.into(),
            params,
        });
    }

    fn serve(&mut self, mut reader: BufReader<std::io::PipeReader>) {
        while let Ok(Some(body)) = framing::read_message(&mut reader) {
            let Ok(message) = Message::parse(&body) else {
                continue;
            };
            let method = match &message {
                Message::Request { method, .. } | Message::Notification { method, .. } => {
                    method.clone()
                }
                Message::Response { .. } => "<response>".into(),
            };
            lock(&self.state).received.push(method.clone());
            if self.options.crash_on.as_deref() == Some(method.as_str()) {
                return;
            }
            if !self.options.delay.is_zero() {
                std::thread::sleep(self.options.delay);
            }
            if method == "initialize"
                && let Some(gate) = &self.options.hold_initialize
            {
                gate.wait();
            }
            match message {
                Message::Request { id, method, params } => {
                    let result = self.answer(&method, &params);
                    let answer = Message::Response {
                        id: id.clone(),
                        result,
                    };
                    match &self.options.held {
                        Some(held) if held.holds(&method) => {
                            lock(&held.inner).answers.push((id, method, answer));
                        }
                        _ => self.send(answer),
                    }
                }
                Message::Notification { method, params } => {
                    if method == "exit" {
                        return;
                    }
                    self.notified(&method, &params);
                }
                Message::Response { id, result } => {
                    if id == RequestId::Str("fake-config".into()) {
                        lock(&self.state).configuration = result.ok();
                    } else if id == RequestId::Str("fake-apply".into()) {
                        lock(&self.state).apply_edit = result.ok();
                    }
                }
            }
        }
    }

    fn answer(&mut self, method: &str, params: &Value) -> Result<Value, ResponseError> {
        match method {
            "initialize" => {
                lock(&self.state).initialize = Some(params.clone());
                lock(&self.state).root = params["rootUri"].as_str().and_then(crate::uri::to_path);
                let offered: Vec<String> = params["capabilities"]["general"]["positionEncodings"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                self.encoding =
                    self.options
                        .encoding
                        .unwrap_or(match offered.first().map(String::as_str) {
                            Some("utf-8") => Encoding::Utf8,
                            Some("utf-32") => Encoding::Utf32,
                            _ => Encoding::Utf16,
                        });
                let encoding = match self.encoding {
                    Encoding::Utf8 => "utf-8",
                    Encoding::Utf16 => "utf-16",
                    Encoding::Utf32 => "utf-32",
                };
                Ok(json!({
                    "capabilities": {
                        "positionEncoding": encoding,
                        "textDocumentSync": {
                            "openClose": true,
                            "change": if self.options.incremental { 2 } else { 1 },
                            "save": { "includeText": false },
                        },
                        "completionProvider": {
                            "triggerCharacters": self.options.trigger_characters,
                            "resolveProvider": true,
                        },
                        "hoverProvider": true,
                        "definitionProvider": true,
                        "referencesProvider": true,
                        "renameProvider": { "prepareProvider": true },
                        "codeActionProvider": { "resolveProvider": true },
                        "executeCommandProvider": { "commands": ["fake.addHeader"] },
                        "documentFormattingProvider": self.options.formatting,
                        "documentRangeFormattingProvider": self.options.formatting,
                    },
                    "serverInfo": { "name": self.options.name, "version": "1.0" },
                }))
            }
            "shutdown" => {
                self.shutdown = true;
                Ok(Value::Null)
            }
            "textDocument/completion" => {
                let (text, offset) = self.at(params).ok_or_else(not_open)?;
                let start = crate::features::word_start(&text, offset);
                let range = self.encoding.range(&text, start..offset);
                let items: Vec<Value> = self
                    .options
                    .completions
                    .iter()
                    .enumerate()
                    .map(|(ix, item)| {
                        json!({
                            "label": item.label,
                            "kind": item.kind,
                            "detail": item.detail,
                            "sortText": format!("{ix:04}"),
                            "textEdit": { "range": range, "newText": item.label },
                            "data": { "index": ix },
                        })
                    })
                    .collect();
                Ok(json!({ "isIncomplete": false, "items": items }))
            }
            "completionItem/resolve" => {
                let mut item = params.clone();
                let ix: usize = saturate(params["data"]["index"].as_u64().unwrap_or(0));
                if let Some(known) = self.options.completions.get(ix) {
                    item["documentation"] =
                        json!({ "kind": "markdown", "value": known.documentation });
                }
                Ok(item)
            }
            "textDocument/hover" => {
                let (text, offset) = self.at(params).ok_or_else(not_open)?;
                let Some((word, range)) = word_at(&text, offset) else {
                    return Ok(Value::Null);
                };
                let value = self
                    .options
                    .hovers
                    .iter()
                    .find(|(known, _)| *known == word)
                    .map(|(_, markdown)| markdown.clone())
                    .unwrap_or_else(|| {
                        format!("```rust\nfn {word}()\n```\n\nThe symbol **{word}**, as the stand-in server explains it.")
                    });
                Ok(json!({
                    "contents": { "kind": "markdown", "value": value },
                    "range": self.encoding.range(&text, range),
                }))
            }
            "textDocument/definition" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let (text, offset) = self.at(params).ok_or_else(not_open)?;
                let Some((word, word_range)) = word_at(&text, offset) else {
                    return Ok(Value::Null);
                };
                if let Some((_, path)) = self
                    .options
                    .definition_files
                    .iter()
                    .find(|(w, _)| *w == word)
                {
                    // As TypeScript answers on an import: a link from the whole string,
                    // quotes included, to the top of the file.
                    let line = text.line_range(text.row_of(word_range.start));
                    let line_text = text.text_in(line.clone());
                    let at = word_range.start - line.start;
                    let open = line_text[..at].rfind(['"', '\'']);
                    let close = line_text[at..].find(['"', '\'']).map(|c| at + c + 1);
                    let origin = match (open, close) {
                        (Some(open), Some(close)) => line.start + open..line.start + close,
                        _ => word_range,
                    };
                    let top = json!({ "line": 0, "character": 0 });
                    let top = json!({ "start": top, "end": top });
                    return Ok(json!([{
                        "targetUri": crate::uri::from_path(path),
                        "targetRange": top,
                        "targetSelectionRange": top,
                        "originSelectionRange": self.encoding.range(&text, origin),
                    }]));
                }
                let all = text.to_string();
                let found = ["fn ", "def ", "function "]
                    .iter()
                    .find_map(|keyword| {
                        all.find(&format!("{keyword}{word}"))
                            .map(|at| at + keyword.len())
                    })
                    .or_else(|| all.find(&word));
                Ok(match found {
                    Some(at) => {
                        json!({ "uri": uri, "range": self.encoding.range(&text, at..at + word.len()) })
                    }
                    None => Value::Null,
                })
            }
            "textDocument/references" => {
                let (text, offset) = self.at(params).ok_or_else(not_open)?;
                let Some((word, _)) = word_at(&text, offset) else {
                    return Ok(json!([]));
                };
                let docs = self.sorted_docs();
                let found: Vec<Value> = docs
                    .iter()
                    .flat_map(|(uri, doc)| {
                        let text = Rope::from_str(doc);
                        occurrences(doc, &word)
                            .into_iter()
                            .map(|range| json!({ "uri": uri, "range": self.encoding.range(&text, range) }))
                            .collect::<Vec<_>>()
                    })
                    .collect();
                Ok(Value::Array(found))
            }
            "textDocument/codeAction" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let text = Rope::from_str(lock(&self.state).docs.get(&uri).ok_or_else(not_open)?);
                let mut actions = Vec::new();
                for diagnostic in params["context"]["diagnostics"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if diagnostic["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("FIXME"))
                    {
                        actions.push(json!({
                            "title": "Change FIXME to TODO",
                            "kind": "quickfix",
                            "isPreferred": true,
                            "diagnostics": [diagnostic],
                            "edit": { "changes": { uri.clone(): [
                                { "range": diagnostic["range"], "newText": "TODO" }
                            ] } },
                        }));
                    }
                }
                let start: gen_lsp_types::Position =
                    serde_json::from_value(params["range"]["start"].clone())
                        .map_err(|_| not_open())?;
                let at = self.encoding.offset(&text, &start);
                if let Some((word, range)) = word_at(&text, at) {
                    actions.push(json!({
                        "title": format!("Uppercase `{word}`"),
                        "kind": "refactor.rewrite",
                        "data": { "uri": uri, "range": self.encoding.range(&text, range), "word": word },
                    }));
                }
                actions.push(json!({
                    "title": "Add a header comment",
                    "kind": "source",
                    "command": { "title": "Add a header comment", "command": "fake.addHeader", "arguments": [uri] },
                }));
                Ok(Value::Array(actions))
            }
            "codeAction/resolve" => {
                let mut action = params.clone();
                let data = &params["data"];
                let word = data["word"].as_str().unwrap_or_default().to_uppercase();
                let uri = data["uri"].as_str().unwrap_or_default().to_string();
                action["edit"] = json!({ "changes": { uri: [
                    { "range": data["range"], "newText": word }
                ] } });
                Ok(action)
            }
            "workspace/executeCommand" => {
                if params["command"] == "fake.addHeader" {
                    let uri = params["arguments"][0].as_str().unwrap_or_default();
                    self.send(Message::Request {
                        id: RequestId::Str("fake-apply".into()),
                        method: "workspace/applyEdit".into(),
                        params: json!({
                            "label": "Add a header comment",
                            "edit": { "changes": { uri: [{
                                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                                "newText": "// Header\n",
                            }] } },
                        }),
                    });
                }
                Ok(Value::Null)
            }
            "textDocument/prepareRename" => {
                let (text, offset) = self.at(params).ok_or_else(not_open)?;
                Ok(match word_at(&text, offset) {
                    Some((word, range)) => json!({
                        "range": self.encoding.range(&text, range),
                        "placeholder": word,
                    }),
                    None => Value::Null,
                })
            }
            "textDocument/rename" => {
                let (text, offset) = self.at(params).ok_or_else(not_open)?;
                let Some((word, _)) = word_at(&text, offset) else {
                    return Err(ResponseError::new(
                        codes::REQUEST_FAILED,
                        "nothing to rename here",
                    ));
                };
                let new_name = params["newName"].as_str().unwrap_or_default();
                let changes: Vec<Value> = self
                    .sorted_docs()
                    .iter()
                    .filter_map(|(uri, doc)| {
                        let text = Rope::from_str(doc);
                        let edits: Vec<Value> = occurrences(doc, &word)
                            .into_iter()
                            .map(|range| json!({ "range": self.encoding.range(&text, range), "newText": new_name }))
                            .collect();
                        (!edits.is_empty()).then(|| {
                            json!({ "textDocument": { "uri": uri, "version": null }, "edits": edits })
                        })
                    })
                    .collect();
                Ok(json!({ "documentChanges": changes }))
            }
            "textDocument/formatting" | "textDocument/rangeFormatting" => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let text = Rope::from_str(lock(&self.state).docs.get(uri).ok_or_else(not_open)?);
                lock(&self.state).formatting_options = Some(params["options"].clone());
                let rows =
                    match serde_json::from_value::<gen_lsp_types::Range>(params["range"].clone()) {
                        Ok(range) => {
                            let bytes = self.encoding.byte_range(&text, &range);
                            text.row_of(bytes.start)..text.row_of(bytes.end) + 1
                        }
                        Err(_) => 0..text.line_count(),
                    };
                let tab: usize = saturate(params["options"]["tabSize"].as_u64().unwrap_or(4));
                let spaces = params["options"]["insertSpaces"].as_bool() == Some(true);
                let mut edits = Vec::new();
                for row in rows {
                    let line = text.line_range(row);
                    let was = text.text_in(line.clone());
                    let mut now = was.trim_end().to_string();
                    if spaces {
                        let tabs = now.len() - now.trim_start_matches('\t').len();
                        now = format!("{}{}", " ".repeat(tabs * tab), &now[tabs..]);
                    }
                    if now != was {
                        edits.push(json!({
                            "range": self.encoding.range(&text, line),
                            "newText": now,
                        }));
                    }
                }
                Ok(Value::Array(edits))
            }
            _ => Err(ResponseError::new(
                codes::METHOD_NOT_FOUND,
                format!("the stand-in does not know {method}"),
            )),
        }
    }

    fn notified(&mut self, method: &str, params: &Value) {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        match method {
            "initialized" => {
                if self.options.ask_configuration {
                    self.send(Message::Request {
                        id: RequestId::Str("fake-config".into()),
                        method: "workspace/configuration".into(),
                        params: json!({ "items": [{ "section": "fake" }] }),
                    });
                }
                if self.options.progress {
                    self.send(Message::Request {
                        id: RequestId::Str("fake-progress".into()),
                        method: "window/workDoneProgress/create".into(),
                        params: json!({ "token": "index" }),
                    });
                    self.notify("$/progress", json!({ "token": "index", "value": { "kind": "begin", "title": "Indexing", "percentage": 0 } }));
                    self.notify("$/progress", json!({ "token": "index", "value": { "kind": "report", "message": "2/4 crates", "percentage": 50 } }));
                    self.notify(
                        "$/progress",
                        json!({ "token": "index", "value": { "kind": "end" } }),
                    );
                }
            }
            "textDocument/didOpen" => {
                let text = params["textDocument"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                lock(&self.state).docs.insert(uri.clone(), text);
                self.publish(&uri);
            }
            "textDocument/didChange" => {
                let Some(mut text) = lock(&self.state).docs.get(&uri).cloned() else {
                    return;
                };
                for change in params["contentChanges"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    let new_text = change["text"].as_str().unwrap_or_default();
                    match serde_json::from_value::<gen_lsp_types::Range>(change["range"].clone()) {
                        Ok(range) => {
                            let rope = Rope::from_str(&text);
                            let bytes = self.encoding.byte_range(&rope, &range);
                            text.replace_range(bytes, new_text);
                        }
                        Err(_) => text = new_text.to_string(),
                    }
                }
                lock(&self.state).docs.insert(uri.clone(), text);
                self.publish(&uri);
            }
            "textDocument/didClose" => {
                lock(&self.state).docs.remove(&uri);
                self.notify(
                    "textDocument/publishDiagnostics",
                    json!({ "uri": uri, "diagnostics": [] }),
                );
            }
            "$/cancelRequest" => lock(&self.state).cancelled.push(params["id"].clone()),
            _ => {}
        }
    }

    /// The document and byte offset a position request is about.
    /// The documents it has and the other source files of the workspace
    /// folder, by uri.
    fn sorted_docs(&self) -> Vec<(String, String)> {
        let (mut docs, root): (Vec<(String, String)>, _) = {
            let state = lock(&self.state);
            (
                state
                    .docs
                    .iter()
                    .map(|(uri, text)| (uri.clone(), text.clone()))
                    .collect(),
                state.root.clone(),
            )
        };
        if let Some(root) = root {
            let mut files = Vec::new();
            source_files(&root, 0, &mut files);
            for path in files {
                let uri = crate::uri::from_path(&path);
                if docs.iter().any(|(known, _)| *known == uri) {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&path) {
                    docs.push((uri, text));
                }
            }
        }
        docs.sort();
        docs
    }

    fn at(&self, params: &Value) -> Option<(Rope, usize)> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let text = Rope::from_str(lock(&self.state).docs.get(uri)?);
        let position: gen_lsp_types::Position =
            serde_json::from_value(params["position"].clone()).ok()?;
        let offset = self.encoding.offset(&text, &position);
        Some((text, offset))
    }

    fn publish(&mut self, uri: &str) {
        let Some(text) = lock(&self.state).docs.get(uri).cloned() else {
            return;
        };
        let rope = Rope::from_str(&text);
        let mut diagnostics = Vec::new();
        for (needle, severity, message) in [
            ("FIXME", 2, "FIXME: this is not finished"),
            ("error!", 1, "an error the stand-in server reports"),
        ] {
            for (at, _) in text.match_indices(needle) {
                diagnostics.push(json!({
                    "range": self.encoding.range(&rope, at..at + needle.len()),
                    "severity": severity,
                    "source": "fake-ls",
                    "code": if severity == 1 { "E0001" } else { "W0001" },
                    "message": message,
                }));
            }
        }
        self.notify(
            "textDocument/publishDiagnostics",
            json!({ "uri": uri, "diagnostics": diagnostics }),
        );
    }
}

fn not_open() -> ResponseError {
    ResponseError::new(codes::INVALID_PARAMS, "the document is not open")
}

/// The word around byte `offset` of `text` and its range.
/// The source files under `dir` (a few levels, no hidden folders or
/// `target`).
fn source_files(dir: &Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            if depth < 4 {
                source_files(&path, depth + 1, out);
            }
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("rs" | "py" | "ts" | "js" | "go")
        ) && out.len() < 200
        {
            out.push(path);
        }
    }
}

/// The whole-word occurrences of `word` in `text`.
fn occurrences(text: &str, word: &str) -> Vec<std::ops::Range<usize>> {
    let is_word = crate::features::is_word_char;
    text.match_indices(word)
        .filter(|(at, _)| {
            let before = text[..*at].chars().next_back();
            let after = text[at + word.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .map(|(at, _)| at..at + word.len())
        .collect()
}

fn word_at(text: &Rope, offset: usize) -> Option<(String, std::ops::Range<usize>)> {
    let line = text.line_range(text.row_of(offset));
    let line_text = text.text_in(line.clone());
    let at = offset - line.start;
    let is_word = crate::features::is_word_char;
    let start = line_text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_word(*ch))
        .last()
        .map_or(at, |(i, _)| i);
    let end = line_text[at..]
        .char_indices()
        .find(|(_, ch)| !is_word(*ch))
        .map_or(line_text.len(), |(i, _)| at + i);
    (end > start).then(|| {
        (
            line_text[start..end].to_string(),
            line.start + start..line.start + end,
        )
    })
}

/// Starts a stand-in for every server asked for, and keeps their handles.
#[derive(Default)]
pub struct FakeLauncher {
    options: FakeOptions,
    /// Refuses to start, with this message (a server that is not installed).
    pub fail: Option<String>,
    /// Looks for the program as Glint does, with this as `PATH`, and starts a stand-in in its
    /// place; `None`: finds nothing and starts one (the tests of downloads use the search).
    pub search_path: Option<std::ffi::OsString>,
    /// Starts a stand-in that crashed again after this long (`None`: as long
    /// as Glint waits).
    pub pause: Option<Duration>,
    started: Mutex<Vec<FakeServer>>,
    located: Mutex<Vec<Located>>,
}

impl FakeLauncher {
    /// A launcher of stand-ins with `options`.
    pub fn new(options: FakeOptions) -> Self {
        Self {
            options,
            ..Self::default()
        }
    }

    /// The stand-ins it started, oldest first.
    pub fn started(&self) -> Vec<FakeServer> {
        lock(&self.started).clone()
    }

    /// The programs it started stand-ins in place of, oldest first.
    pub fn located(&self) -> Vec<Located> {
        lock(&self.located).clone()
    }
}

impl Launcher for FakeLauncher {
    fn locate(
        &self,
        spec: &ServerSpec,
        file: &Path,
        root: &Path,
        settings: &ServerSettings,
    ) -> Result<Located, Missing> {
        if let Some(why) = &self.fail {
            return Err(Missing::NotFound(why.clone()));
        }
        match &self.search_path {
            Some(path) => crate::manager::locate_on(spec, file, root, settings, path),
            None => Ok(Located {
                program: "glint-lsp-stand-in".into(),
                args: Vec::new(),
                name: "stand-in".into(),
                origin: Origin::Path,
                extension: false,
                env: Vec::new(),
            }),
        }
    }

    fn spawn(
        &self,
        _spec: &ServerSpec,
        located: &Located,
        _root: &Path,
    ) -> Result<Transport, crate::LaunchError> {
        let (server, transport) = FakeServer::start(self.options.clone())?;
        lock(&self.started).push(server);
        lock(&self.located).push(located.clone());
        Ok(transport)
    }

    fn pause_after(&self, crashes: usize) -> Duration {
        self.pause
            .unwrap_or_else(|| SystemLauncher.pause_after(crashes))
    }
}
