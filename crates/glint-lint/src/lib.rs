//! Linters, without UI.
//!
//! Glint ships no linter and installs none: it runs the one a project already
//! uses, as that project's CI does. A linter applies to a file when
//!
//! 1. the project has its configuration (`eslint.config.js`, `biome.json`,
//!    `ruff.toml` or `[tool.ruff]`, `Cargo.toml`), in the file's folder or one
//!    above it, up to the project root;
//! 2. its program is there: the project's own (`node_modules/.bin`, `.venv/bin`)
//!    first, then `PATH` as a terminal has it;
//! 3. the file is in a language it reads.
//!
//! So a JavaScript project never starts Rust's tools. [`linters`] answers that
//! question for one file; a [`Found`] linter then lints the file
//! ([`Found::lint`]), the whole project ([`Found::lint_project`], Clippy) or
//! returns the text with its safe fixes applied ([`Found::fix`]).
//!
//! | Linter | Reads | Lints unsaved text | Fixes |
//! |---|---|---|---|
//! | ESLint | `eslint --format json-with-metadata --stdin` | yes | `--fix-dry-run` |
//! | Biome | `biome lint --reporter=json <file>` | no (the saved file) | `--write --stdin-file-path` |
//! | Ruff | `ruff check --output-format json -` | yes | `--fix -` |
//! | Clippy | `cargo clippy --message-format=json` | no (the saved project) | no |
//! | TypeScript | `tsc --noEmit -p` for each project of `tsconfig.json` | no (the saved project) | no |
//!
//! A file linter can also say what can be done about each finding
//! ([`Found::lint_with_fixes`]): ESLint's own fix of it, the fixes its rule
//! suggests, the rule's page, and the rows of a quick-fix list made of them
//! ([`Report::quick_fixes`]).
//!
//! [`prettier`] finds and runs the project's Prettier the same way (its
//! configuration or its install makes it the project's; its program is looked
//! up as the linters' are), on the unsaved text of a file.
//!
//! Besides the project's own install and `PATH`, a program is looked for in the tools of the
//! installed extensions ([`Places::tools`]): the Prettier, Biome and Ruff extensions' programs,
//! which the app gives. The project's own comes first. [`linters`] also says which linters a
//! project configures that are installed nowhere, and [`find_formatter`] finds Biome or Ruff to
//! format a file with ([`Found::format`]).
//!
//! [`external`] runs a formatter an extension declares: a program that reads a file's text on its
//! input and writes it formatted.
//!
//! Everything here blocks (it runs programs): call it off the UI thread. A
//! [`Cancel`] stops a run that is no longer wanted.
//!
//! ```no_run
//! # use std::path::Path;
//! let root = Path::new("/work/site");
//! let file = root.join("src/app.js");
//! for linter in glint_lint::linters(&file, root, &glint_lint::Places::default()).found {
//!     let findings = linter.lint(&file, Some("let a = 1\n"), &glint_lint::Cancel::default());
//!     println!("{}: {findings:?}", linter.linter.name());
//! }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

mod biome;
mod clippy;
mod detect;
mod env;
mod eslint;
pub mod external;
pub mod prettier;
mod process;
mod quick_fix;
mod ruff;
mod text;
mod typescript;
pub mod typescript_message;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use detect::{Linters, Places, ToolProgram, find_formatter, is_config_file, linters};
pub use env::{login_path, login_vars};
pub use process::Cancel;
pub use quick_fix::{
    DisableComment, Fixes, QuickFix, QuickFixAction, QuickFixOptions, Report, Suggestion, TextEdit,
};
pub use typescript::read_jsonc;

/// A linter Glint knows how to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Linter {
    /// ESLint (JavaScript, TypeScript).
    Eslint,
    /// Biome (JavaScript, TypeScript, JSON, CSS).
    Biome,
    /// Ruff (Python).
    Ruff,
    /// Clippy (Rust), through `cargo clippy`.
    Clippy,
    /// TypeScript's own type checks, through the project's `tsc`.
    TypeScript,
}

/// What a linter checks in one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// One file.
    File,
    /// The whole project (Clippy compiles the workspace; `tsc` checks every
    /// project of the `tsconfig.json`).
    Project,
}

impl Linter {
    /// Every linter.
    pub const ALL: [Linter; 5] = [
        Linter::Eslint,
        Linter::Biome,
        Linter::Ruff,
        Linter::Clippy,
        Linter::TypeScript,
    ];

    /// Its id in settings and commands: `eslint`.
    pub fn id(self) -> &'static str {
        match self {
            Linter::Eslint => "eslint",
            Linter::Biome => "biome",
            Linter::Ruff => "ruff",
            Linter::Clippy => "clippy",
            Linter::TypeScript => "typescript",
        }
    }

    /// Its name as its makers write it: `ESLint`.
    pub fn name(self) -> &'static str {
        match self {
            Linter::Eslint => "ESLint",
            Linter::Biome => "Biome",
            Linter::Ruff => "Ruff",
            Linter::Clippy => "Clippy",
            Linter::TypeScript => "TypeScript",
        }
    }

    /// The linter with this id.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|linter| linter.id() == id)
    }

    /// Whether it reads files like `path` (by extension).
    pub fn handles(self, path: &Path) -> bool {
        let Some(extension) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let extension = extension.to_ascii_lowercase();
        let extensions: &[&str] = match self {
            Linter::Eslint => &[
                "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "vue", "svelte", "astro",
            ],
            Linter::Biome => &[
                "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "json", "jsonc", "css",
            ],
            Linter::Ruff => &["py", "pyi"],
            Linter::Clippy => &["rs"],
            Linter::TypeScript => &["ts", "tsx", "mts", "cts"],
        };
        extensions.contains(&extension.as_str())
    }

    /// What one run checks.
    pub fn scope(self) -> Scope {
        match self {
            Linter::Clippy | Linter::TypeScript => Scope::Project,
            _ => Scope::File,
        }
    }

    /// Whether it can lint text that is not saved yet (it reads the text from
    /// its input). The others read the file from the disk.
    pub fn lints_unsaved(self) -> bool {
        matches!(self, Linter::Eslint | Linter::Ruff)
    }

    /// Whether it can return a text with its safe fixes applied.
    pub fn fixes(self) -> bool {
        matches!(self, Linter::Eslint | Linter::Biome | Linter::Ruff)
    }

    /// Whether it formats files (Biome, Ruff), and a part of one (Ruff).
    pub fn formats(self, range: bool) -> bool {
        match self {
            Linter::Biome => !range,
            Linter::Ruff => true,
            _ => false,
        }
    }
}

/// How bad a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// An error.
    Error,
    /// A warning.
    Warning,
    /// Information.
    Info,
    /// A hint.
    Hint,
}

/// A place in a text: 0-based line and **byte** column in that line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    /// 0-based line.
    pub line: u32,
    /// Byte column within the line.
    pub column: u32,
}

impl Position {
    /// A position.
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

/// What a linter reported about a range of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The file (absolute).
    pub path: PathBuf,
    /// Where it starts.
    pub start: Position,
    /// Where it ends (not before `start`; equal to it for a point).
    pub end: Position,
    /// How bad.
    pub severity: Severity,
    /// The message.
    pub message: String,
    /// Who reported it.
    pub linter: Linter,
    /// The rule: `no-unused-vars`, `lint/style/useConst`, `F401`,
    /// `clippy::needless_return`.
    pub code: Option<String>,
    /// Whether the linter says that it can fix it itself. Biome since 2.4.0 says so for some
    /// rules only, so `false` there is no promise that it cannot.
    pub fixable: bool,
}

/// A linter found for a file: its program, and the folder its configuration
/// is in (where it runs).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Found {
    /// The linter.
    pub linter: Linter,
    /// Its program (`…/node_modules/.bin/eslint`, `/opt/homebrew/bin/biome`,
    /// `cargo`).
    pub program: PathBuf,
    /// The folder of its configuration: the run's working directory.
    pub root: PathBuf,
}

/// A run that did not produce findings: the linter is broken, misconfigured
/// or was stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The run was cancelled ([`Cancel`]) or took too long.
    Stopped,
    /// The linter said why it cannot run (its own words, shortened).
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Stopped => f.write_str("stopped"),
            Error::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl Found {
    /// Lints `path`: `text` when the linter can read unsaved text
    /// ([`Linter::lints_unsaved`]) and one is given, else the file on the
    /// disk. Findings are about `path` only.
    pub fn lint(
        &self,
        path: &Path,
        text: Option<&str>,
        cancel: &Cancel,
    ) -> Result<Vec<Finding>, Error> {
        self.lint_with_fixes(path, text, cancel)
            .map(|report| report.findings)
    }

    /// Lints `path` as [`Found::lint`] does, keeping what the linter offers
    /// for each finding (ESLint: its fix, its rule's suggestions and page).
    /// Edits are in bytes of the text the linter read: `text`, or the file's.
    pub fn lint_with_fixes(
        &self,
        path: &Path,
        text: Option<&str>,
        cancel: &Cancel,
    ) -> Result<Report, Error> {
        let findings = match self.linter {
            Linter::Eslint => return eslint::lint(self, path, text, cancel),
            Linter::Biome => biome::lint(self, path, cancel)?,
            Linter::Ruff => ruff::lint(self, path, text, cancel)?,
            Linter::Clippy | Linter::TypeScript => {
                let mut findings = self.lint_project(cancel)?;
                findings.retain(|finding| finding.path == path);
                findings
            }
        };
        Ok(Report::without_fixes(findings))
    }

    /// Lints the whole project as it is on the disk (Clippy, TypeScript): findings of
    /// every file. A file linter has none to give this way.
    pub fn lint_project(&self, cancel: &Cancel) -> Result<Vec<Finding>, Error> {
        match self.linter {
            Linter::Clippy => clippy::lint(self, cancel),
            Linter::TypeScript => typescript::lint(self, cancel),
            _ => Ok(Vec::new()),
        }
    }

    /// `text` (of `path`) formatted by the linter's formatter (Biome, Ruff), all of it or `range`
    /// of it (bytes; Ruff only), as the project's configuration says. Stopped after `limit` or by
    /// `cancel`; [`Error::Failed`] with the formatter's first error line.
    pub fn format(
        &self,
        path: &Path,
        text: &str,
        range: Option<Range<usize>>,
        limit: Duration,
        cancel: &Cancel,
    ) -> Result<String, Error> {
        match (self.linter, range) {
            (Linter::Biome, None) => biome::format(self, path, text, limit, cancel),
            (Linter::Ruff, range) => ruff::format(self, path, text, range, limit, cancel),
            (Linter::Biome, Some(_)) => Err(Error::Failed("Biome formats whole files only".into())),
            (linter, _) => Err(Error::Failed(format!(
                "{} does not format files",
                linter.name()
            ))),
        }
    }

    /// `text` (of `path`) with the linter's safe fixes applied: `None` when
    /// it would change nothing, or the linter does not fix
    /// ([`Linter::fixes`]).
    pub fn fix(&self, path: &Path, text: &str, cancel: &Cancel) -> Result<Option<String>, Error> {
        let fixed = match self.linter {
            Linter::Eslint => eslint::fix(self, path, text, cancel)?,
            Linter::Biome => biome::fix(self, path, text, cancel)?,
            Linter::Ruff => ruff::fix(self, path, text, cancel)?,
            Linter::Clippy | Linter::TypeScript => None,
        };
        Ok(fixed.filter(|fixed| fixed != text))
    }
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests {
    use super::*;

    /// A file's name says which tools read it, and whether it configures one: when such a file
    /// changes, what was known of its project's tools is forgotten.
    #[test]
    fn what_each_tool_reads_and_is_configured_by() {
        for (name, tools) in [
            (
                "src/App.TSX",
                "eslint biome typescript prettier prettier-range",
            ),
            ("lib/a.cjs", "eslint biome prettier prettier-range"),
            ("package.json", "biome prettier prettier-range"),
            ("App.vue", "eslint prettier"),
            ("site.css", "biome prettier"),
            ("README.md", "prettier"),
            ("app/main.py", "ruff"),
            ("src/lib.rs", "clippy"),
            ("Makefile", ""),
        ] {
            let path = Path::new(name);
            let mut reads: Vec<&str> = Linter::ALL
                .into_iter()
                .filter(|linter| linter.handles(path))
                .map(Linter::id)
                .collect();
            reads.extend(prettier::handles(path).then_some("prettier"));
            reads.extend(prettier::formats_ranges(path).then_some("prettier-range"));
            assert_eq!(reads.join(" "), tools, "{name}");
        }
        for (name, linters, prettier) in [
            ("eslint.config.ts", true, false),
            (".eslintrc.cjs", true, false),
            ("biome.json", true, false),
            ("ruff.toml", true, false),
            ("pyproject.toml", true, false),
            ("Cargo.toml", true, false),
            // TypeScript's configurations, a solution's projects included.
            ("tsconfig.app.json", true, false),
            ("package.json", true, false),
            (".prettierrc", false, true),
            ("prettier.config.mjs", false, true),
            ("jsconfig.json", false, false),
            ("main.rs", false, false),
        ] {
            assert_eq!(
                (is_config_file(name), prettier::is_config_file(name)),
                (linters, prettier),
                "{name}"
            );
        }
        for linter in Linter::ALL {
            assert_eq!(Linter::from_id(linter.id()), Some(linter));
        }
    }

    /// A linter that cannot run says why, in its own words. A file its configuration leaves out
    /// and a project without errors have no findings, and code that does not build is not a
    /// failure of Clippy.
    #[cfg(unix)]
    #[test]
    fn a_tool_that_cannot_run_says_why() {
        use Linter::{Biome, Clippy, Eslint, Ruff, TypeScript};
        let dir = test_support::TempDir::new("cannot-run");
        let file = dir.write("src/a.ts", "");
        for (linter, body, said) in [
            (
                Eslint,
                "echo 'Oops! Something went wrong! :(' >&2; echo >&2; echo 'No eslint.config.js file.' >&2; exit 2",
                Err("ESLint: Oops! Something went wrong! :(\nNo eslint.config.js file."),
            ),
            // Not its JSON: Node.js failing to start it, say.
            (
                Eslint,
                "echo 'node: bad option'",
                Err("ESLint: node: bad option"),
            ),
            (
                Biome,
                "echo 'biome.json: Found an unknown key `lintr`.' >&2; exit 2",
                Err("Biome: biome.json: Found an unknown key `lintr`."),
            ),
            (
                Biome,
                "echo 'No files were processed in the specified paths.' >&2; exit 1",
                Ok(()),
            ),
            (
                Ruff,
                "echo 'ruff failed' >&2; echo '  Cause: Failed to parse ruff.toml' >&2; exit 2",
                Err("Ruff: ruff failed\nCause: Failed to parse ruff.toml"),
            ),
            (
                Clippy,
                "echo 'error: no such command: `clippy`' >&2; exit 101",
                Err("Clippy: error: no such command: `clippy`"),
            ),
            (
                Clippy,
                r#"echo '{"reason":"compiler-message","message":{"level":"error","message":"aborting","spans":[]}}'; exit 101"#,
                Ok(()),
            ),
            (
                TypeScript,
                "echo 'node: command not found' >&2; exit 127",
                Err("TypeScript: node: command not found"),
            ),
            (TypeScript, "exit 0", Ok(())),
        ] {
            let found = dir.linter(linter, body);
            assert_eq!(
                found.lint(&file, None, &Cancel::default()),
                said.map(|()| Vec::new())
                    .map_err(|said| Error::Failed(said.into())),
                "{linter:?}: {body}"
            );
        }
        let gone = Found {
            program: dir.path().join("nope"),
            ..dir.linter(Ruff, "")
        };
        let error = gone
            .lint(&file, None, &Cancel::default())
            .expect_err("no such program");
        assert!(error.to_string().contains("nope"), "{error}");
    }
}
