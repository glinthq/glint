//! Format Document, Format Selection and Format Document With… in the window, and what the ⚡
//! tooltip says of the file's formatter. Which formatter a file has and how it runs is the folder's
//! host's ([`glint_project_host::project_host::format`]).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_editor::{Document, Editor};
use glint_extensions::tools::Tool;
use glint_l10n::tr;
use glint_lint::external::Unfound;
use glint_lint::prettier::{self, InProject};
use glint_lint::{Cancel, Linter};
use glint_platform::Platform;
use glint_text::{Rope, RopeExt as _};
use glint_ui::picker::Picker;
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Context, DismissEvent, Entity, EntityId, FocusHandle,
    IntoElement as _, Subscription, Task, WeakEntity, Window,
};

use super::Workspace;
use super::lsp::EditorRequests;
use glint_base::config;
use glint_base::formatters::Formatter;
use glint_base::notifications::Notification;
use glint_pickers::formatter_picker::{FormatterOutcome, FormatterPicker};
use glint_project_host::project_host::ProjectHost;
use glint_project_host::project_host::format::{
    Choice, Gate, Job, Mode, Problem, choose, find_extension, formatter_label, run,
};
use glint_tabs::items::editor::EditorItem;

gpui_kit::actions!(
    format,
    [
        /// ⇧⌥F: formats the active file.
        FormatDocument,
        /// ⌘K ⌘F: formats the selection of the active file.
        FormatSelection,
        /// Lists the file's formatters: format with one, or make one the
        /// default.
        FormatDocumentWith,
    ]
);

/// The format commands, owned by the workspace (see `command_lists.rs`).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("editor.action.formatDocument", Box::new(FormatDocument)),
        ("editor.action.formatSelection", Box::new(FormatSelection)),
        (
            "editor.action.formatDocument.multiple",
            Box::new(FormatDocumentWith),
        ),
    ]
}

/// How long an asked-for format may take (it shows nothing meanwhile, as
/// VS Code; a format on save has `glint.format.saveTimeout`).
const EXPLICIT_LIMIT: Duration = Duration::from_secs(30);

/// What the tooltip knows of a file's Prettier is looked up again after this.
const KNOWN_FOR: Duration = Duration::from_secs(10);

/// What the tooltip knows of a file's formatters.
struct Known {
    at: Instant,
    project: InProject,
    /// The Prettier that would format it, or why none would.
    prettier: Result<prettier::Prettier, prettier::Missing>,
    /// Biome's program is there for it (when Biome formats its language).
    biome: bool,
    /// Ruff's program is there for it (when Ruff formats its language).
    ruff: bool,
    /// The extensions' formatters whose program is there for it.
    declared: HashSet<String>,
    /// Those whose program is there and waits for Node.js.
    needs_node: HashSet<String>,
}

/// "Format Document With…", open.
struct PickerState {
    picker: Entity<Picker<FormatterPicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// A window's part of formatting.
#[derive(Default)]
pub(crate) struct FormatState {
    /// Prettier runs although the workspace keeps no state (tests, screenshots): a host
    /// it opens later is told too.
    pub(super) unattended: bool,
    /// What the tooltip knows of each file's Prettier.
    known: HashMap<PathBuf, Known>,
    /// Files whose Prettier is being looked up for it.
    looking: HashSet<PathBuf>,
    /// Each Prettier program's version (`None`: being asked, or it did not say).
    versions: HashMap<PathBuf, Option<String>>,
    /// Asked-for formats under way, by document: a newer one replaces it.
    asked: HashMap<EntityId, (u64, Cancel, Task<()>)>,
    /// The host's formats before a save under way.
    saving: Rc<Cell<usize>>,
    next: u64,
    picker: Option<PickerState>,
    /// The file "Format Document With…" was opened for. Kept apart from the
    /// picker: the picker closes before what was picked is applied.
    picker_target: Option<WeakEntity<Document>>,
    /// Lists what the file's formatters are, for the picker.
    picker_task: Option<Task<()>>,
}

impl FormatState {
    /// Drops what was looked up of the files' formatters: the tools or the settings
    /// changed.
    pub(crate) fn forget_known(&mut self) {
        self.known.clear();
    }
}

/// Whether Format Document and Format Selection have something to run for a file, in any
/// window with an editor menu: its folder's host says which formatter it is.
pub(crate) trait FormatChecks: EditorRequests {
    /// What this window knows of its files' formatters.
    fn format_state(&mut self) -> &mut FormatState;

    /// The formatter of `editor`'s file as far as it is known, reading and
    /// running nothing on the UI thread (the context menu): whether Format
    /// Document and Format Selection have something to run.
    fn format_offers(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) -> FormatOffers {
        let document = editor.read(cx).document().clone();
        let Some(host) = self.host_of_editor(editor.entity_id(), cx) else {
            return FormatOffers::default();
        };
        let job = host.update(cx, |host, cx| {
            host.format_job(&document, None, Rope::new(), None, None, Duration::ZERO, cx)
        });
        let Some(job) = job else {
            return FormatOffers::default();
        };
        let known = self
            .format_state()
            .known
            .get(&job.file)
            .map(|known| known.project.clone());
        let mut inputs = job.inputs.clone();
        let assumed = known.is_none();
        if assumed {
            self.format_look_up(&job, cx);
        }
        inputs.project = known.unwrap_or_default();
        // Prettier formats a part of only some files; a server, if it offers
        // range formatting.
        let prettier = FormatOffers {
            document: true,
            selection: prettier::formats_ranges(&job.file),
        };
        // Until the project is known (it is being looked up now), a file
        // Prettier reads keeps Prettier's rows where the project's Prettier
        // could be the formatter, and Format Document says what there is.
        let prettier_may_be = inputs.prettier_enabled
            && inputs.prettier_reads
            && matches!(
                inputs.default.as_deref(),
                None | Some("prettier" | "esbenp.prettier-vscode")
            );
        match choose(&inputs) {
            Choice::Use(Formatter::Prettier) => prettier,
            // Biome formats whole files, Ruff a part of one too.
            Choice::Use(Formatter::Biome) => FormatOffers {
                document: true,
                selection: false,
            },
            Choice::Use(Formatter::Ruff) => FormatOffers {
                document: true,
                selection: true,
            },
            Choice::Use(Formatter::Extension { .. }) => FormatOffers {
                document: true,
                selection: false,
            },
            Choice::Use(Formatter::Server { .. }) => FormatOffers {
                document: true,
                selection: inputs.server.is_some_and(|server| server.ranges),
            },
            _ if assumed && prettier_may_be => prettier,
            // A turned-off formatter keeps its row, as a turned-off tool's
            // does: Format Document offers Enable.
            Choice::NotYet(named) if host.read(cx).turned_off().formatters.contains_key(&named) => {
                FormatOffers {
                    document: true,
                    selection: false,
                }
            }
            Choice::NoFormatter | Choice::NotYet(_) | Choice::Unavailable(_) => {
                FormatOffers::default()
            }
        }
    }

    /// Looks up what the project has of Prettier for `job`'s file, for the
    /// tooltip.
    fn format_look_up(&mut self, job: &Job, cx: &mut Context<Self>) {
        if !self.format_state().looking.insert(job.file.clone()) {
            return;
        }
        let (file, root, prettier_path, places, formatters) = (
            job.file.clone(),
            job.root.clone(),
            job.prettier_path.clone(),
            job.places.clone(),
            job.formatters.clone(),
        );
        cx.spawn(async move |this, cx| {
            let found = file.clone();
            let (project, prettier, biome, ruff, declared, needs_node) = cx
                .background_spawn(async move {
                    let project = prettier::in_project(&found, &root, Platform::native());
                    let prettier = prettier::find(
                        &found,
                        &root,
                        prettier_path.as_deref(),
                        &places,
                        Platform::native(),
                    );
                    let formats = |linter: Linter| {
                        linter.handles(&found)
                            && glint_lint::find_formatter(linter, &found, &root, &places).is_some()
                    };
                    let mut declared = HashSet::new();
                    let mut needs_node = HashSet::new();
                    for f in &formatters {
                        match find_extension(&f.run, &found, &root, &places) {
                            Ok(_) => declared.insert(f.id.clone()),
                            Err(Unfound::NeedsNode) => needs_node.insert(f.id.clone()),
                            Err(Unfound::NotFound) => false,
                        };
                    }
                    (
                        project,
                        prettier,
                        formats(Linter::Biome),
                        formats(Linter::Ruff),
                        declared,
                        needs_node,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                this.format_state().looking.remove(&file);
                this.format_state().known.insert(
                    file,
                    Known {
                        at: Instant::now(),
                        project,
                        prettier,
                        biome,
                        ruff,
                        declared,
                        needs_node,
                    },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl FormatChecks for Workspace {
    fn format_state(&mut self) -> &mut FormatState {
        &mut self.tooling.format
    }
}

/// The formatters a file has, for Format Document With….
pub(crate) struct Listed {
    /// The language's id (`None`: a file of no language Glint knows, formatted all the
    /// same, with no language block to configure).
    pub language_id: Option<String>,
    /// Its name.
    pub language: String,
    /// The formatters whose programs are found.
    pub formatters: Vec<Formatter>,
    /// The default the settings name.
    pub default: Option<String>,
}

/// Looks up (off the main thread) the formatters of `job`'s file, `document`'s.
pub(crate) fn list_formatters(
    job: Job,
    document: Option<Entity<Document>>,
    cx: &App,
) -> Task<Listed> {
    let language_id = document
        .and_then(|document| document.read(cx).language())
        .map(|l| l.as_str().to_string());
    let (file, root, prettier_path, places, formatters) = (
        job.file.clone(),
        job.root.clone(),
        job.prettier_path.clone(),
        job.places.clone(),
        job.formatters.clone(),
    );
    let inputs = job.inputs;
    cx.background_spawn(async move {
        let prettier = prettier::handles(&file)
            && prettier::find(
                &file,
                &root,
                prettier_path.as_deref(),
                &places,
                Platform::native(),
            )
            .is_ok();
        // Biome and Ruff where their program is found.
        let formats = |linter: Linter| {
            linter.handles(&file)
                && glint_lint::find_formatter(linter, &file, &root, &places).is_some()
        };
        let mut found = Vec::new();
        if prettier && inputs.prettier_enabled {
            found.push(Formatter::Prettier);
        }
        if formats(Linter::Biome) {
            found.push(Formatter::Biome);
        }
        if formats(Linter::Ruff) {
            found.push(Formatter::Ruff);
        }
        if let Some(server) = inputs.server.filter(|s| s.running && s.documents) {
            found.push(server.formatter());
        }
        // An extension's, for its languages, where its program is found.
        let declared: Vec<String> = formatters
            .iter()
            .filter(|f| find_extension(&f.run, &file, &root, &places).is_ok())
            .map(|f| f.id.clone())
            .collect();
        found.extend(
            inputs
                .declared
                .iter()
                .filter(|d| d.reads && declared.iter().any(|id| id == d.formatter.id()))
                .map(|d| d.formatter),
        );
        Listed {
            language_id,
            language: inputs.language.clone(),
            formatters: found,
            default: inputs.default.clone(),
        }
    })
}

/// "No formatter for … files".
pub(crate) fn no_formatter(language: &str) -> Notification {
    Notification::info(format!("No formatter for {language} files"))
        .message("Glint formats with Prettier, Biome, Ruff or the language server.")
}

/// Makes `formatter` the default of `language`'s files in the user's settings, and says so
/// or why not.
pub(crate) fn set_default_formatter(
    language: &str,
    formatter: Formatter,
    cx: &mut App,
) -> Notification {
    let key = format!("[{language}]");
    let written = config::write_user_setting_entry(
        &key,
        "editor.defaultFormatter",
        serde_json::json!(formatter.id()),
        cx,
    );
    match written {
        Ok(()) => Notification::success(format!("{} formats these files now", formatter.name()))
            .message(format!(
                "\"editor.defaultFormatter\" in \"{key}\" of your settings"
            )),
        Err(error) => Notification::error("Cannot set the default formatter")
            .message(format!("settings.json was left unchanged: {error}")),
    }
}

impl Workspace {
    /// Lets Prettier run in a workspace that keeps no state (tests,
    /// screenshots): it stays off there otherwise, as the linters do.
    pub fn format_unattended(&mut self, cx: &mut Context<Self>) {
        self.tooling.format.unattended = true;
        self.folder
            .host
            .update(cx, |host, cx| host.format_unattended(cx));
        cx.notify();
    }

    /// The host's formats before a save, read without the app at hand.
    pub(super) fn follow_host_format(&mut self, host: &ProjectHost) {
        self.tooling.format.saving = host.format.saving.clone();
    }

    /// Whether a format is under way.
    pub fn is_formatting(&self) -> bool {
        !self.tooling.format.asked.is_empty() || self.tooling.format.saving.get() > 0
    }

    /// Settings changed: what the tooltip knows may no longer hold.
    pub(super) fn format_settings_changed(&mut self) {
        self.tooling.format.forget_known();
    }

    /// ⇧⌥F: formats the active file.
    pub fn format_document(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.active_editor(cx) else {
            return;
        };
        let editor = item.read(cx).editor().clone();
        self.format_asked(&editor, None, None, cx);
    }

    /// ⌘K ⌘F: formats the selection of the active file (the caret's line
    /// without one).
    pub fn format_selection(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.active_editor(cx) else {
            return;
        };
        let editor = item.read(cx).editor().clone();
        let range = {
            let editor = editor.read(cx);
            let selection = editor.selections().primary().range();
            if selection.is_empty() {
                let text = editor.document().read(cx).text();
                text.line_range(text.row_of(selection.start))
            } else {
                selection
            }
        };
        self.format_asked(&editor, Some(range), None, cx);
    }

    /// Formats `editor`'s file because the person asked: `range` of it only,
    /// with `chosen` when Format Document With… picked one (or the tool just
    /// installed for it).
    pub(super) fn format_asked(
        &mut self,
        editor: &Entity<Editor>,
        range: Option<Range<usize>>,
        chosen: Option<Formatter>,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document().clone();
        let (text, version) = {
            let document = document.read(cx);
            (document.text().clone(), document.version())
        };
        // The file's own folder takes what the extensions give it now: a guest file's folder is not
        // the window's.
        let host = self.host_of_document(&document, cx);
        self.follow_given_of(&host, cx);
        let job = host.update(cx, |host, cx| {
            host.format_job(&document, None, text, range, chosen, EXPLICIT_LIMIT, cx)
        });
        let Some(job) = job else {
            self.notify(
                Notification::info("Save the file to format it")
                    .message("A formatter reads a file's settings by its path."),
                cx,
            );
            return;
        };
        let (file, language) = (job.file.clone(), job.inputs.language.clone());
        let asked_range = job.range.clone();
        let chosen = job.chosen;
        let cancel = job.cancel.clone();
        let key = document.entity_id();
        if let Some((_, older, _)) = self.tooling.format.asked.remove(&key) {
            older.stop();
        }
        self.tooling.format.next += 1;
        let run_id = self.tooling.format.next;
        let weak = document.downgrade();
        let task = cx.spawn(async move |this, cx| {
            let mut result = cx.background_spawn(async move { run(job) }).await;
            this.update(cx, |this, cx| {
                if this
                    .tooling
                    .format
                    .asked
                    .get(&key)
                    .is_some_and(|(id, ..)| *id == run_id)
                {
                    this.tooling.format.asked.remove(&key);
                }
                // A tool that is missing, or an extension turned off: the
                // format waits for its Install or Enable button.
                if let Err(problem) = &mut result {
                    if let Some(tool) = problem.missing_tool() {
                        this.offer_tool(tool, weak.clone(), asked_range.clone(), version);
                    }
                    if let Problem::Disabled { offer, .. } = problem {
                        *offer =
                            Some(this.offer_enable(weak.clone(), asked_range, version, chosen));
                    }
                }
                // The file's own folder says it, and its Trust Folder trusts that folder.
                let said = host.update(cx, |host, cx| {
                    host.format_done(&weak, version, &file, &language, result, Mode::Asked, cx)
                });
                if let Some(notification) = said {
                    this.notify_about(notification, &host, cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.tooling
            .format
            .asked
            .insert(key, (run_id, cancel, task));
        cx.notify();
    }

    // ----- what shows -----

    /// The active file's formatter for the ⚡ tooltip ("Prettier 3.7.4",
    /// "rust-analyzer"); `None` without one. Looks up (off the UI thread)
    /// what is not known yet, or no longer fresh.
    pub fn active_formatter(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let editor = self.active_editor(cx)?.read(cx).editor().clone();
        self.formatter_label(&editor, cx)
    }
}

/// ⚡'s formatter line, in whichever window shows the file: a project window's active file,
/// the Agents window's file tab in front.
pub(crate) trait FormatterLabel: FormatChecks {
    /// `editor`'s file's formatter for the ⚡ tooltip ("Prettier 3.7.4", "rust-analyzer");
    /// `None` without one. Looks up (off the UI thread) what is not known yet, or no longer
    /// fresh.
    fn formatter_label(
        &mut self,
        editor: &Entity<glint_editor::Editor>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let document = editor.read(cx).document().clone();
        let host = self.host_of_editor(editor.entity_id(), cx)?;
        let job = host.update(cx, |host, cx| {
            host.format_job(&document, None, Rope::new(), None, None, Duration::ZERO, cx)
        })?;
        let mut inputs = job.inputs.clone();
        let known = self.format_state().known.get(&job.file);
        if known.is_none_or(|known| known.at.elapsed() > KNOWN_FOR) {
            self.format_look_up(&job, cx);
        }
        let known = self.format_state().known.get(&job.file)?;
        inputs.project = known.project.clone();
        let (prettier, biome, ruff) = (known.prettier.clone(), known.biome, known.ruff);
        let declared = known.declared.clone();
        let needs_node = known.needs_node.clone();
        let choice = choose(&inputs);
        // The program is there; Node.js, which runs it, is not.
        let without_node = match &choice {
            Choice::Use(Formatter::Prettier) => prettier == Err(prettier::Missing::NeedsNode),
            Choice::Use(Formatter::Extension { id, .. }) => needs_node.contains(*id),
            _ => false,
        };
        if let Choice::Use(formatter) = &choice
            && without_node
            && job.gate == Gate::Open
        {
            return Some(format!("{} (needs Node.js)", formatter.name()));
        }
        let installed = match &choice {
            Choice::Use(Formatter::Prettier) => prettier.is_ok(),
            Choice::Use(Formatter::Biome) => biome,
            Choice::Use(Formatter::Ruff) => ruff,
            Choice::Use(Formatter::Extension { id, .. }) => declared.contains(*id),
            _ => false,
        };
        // The only extension that gives it is turned off.
        let off = host.read(cx).turned_off().clone();
        let turned_off = match &choice {
            Choice::Use(formatter) if job.gate == Gate::Open => formatter
                .tool()
                .filter(|tool| *tool != Tool::Prettier || job.prettier_path.is_none())
                .filter(|tool| off.tools.contains_key(tool.id()))
                .map(|_| formatter.name().to_string()),
            Choice::NotYet(named) => off.formatters.get(named).map(|off| off.name.clone()),
            _ => None,
        };
        if let Some(name) = turned_off.filter(|_| !installed) {
            return Some(tr!(glint_ui::locale(cx), "{name} (disabled)", name = name));
        }
        let version = match (&choice, prettier) {
            (Choice::Use(Formatter::Prettier), Ok(prettier)) if job.gate == Gate::Open => {
                self.prettier_version(prettier, cx)
            }
            _ => None,
        };
        formatter_label(&choice, job.gate, installed, version.as_deref())
    }

    /// Prettier's version (`prettier --version`), asked once per program
    /// (Glint's own: per script).
    fn prettier_version(
        &mut self,
        prettier: prettier::Prettier,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let program = prettier
            .script
            .clone()
            .unwrap_or_else(|| prettier.program.clone());
        if let Some(known) = self.format_state().versions.get(&program) {
            return known.clone();
        }
        self.format_state().versions.insert(program.clone(), None);
        cx.spawn(async move |this, cx| {
            let version = cx
                .background_spawn(async move { prettier.version(&Cancel::default()).ok() })
                .await;
            this.update(cx, |this, cx| {
                this.format_state().versions.insert(program, version);
                cx.notify();
            })
            .ok();
        })
        .detach();
        None
    }
}

impl<T: FormatChecks> FormatterLabel for T {}

impl Workspace {
    // ----- Format Document With… -----

    /// Opens "Format Document With…" for the active file: its formatters,
    /// the default marked, then Configure Default Formatter….
    pub fn open_formatter_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tooling.format.picker.is_some() {
            self.close_formatter_picker(window, cx);
            return;
        }
        let Some(item) = self.active_editor(cx) else {
            return;
        };
        let editor = item.read(cx).editor().clone();
        let document = editor.read(cx).document().clone();
        let host = self.host_of_document(&document, cx);
        self.follow_given_of(&host, cx);
        let job = host.update(cx, |host, cx| {
            host.format_job(&document, None, Rope::new(), None, None, Duration::ZERO, cx)
        });
        let Some(job) = job else {
            self.notify(Notification::info("Save the file to format it"), cx);
            return;
        };
        let document = editor.read(cx).document().downgrade();
        let listed = list_formatters(job, document.upgrade(), cx);
        let return_focus = window.focused(cx);
        self.tooling.format.picker_task = Some(cx.spawn_in(window, async move |this, cx| {
            let listed = listed.await;
            this.update_in(cx, |this, window, cx| {
                this.tooling.format.picker_task = None;
                if listed.formatters.is_empty() {
                    this.notify(no_formatter(&listed.language), cx);
                    return;
                }
                this.show_formatter_picker(
                    FormatterPicker::new(
                        Some(Self::taking(Self::apply_formatter_outcome, cx)),
                        listed.language_id,
                        listed.language,
                        listed.formatters,
                        listed.default,
                    ),
                    document,
                    return_focus,
                    window,
                    cx,
                );
            })
            .ok();
        }));
    }

    fn show_formatter_picker(
        &mut self,
        delegate: FormatterPicker,
        document: WeakEntity<Document>,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popup(window, cx);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_formatter_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.tooling.format.picker = Some(PickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        self.tooling.format.picker_target = Some(document);
        cx.notify();
    }

    /// Closes "Format Document With…".
    pub fn close_formatter_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.tooling.format.picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open "Format Document With…" (tests).
    pub fn formatter_picker(&self) -> Option<&Entity<Picker<FormatterPicker>>> {
        self.tooling
            .format
            .picker
            .as_ref()
            .map(|state| &state.picker)
    }

    /// What was picked in "Format Document With…": format with it, or make it
    /// the default of the file's language in the user settings.
    pub fn apply_formatter_outcome(
        &mut self,
        outcome: FormatterOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = self
            .tooling
            .format
            .picker_target
            .take()
            .and_then(|document| document.upgrade());
        self.close_formatter_picker(window, cx);
        match outcome {
            FormatterOutcome::FormatWith(formatter) => {
                let Some(document) = document else { return };
                let editor = self
                    .items_of::<EditorItem>(cx)
                    .into_iter()
                    .find(|item| item.read(cx).document(cx) == document)
                    .map(|item| item.read(cx).editor().clone());
                if let Some(editor) = editor {
                    self.format_asked(&editor, None, Some(formatter), cx);
                }
            }
            FormatterOutcome::SetDefault {
                language,
                formatter,
            } => {
                let said = set_default_formatter(&language, formatter, cx);
                self.notify(said, cx);
            }
        }
    }

    /// "Format Document With…" over the workspace, when open.
    pub(super) fn render_formatter_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.formatter_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            glint_ui::picker::PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_formatter_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    /// Adds the format commands' handlers to the workspace's root element.
    pub(super) fn format_listeners(
        &self,
        root: gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        use gpui_kit::InteractiveElement as _;
        root.on_action(
            cx.listener(|this, _: &FormatDocument, window, cx| this.format_document(window, cx)),
        )
        .on_action(
            cx.listener(|this, _: &FormatSelection, window, cx| this.format_selection(window, cx)),
        )
        .on_action(cx.listener(|this, _: &FormatDocumentWith, window, cx| {
            this.open_formatter_picker(window, cx)
        }))
    }
}

/// Whether the format commands have something to run for a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FormatOffers {
    /// Format Document and Format Document With….
    pub(super) document: bool,
    /// Format Selection.
    pub(super) selection: bool,
}
