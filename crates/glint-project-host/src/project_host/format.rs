//! Formatting: Format Document (⇧⌥F), Format Selection (⌘K ⌘F), Format Document With…, and format
//! on save.
//!
//! - **Which formatter** is decided each time one is asked for ([`choose`]):
//!   `editor.defaultFormatter` for the file's language (its `"[language]"` block included) names
//!   it, `prettier`, `biome`, `ruff` or a language server's id; with none, the project's Prettier
//!   when the project has it for the file (its configuration or its own install) and Prettier reads
//!   the language, else the language server when it formats, else none. VS Code asks when it finds
//!   several; here the project's own Prettier is the project's choice, and Format Document With…
//!   can make another the default. Biome and Ruff format only where `editor.defaultFormatter` names
//!   them, as in VS Code.
//! - **Prettier** is the project's (`glint_lint::prettier`), else the Prettier extension's
//!   (installed when asked, run by Node.js), run on the unsaved text; **Biome** and **Ruff** the
//!   same way (`biome format`, `ruff format`). They run only where linters may run: a trusted
//!   folder, with smart mode on. An extension's tool is used only where the tool is expected: the
//!   project configures it, or `editor.defaultFormatter` names it. A missing one is said with a
//!   button that installs its extension, and the format that waited runs once it is installed.
//! - **An extension's formatter** formats where `editor.defaultFormatter` names it, whole files
//!   only, on the unsaved text (`glint_lint::external`), where the others run.
//! - **Language servers** format with `textDocument/formatting` and
//!   `rangeFormatting`, sent the document's indentation.
//! - **The result** is made as small edits ([`minimal_edits`]: the changed
//!   lines, and in a line its changed part) with `Document::edit`, one undo
//!   step, so the caret stays on its text (`Document::set_text`, one
//!   replacement from the first difference to the last, is the fallback). A
//!   result for a text that changed while the formatter ran is dropped, and a
//!   text the formatter leaves as it was stays clean.
//! - **Format on save** (`editor.formatOnSave`): the editor's save
//!   (`items/editor.rs`) asks the folder's host ([`ProjectHost::format_before_save`],
//!   whichever window saves) to format the text it is saving, then writes it, in one write. A formatter's error, or
//!   one slower than `glint.format.saveTimeout`, never stops a save: the file
//!   is saved as it was, and the failure is said once per file and message.
//! - **Where it shows**: the ⚡ button's tooltip names the file's formatter
//!   (`Workspace::code_intel_tooltip`).

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_editor::Document;
use glint_extensions::tools::Tool;
use glint_l10n::{Locale, tr};
use glint_lint::external::{ExtensionFormatter, Indent, Unfound};
use glint_lint::prettier::{self, FormatOptions, InProject};
use glint_lint::{Cancel, Error as RunError, Linter, Places};
use glint_lsp::FormattingOptions;
use glint_platform::Platform;
use glint_platform::num::saturate;
use glint_text::Rope;
use gpui_kit::{App, AppContext as _, Context, Entity, Task, WeakEntity};

use super::TRUST_COMMAND;
use crate::project_host::ProjectHost;
use glint_base::config;
use glint_base::formatters::Formatter;
use glint_base::notifications::Notification;
use glint_extensions_ui::dev_tools::{INSTALL_COMMAND, SHOW_TOOLS_COMMAND};
use glint_extensions_ui::dev_tools::{InstalledFormatter, TurnedOff};

/// A save waits this much past its timeout for the formatter's own stop.
const SAVE_GRACE: Duration = Duration::from_millis(500);

/// The command that installs Prettier in a project, as its documentation
/// gives it.
const INSTALL_PRETTIER: &str = "npm install --save-dev prettier";

/// The command of Format Document With….
const FORMAT_WITH_COMMAND: &str = "editor.action.formatDocument.multiple";

/// A formatter an extension declares, as far as choosing goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Declared {
    /// The formatter.
    pub formatter: Formatter,
    /// It formats the file's language.
    pub reads: bool,
}

/// The file's language server as far as formatting goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerFormats {
    /// Its id in settings.
    pub id: &'static str,
    /// Its name for people.
    pub name: &'static str,
    /// It runs and said what it offers.
    pub running: bool,
    /// It formats whole documents.
    pub documents: bool,
    /// It formats ranges.
    pub ranges: bool,
}

impl ServerFormats {
    /// The server as a formatter.
    pub fn formatter(self) -> Formatter {
        Formatter::Server {
            id: self.id,
            name: self.name,
        }
    }
}

/// What a file's formatter is decided from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    /// `editor.defaultFormatter` for the file's language.
    pub default: Option<String>,
    /// `prettier.enable`.
    pub prettier_enabled: bool,
    /// `prettier.requireConfig`.
    pub require_config: bool,
    /// Prettier reads the file's language.
    pub prettier_reads: bool,
    /// Biome formats the file's language (JavaScript, TypeScript, JSON, CSS).
    pub biome_reads: bool,
    /// Ruff formats the file's language (Python).
    pub ruff_reads: bool,
    /// What the project has of Prettier for the file.
    pub project: InProject,
    /// The language server of the file's language, if Glint knows one.
    pub server: Option<ServerFormats>,
    /// The formatters installed extensions declare.
    pub declared: Vec<Declared>,
    /// The language's name, for what is said ("TypeScript").
    pub language: String,
}

/// The formatter of a file, or why there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// This one.
    Use(Formatter),
    /// None for the file.
    NoFormatter,
    /// `editor.defaultFormatter` names one Glint cannot run.
    NotYet(String),
    /// The one `editor.defaultFormatter` names cannot format this file: why.
    Unavailable(String),
}

/// The formatter of a file, as the module's rules say.
pub fn choose(inputs: &Inputs) -> Choice {
    let prettier_may = |inputs: &Inputs| !inputs.require_config || inputs.project.config.is_some();
    match inputs.default.as_deref() {
        // The importer writes the extension's id as `prettier`; a hand-written
        // one is read the same.
        Some("prettier" | "esbenp.prettier-vscode") => {
            if !inputs.prettier_enabled {
                Choice::Unavailable("Prettier is off (\"prettier.enable\")".into())
            } else if !inputs.prettier_reads {
                Choice::Unavailable(format!(
                    "Prettier does not format {} files",
                    inputs.language
                ))
            } else if !prettier_may(inputs) {
                Choice::Unavailable(
                    "Prettier formats only files with a Prettier configuration \
                     (\"prettier.requireConfig\")"
                        .into(),
                )
            } else {
                Choice::Use(Formatter::Prettier)
            }
        }
        // The importer writes VS Code's extension ids as `biome` and `ruff`.
        Some("biome" | "biomejs.biome") => match inputs.biome_reads {
            true => Choice::Use(Formatter::Biome),
            false => {
                Choice::Unavailable(format!("Biome does not format {} files", inputs.language))
            }
        },
        Some("ruff" | "charliermarsh.ruff") => match inputs.ruff_reads {
            true => Choice::Use(Formatter::Ruff),
            false => Choice::Unavailable(format!("Ruff does not format {} files", inputs.language)),
        },
        Some(name) => match glint_lsp::catalog::by_id(name) {
            Some(spec) => match inputs.server {
                Some(server) if server.id == spec.id && !server.running => {
                    Choice::Unavailable(format!("{} is not running", spec.name))
                }
                Some(server) if server.id == spec.id && !server.documents => {
                    Choice::Unavailable(format!("{} does not format files", spec.name))
                }
                Some(server) if server.id == spec.id => Choice::Use(server.formatter()),
                _ => Choice::Unavailable(format!(
                    "{} does not read {} files",
                    spec.name, inputs.language
                )),
            },
            None => match inputs.declared.iter().find(|d| d.formatter.id() == name) {
                Some(declared) if declared.reads => Choice::Use(declared.formatter),
                Some(declared) => Choice::Unavailable(format!(
                    "{} does not format {} files",
                    declared.formatter.name(),
                    inputs.language
                )),
                None => Choice::NotYet(name.to_string()),
            },
        },
        None => {
            let prettier = inputs.prettier_enabled
                && inputs.prettier_reads
                && inputs.project.has_prettier()
                && prettier_may(inputs);
            match inputs.server {
                _ if prettier => Choice::Use(Formatter::Prettier),
                Some(server) if server.running && server.documents => {
                    Choice::Use(server.formatter())
                }
                _ => Choice::NoFormatter,
            }
        }
    }
}

/// Why a format did not happen, as it is said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// No formatter for the file's language; `offer`: Prettier reads it and
    /// is installed nowhere, so Glint offers to install it.
    NoFormatter {
        /// Whether to offer to install Prettier.
        offer: bool,
    },
    /// `editor.defaultFormatter` names one Glint cannot run.
    NotYet(String),
    /// The default one cannot format this file.
    Unavailable(String),
    /// The project's Prettier was chosen and is installed nowhere; `offer`:
    /// Node.js is there to run Glint's, so Glint offers to install it.
    NotInstalled {
        /// Whether to offer to install Glint's.
        offer: bool,
    },
    /// Glint's own Prettier was chosen and there is no Node.js to run it.
    NeedsNode,
    /// Biome or Ruff was chosen and is installed nowhere.
    ToolMissing(Tool),
    /// An extension's formatter was chosen and its program is nowhere.
    NotFound(&'static str),
    /// An extension's formatter runs with Node.js, and there is none.
    NodeMissing(&'static str),
    /// The formatter (Prettier, Biome, Ruff) waits for the folder's trust.
    Untrusted(&'static str),
    /// Smart mode is off.
    SmartModeOff,
    /// The formatter formats whole files only (Format Selection).
    WholeFilesOnly(&'static str),
    /// The formatter failed, in its words.
    Failed(&'static str, String),
    /// The formatter did not answer in time.
    TimedOut(&'static str),
    /// The extension that gives the formatter is turned off; said in the
    /// interface's language.
    Disabled {
        /// The formatter.
        name: String,
        /// The extension that gives it.
        extension: String,
        /// The interface's language.
        locale: Locale,
        /// The number of the format waiting for Enable (an asked one).
        offer: Option<u64>,
    },
}

impl Problem {
    /// What is said about `file` (a file of `language`).
    fn notification(&self, file: &str, language: &str) -> Notification {
        match self {
            Problem::NoFormatter { offer: true } => {
                Notification::info(format!("No formatter for {language} files"))
                    .action("Format Document With…", FORMAT_WITH_COMMAND)
                    .secondary_with("Install Prettier", INSTALL_COMMAND, Tool::Prettier.id())
            }
            Problem::NoFormatter { offer: false } => {
                Notification::info(format!("No formatter for {language} files"))
                    .action("Format Document With…", FORMAT_WITH_COMMAND)
            }
            Problem::NotYet(name) => {
                Notification::info(format!("Glint cannot run the formatter \"{name}\" yet"))
                    .message("\"editor.defaultFormatter\" names it for these files.")
            }
            Problem::Unavailable(why) => Notification::info(why.clone()),
            Problem::NotInstalled { offer: true } => {
                Notification::warning("Prettier is not installed in this project")
                    .message(format!("Install it with {INSTALL_PRETTIER}"))
                    .action_with("Install Prettier", INSTALL_COMMAND, Tool::Prettier.id())
            }
            // The extension's would need Node.js too: its row has the guide.
            Problem::NotInstalled { offer: false } => {
                Notification::warning("Prettier is not installed in this project")
                    .message(format!("Install it with {INSTALL_PRETTIER}"))
                    .action_with("Show Tools", SHOW_TOOLS_COMMAND, Tool::Prettier.id())
            }
            Problem::NeedsNode => Notification::warning("Prettier needs Node.js")
                .message("The Prettier extension runs with Node.js, which is not installed.")
                .action_with("Show Tools", SHOW_TOOLS_COMMAND, Tool::Prettier.id()),
            Problem::NotFound(name) => Notification::warning(format!("{name} was not found"))
                .message("\"editor.defaultFormatter\" names it for these files."),
            Problem::NodeMissing(name) => Notification::warning(format!("{name} needs Node.js"))
                .action("Install Guide", glint_base::extensions::NODE_GUIDE_COMMAND),
            Problem::ToolMissing(tool) => {
                Notification::warning(format!("{} is not installed", tool.name()))
                    .message("\"editor.defaultFormatter\" names it for these files.")
                    .action_with(
                        format!("Install {}", tool.name()),
                        INSTALL_COMMAND,
                        tool.id(),
                    )
            }
            Problem::Untrusted(name) => {
                Notification::info(format!("{name} runs only in a trusted folder"))
                    .message(format!(
                        "A project's {name} and its configuration are the project's code."
                    ))
                    .action("Trust Folder", TRUST_COMMAND)
            }
            Problem::SmartModeOff => Notification::info("Formatters run with smart mode on")
                .message("Turn it on with the ⚡ button (\"glint.smartMode\")."),
            Problem::WholeFilesOnly(name) => {
                Notification::info(format!("{name} formats whole files only"))
            }
            Problem::Failed(name, message) => {
                Notification::warning(format!("{name} could not format {file}"))
                    .message(message.clone())
            }
            Problem::TimedOut(name) => {
                Notification::warning(format!("{name} took too long to format {file}"))
            }
            Problem::Disabled {
                name,
                extension,
                locale,
                offer,
            } => Notification::warning(tr!(*locale, "{name} is disabled", name = name))
                .action_with(
                    tr!(*locale, "Enable {name}", name = name),
                    glint_base::extensions::ENABLE_COMMAND,
                    match offer {
                        Some(offer) => format!("{extension}#{offer}"),
                        None => extension.clone(),
                    },
                ),
        }
    }

    /// Whether a format on save says it (once per file and message): what
    /// went wrong, and a formatter `editor.defaultFormatter` names that cannot
    /// run; not a file with no formatter, nor
    /// Prettier waiting for trust or smart mode.
    fn said_on_save(&self) -> bool {
        matches!(
            self,
            Problem::NotYet(_)
                | Problem::Unavailable(_)
                | Problem::NotInstalled { .. }
                | Problem::NeedsNode
                | Problem::ToolMissing(_)
                | Problem::NotFound(_)
                | Problem::NodeMissing(_)
                | Problem::Failed(..)
                | Problem::TimedOut(_)
                | Problem::Disabled { .. }
        )
    }

    /// The tool whose install the format waits for, when it says one is
    /// missing.
    pub fn missing_tool(&self) -> Option<Tool> {
        match self {
            Problem::NotInstalled { offer: true } | Problem::NoFormatter { offer: true } => {
                Some(Tool::Prettier)
            }
            Problem::ToolMissing(tool) => Some(*tool),
            _ => None,
        }
    }
}

/// Whether Prettier may run here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// It may.
    Open,
    /// The folder is not trusted yet.
    Untrusted,
    /// Smart mode is off.
    SmartModeOff,
}

/// What a format is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Asked for: everything that happens is said.
    Asked,
    /// Before a save: failures are said once, the rest is quiet.
    Save,
}

/// One format, with everything it needs off the UI thread.
pub struct Job {
    /// The file, as the document has it.
    pub file: PathBuf,
    /// The project root (the file's folder without a project).
    pub root: PathBuf,
    /// The text to format.
    pub text: Rope,
    /// Only these bytes of it (Format Selection).
    pub range: Option<Range<usize>>,
    /// The one picked in Format Document With….
    pub chosen: Option<Formatter>,
    /// What decides the formatter, but the project's Prettier (looked up here).
    pub inputs: Inputs,
    /// `prettier.prettierPath`.
    pub prettier_path: Option<PathBuf>,
    /// The extensions' tools and `PATH`.
    pub places: Places,
    /// The formatters installed extensions declare, as they run.
    pub formatters: Vec<InstalledFormatter>,
    /// What turned-off extensions would give.
    pub off: TurnedOff,
    /// The interface's language, for what a format says of them.
    pub locale: Locale,
    /// `prettier.configPath`, `prettier.ignorePath`.
    pub prettier_options: FormatOptions,
    /// Whether Prettier may run.
    pub gate: Gate,
    /// The running server of the file, and the path it knows the file by.
    pub server: Option<(glint_lsp::Server, PathBuf)>,
    /// The document's indentation.
    pub indent: FormattingOptions,
    /// When it has to be done.
    pub deadline: Instant,
    /// Stops it early.
    pub cancel: Cancel,
}

/// `problem`, said as turned off where the formatter it misses comes from an
/// extension that is turned off: that one is not offered for install.
/// `own_prettier`: `prettier.prettierPath` names the Prettier, so a missing
/// one is not the extension's.
fn said_as_turned_off(
    problem: Problem,
    off: &TurnedOff,
    own_prettier: bool,
    locale: Locale,
) -> Problem {
    let disabled = |name: &str, extension: &String| Problem::Disabled {
        name: name.to_string(),
        extension: extension.clone(),
        locale,
        offer: None,
    };
    let prettier = off.tools.get(Tool::Prettier.id());
    let said = match &problem {
        Problem::NotInstalled { .. } if own_prettier => prettier
            .is_some()
            .then_some(Problem::NotInstalled { offer: false }),
        Problem::NotInstalled { .. } => prettier.map(|extension| disabled("Prettier", extension)),
        Problem::ToolMissing(tool) => off
            .tools
            .get(tool.id())
            .map(|extension| disabled(tool.name(), extension)),
        Problem::NotYet(named) => off
            .formatters
            .get(named)
            .map(|off| disabled(&off.name, &off.extension)),
        Problem::NoFormatter { offer: true } => prettier
            .is_some()
            .then_some(Problem::NoFormatter { offer: false }),
        _ => None,
    };
    said.unwrap_or(problem)
}

/// Runs a format: chooses the formatter (the project's Prettier is looked up
/// now), runs it, and returns the whole formatted text. Blocks.
pub fn run(job: Job) -> Result<(Formatter, String), Problem> {
    let (off, locale) = (job.off.clone(), job.locale);
    let own_prettier = job.prettier_path.is_some();
    run_chosen(job).map_err(|problem| said_as_turned_off(problem, &off, own_prettier, locale))
}

/// [`run`], saying what is missing as it finds it.
fn run_chosen(mut job: Job) -> Result<(Formatter, String), Problem> {
    job.inputs.project = prettier::in_project(&job.file, &job.root, Platform::native());
    let formatter = match job.chosen {
        Some(formatter) => formatter,
        None => match choose(&job.inputs) {
            Choice::Use(formatter) => formatter,
            Choice::NoFormatter => {
                // Prettier would format it, is installed nowhere, and Node.js
                // is there to run Glint's: Glint offers its own.
                let inputs = &job.inputs;
                let offer = inputs.prettier_enabled
                    && inputs.prettier_reads
                    && (!inputs.require_config || inputs.project.config.is_some())
                    && prettier::find(
                        &job.file,
                        &job.root,
                        job.prettier_path.as_deref(),
                        &job.places,
                        Platform::native(),
                    ) == Err(prettier::Missing::NotInstalled)
                    && has_node(&job.places);
                return Err(Problem::NoFormatter { offer });
            }
            Choice::NotYet(name) => return Err(Problem::NotYet(name)),
            Choice::Unavailable(why) => return Err(Problem::Unavailable(why)),
        },
    };
    let left = || job.deadline.saturating_duration_since(Instant::now());
    match formatter {
        Formatter::Prettier => {
            match job.gate {
                Gate::Open => {}
                Gate::Untrusted => return Err(Problem::Untrusted("Prettier")),
                Gate::SmartModeOff => return Err(Problem::SmartModeOff),
            }
            if job.range.is_some() && !prettier::formats_ranges(&job.file) {
                return Err(Problem::WholeFilesOnly("Prettier"));
            }
            let found = prettier::find(
                &job.file,
                &job.root,
                job.prettier_path.as_deref(),
                &job.places,
                Platform::native(),
            )
            .map_err(|missing| match missing {
                prettier::Missing::NotInstalled => Problem::NotInstalled {
                    offer: has_node(&job.places),
                },
                prettier::Missing::NeedsNode => Problem::NeedsNode,
            })?;
            let options = FormatOptions {
                range: job.range.clone(),
                ..job.prettier_options.clone()
            };
            let text = job.text.to_string();
            match found.format(&job.file, &text, &options, left(), &job.cancel) {
                Ok(formatted) => Ok((formatter, formatted)),
                Err(RunError::Stopped) => Err(Problem::TimedOut("Prettier")),
                Err(RunError::Failed(message)) => Err(Problem::Failed("Prettier", message)),
            }
        }
        Formatter::Biome | Formatter::Ruff => {
            let (name, linter, tool) = match formatter {
                Formatter::Biome => ("Biome", Linter::Biome, Tool::Biome),
                _ => ("Ruff", Linter::Ruff, Tool::Ruff),
            };
            match job.gate {
                Gate::Open => {}
                Gate::Untrusted => return Err(Problem::Untrusted(name)),
                Gate::SmartModeOff => return Err(Problem::SmartModeOff),
            }
            if job.range.is_some() && !linter.formats(true) {
                return Err(Problem::WholeFilesOnly(name));
            }
            let found = glint_lint::find_formatter(linter, &job.file, &job.root, &job.places)
                .ok_or(Problem::ToolMissing(tool))?;
            let text = job.text.to_string();
            match found.format(&job.file, &text, job.range.clone(), left(), &job.cancel) {
                Ok(formatted) => Ok((formatter, formatted)),
                Err(RunError::Stopped) => Err(Problem::TimedOut(name)),
                Err(RunError::Failed(message)) => Err(Problem::Failed(name, message)),
            }
        }
        Formatter::Extension { id, name } => {
            match job.gate {
                Gate::Open => {}
                Gate::Untrusted => return Err(Problem::Untrusted(name)),
                Gate::SmartModeOff => return Err(Problem::SmartModeOff),
            }
            if job.range.is_some() {
                return Err(Problem::WholeFilesOnly(name));
            }
            let Some(run) = job.formatters.iter().find(|f| f.id == id).map(|f| &f.run) else {
                return Err(Problem::NotFound(name));
            };
            let found =
                find_extension(run, &job.file, &job.root, &job.places).map_err(|unfound| {
                    match unfound {
                        Unfound::NotFound => Problem::NotFound(name),
                        Unfound::NeedsNode => Problem::NodeMissing(name),
                    }
                })?;
            let text = job.text.to_string();
            let indent = Indent {
                tab_size: job.indent.tab_size,
                insert_spaces: job.indent.insert_spaces,
            };
            match found.format(
                name,
                &job.file,
                &job.root,
                &text,
                indent,
                left(),
                &job.cancel,
            ) {
                Ok(formatted) => Ok((formatter, formatted)),
                Err(RunError::Stopped) => Err(Problem::TimedOut(name)),
                Err(RunError::Failed(message)) => Err(Problem::Failed(name, message)),
            }
        }
        Formatter::Server { name, .. } => {
            let Some((server, path)) = job.server else {
                return Err(Problem::Unavailable(format!("{name} is not running")));
            };
            let asked = match &job.range {
                Some(range) => server.range_formatting(&path, &job.text, range.clone(), job.indent),
                None => server.formatting(&path, job.indent),
            };
            let (answer, encoding) = asked.map_err(|error| match error {
                glint_lsp::Error::Unsupported if job.range.is_some() => {
                    Problem::WholeFilesOnly(name)
                }
                glint_lsp::Error::Unsupported => {
                    Problem::Unavailable(format!("{name} does not format files"))
                }
                glint_lsp::Error::NotReady => {
                    Problem::Unavailable(format!("{name} is still starting"))
                }
                other => Problem::Failed(name, other.to_string()),
            })?;
            let value = answer.wait(left()).map_err(|error| match error {
                glint_lsp::Error::Timeout { .. } => Problem::TimedOut(name),
                other => Problem::Failed(name, other.to_string()),
            })?;
            let edits = glint_lsp::features::text_edits(value, &job.text, encoding)
                .map_err(|error| Problem::Failed(name, error.to_string()))?;
            Ok((
                formatter,
                glint_lsp::features::apply_edits(&job.text, &edits),
            ))
        }
    }
}

/// The program of an extension's formatter for `file`, if it is there.
pub fn find_extension(
    run: &ExtensionFormatter,
    file: &Path,
    root: &Path,
    places: &Places,
) -> Result<glint_lint::external::Runnable, Unfound> {
    run.find(file, root, places, Platform::native())
}

/// Whether Node.js is there to run the extension's Prettier.
fn has_node(places: &Places) -> bool {
    prettier::find_node(&places.path(), Platform::native()).is_some()
}

/// The edits that turn `old` into `new`, sorted: the lines that changed (a
/// line diff), and within a changed line only its changed part, so a caret
/// keeps its place in what the formatter left alone. One replacement of all
/// that differs when the lines do not account for it (a final line break).
fn minimal_edits(old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    if old == new {
        return Vec::new();
    }
    let starts = |text: &str| -> Vec<usize> {
        std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect()
    };
    let (old_starts, new_starts) = (starts(old), starts(new));
    let at =
        |starts: &[usize], len: usize, row: u32| starts.get(row as usize).copied().unwrap_or(len);
    let mut edits = Vec::new();
    for hunk in glint_project::git::diff_hunks(old, new) {
        let (from, to) = (hunk.base_rows.clone(), hunk.rows);
        // Line for line: each pair on its own.
        let pairs: Vec<(u32, u32)> = if from.len() == to.len() {
            from.clone().zip(to.clone()).collect()
        } else {
            Vec::new()
        };
        if pairs.is_empty() {
            let range =
                at(&old_starts, old.len(), from.start)..at(&old_starts, old.len(), from.end);
            let text =
                &new[at(&new_starts, new.len(), to.start)..at(&new_starts, new.len(), to.end)];
            edits.push(trimmed(old, range, text));
        } else {
            for (a, b) in pairs {
                let range = at(&old_starts, old.len(), a)..at(&old_starts, old.len(), a + 1);
                let text = &new[at(&new_starts, new.len(), b)..at(&new_starts, new.len(), b + 1)];
                edits.push(trimmed(old, range, text));
            }
        }
    }
    edits.retain(|(range, text)| !(range.is_empty() && text.is_empty()));
    // What the lines do not say (a final line break, `\r`): all at once.
    let mut made = String::with_capacity(new.len());
    let mut from = 0;
    for (range, text) in &edits {
        made.push_str(&old[from..range.start]);
        made.push_str(text);
        from = range.end;
    }
    made.push_str(&old[from..]);
    if made != new {
        let whole = trimmed(old, 0..old.len(), new);
        return vec![whole];
    }
    edits
}

/// `range` of `old` replaced by `text`, less what they start and end with in
/// common.
fn trimmed(old: &str, range: Range<usize>, text: &str) -> (Range<usize>, String) {
    let before = &old[range.clone()];
    let mut prefix = before
        .bytes()
        .zip(text.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(prefix) || !text.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = before[prefix..]
        .bytes()
        .rev()
        .zip(text[prefix..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - suffix)
        || !text.is_char_boundary(text.len() - suffix)
    {
        suffix -= 1;
    }
    (
        range.start + prefix..range.end - suffix,
        text[prefix..text.len() - suffix].to_string(),
    )
}

/// A folder's formatting state, in its host: what a format on save needs whichever
/// window saves.
#[derive(Default)]
pub struct HostFormat {
    /// Prettier runs although the host is not the real app's (tests, screenshots).
    unattended: bool,
    /// What a format on save said, by file (said once).
    told: HashSet<(PathBuf, String)>,
    /// Formats before a save under way, shared with the folder's windows.
    pub saving: Rc<Cell<usize>>,
}

/// Whether an editor's save of a file of `language` waits for a format
/// (`editor.formatOnSave` is on for it): the host that serves its document runs it.
pub fn formats_on_save(language: Option<&str>, cx: &App) -> bool {
    config::language_settings(language, cx)
        .editor
        .format_on_save
}

/// The folder's formats on save run on its host, whichever window saves.
impl ProjectHost {
    /// Lets Prettier run in a host that is not the real app's (tests, screenshots).
    pub fn format_unattended(&mut self, cx: &mut Context<Self>) {
        self.format.unattended = true;
        cx.notify();
    }

    /// Whether Prettier may run: the real app (or [`Self::format_unattended`]),
    /// smart mode on, a trusted folder.
    fn prettier_gate(&mut self, cx: &Context<Self>) -> Gate {
        if !config::settings(cx).glint.smart_mode {
            return Gate::SmartModeOff;
        }
        if !(self.attended() || self.format.unattended) || !self.folder_trusted() {
            return Gate::Untrusted;
        }
        Gate::Open
    }

    /// Formats `text` (version `version` of `document`, as it is being
    /// saved) before it is written: the editor's save waits for the task.
    /// `None`: `editor.formatOnSave` is off for it.
    /// `at`: the new name it is being saved under (Save As), which the
    /// formatter reads it as.
    pub fn format_before_save(
        &mut self,
        document: &Entity<Document>,
        at: Option<PathBuf>,
        text: Rope,
        version: u64,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let language = at
            .as_deref()
            .and_then(glint_syntax::detect)
            .or_else(|| document.read(cx).language());
        let settings = config::language_settings(language.map(|l| l.as_str()), cx);
        if !settings.editor.format_on_save {
            return None;
        }
        let timeout = Duration::from_millis(settings.format.save_timeout.max(1));
        self.follow_given(cx);
        let job = self.format_job(document, at, text, None, None, timeout, cx)?;
        let (file, language) = (job.file.clone(), job.inputs.language.clone());
        let cancel = job.cancel.clone();
        let weak = document.downgrade();
        let timer = cx.background_executor().timer(timeout + SAVE_GRACE);
        self.format.saving.set(self.format.saving.get() + 1);
        cx.notify();
        Some(cx.spawn(async move |this, cx| {
            let work = cx.background_spawn(async move { run(job) });
            let result = match glint_lsp::within(work, timer).await {
                Some(result) => result,
                None => {
                    cancel.stop();
                    Err(Problem::TimedOut("The formatter"))
                }
            };
            this.update(cx, |this, cx| {
                let saving = this.format.saving.get().saturating_sub(1);
                this.format.saving.set(saving);
                if let Some(notification) =
                    this.format_done(&weak, version, &file, &language, result, Mode::Save, cx)
                {
                    this.notify(notification, cx);
                }
                cx.notify();
            })
            .ok();
        }))
    }

    /// Everything a format of `document`'s file needs off the UI thread.
    /// `None` for a file not saved yet.
    /// `at`: the file's new name (Save As), whose language it then has.
    #[allow(clippy::too_many_arguments)]
    pub fn format_job(
        &mut self,
        document: &Entity<Document>,
        at: Option<PathBuf>,
        text: Rope,
        range: Option<Range<usize>>,
        chosen: Option<Formatter>,
        limit: Duration,
        cx: &mut Context<Self>,
    ) -> Option<Job> {
        let (file, language, indent) = {
            let document = document.read(cx);
            let indent = FormattingOptions {
                tab_size: saturate::<u32>(document.tab_size()),
                insert_spaces: document.indent_style().insert_spaces(),
            };
            let language = document.language();
            match at {
                Some(at) => {
                    let named = glint_syntax::detect(&at).or(language);
                    (at, named, indent)
                }
                None => (document.path()?.to_path_buf(), language, indent),
            }
        };
        // A new name of another language is not the server's file any more.
        let same_language = language == document.read(cx).language();
        let settings = config::language_settings(language.map(|l| l.as_str()), cx);
        let project = self.root().map(Path::to_path_buf);
        let formatters = self.tool_formatters();
        let reads = |languages: &[String]| {
            language.is_some_and(|l| languages.iter().any(|id| id == l.as_str()))
        };
        let mut declared: Vec<Declared> = formatters
            .iter()
            .map(|f| Declared {
                formatter: Formatter::extension(&f.id, &f.name),
                reads: reads(&f.languages),
            })
            .collect();
        // A turned-off one that would not format the file is told so, as one
        // left on is; one that would is offered Enable.
        declared.extend(
            self.turned_off()
                .formatters
                .iter()
                .filter(|(_, off)| !reads(&off.languages))
                .map(|(id, off)| Declared {
                    formatter: Formatter::extension(id, &off.name),
                    reads: false,
                }),
        );
        let places = self.tool_places(cx);
        let root = project
            .filter(|root| file.starts_with(root))
            .or_else(|| file.parent().map(Path::to_path_buf))?;
        let gate = self.prettier_gate(cx);
        let server = self.server_of(document).filter(|_| same_language);
        let caps = server
            .as_ref()
            .and_then(|(server, _)| server.capabilities());
        let inputs = Inputs {
            default: settings.editor.default_formatter.clone(),
            prettier_enabled: settings.format.prettier_enable,
            require_config: settings.format.prettier_require_config,
            prettier_reads: prettier::handles(&file),
            biome_reads: Linter::Biome.handles(&file),
            ruff_reads: Linter::Ruff.handles(&file),
            project: InProject::default(),
            server: language
                .and_then(|l| glint_lsp::catalog::for_language(l.as_str()))
                .map(|spec| ServerFormats {
                    id: spec.id.as_str(),
                    name: spec.name.as_str(),
                    running: caps.is_some(),
                    documents: caps.as_ref().is_some_and(|caps| caps.formatting),
                    ranges: caps.as_ref().is_some_and(|caps| caps.range_formatting),
                }),
            declared,
            language: crate::language_picker::language_name(language).to_string(),
        };
        let relative = |path: &Option<String>| path.as_ref().map(|path| root.join(path));
        Some(Job {
            places,
            formatters,
            off: self.turned_off().clone(),
            locale: glint_ui::locale(cx),
            prettier_path: settings.format.prettier_path.as_ref().map(PathBuf::from),
            prettier_options: FormatOptions {
                config: relative(&settings.format.prettier_config_path),
                ignore: relative(&settings.format.prettier_ignore_path),
                range: None,
            },
            file,
            root,
            text,
            range,
            chosen,
            inputs,
            gate,
            server,
            indent,
            deadline: Instant::now() + limit,
            cancel: Cancel::default(),
        })
    }

    /// A format ended: its text replaces the document's, unless the document
    /// changed meanwhile; what went wrong is said (on save, once).
    #[allow(clippy::too_many_arguments)]
    pub fn format_done(
        &mut self,
        document: &WeakEntity<Document>,
        version: u64,
        file: &Path,
        language: &str,
        result: Result<(Formatter, String), Problem>,
        mode: Mode,
        cx: &mut Context<Self>,
    ) -> Option<Notification> {
        cx.notify();
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        match result {
            Ok((_, formatted)) => {
                self.format.told.retain(|(told, _)| told != file);
                let document = document.upgrade()?;
                // Typed meanwhile: the result is of an older text.
                if document.read(cx).version() != version {
                    return None;
                }
                // As small edits as the lines allow, one undo step: a caret
                // keeps its place in what the formatter left alone. The same
                // text changes nothing, and the file stays clean.
                let formatted = formatted.replace("\r\n", "\n");
                let current = document.read(cx).text().to_string();
                let edits = minimal_edits(&current, &formatted);
                if edits.is_empty() {
                    return None;
                }
                match glint_text::ChangeSet::from_edits(edits) {
                    Ok(changes) => document.update(cx, |document, cx| document.edit(changes, cx)),
                    Err(_) => document.update(cx, |document, cx| document.set_text(&formatted, cx)),
                };
                None
            }
            Err(problem) => {
                let notification = problem.notification(&name, language);
                if mode == Mode::Save {
                    if !problem.said_on_save() {
                        return None;
                    }
                    let said = format!(
                        "{}\n{}",
                        notification.title,
                        notification.message.as_deref().unwrap_or_default()
                    );
                    if !self.format.told.insert((file.to_path_buf(), said)) {
                        return None;
                    }
                    log::warn!(
                        "format on save of {}: {}",
                        file.display(),
                        notification.title
                    );
                }
                Some(notification)
            }
        }
    }
}

/// How the tooltip names a file's formatter: with why it cannot run when it
/// cannot (as the server's line says its state). `None`: there is none.
pub fn formatter_label(
    choice: &Choice,
    gate: Gate,
    installed: bool,
    version: Option<&str>,
) -> Option<String> {
    Some(match choice {
        Choice::Use(
            formatter @ (Formatter::Prettier
            | Formatter::Biome
            | Formatter::Ruff
            | Formatter::Extension { .. }),
        ) => {
            let name = formatter.name();
            match (gate, installed, version) {
                (Gate::SmartModeOff, ..) => format!("{name} (smart mode is off)"),
                (Gate::Untrusted, ..) => format!("{name} (runs only in a trusted folder)"),
                (Gate::Open, false, _) => format!("{name} (not installed)"),
                (Gate::Open, true, Some(version)) => format!("{name} {version}"),
                (Gate::Open, true, None) => name.to_string(),
            }
        }
        Choice::Use(formatter) => formatter.name().to_string(),
        Choice::NotYet(name) => format!("{name} (Glint cannot run it yet)"),
        Choice::Unavailable(why) => format!("none ({why})"),
        Choice::NoFormatter => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TS_SERVER: Formatter = Formatter::Server {
        id: "typescript",
        name: "TypeScript",
    };

    /// A row of the tables below: a file, what is special about it, and what comes of it. The words
    /// that say what the formatter is chosen from are in the inputs, the others are given back.
    fn read_row(row: &'static str) -> (&'static str, Inputs, Vec<&'static str>, &'static str) {
        let (case, want) = row.split_once(" => ").expect("what comes of it");
        let mut words = case.split(", ");
        let file = words.next().expect("a file");
        let path = Path::new(file);
        let language = glint_syntax::detect(path).expect("a language").as_str();
        let declared = |id: &str, name: &str, reads: &str| Declared {
            formatter: Formatter::extension(id, name),
            reads: language == reads,
        };
        let mut inputs = Inputs {
            default: None,
            prettier_enabled: true,
            require_config: false,
            prettier_reads: prettier::handles(path),
            biome_reads: Linter::Biome.handles(path),
            ruff_reads: Linter::Ruff.handles(path),
            project: InProject::default(),
            server: None,
            // The second one may not take the name of Glint's own.
            declared: vec![
                declared("upper", "Upper", "shellscript"),
                declared("prettier", "Other", "typescript"),
            ],
            language: crate::language_picker::language_name(glint_syntax::detect(path)).to_string(),
        };
        let server = |running, documents| {
            glint_lsp::catalog::for_language(language).map(|spec| ServerFormats {
                id: spec.id.as_str(),
                name: spec.name.as_str(),
                running,
                documents,
                ranges: documents,
            })
        };
        let mut others = Vec::new();
        for word in words {
            match word {
                "configured" => inputs.project.config = Some("/p/.prettierrc".into()),
                "installed" => inputs.project.program = Some("/p/prettier".into()),
                "server" => inputs.server = server(true, true),
                "quiet server" => inputs.server = server(true, false),
                "starting server" => inputs.server = server(false, false),
                "prettier.enable off" => inputs.prettier_enabled = false,
                "prettier.requireConfig" => inputs.require_config = true,
                _ => match word.strip_prefix("default ") {
                    Some(name) => inputs.default = Some(name.into()),
                    None => others.push(word),
                },
            }
        }
        (file, inputs, others, want)
    }

    /// Which formatter a file gets, or why none, from what the project has of Prettier, the
    /// language's server and the settings.
    #[test]
    fn chooses_the_formatter() {
        for row in [
            // No default: the project's Prettier, by its configuration or its own install, for the
            // languages it reads; else a server that formats; else none.
            "a.ts, configured, server => Prettier",
            "a.ts, installed, server => Prettier",
            "a.rs, configured, server => rust-analyzer",
            "a.ts, server => TypeScript",
            "a.ts, quiet server => none",
            "a.ts, starting server => none",
            "a.ts => none",
            // The default wins, by Glint's name for it or VS Code's.
            "a.ts, configured, server, default typescript => TypeScript",
            "a.ts, server, default prettier => Prettier",
            "a.ts, server, default esbenp.prettier-vscode => Prettier",
            "a.ts, default biome => Biome",
            "a.ts, default biomejs.biome => Biome",
            "a.py, default ruff => Ruff",
            "a.py, default charliermarsh.ruff => Ruff",
            // One that cannot format the file says so, and no other takes its place.
            "a.rs, server, default prettier => Prettier does not format Rust files",
            "a.py, server, default biome => Biome does not format Python files",
            "a.ts, server, default ruff => Ruff does not format TypeScript files",
            "a.ts, server, default gopls => gopls does not read TypeScript files",
            "a.ts, starting server, default gopls => gopls does not read TypeScript files",
            "a.ts, quiet server, default gopls => gopls does not read TypeScript files",
            "a.ts, starting server, default typescript => TypeScript is not running",
            "a.ts, quiet server, default typescript => TypeScript does not format files",
            "a.ts, configured, default dprint => not yet: dprint",
            // An extension's, only where it is named.
            "a.sh => none",
            "a.sh, default upper => Upper",
            "a.ts, server, default upper => Upper does not format TypeScript files",
            // What the settings say about Prettier.
            "a.ts, configured, server, prettier.enable off => TypeScript",
            "a.ts, default prettier, prettier.enable off => Prettier is off (\"prettier.enable\")",
            "a.ts, installed, server, prettier.requireConfig => TypeScript",
            "a.ts, configured, prettier.requireConfig => Prettier",
            "a.ts, default prettier, prettier.requireConfig => Prettier formats only files \
             with a Prettier configuration (\"prettier.requireConfig\")",
        ] {
            let (_, inputs, others, want) = read_row(row);
            assert!(others.is_empty(), "{others:?}");
            let chosen = match choose(&inputs) {
                Choice::Use(formatter) => formatter.name().to_string(),
                Choice::NoFormatter => "none".into(),
                Choice::NotYet(name) => format!("not yet: {name}"),
                Choice::Unavailable(why) => why,
            };
            assert_eq!(chosen, want, "{row}");
        }
    }

    /// What a format of the unsaved text runs, or what it says instead: its title, its words, its
    /// buttons, and whether a format on save says nothing. The extensions with the tools, `upper`
    /// and `lower` (a script Node.js runs) are installed, Node.js is, and the folder is trusted,
    /// unless a row says otherwise.
    #[cfg(unix)]
    #[test]
    fn what_a_format_runs_and_why_not() {
        use std::os::unix::fs::PermissionsExt as _;

        use glint_lint::ToolProgram;
        use glint_lint::external::FormatterProgram;

        use glint_extensions_ui::dev_tools::TurnedOffFormatter;

        let dir = glint_platform::temp::run_dir("glint-app-formats");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("a folder");
        let dir = dir.canonicalize().expect("a folder");
        // One stand-in for them all: it notes what it is run with and gives its input in capitals.
        let program = format!(
            "#!/bin/sh\necho \"$0 $*\" > '{}/ran.txt'\ninput=$(cat)\ncase \"$input\" in\n\
             fail) echo 'unexpected word' >&2; exit 1 ;;\nhang) sleep 30 ;;\nesac\n\
             echo \"$input\" | tr a-z A-Z\n",
            dir.display()
        );
        for (path, text) in [
            ("bin/node", program.as_str()),
            ("extensions/biome", &program),
            ("extensions/ruff", &program),
            ("extensions/upper", &program),
            ("own/node_modules/.bin/prettier", &program),
            ("extensions/prettier.cjs", ""),
            ("extensions/lower.js", ""),
            ("clone/.prettierrc", "{}"),
            // These two alone make neither the formatter.
            ("plain/biome.json", "{}"),
            ("plain/ruff.toml", ""),
        ] {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
            std::fs::write(&path, text).expect("written");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("set");
        }
        let extension = |path: &str| dir.join("extensions").join(path);
        // What each button runs.
        let buttons = [
            "Format Document With…: editor.action.formatDocument.multiple",
            "Install Prettier: glint.tools.install prettier",
            "Install Biome: glint.tools.install biome",
            "Install Ruff: glint.tools.install ruff",
            "Show Tools: glint.extensions.showTools prettier",
            "Install Guide: glint.extensions.nodeInstallGuide",
            "Trust Folder: glint.trustWorkspace",
            "Enable Prettier: glint.extensions.enable prettier",
            "Enable Biome: glint.extensions.enable biome",
            "Enable Upper: glint.extensions.enable upper",
        ];

        for row in [
            // Prettier: the project's own, else the extension's where the project configures it or
            // the default names it.
            "own/a.ts => own/node_modules/.bin/prettier --stdin-filepath own/a.ts",
            "clone/a.ts => bin/node extensions/prettier.cjs --stdin-filepath clone/a.ts",
            "plain/a.ts, default prettier => \
             bin/node extensions/prettier.cjs --stdin-filepath plain/a.ts",
            "own/a.ts, a range => own/node_modules/.bin/prettier \
             --stdin-filepath own/a.ts --range-start 10 --range-end 15",
            "own/a.css, a range => Prettier formats whole files only (quiet on save)",
            "own/a.ts, fails => Prettier could not format a.ts: unexpected word",
            "own/a.ts, hangs => Prettier took too long to format a.ts",
            "own/a.ts, untrusted => Prettier runs only in a trusted folder: A project's Prettier \
             and its configuration are the project's code. [Trust Folder] (quiet on save)",
            "own/a.ts, smart mode off => Formatters run with smart mode on: \
             Turn it on with the ⚡ button (\"glint.smartMode\"). (quiet on save)",
            "clone/a.ts, no node => Prettier needs Node.js: The Prettier extension runs with \
             Node.js, which is not installed. [Show Tools]",
            "clone/a.ts, no prettier => Prettier is not installed in this project: \
             Install it with npm install --save-dev prettier [Install Prettier]",
            "clone/a.ts, no prettier, no node => Prettier is not installed in this project: \
             Install it with npm install --save-dev prettier [Show Tools]",
            // None: Prettier is offered where it would format and is installed nowhere.
            "plain/a.ts => \
             No formatter for TypeScript files [Format Document With…] (quiet on save)",
            "plain/a.ts, no prettier => No formatter for TypeScript files \
             [Format Document With…] [Install Prettier] (quiet on save)",
            "plain/a.ts, no prettier, no node => \
             No formatter for TypeScript files [Format Document With…] (quiet on save)",
            "plain/a.ts, no prettier, prettier.enable off => \
             No formatter for TypeScript files [Format Document With…] (quiet on save)",
            "plain/a.ts, no prettier, prettier.requireConfig => \
             No formatter for TypeScript files [Format Document With…] (quiet on save)",
            "plain/a.py, no prettier => \
             No formatter for Python files [Format Document With…] (quiet on save)",
            // Biome and Ruff, where the default names them.
            "plain/a.ts, default biome => \
             extensions/biome format --colors=off --stdin-file-path plain/a.ts",
            "plain/a.ts, default biome, a range => Biome formats whole files only (quiet on save)",
            "plain/a.ts, default biome, fails => Biome could not format a.ts: unexpected word",
            "plain/a.ts, default biome, hangs => Biome took too long to format a.ts",
            "plain/a.ts, default biome, untrusted => Biome runs only in a trusted folder: A \
             project's Biome and its configuration are the project's code. [Trust Folder] \
             (quiet on save)",
            "plain/a.ts, default biome, smart mode off => Formatters run with smart mode on: \
             Turn it on with the ⚡ button (\"glint.smartMode\"). (quiet on save)",
            "plain/a.ts, default biome, no biome => Biome is not installed: \
             \"editor.defaultFormatter\" names it for these files. [Install Biome]",
            "plain/a.py, default ruff, a range => \
             extensions/ruff format --force-exclude --stdin-filename plain/a.py --range=2:1-2:6 -",
            "plain/a.py, default ruff, no ruff => Ruff is not installed: \
             \"editor.defaultFormatter\" names it for these files. [Install Ruff]",
            // An extension's formatter, where the default names it.
            "plain/a.sh, default upper => extensions/upper plain/a.sh 4 true",
            "plain/a.sh, default upper, a range => Upper formats whole files only (quiet on save)",
            "plain/a.sh, default upper, fails => Upper could not format a.sh: unexpected word",
            "plain/a.sh, default upper, hangs => Upper took too long to format a.sh",
            "plain/a.sh, default upper, untrusted => Upper runs only in a trusted folder: A \
             project's Upper and its configuration are the project's code. [Trust Folder] \
             (quiet on save)",
            "plain/a.sh, default upper, smart mode off => Formatters run with smart mode on: \
             Turn it on with the ⚡ button (\"glint.smartMode\"). (quiet on save)",
            "plain/a.sh, default upper, no upper => Upper was not found: \
             \"editor.defaultFormatter\" names it for these files.",
            "plain/a.sh, picked lower => bin/node extensions/lower.js plain/a.sh 4 true",
            "plain/a.sh, picked lower, no node => Lower needs Node.js [Install Guide]",
            // The one picked is used, whatever the default is.
            "clone/a.ts, default biome, picked prettier => \
             bin/node extensions/prettier.cjs --stdin-filepath clone/a.ts",
            "clone/a.ts, picked typescript => TypeScript is not running",
            "clone/a.ts, default dprint => Glint cannot run the formatter \"dprint\" yet: \
             \"editor.defaultFormatter\" names it for these files.",
            "clone/a.ts, default ruff => Ruff does not format TypeScript files",
            // What an extension that is turned off would give is enabled, never installed again.
            "clone/a.ts, prettier turned off => Prettier is disabled [Enable Prettier]",
            "plain/a.ts, default biome, biome turned off => Biome is disabled [Enable Biome]",
            "plain/a.sh, default upper, upper turned off => Upper is disabled [Enable Upper]",
            "plain/a.ts, prettier turned off => \
             No formatter for TypeScript files [Format Document With…] (quiet on save)",
            // `prettier.prettierPath` names a folder without one: enabling the extension would
            // not help.
            "clone/a.ts, prettier turned off, prettierPath => Prettier is not installed in this \
             project: Install it with npm install --save-dev prettier [Show Tools]",
        ] {
            let (file, inputs, others, want) = read_row(row);
            let tool = |id: &str, path: &str, with_node| {
                let program = extension(path);
                (id.to_string(), ToolProgram { program, with_node })
            };
            let formatter = |id: &str, name: &str, path: &str, with_node| InstalledFormatter {
                id: id.into(),
                name: name.into(),
                languages: vec!["shellscript".into()],
                run: ExtensionFormatter {
                    program: FormatterProgram::Download {
                        program: Some(extension(path)),
                        with_node,
                    },
                    args: ["${file}", "${tabSize}", "${insertSpaces}"]
                        .map(Into::into)
                        .into(),
                },
            };
            let mut job = Job {
                file: dir.join(file),
                root: dir.join(file).parent().expect("a folder").to_path_buf(),
                text: "let a = 1\nlet b = 2".into(),
                range: None,
                chosen: None,
                inputs,
                prettier_path: None,
                places: Places {
                    tools: [
                        tool("prettier", "prettier.cjs", true),
                        tool("biome", "biome", false),
                        tool("ruff", "ruff", false),
                    ]
                    .into(),
                    path: Some(dir.join("bin").into()),
                },
                formatters: vec![
                    formatter("upper", "Upper", "upper", false),
                    formatter("lower", "Lower", "lower.js", true),
                ],
                off: TurnedOff::default(),
                locale: Locale::En,
                prettier_options: FormatOptions::default(),
                gate: Gate::Open,
                server: None,
                indent: FormattingOptions {
                    tab_size: 4,
                    insert_spaces: true,
                },
                deadline: Instant::now() + glint_platform::timing::HANG_GUARD,
                cancel: Cancel::default(),
            };
            for word in others {
                match word {
                    "a range" => job.range = Some(10..15),
                    "fails" => job.text = "fail".into(),
                    "hangs" => {
                        job.text = "hang".into();
                        job.deadline = Instant::now();
                    }
                    "untrusted" => job.gate = Gate::Untrusted,
                    "smart mode off" => job.gate = Gate::SmartModeOff,
                    "no node" => job.places.path = Some(dir.join("extensions").into()),
                    "no upper" => job.formatters.retain(|formatter| formatter.id != "upper"),
                    "prettierPath" => job.prettier_path = Some(dir.join("plain")),
                    "upper turned off" => {
                        job.inputs.declared.clear();
                        let off = TurnedOffFormatter {
                            name: "Upper".into(),
                            extension: "upper".into(),
                            languages: Vec::new(),
                        };
                        job.off.formatters.insert("upper".into(), off);
                    }
                    "picked prettier" => job.chosen = Some(Formatter::Prettier),
                    "picked typescript" => job.chosen = Some(TS_SERVER),
                    "picked lower" => job.chosen = Some(Formatter::extension("lower", "Lower")),
                    _ => {
                        let (id, off) = match word.strip_suffix(" turned off") {
                            Some(id) => (id, true),
                            None => (
                                word.strip_prefix("no ").expect("a word of the table"),
                                false,
                            ),
                        };
                        job.places.tools.remove(id).expect("a tool");
                        if off {
                            job.off.tools.insert(id.into(), id.into());
                        }
                    }
                }
            }
            let text = job.text.to_string();
            let (language, name) = (job.inputs.language.clone(), file.rsplit('/').next());
            let said = match run(job) {
                Ok((_, formatted)) => {
                    assert_eq!(formatted.trim_end(), text.to_uppercase(), "{row}");
                    std::fs::read_to_string(dir.join("ran.txt")).expect("it ran")
                }
                Err(problem) => {
                    let notice = problem.notification(name.expect("a name"), &language);
                    let mut said = notice.title.to_string();
                    if let Some(words) = &notice.message {
                        said += &format!(": {words}");
                    }
                    for button in [notice.action, notice.secondary].into_iter().flatten() {
                        said += &format!(" [{}]", button.label);
                        let argument = button.argument.unwrap_or_default();
                        let runs = format!("{}: {} {argument}", button.label, button.command);
                        assert!(buttons.contains(&runs.trim_end()), "{row}: {runs}");
                    }
                    if !problem.said_on_save() {
                        said += " (quiet on save)";
                    }
                    said
                }
            };
            let said = said.replace(&format!("{}/", dir.display()), "");
            assert_eq!(said.trim_end(), want, "{row}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The edits a format makes leave alone what it did not change, so a
    /// caret keeps its place.
    #[test]
    fn edits_are_as_small_as_the_lines_allow() {
        let made = |old: &str, new: &str| {
            let edits = minimal_edits(old, new);
            let mut text = old.to_string();
            for (range, with) in edits.iter().rev() {
                text.replace_range(range.clone(), with);
            }
            assert_eq!(text, new, "{old:?} → {new:?}");
            edits
        };
        // Spaces around `=` on every line: one small edit per change, none
        // touching `c`.
        let edits = made(
            "let a=1\nlet b  =  2\nlet c=3\n",
            "let a = 1\nlet b = 2\nlet c = 3\n",
        );
        assert_eq!(edits.len(), 3);
        assert_eq!(edits[2], (25..26, " = ".into()));
        // Lines added, removed, a final line break, é.
        made("a\nb\n", "a\nx\ny\nb\n");
        made("a\nx\ny\nb\n", "a\nb\n");
        made("let é=1", "let é = 1\n");
        made("a\n", "a");
        made("", "x\n");
        assert!(minimal_edits("same\n", "same\n").is_empty());
    }

    /// The tooltip says why the formatter cannot run, when it cannot.
    #[test]
    fn the_tooltip_names_the_formatter_and_its_state() {
        let prettier = Choice::Use(Formatter::Prettier);
        let label = |choice: &Choice, gate, installed, version| {
            formatter_label(choice, gate, installed, version)
        };
        assert_eq!(
            label(&prettier, Gate::Open, true, Some("3.7.4")).as_deref(),
            Some("Prettier 3.7.4")
        );
        assert_eq!(
            label(&prettier, Gate::Open, true, None).as_deref(),
            Some("Prettier")
        );
        assert_eq!(
            label(&prettier, Gate::Open, false, None).as_deref(),
            Some("Prettier (not installed)")
        );
        assert_eq!(
            label(&prettier, Gate::Untrusted, true, None).as_deref(),
            Some("Prettier (runs only in a trusted folder)")
        );
        assert_eq!(
            label(&prettier, Gate::SmartModeOff, true, None).as_deref(),
            Some("Prettier (smart mode is off)")
        );
        assert_eq!(
            label(&Choice::Use(TS_SERVER), Gate::Untrusted, false, None).as_deref(),
            Some("TypeScript")
        );
        assert_eq!(
            label(
                &Choice::Unavailable("rust-analyzer is not running".into()),
                Gate::Open,
                false,
                None
            )
            .as_deref(),
            Some("none (rust-analyzer is not running)")
        );
        assert_eq!(label(&Choice::NoFormatter, Gate::Open, true, None), None);
    }
}
