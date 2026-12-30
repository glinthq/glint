//! Linters of a folder (`glint-lint` runs them; this decides when, and
//! shows what they say).
//!
//! A file gets the linters its project uses ([`glint_lint::linters`]: the
//! project's configuration and the project's own install), so a JavaScript
//! project never starts Rust's tools. They run
//!
//! - when the file is opened, reloaded or saved;
//! - a moment after typing stops, for linters that read unsaved text (ESLint,
//!   Ruff), unless `glint.lint.run` is `onSave`;
//! - for the whole project (Clippy, TypeScript's `tsc`), when a file of its
//!   language is opened the first time and on every save of one.
//!
//! A linter's program is the project's own, else the installed extension's (Biome and Ruff), else
//! the one on `PATH`. A linter the project configures whose program is nowhere is named in the ⚡
//! button's tooltip ("Ruff (not installed: Extensions › Glint)"), never in a notification.
//!
//! Nothing runs with `glint.smartMode` or `glint.lint.enabled` off, with the
//! linter's own setting off (`glint.lint.eslint` …), or in a folder that is
//! not trusted: a linter's configuration is the project's code (see
//! `workspace/trust.rs`).
//!
//! A run that the text has outlived is stopped and started again; what a run
//! found is shown only if the text is still the one it read. Findings go to
//! the document (squiggles, gutter dots, the problems chip) and to every
//! Problems tool, with the linter and its rule (`eslint(no-undef)`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use glint_editor::{Diagnostic, Document, Severity};
use glint_extensions::tools::Tool;
use glint_l10n::tr;
use glint_lint::{Cancel, Error, Finding, Found, Linter, Report, Scope};
use glint_project::ProjectEvent;
use glint_settings::settings::{LintRun, Settings};
use glint_text::{Point, RopeExt};
use glint_tools::problems;
use gpui_kit::{App, AppContext as _, Context, Entity, Task, WeakEntity};

use crate::project_host::{HostEvent, ProjectHost};
use glint_base::config;
use glint_base::notifications::Notification;

/// How long typing must pause before a linter reads the unsaved text.
const TYPING_PAUSE: Duration = Duration::from_millis(400);

/// Larger files are not linted (a generated bundle, a data dump).
const MAX_LEN: usize = 2 * 1024 * 1024;

/// Why a document is linted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LintTrigger {
    /// Opened, reloaded from the disk, or its linters just became known.
    Opened,
    /// Saved.
    Saved,
    /// Edited (linted once typing pauses).
    Edited,
}

/// A linter of a file, for the status bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinterStatus {
    /// The linter.
    pub linter: Linter,
    /// Whether a run of it is under way (for this file, or its project).
    pub running: bool,
    /// Why it could not run last time.
    pub failed: Option<String>,
}

/// A linter at work.
pub struct Run {
    cancel: Cancel,
    /// Asked for again while it ran: starts anew when it ends.
    again: bool,
    /// The version of the text it reads (a file linter's).
    version: u64,
    _task: Task<()>,
}

/// A folder's linting state, in its host (every window of the folder reads it).
#[derive(Default)]
pub struct LintState {
    /// Linters run although the host is not the real app's (see
    /// `Workspace::lint_unattended`).
    pub unattended: bool,
    /// The linters of each file asked about (`None`: being looked for).
    found: HashMap<PathBuf, Option<Vec<Found>>>,
    /// The linters each file's project configures whose program is nowhere.
    missing: HashMap<PathBuf, Vec<Linter>>,
    /// Counts the times every file's linters were forgotten: a look-up
    /// started before the last one answers for what was there then.
    look_ups: u64,
    /// What the linters said and which of them run: the folder's windows read it too.
    pub shared: LintShared,
    /// ESLint's last answer about each open file, with what it offers for each finding, and the
    /// version of the text it read (quick fixes).
    eslint_reports: HashMap<PathBuf, (u64, Report)>,

    /// Files waiting for typing to pause.
    pauses: HashMap<PathBuf, Task<()>>,
    /// Why a linter could not run last time (told once).
    failures: HashMap<Linter, String>,
    /// Saves that write a fix: not fixed again.
    fix_saves: HashSet<PathBuf>,
    /// The settings the state was built with (a change starts over).
    signature: Option<(bool, [bool; Linter::ALL.len()])>,
    /// Counts changes of what linters or language servers said; each Problems tool has
    /// the one it shows.
    pub generation: u64,
}

/// What a folder's linters said and which run, in a handle the host and the windows that
/// show the folder share: they read it without the app at hand.
pub type LintShared = Rc<RefCell<Findings>>;

/// See [`LintShared`].
#[derive(Default)]
pub struct Findings {
    /// What each file linter said about each open file.
    files: HashMap<(Linter, PathBuf), Vec<Finding>>,
    /// What each project linter said, by the folder it ran in.
    projects: HashMap<(Linter, PathBuf), Vec<Finding>>,
    /// Runs under way, by linter and file (or project folder).
    pub running: HashMap<(Linter, PathBuf), Run>,
}

impl Findings {
    /// Everything said about `path`, by every linter.
    pub fn of(&self, path: &Path) -> Vec<Finding> {
        let files = self
            .files
            .iter()
            .filter(|((_, file), _)| file == path)
            .flat_map(|(_, findings)| findings.iter());
        let projects = self
            .projects
            .values()
            .flat_map(|findings| findings.iter())
            .filter(|finding| finding.path == path);
        let mut all: Vec<Finding> = files.chain(projects).cloned().collect();
        all.sort_by_key(|finding| (finding.start, finding.end, finding.linter));
        all
    }
}

fn linter_enabled(settings: &Settings, linter: Linter) -> bool {
    let glint = &settings.glint;
    match linter {
        Linter::Eslint => glint.lint_eslint,
        Linter::Biome => glint.lint_biome,
        Linter::Ruff => glint.lint_ruff,
        Linter::Clippy => glint.lint_clippy,
        Linter::TypeScript => glint.lint_typescript,
    }
}

fn signature(settings: &Settings) -> (bool, [bool; Linter::ALL.len()]) {
    (
        settings.glint.smart_mode && settings.glint.lint_enabled,
        Linter::ALL.map(|linter| linter_enabled(settings, linter)),
    )
}

/// The finding as the editor shows it: its range in `document`'s text, and
/// the message with who says it (`'foo' is not defined. eslint(no-undef)`).
fn diagnostic(finding: &Finding, document: &Document) -> Diagnostic {
    let rope = document.text();
    let offset = |position: glint_lint::Position| {
        rope.point_to_offset(Point::new(position.line as usize, position.column as usize))
    };
    let start = offset(finding.start);
    let end = offset(finding.end).max(start);
    let severity = match finding.severity {
        glint_lint::Severity::Error => Severity::Error,
        glint_lint::Severity::Warning => Severity::Warning,
        glint_lint::Severity::Info => Severity::Info,
        glint_lint::Severity::Hint => Severity::Hint,
    };
    let source = match &finding.code {
        Some(code) => format!("{}({code})", finding.linter.id()),
        None => finding.linter.id().to_string(),
    };
    Diagnostic::new(
        start..end,
        severity,
        format!("{} {source}", finding.message),
    )
    .with_detail(crate::problem_detail::of_finding(finding))
}

fn problem(finding: &Finding) -> problems::Diagnostic {
    let position = |position: glint_lint::Position| {
        glint_tools::TextPosition::new(position.line, position.column)
    };
    problems::Diagnostic {
        path: finding.path.clone(),
        range: position(finding.start)..position(finding.end),
        severity: match finding.severity {
            glint_lint::Severity::Error => problems::Severity::Error,
            glint_lint::Severity::Warning => problems::Severity::Warning,
            glint_lint::Severity::Info => problems::Severity::Info,
            glint_lint::Severity::Hint => problems::Severity::Hint,
        },
        message: finding.message.clone(),
        source: Some(finding.linter.name().to_string()),
        code: finding.code.clone(),
    }
}

/// The folder's linters run on its host, once for every window that shows it: the host
/// hears each document and lints it; what they say is drawn in its editors there.
impl ProjectHost {
    /// Whether linters may run: smart mode and `glint.lint.enabled` are on, the
    /// folder is trusted.
    pub fn lint_allowed(&mut self, cx: &Context<Self>) -> bool {
        // The real app only, unless asked for: a test or a screenshot would
        // run this machine's cargo and node on its fixtures.
        if !(self.attended() || self.lint.unattended) {
            return false;
        }
        let settings = config::settings(cx);
        if !(settings.glint.smart_mode && settings.glint.lint_enabled) {
            return false;
        }
        self.folder_trusted()
    }

    /// Lets linters run in a host that is not the real app's (tests, screenshots): they
    /// stay off there otherwise.
    pub fn lint_unattended(&mut self, cx: &mut Context<Self>) {
        self.lint.unattended = true;
        self.lint_reset(cx);
    }

    /// The folder's trust changed, or the project opened: what was known is forgotten,
    /// and the open files are linted (if they may be now).
    pub fn lint_reset(&mut self, cx: &mut Context<Self>) {
        let shared = self.lint.shared.clone();
        for run in shared.borrow().running.values() {
            run.cancel.stop();
        }
        // The handle stays: the windows hold it.
        *shared.borrow_mut() = Findings::default();
        self.lint = LintState {
            shared,
            unattended: self.lint.unattended,
            generation: self.lint.generation,
            signature: Some(signature(&config::settings(cx))),
            // Not from zero: a look-up still running is of the state before.
            look_ups: self.lint.look_ups + 1,
            ..LintState::default()
        };
        let documents: Vec<_> = self.documents().all().into_iter().map(|(_, d)| d).collect();
        // What the language servers said stays.
        self.diagnostics_changed(documents.clone(), cx);
        for document in documents {
            self.lint_document(&document, LintTrigger::Opened, cx);
        }
        // ESLint's quick fixes may have come or gone (the lightbulb).
        cx.emit(HostEvent::ServersChanged);
        cx.notify();
    }

    /// Settings changed: if they turn linters on or off, start over.
    pub fn lint_settings_changed(&mut self, cx: &mut Context<Self>) {
        let now = Some(signature(&config::settings(cx)));
        if self.lint.signature.is_some() && self.lint.signature != now {
            self.lint_reset(cx);
        }
        self.lint.signature = now;
    }

    /// Files changed on the disk: a linter's configuration that came, went or
    /// changed may change which linters a file gets, and what they say.
    pub fn lint_files_changed(&mut self, events: &[ProjectEvent], cx: &mut Context<Self>) {
        let is_config = |path: &Path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(glint_lint::is_config_file)
        };
        let changed = events.iter().any(|event| match event {
            ProjectEvent::Created { path, .. }
            | ProjectEvent::Modified { path }
            | ProjectEvent::Removed { path } => is_config(path),
            ProjectEvent::Renamed { from, to, .. } => is_config(from) || is_config(to),
            ProjectEvent::Rescan { .. } | ProjectEvent::GitStateChanged => false,
        });
        if changed && !self.lint.found.is_empty() {
            self.lint_tools_changed(cx);
        }
    }

    /// What may make a file's linters others (a configuration, a tool's
    /// extension installed, removed or turned off) changed: they are looked
    /// for again, and the open files linted.
    pub fn lint_tools_changed(&mut self, cx: &mut Context<Self>) {
        self.lint.found.clear();
        self.lint.missing.clear();
        self.lint.look_ups += 1;
        for (_, document) in self.documents().all() {
            self.lint_document(&document, LintTrigger::Opened, cx);
        }
        cx.notify();
    }

    /// Forgets what was said about files no tab shows any more.
    pub fn lint_prune(&mut self, cx: &mut Context<Self>) {
        let open: HashSet<PathBuf> = self
            .documents()
            .all()
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        let before = self.lint.shared.borrow().files.len();
        self.lint
            .shared
            .borrow_mut()
            .files
            .retain(|(_, path), _| open.contains(path));
        self.lint
            .eslint_reports
            .retain(|path, _| open.contains(path));
        self.lint.found.retain(|path, _| open.contains(path));
        self.lint.missing.retain(|path, _| open.contains(path));
        self.lint.pauses.retain(|path, _| open.contains(path));
        self.lint.fix_saves.retain(|path| open.contains(path));
        for ((linter, path), run) in &self.lint.shared.borrow().running {
            if linter.scope() == Scope::File && !open.contains(path) {
                run.cancel.stop();
            }
        }
        if self.lint.shared.borrow().files.len() != before {
            self.diagnostics_changed(Vec::new(), cx);
        }
    }

    /// Lints `document` for `trigger` (see the module's rules), finding its
    /// linters first if they are not known yet.
    pub fn lint_document(
        &mut self,
        document: &Entity<Document>,
        trigger: LintTrigger,
        cx: &mut Context<Self>,
    ) {
        let (Some(path), loading, len) = ({
            let document = document.read(cx);
            (
                document.path().map(Path::to_path_buf),
                document.is_loading(),
                document.len(),
            )
        }) else {
            return;
        };
        if loading || len > MAX_LEN || !self.lint_allowed(cx) {
            return;
        }
        let found = match self.lint.found.get(&path) {
            Some(Some(found)) => found.clone(),
            // Being looked for: it is linted when they are known.
            Some(None) => return,
            None => {
                let Some(root) = self.root().map(Path::to_path_buf) else {
                    return;
                };
                self.follow_given(cx);
                // What is given changed: every open file, this one too, is
                // being looked up already.
                if self.lint.found.contains_key(&path) {
                    return;
                }
                self.lint.found.insert(path.clone(), None);
                let document = document.downgrade();
                let places = self.tool_places(cx);
                let look_up = self.lint.look_ups;
                cx.spawn(async move |this, cx| {
                    let file = path.clone();
                    let linters = cx
                        .background_spawn(async move { glint_lint::linters(&file, &root, &places) })
                        .await;
                    this.update(cx, |this, cx| {
                        // Forgotten meanwhile (closed, or the state started over).
                        if this.lint.look_ups != look_up
                            || this.lint.found.get(&path) != Some(&None)
                        {
                            return;
                        }
                        // A run that was stopped may have left the end to this look-up: with
                        // no ESLint, a ⌘. waiting for it gets no rows.
                        let of = |found: &Found| found.linter == Linter::Eslint;
                        if !linters.found.iter().any(of) {
                            cx.emit(HostEvent::Linted(path.clone()));
                        }
                        this.lint.missing.insert(path.clone(), linters.missing);
                        this.lint.found.insert(path, Some(linters.found));
                        // ESLint brings quick fixes (the lightbulb).
                        cx.emit(HostEvent::ServersChanged);
                        if let Some(document) = document.upgrade() {
                            this.lint_document(&document, LintTrigger::Opened, cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                return;
            }
        };
        let settings = config::settings(cx);
        let found: Vec<Found> = found
            .into_iter()
            .filter(|found| linter_enabled(&settings, found.linter))
            .collect();
        if trigger == LintTrigger::Edited {
            let reads_typing = settings.glint.lint_run == LintRun::OnType
                && found.iter().any(|found| found.linter.lints_unsaved());
            if reads_typing {
                let document = document.downgrade();
                let pause = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TYPING_PAUSE).await;
                    this.update(cx, |this, cx| {
                        if let Some(document) = document.upgrade() {
                            this.lint_typed(&document, cx);
                        }
                    })
                    .ok();
                });
                self.lint.pauses.insert(path, pause);
            }
            return;
        }
        self.lint.pauses.remove(&path);
        for found in found {
            match found.linter.scope() {
                Scope::File => self.lint_file(document, &path, found, cx),
                // The first file of a project, and every save.
                Scope::Project => {
                    let key = (found.linter, found.root.clone());
                    let known = self.lint.shared.borrow().projects.contains_key(&key);
                    if trigger == LintTrigger::Saved || !known {
                        self.lint_project(found, cx);
                    }
                }
            }
        }
    }

    /// Typing paused: the linters that read unsaved text read it.
    fn lint_typed(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let Some(path) = document.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        self.lint.pauses.remove(&path);
        if !self.lint_allowed(cx) {
            return;
        }
        let Some(Some(found)) = self.lint.found.get(&path).cloned() else {
            return;
        };
        let settings = config::settings(cx);
        for found in found {
            if found.linter.lints_unsaved() && linter_enabled(&settings, found.linter) {
                self.lint_file(document, &path, found, cx);
            }
        }
    }

    /// Runs a file linter on `document`: its text, if the linter reads unsaved
    /// text; else the saved file, unless the document differs from it.
    fn lint_file(
        &mut self,
        document: &Entity<Document>,
        path: &Path,
        found: Found,
        cx: &mut Context<Self>,
    ) {
        let key = (found.linter, path.to_path_buf());
        if let Some(run) = self.lint.shared.borrow_mut().running.get_mut(&key) {
            // It reads a text that is no longer the one: again when it stops.
            run.cancel.stop();
            run.again = true;
            return;
        }
        let (version, text) = {
            let document = document.read(cx);
            let text = if found.linter.lints_unsaved() {
                Some(document.text().to_string())
            } else if document.is_dirty() {
                return;
            } else {
                None
            };
            (document.version(), text)
        };
        let cancel = Cancel::default();
        let task = cx.spawn({
            let (cancel, key, path) = (cancel.clone(), key.clone(), path.to_path_buf());
            let document = document.downgrade();
            async move |this, cx| {
                let linter = found.clone();
                let result = cx
                    .background_spawn(async move {
                        linter.lint_with_fixes(&path, text.as_deref(), &cancel)
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.file_linted(key, found, document, version, result, cx)
                })
                .ok();
            }
        });
        self.lint.shared.borrow_mut().running.insert(
            key,
            Run {
                cancel,
                again: false,
                version,
                _task: task,
            },
        );
        cx.notify();
    }

    fn file_linted(
        &mut self,
        key: (Linter, PathBuf),
        found: Found,
        document: WeakEntity<Document>,
        version: u64,
        result: Result<Report, Error>,
        cx: &mut Context<Self>,
    ) {
        let ran = self.lint.shared.borrow_mut().running.remove(&key);
        let again = ran.is_some_and(|run| run.again);
        cx.notify();
        let Some(document) = document.upgrade() else {
            return;
        };
        if again {
            // As the linter was found last: a tool may have been updated while the run went,
            // and the program it started with is then the old one, or gone. While it is being
            // looked for nothing starts: the end of a look-up lints the open files itself.
            if let Some(Some(linters)) = self.lint.found.get(&key.1) {
                let now = linters.iter().find(|found| found.linter == key.0).cloned();
                match now {
                    Some(found) => self.lint_file(&document, &key.1, found, cx),
                    // The file lost ESLint: a ⌘. waiting for it gets no rows.
                    None if key.0 == Linter::Eslint => cx.emit(HostEvent::Linted(key.1)),
                    None => {}
                }
            }
            return;
        }
        let eslint = key.0 == Linter::Eslint;
        let path = key.1.clone();
        match result {
            Ok(report) => {
                self.lint.failures.remove(&key.0);
                // The text moved on while it ran: what it found is about
                // another text (the edit asked for a new run, or a save will).
                let current = {
                    let document = document.read(cx);
                    document.version() == version
                        && (found.linter.lints_unsaved() || !document.is_dirty())
                };
                if current {
                    if eslint {
                        self.lint
                            .eslint_reports
                            .insert(path.clone(), (version, report.clone()));
                    }
                    self.lint
                        .shared
                        .borrow_mut()
                        .files
                        .insert(key, report.findings);
                    self.diagnostics_changed(vec![document.clone()], cx);
                }
            }
            Err(Error::Stopped) => {}
            Err(Error::Failed(message)) => self.lint_failed(key.0, message, cx),
        }
        // A ⌘. may be waiting for what ESLint says about this text.
        if eslint {
            cx.emit(HostEvent::Linted(path));
        }
    }

    /// Runs a project linter (Clippy) in its folder, on the saved files.
    fn lint_project(&mut self, found: Found, cx: &mut Context<Self>) {
        let key = (found.linter, found.root.clone());
        if let Some(run) = self.lint.shared.borrow_mut().running.get_mut(&key) {
            run.cancel.stop();
            run.again = true;
            return;
        }
        let cancel = Cancel::default();
        let task = cx.spawn({
            let (cancel, key) = (cancel.clone(), key.clone());
            async move |this, cx| {
                let linter = found.clone();
                let result = cx
                    .background_spawn(async move { linter.lint_project(&cancel) })
                    .await;
                this.update(cx, |this, cx| this.project_linted(key, found, result, cx))
                    .ok();
            }
        });
        self.lint.shared.borrow_mut().running.insert(
            key,
            Run {
                cancel,
                again: false,
                version: 0,
                _task: task,
            },
        );
        cx.notify();
    }

    fn project_linted(
        &mut self,
        key: (Linter, PathBuf),
        found: Found,
        result: Result<Vec<Finding>, Error>,
        cx: &mut Context<Self>,
    ) {
        let ran = self.lint.shared.borrow_mut().running.remove(&key);
        let again = ran.is_some_and(|run| run.again);
        cx.notify();
        if again {
            self.lint_project(found, cx);
            return;
        }
        match result {
            Ok(findings) => {
                self.lint.failures.remove(&key.0);
                self.lint.shared.borrow_mut().projects.insert(key, findings);
                // It read the saved files: a document with unsaved changes
                // keeps what it shows until it is saved (and linted again).
                let saved: Vec<_> = self
                    .documents()
                    .all()
                    .into_iter()
                    .map(|(_, document)| document)
                    .filter(|document| !document.read(cx).is_dirty())
                    .collect();
                self.diagnostics_changed(saved, cx);
            }
            Err(Error::Stopped) => {}
            Err(Error::Failed(message)) => self.lint_failed(key.0, message, cx),
        }
    }

    /// A linter could not run: said once, until it runs again or says
    /// something else.
    fn lint_failed(&mut self, linter: Linter, message: String, cx: &mut Context<Self>) {
        if self.lint.failures.get(&linter) == Some(&message) {
            return;
        }
        log::warn!("{}: {message}", linter.id());
        self.lint.failures.insert(linter, message.clone());
        self.notify(
            Notification::warning(format!("{} could not run", linter.name())).message(message),
            cx,
        );
        cx.notify();
    }

    /// Everything said about `path`, by every linter.
    pub fn lint_findings(&self, path: &Path) -> Vec<Finding> {
        self.lint.shared.borrow().of(path)
    }

    /// Shows on `document` what its linters and its language server said.
    fn draw_diagnostics(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let Some(path) = document.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let findings = self.lint_findings(&path);
        let servers = self.lsp_diagnostics(&path, document.read(cx).text());
        document.update(cx, |document, cx| {
            let mut diagnostics: Vec<Diagnostic> = findings
                .iter()
                .map(|finding| diagnostic(finding, document))
                .collect();
            diagnostics.extend(servers);
            document.set_diagnostics(diagnostics, cx);
        });
    }

    /// What linters or language servers said changed: `documents` show it in their
    /// editors (wherever they are), and every window's Problems lists it.
    pub fn diagnostics_changed(
        &mut self,
        documents: Vec<Entity<Document>>,
        cx: &mut Context<Self>,
    ) {
        for document in &documents {
            self.draw_diagnostics(document, cx);
        }
        self.lint.generation += 1;
        cx.emit(HostEvent::Diagnostics(documents));
    }

    /// Every linter's finding and server's diagnostic of the folder, for Problems.
    pub fn problems(&self) -> Vec<problems::Diagnostic> {
        let shared = self.lint.shared.borrow();
        let mut all: Vec<problems::Diagnostic> = shared
            .files
            .values()
            .chain(shared.projects.values())
            .flat_map(|findings| findings.iter())
            .map(problem)
            .collect();
        all.extend(self.lsp_problems());
        all
    }

    /// The linters of `path`, as far as they are known, with what they are
    /// doing (the status bar).
    pub fn linters_of(&self, path: &Path, cx: &App) -> Vec<LinterStatus> {
        let Some(Some(found)) = self.lint.found.get(path) else {
            return Vec::new();
        };
        let settings = config::settings(cx);
        found
            .iter()
            .filter(|found| linter_enabled(&settings, found.linter))
            .map(|found| {
                let key = match found.linter.scope() {
                    Scope::File => (found.linter, path.to_path_buf()),
                    Scope::Project => (found.linter, found.root.clone()),
                };
                LinterStatus {
                    linter: found.linter,
                    running: self.lint.shared.borrow().running.contains_key(&key),
                    failed: self.lint.failures.get(&found.linter).cloned(),
                }
            })
            .collect()
    }

    /// The linters of `path` that the project configures and are installed nowhere.
    pub fn missing_linters(&self, path: &Path) -> &[Linter] {
        self.lint.missing.get(path).map_or(&[], Vec::as_slice)
    }

    /// The document was saved: with `glint.lint.fixOnSave`, its linters' safe
    /// fixes are applied and saved (that save is not fixed again); then it is
    /// linted.
    pub fn lint_saved(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let path = document.read(cx).path().map(Path::to_path_buf);
        let own = path.is_some_and(|path| self.lint.fix_saves.remove(&path));
        if !own && config::settings(cx).glint.lint_fix_on_save && self.lint_allowed(cx) {
            self.fix_document(document, true, cx);
        }
        self.lint_document(document, LintTrigger::Saved, cx);
    }

    /// Applies the safe fixes of `document`'s linters to its text (one undo
    /// step). `on_save`: quietly, and the result is saved (by a window that shows it,
    /// [`HostEvent::Fixed`]).
    pub fn fix_document(
        &mut self,
        document: &Entity<Document>,
        on_save: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(path), version, text) = ({
            let document = document.read(cx);
            (
                document.path().map(Path::to_path_buf),
                document.version(),
                document.text().to_string(),
            )
        }) else {
            return;
        };
        let root = self.root().map(Path::to_path_buf);
        let (Some(root), true) = (root, self.lint_allowed(cx)) else {
            if !on_save {
                self.notify(
                    Notification::info("Linters are off")
                        .message("They run in a trusted folder, with \"glint.lint.enabled\" on."),
                    cx,
                );
            }
            return;
        };
        self.follow_given(cx);
        let known = self.lint.found.get(&path).cloned().flatten();
        let settings = config::settings(cx);
        let places = self.tool_places(cx);
        let document = document.downgrade();
        cx.spawn(async move |this, cx| {
            let file = path.clone();
            let original = text.clone();
            let (fixed, failures) = cx
                .background_spawn(async move {
                    let found =
                        known.unwrap_or_else(|| glint_lint::linters(&file, &root, &places).found);
                    let cancel = Cancel::default();
                    let mut text = text;
                    let mut failures = Vec::new();
                    let mut fixers = 0;
                    for found in found {
                        if !found.linter.fixes() || !linter_enabled(&settings, found.linter) {
                            continue;
                        }
                        fixers += 1;
                        match found.fix(&file, &text, &cancel) {
                            Ok(Some(fixed)) => text = fixed,
                            Ok(None) | Err(Error::Stopped) => {}
                            Err(Error::Failed(message)) => failures.push((found.linter, message)),
                        }
                    }
                    ((fixers > 0).then_some(text), failures)
                })
                .await;
            this.update(cx, |this, cx| {
                for (linter, message) in failures {
                    this.lint_failed(linter, message, cx);
                }
                let Some(document) = document.upgrade() else {
                    return;
                };
                let Some(fixed) = fixed else {
                    if !on_save {
                        this.notify(Notification::info("No linter here fixes this file"), cx);
                    }
                    return;
                };
                // Edited meanwhile: the fixes are of an older text.
                if document.read(cx).version() != version {
                    return;
                }
                if fixed == original {
                    if !on_save {
                        this.notify(Notification::info("Nothing to fix"), cx);
                    }
                    return;
                }
                document.update(cx, |document, cx| document.set_text(&fixed, cx));
                if on_save {
                    this.lint.fix_saves.insert(path);
                    cx.emit(HostEvent::Fixed(document));
                }
            })
            .ok();
        })
        .detach();
    }
}

// ----- what quick fixes ask (quick_fix.rs) -----

impl ProjectHost {
    /// ESLint, when it lints `path` now: the file's linter, on, and allowed
    /// here (smart mode, `glint.lint.enabled`, a trusted folder).
    pub fn eslint_of(&mut self, path: &Path, cx: &Context<Self>) -> Option<Found> {
        if !self.lint_allowed(cx) || !linter_enabled(&config::settings(cx), Linter::Eslint) {
            return None;
        }
        self.lint
            .found
            .get(path)?
            .as_ref()?
            .iter()
            .find(|found| found.linter == Linter::Eslint)
            .cloned()
    }

    /// What ESLint last said about `path`, with what it offers, if it read
    /// the text at `version`.
    pub fn eslint_report(&self, path: &Path, version: u64) -> Option<&Report> {
        self.lint
            .eslint_reports
            .get(path)
            .filter(|(read, _)| *read == version)
            .map(|(_, report)| report)
    }

    /// Whether ESLint is reading `path` now.
    pub fn eslint_running(&self, path: &Path) -> bool {
        self.lint
            .shared
            .borrow()
            .running
            .contains_key(&(Linter::Eslint, path.to_path_buf()))
    }

    /// Has ESLint read `document`'s text now, without waiting for typing to
    /// pause; a run of this very text already under way is left to end.
    /// Whether a run will answer (a file too large is not linted).
    pub fn eslint_read_now(
        &mut self,
        document: &Entity<Document>,
        path: &Path,
        found: Found,
        cx: &mut Context<Self>,
    ) -> bool {
        let (version, len) = {
            let document = document.read(cx);
            (document.version(), document.len())
        };
        if len > MAX_LEN {
            return false;
        }
        self.lint.pauses.remove(path);
        let reading = self
            .lint
            .shared
            .borrow()
            .running
            .get(&(Linter::Eslint, path.to_path_buf()))
            .is_some_and(|run| run.version == version && !run.again);
        if !reading {
            self.lint_file(document, path, found, cx);
        }
        true
    }
}

impl ProjectHost {
    /// ⚡'s names of `path`'s linters, in whichever window shows it (a project window, or the
    /// Agents window). See `Workspace::active_linters`.
    pub fn linters_line(&self, path: &Path, cx: &App) -> Option<String> {
        let mut names: Vec<String> = self
            .linters_of(path, cx)
            .iter()
            .map(|status| status.linter.name().to_string())
            .collect();
        let settings = config::settings(cx);
        let locale = glint_ui::locale(cx);
        let off = self.turned_off().tools.clone();
        names.extend(
            self.missing_linters(path)
                .iter()
                .filter(|linter| matches!(linter, Linter::Biome | Linter::Ruff))
                .filter(|linter| linter_enabled(&settings, **linter))
                .map(|linter| {
                    let tool = match linter {
                        Linter::Ruff => Tool::Ruff,
                        _ => Tool::Biome,
                    };
                    if off.contains_key(tool.id()) {
                        tr!(locale, "{name} (disabled)", name = linter.name())
                    } else {
                        format!("{} (not installed: Extensions › Glint)", linter.name())
                    }
                }),
        );
        (!names.is_empty()).then(|| names.join(" · "))
    }
}
