//! The manager against the stand-in server: start, sync, features, crashes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_lsp::catalog::{Catalog, Defaults, Download, ExtensionServer, Hooked, ServerSettings};
use glint_lsp::fake::{FakeLauncher, FakeOptions, FakeServer, Gate};
use glint_lsp::features;
use glint_lsp::{
    Config, Encoding, Event, Events, Launcher as _, Manager, ServerState, Severity, Signal,
    StatusState, SystemLauncher,
};
use glint_platform::timing::HANG_GUARD;
use glint_text::{ChangeSet, Point, Rope};
use serde_json::json;

fn root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\work\app")
    } else {
        PathBuf::from("/work/app")
    }
}

struct Harness {
    events: Arc<Events<Event>>,
    seen: Vec<Event>,
    manager: Manager,
    launcher: Arc<FakeLauncher>,
}

impl Harness {
    fn new(options: FakeOptions) -> Self {
        Self::with(FakeLauncher::new(options))
    }

    fn with(launcher: FakeLauncher) -> Self {
        let events = Events::new(Signal::new());
        let launcher = Arc::new(launcher);
        let manager = Manager::new(events.clone(), launcher.clone());
        Self {
            events,
            seen: Vec::new(),
            manager,
            launcher,
        }
    }

    /// Waits until an event matches `want` (events seen meanwhile are kept).
    fn until(&mut self, what: &str, want: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + HANG_GUARD;
        loop {
            for event in self.events.drain() {
                self.seen.push(event);
            }
            if let Some(ix) = self.seen.iter().position(&want) {
                return self.seen.remove(ix);
            }
            assert!(Instant::now() < deadline, "no {what} in {:#?}", self.seen);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits until a server runs or cannot start, and says which.
    fn settled(&mut self) -> ServerState {
        match self.until("server that runs or is down", |e| {
            matches!(
                e,
                Event::State {
                    state: ServerState::Running
                        | ServerState::Failed(_)
                        | ServerState::Unavailable(_),
                    ..
                }
            )
        }) {
            Event::State { state, .. } => state,
            _ => unreachable!(),
        }
    }

    fn running(&mut self) {
        assert_eq!(self.settled(), ServerState::Running);
    }

    fn diagnostics(&mut self, path: &Path) -> Vec<glint_lsp::Diagnostic> {
        match self.until(
            "diagnostics",
            |e| matches!(e, Event::Diagnostics { path: p, .. } if p == path),
        ) {
            Event::Diagnostics { diagnostics, .. } => diagnostics,
            _ => unreachable!(),
        }
    }

    /// Sets the settings of the one server `id`.
    fn configure(&self, id: &str, settings: ServerSettings) {
        let mut config = Config::default();
        config.servers.insert(id.into(), settings);
        self.manager.set_config(config);
    }

    /// The stand-in started last.
    fn last(&self) -> FakeServer {
        self.launcher.started().last().expect("a server").clone()
    }

    fn status(&self, path: &Path) -> Option<StatusState> {
        self.manager.status_for(path).map(|status| status.state)
    }
}

/// Waits for `check` to hold.
fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !check() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn edit(text: &mut Rope, changes: &ChangeSet) {
    changes.apply(text);
}

/// The server `id` that the extension `name` brings for `language`, with nothing to run yet.
fn extension_server(name: &str, id: &str, language: &str) -> ExtensionServer {
    ExtensionServer {
        extension_name: name.into(),
        id: id.into(),
        name: name.into(),
        languages: vec![language.into()],
        programs: Vec::new(),
        download: None,
        defaults: Defaults::default(),
        hooks: None,
    }
}

#[test]
fn edits_before_the_server_is_ready_are_sent_whole() {
    // The stand-in answers `initialize` only once the test has made its edit, however long
    // the test takes to get there (a 30 ms pause was a window a busy machine missed).
    let ready = Gate::new();
    let mut h = Harness::new(FakeOptions {
        incremental: true,
        hold_initialize: Some(ready.clone()),
        ..FakeOptions::default()
    });
    let file = root().join("a.py");
    let mut text = Rope::from_str("x = 1\n");
    h.manager.open(&file, "python", &root(), &text);
    // Started, `initialize` on its way and not answered.
    eventually("a server", || h.manager.server_for(&file).is_some());
    let server = h.manager.server_for(&file).expect("a server");
    assert!(server.capabilities().is_none(), "not initialized yet");
    let change = ChangeSet::insert(0, "# FIXME\n");
    edit(&mut text, &change);
    h.manager.change(&file, &[change], &text);
    ready.open();
    h.running();
    let fake = h.launcher.started()[0].clone();
    let expected = text.to_string();
    eventually("the text", || {
        fake.text(&file).as_deref() == Some(expected.as_str())
    });
    let received = fake.received();
    let order: Vec<&str> = received
        .iter()
        .map(String::as_str)
        .filter(|m| !m.starts_with('$'))
        .collect();
    assert_eq!(
        &order[..4],
        [
            "initialize",
            "initialized",
            "textDocument/didOpen",
            "textDocument/didChange"
        ]
    );
}

/// Whatever the server counts columns in, its own choice among them.
#[test]
fn diagnostics_come_in_byte_columns_and_follow_the_text() {
    for encoding in [Encoding::Utf8, Encoding::Utf16, Encoding::Utf32] {
        let mut h = Harness::new(FakeOptions {
            encoding: Some(encoding),
            ..FakeOptions::default()
        });
        let file = root().join("lib.rs");
        let mut text = Rope::from_str("// 😀 FIXME\nerror!(\"x\");\n");
        h.manager.open(&file, "rust", &root(), &text);
        let mut found = h.diagnostics(&file);
        found.sort_by_key(|d| d.range.start);
        let found: Vec<_> = found
            .into_iter()
            .map(|d| (d.severity, d.range, d.source, d.code))
            .collect();
        let source = Some("fake-ls".to_string());
        // `// 😀 ` is 8 bytes (the emoji is 4), 6 UTF-16 units and 5 characters.
        let fixme = Point::new(0, 8)..Point::new(0, 13);
        let error = Point::new(1, 0)..Point::new(1, 6);
        assert_eq!(
            found,
            [
                (
                    Severity::Warning,
                    fixme,
                    source.clone(),
                    Some("W0001".into())
                ),
                (Severity::Error, error, source, Some("E0001".into())),
            ],
            "{encoding:?}"
        );

        let fix = ChangeSet::replace(8..13, "done");
        edit(&mut text, &fix);
        h.manager.change(&file, &[fix], &text);
        assert_eq!(h.diagnostics(&file).len(), 1, "{encoding:?}");
        h.manager.close(&file);
        assert!(h.diagnostics(&file).is_empty(), "closing clears them");
    }
}

/// One session from its first word: what the client says it can do, the settings the server asks
/// for, its work, and an answer of each kind.
#[test]
fn what_a_server_is_told_and_asked() {
    let mut h = Harness::new(FakeOptions {
        ask_configuration: true,
        progress: true,
        ..FakeOptions::default()
    });
    h.configure(
        "rust-analyzer",
        ServerSettings {
            settings: Some(json!({ "fake": { "level": 3 } })),
            ..Default::default()
        },
    );
    let file = root().join("main.rs");
    let source = "fn helper() {}\nfn main() {\n\tlet é = Vec::new();  \n\té.pu\n\thelper();\n}\n";
    let at = |needle: &str| source.find(needle).expect("in the source");
    let text = Rope::from_str(source);
    h.manager.open(&file, "rust", &root(), &text);
    h.running();
    let fake = h.last();

    let told = fake.initialize_params().expect("initialize");
    assert_eq!(told["clientInfo"]["name"], "Glint");
    let client = &told["capabilities"];
    assert_eq!(
        client["general"]["positionEncodings"],
        json!(["utf-8", "utf-16"])
    );
    for formatting in ["formatting", "rangeFormatting"] {
        assert_eq!(
            client["textDocument"][formatting],
            json!({ "dynamicRegistration": false })
        );
    }
    eventually("the settings", || fake.configuration().is_some());
    assert_eq!(fake.configuration(), Some(json!([{ "level": 3 }])));

    let begun = h.until("start of its work", |e| {
        matches!(e, Event::Progress { progress, .. } if progress.title.as_deref() == Some("Indexing"))
    });
    assert!(matches!(begun, Event::Progress { progress, .. } if progress.percentage == Some(0)));
    h.until(
        "end of its work",
        |e| matches!(e, Event::Progress { progress, .. } if progress.done),
    );
    let statuses = h.manager.statuses();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].spec.id, "rust-analyzer");
    assert_eq!(statuses[0].state, StatusState::Running);

    // Completion, and the documentation that comes when an item is resolved.
    let server = h.manager.server_for(&file).expect("a server");
    let caret = at("é.pu") + "é.pu".len();
    let (answer, encoding) = server
        .completion(&file, &text, caret, None, false)
        .expect("asked");
    assert_eq!(encoding, Encoding::Utf8, "the first one offered");
    let answer = answer.wait(HANG_GUARD).expect("answer");
    let list = features::completions(answer, &text, encoding, caret);
    let push = list
        .items
        .iter()
        .find(|item| item.label == "push")
        .expect("push");
    assert_eq!(push.replace, caret - 2..caret);
    assert_eq!(push.insert, "push");
    assert_eq!(push.kind, Some(features::CompletionKind::Method));
    assert!(push.documentation.is_none(), "given when resolved");
    let resolved = server
        .resolve_completion(push.item.clone())
        .expect("asked")
        .wait(HANG_GUARD)
        .expect("resolved");
    assert_eq!(
        features::resolved(&resolved).0.as_deref(),
        Some("Appends an element to the back of a collection.")
    );

    // Hover and definition.
    let call = at("helper();");
    let (answer, encoding) = server.hover(&file, &text, call + 2).expect("asked");
    let hover = features::hover(answer.wait(HANG_GUARD).expect("answer"), &text, encoding)
        .expect("a hover");
    assert!(hover.markdown.contains("**helper**"), "{}", hover.markdown);
    assert_eq!(hover.range, Some(call..call + 6));
    let (answer, encoding) = server.definition(&file, &text, call + 2).expect("asked");
    let answer = answer.wait(HANG_GUARD).expect("answer");
    let found = features::locations(answer, encoding, &|_| Some(text.clone()));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, file);
    assert_eq!(found[0].range, Point::new(0, 3)..Point::new(0, 9));

    // Formatting: the document's indentation goes with the request; a range is the lines it
    // covers.
    let options = glint_lsp::FormattingOptions {
        tab_size: 2,
        insert_spaces: true,
    };
    let (answer, encoding) = server.formatting(&file, options).expect("asked");
    let answer = answer.wait(HANG_GUARD).expect("answer");
    let edits = features::text_edits(answer, &text, encoding).expect("edits");
    assert_eq!(edits.len(), 3, "one per changed line: {edits:?}");
    assert_eq!(
        features::apply_edits(&text, &edits),
        "fn helper() {}\nfn main() {\n  let é = Vec::new();\n  é.pu\n  helper();\n}\n"
    );
    assert_eq!(
        fake.formatting_options(),
        Some(json!({ "tabSize": 2, "insertSpaces": true }))
    );
    let line = at("let é");
    let (answer, encoding) = server
        .range_formatting(&file, &text, line..line + 6, options)
        .expect("asked");
    let answer = answer.wait(HANG_GUARD).expect("answer");
    let edits = features::text_edits(answer, &text, encoding).expect("edits");
    assert_eq!(
        features::apply_edits(&text, &edits),
        "fn helper() {}\nfn main() {\n  let é = Vec::new();\n\té.pu\n\thelper();\n}\n"
    );

    // A server that does not format: said before anything is sent.
    let mut plain = Harness::new(FakeOptions {
        formatting: false,
        ..FakeOptions::default()
    });
    plain.manager.open(&file, "rust", &root(), &text);
    plain.running();
    let server = plain.manager.server_for(&file).expect("a server");
    for asked in [
        server.formatting(&file, options),
        server.range_formatting(&file, &text, 0..1, options),
    ] {
        assert!(matches!(asked, Err(glint_lsp::Error::Unsupported)));
    }
}

/// A server that crashes starts again with its documents, after a pause twice as long each
/// time; the fifth crash leaves it down until "Restart Language Servers".
#[test]
fn a_crashed_server_starts_again_five_times_at_most() {
    assert_eq!(
        [1, 2, 3, 4].map(|crashes| SystemLauncher.pause_after(crashes).as_millis()),
        [500, 1000, 2000, 4000]
    );
    let mut launcher = FakeLauncher::new(FakeOptions {
        crash_on: Some("textDocument/hover".into()),
        ..FakeOptions::default()
    });
    let pause = Duration::from_millis(50);
    launcher.pause = Some(pause);
    let mut h = Harness::with(launcher);
    let file = root().join("main.rs");
    let text = Rope::from_str("fn main() {}\n");
    h.manager.open(&file, "rust", &root(), &text);
    let mut ids = Vec::new();
    let mut crashed: Option<Instant> = None;
    // Five crashes, and one more once the budget is fresh.
    for crash in 1..=6 {
        h.running();
        assert_eq!(h.launcher.started().len(), crash);
        assert!(crashed.take().is_none_or(|at| at.elapsed() >= pause));
        let fake = h.last();
        eventually("its document", || {
            fake.text(&file).as_deref() == Some("fn main() {}\n")
        });
        let server = h.manager.server_for(&file).expect("a server");
        assert!(!ids.contains(&server.id()), "a session of its own");
        ids.push(server.id());
        let asked = Instant::now();
        let (answer, _) = server.hover(&file, &text, 3).expect("asked");
        assert_eq!(answer.wait(HANG_GUARD), Err(glint_lsp::Error::Exited));
        h.until("crash", |e| {
            matches!(
                e,
                Event::State {
                    state: ServerState::Crashed(_),
                    ..
                }
            )
        });
        if crash == 5 {
            let ServerState::Failed(message) = h.settled() else {
                panic!("a sixth start after five crashes");
            };
            assert!(message.contains("crashed 5 times"), "{message}");
            assert_eq!(h.status(&file), Some(StatusState::Down(message)));
            h.manager.restart();
        } else {
            crashed = Some(asked);
        }
    }
    h.running();
}

#[test]
fn a_server_that_is_not_installed_says_so_once() {
    let mut launcher = FakeLauncher::new(FakeOptions::default());
    launcher.fail = Some("No rust-analyzer language server was found.".into());
    let mut h = Harness::with(launcher);
    let a = root().join("a.rs");
    let b = root().join("b.rs");
    h.manager.open(&a, "rust", &root(), &Rope::from_str(""));
    assert_eq!(
        h.settled(),
        ServerState::Failed("No rust-analyzer language server was found.".into())
    );
    // Not tried again for every file: a start is said at once.
    h.manager.open(&b, "rust", &root(), &Rope::from_str(""));
    assert_eq!(h.events.drain(), []);
    assert!(matches!(h.status(&b), Some(StatusState::Down(_))));
    assert!(h.manager.server_for(&a).is_none());
    // A language without a server: nothing happens.
    let notes = root().join("notes.md");
    h.manager
        .open(&notes, "markdown", &root(), &Rope::from_str(""));
    assert_eq!(h.manager.statuses().len(), 1);
}

#[test]
fn a_stopped_server_is_asked_to_leave_and_starts_again() {
    let mut h = Harness::new(FakeOptions::default());
    let file = root().join("main.rs");
    h.manager
        .open(&file, "rust", &root(), &Rope::from_str("fn main() {}\n"));
    h.running();
    let fake = h.last();
    h.manager.stop_all();
    eventually("shutdown and exit", || {
        fake.received()
            .ends_with(&["shutdown".into(), "exit".into()])
    });
    assert!(h.manager.server_for(&file).is_none());
    // Opening a file starts it again, for the documents that stayed open too.
    let other = root().join("lib.rs");
    h.manager
        .open(&other, "rust", &root(), &Rope::from_str("mod a;\n"));
    h.running();
    assert_eq!(h.launcher.started().len(), 2);
    let fake = h.last();
    eventually("both documents", || {
        fake.text(&file).is_some() && fake.text(&other).is_some()
    });
    // One opened while it runs.
    let third = root().join("a.rs");
    h.manager
        .open(&third, "rust", &root(), &Rope::from_str("fn a() {}\n"));
    eventually("the third", || fake.text(&third).is_some());
    // Turned off in the settings, which another server of the folder does not feel.
    let go = root().join("main.go");
    h.manager
        .open(&go, "go", &root(), &Rope::from_str("package main\n"));
    h.running();
    h.seen.clear();
    h.configure(
        "rust-analyzer",
        ServerSettings {
            enabled: Some(false),
            ..Default::default()
        },
    );
    h.until("stop", |e| {
        matches!(
            e,
            Event::State {
                state: ServerState::Stopped,
                ..
            }
        )
    });
    assert_eq!(h.status(&file), Some(StatusState::Off));
    assert_eq!(h.status(&go), Some(StatusState::Running));
    assert!(h.manager.server_for(&file).is_none());
    eventually("exit", || fake.received().iter().any(|m| m == "exit"));
}

#[test]
fn changes_apply_to_the_text_the_server_has_even_when_the_document_ran_ahead() {
    let mut h = Harness::new(FakeOptions::default());
    let file = root().join("main.rs");
    let start = Rope::from_str("abc\n");
    h.manager.open(&file, "rust", &root(), &start);
    h.running();
    let fake = h.launcher.started()[0].clone();
    eventually("open", || fake.text(&file).is_some());
    // Two edits happened; the first one's event is handled while the
    // document already has both.
    let first = ChangeSet::insert(3, "d");
    let second = ChangeSet::insert(0, "_");
    let mut now = start;
    first.apply(&mut now);
    second.apply(&mut now);
    h.manager.change(&file, &[first], &now);
    eventually("the first edit only", || {
        fake.text(&file).as_deref() == Some("abcd\n")
    });
    h.manager.change(&file, &[second], &now);
    eventually("both", || fake.text(&file).as_deref() == Some("_abcd\n"));
    // An edit that does not fit the text: the document's text, whole.
    let stray = ChangeSet::replace(40..50, "");
    h.manager
        .change(&file, &[stray], &Rope::from_str("fresh\n"));
    eventually("the whole text", || {
        fake.text(&file).as_deref() == Some("fresh\n")
    });
}

/// A stand-in for the app's fetcher: it puts a program where the download
/// goes, or fails as asked, and reports progress.
struct Fetches {
    dir: PathBuf,
    fail: std::sync::Mutex<Option<glint_lsp::FetchError>>,
    asked: std::sync::atomic::AtomicUsize,
}

impl glint_lsp::Fetcher for Fetches {
    fn fetch(
        &self,
        download: &glint_lsp::catalog::Download,
        progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    ) -> Result<PathBuf, glint_lsp::FetchError> {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let fail = self.fail.lock().expect("lock").take();
        if let Some(error) = fail {
            return Err(error);
        }
        assert!(progress(4_100_000, Some(9_300_000)), "still wanted");
        let folder = self.dir.join(&download.name).join(&download.version);
        Ok(program(&folder.join("server")))
    }
}

/// Puts a program at `path`, as each system names one; where it is.
fn program(path: &Path) -> PathBuf {
    let path = path.with_extension(std::env::consts::EXE_EXTENSION);
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
    std::fs::write(&path, "#!/bin/sh\n").expect("program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
    path
}

/// It is looked for from the folder of the file that is opened.
#[test]
fn the_projects_own_server_is_started() {
    let dir = glint_platform::temp::run_dir("glint-lsp-manager-project");
    let own = program(&dir.join("web/node_modules/.bin/typescript-language-server"));
    let mut launcher = FakeLauncher::new(FakeOptions::default());
    launcher.search_path = Some(std::ffi::OsString::new());
    let mut h = Harness::with(launcher);
    let file = dir.join("web/src/app.ts");
    h.manager
        .open(&file, "typescript", &dir, &Rope::from_str(""));
    h.running();
    assert_eq!(h.launcher.located()[0].program, own);
    std::fs::remove_dir_all(&dir).ok();
}

/// A server whose program is an extension's download waits for it, says how far it is, starts with
/// its documents, and a failure is said with what helps; Try Again downloads again.
#[test]
fn a_server_waits_for_its_download() {
    let dir = glint_platform::temp::run_dir("glint-lsp-manager-download");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("temp");
    let mut launcher = FakeLauncher::new(FakeOptions::default());
    launcher.search_path = Some(std::ffi::OsString::new());
    let mut h = Harness::with(launcher);
    let fetches = Arc::new(Fetches {
        dir: dir.join("downloads"),
        fail: std::sync::Mutex::new(Some(glint_lsp::FetchError::Source {
            host: "registry.npmjs.org".into(),
            why: "registry.npmjs.org answered 503".into(),
        })),
        asked: Default::default(),
    });
    let asked = || fetches.asked.load(std::sync::atomic::Ordering::SeqCst);
    h.manager.set_fetcher(fetches.clone());
    let catalog = |program: Option<PathBuf>| {
        let mut server = extension_server("Notes", "notes-ls", "markdown");
        server.download = Some(Download {
            extension: "notes".into(),
            extension_name: "Notes".into(),
            name: "notes-ls".into(),
            version: "1.2.0".into(),
            program,
            no_build: None,
            args: vec!["--stdio".into()],
            runs_with_node: false,
        });
        Catalog::with_extensions([server])
    };
    h.manager.set_catalog(catalog(None));
    let a = root().join("a.md");
    let b = root().join("b.md");
    h.manager
        .open(&a, "markdown", &root(), &Rope::from_str("# A\n"));
    h.manager
        .open(&b, "markdown", &root(), &Rope::from_str("# B\n"));
    // The first try fails: said with the host once and Try Again.
    let message = "Could not download Notes 1.2.0 from registry.npmjs.org: answered 503.";
    assert_eq!(
        h.settled(),
        ServerState::Unavailable(glint_lsp::Unavailable {
            message: message.into(),
            extension: "notes".into(),
            remedy: glint_lsp::Remedy::TryAgain,
        })
    );
    assert_eq!(h.status(&a), Some(StatusState::Down(message.into())));
    // Try Again: downloaded, its progress said, then it starts with both
    // documents.
    h.manager.retry_download("notes");
    let progress = h.until("the download's progress", |e| {
        matches!(e, Event::Progress { progress, .. }
            if progress.token == glint_lsp::DOWNLOAD_TOKEN && !progress.done)
    });
    let Event::Progress { progress, .. } = progress else {
        unreachable!()
    };
    assert_eq!(progress.title.as_deref(), Some("Downloading"));
    assert_eq!(progress.message.as_deref(), Some("4.1 of 9.3 MB"));
    assert_eq!(progress.percentage, Some(44));
    h.running();
    assert_eq!(asked(), 2);
    let fake = h.last();
    eventually("both documents", || {
        fake.text(&a).is_some() && fake.text(&b).is_some()
    });
    let located = h.launcher.located();
    assert!(located[0].program.starts_with(dir.join("downloads")));
    assert_eq!(located[0].args, ["--stdio"]);
    let status = h.manager.status_for(&a).expect("status");
    assert_eq!(
        status.program.as_deref(),
        Some("server 1.2.0 (Notes extension)")
    );
    assert!(
        h.manager
            .files_in_use()
            .iter()
            .any(|file| file.starts_with(dir.join("downloads"))),
        "the download is in use"
    );
    // The catalog knows the program now: a restart downloads nothing.
    h.manager.restart();
    h.running();
    assert_eq!(h.launcher.started().len(), 2);
    assert_eq!(asked(), 2);
    // A catalog that differs only in where the program is now (another window fetched it)
    // restarts nothing: a restart would be a session of its own at once.
    let session = |h: &Harness| h.manager.status_for(&a).map(|status| status.id);
    let before = session(&h);
    h.manager
        .set_catalog(catalog(Some(PathBuf::from("/elsewhere/notes-ls"))));
    assert_eq!(session(&h), before);
    std::fs::remove_dir_all(&dir).ok();
}

/// An extension's code: it fails first, then says what to run.
#[derive(Default)]
struct Code {
    asked: std::sync::atomic::AtomicUsize,
}

impl glint_lsp::catalog::Hooks for Code {
    fn command(
        &self,
        hooked: &glint_lsp::catalog::Hooked,
        _root: &Path,
    ) -> Result<glint_lsp::catalog::HookCommand, glint_lsp::catalog::HookError> {
        if self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            return Err(format!("The {} extension failed: no Lua", hooked.extension_name).into());
        }
        Ok(glint_lsp::catalog::HookCommand {
            program: PathBuf::from("/lua/lua-language-server"),
            args: vec!["--stdio".into()],
            env: Vec::new(),
        })
    }

    fn initialization_options(
        &self,
        _: &glint_lsp::catalog::Hooked,
        _: &Path,
    ) -> Option<serde_json::Value> {
        Some(json!({ "from": "the hook" }))
    }

    fn workspace_configuration(
        &self,
        _: &glint_lsp::catalog::Hooked,
        _: &Path,
    ) -> Option<serde_json::Value> {
        None
    }
}

/// A server whose extension's code says what runs starts with its answer; a failure of the code is
/// the server's, in the code's own words.
#[test]
fn a_server_asks_its_extensions_code() {
    let mut launcher = FakeLauncher::new(FakeOptions::default());
    launcher.search_path = Some(std::ffi::OsString::new());
    let mut h = Harness::with(launcher);
    h.manager.set_hooks(Arc::new(Code::default()));
    let mut server = extension_server("Lua Tools", "lua", "lua");
    server.hooks = Some(Hooked {
        extension: "lua-tools".into(),
        extension_name: "Lua Tools".into(),
        server: "lua".into(),
        command: true,
        initialization_options: true,
        workspace_configuration: false,
    });
    h.manager.set_catalog(Catalog::with_extensions([server]));
    let file = root().join("a.lua");
    h.manager
        .open(&file, "lua", &root(), &Rope::from_str("x = 1\n"));
    assert_eq!(
        h.settled(),
        ServerState::Failed("The Lua Tools extension failed: no Lua".into())
    );
    h.manager.restart_servers(&["lua"]);
    h.running();
    let located = h.launcher.located();
    assert_eq!(located[0].program, Path::new("/lua/lua-language-server"));
    let told = h.last().initialize_params().expect("initialize");
    assert_eq!(told["initializationOptions"], json!({ "from": "the hook" }));
    assert_eq!(
        h.manager
            .status_for(&file)
            .and_then(|s| s.program)
            .as_deref(),
        Some("lua-language-server (Lua Tools extension)")
    );
}
