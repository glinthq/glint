//! `glint-extension.json`, version 1: what a Glint extension declares, and its checks.
//!
//! JSON with comments and trailing commas, as Glint's settings are. Every
//! mistake is an error with the line and column it is at ([`ReadError::Invalid`]):
//! an unknown field at any level, an id, version or range that does not
//! parse, a path that leaves the extension's folder, a download without a
//! checksum for a system it names, a language server whose download names
//! nothing, a language Glint does not know. The `glint` range is read before
//! anything else: a manifest written for a newer Glint is refused by it, with
//! the version it needs, so a field this Glint does not know is a typo and
//! never quietly ignored.

mod code;
mod grammars;

#[cfg(any(test, feature = "fuzzing"))]
pub(crate) use grammars::fuzz_grammar;
pub use grammars::{CommentTokens, GrammarContribution, GrammarError, GrammarLanguage};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use jsonc_parser::ast::{Object, ObjectProp, ObjectPropName, Value as Ast};
use jsonc_parser::common::Range;
use serde_json::Value;

pub use code::{
    Code, CommandContribution, CommandNames, ConfigurationKey, PanelAccess, PanelContribution,
    ViewAction, ViewContribution, is_panel_id, name_fits,
};
pub use glint_extension_host::{Hook, Permissions};

use super::download::System;
use crate::manifest::{IconThemeContribution, SnippetContribution, ThemeContribution};
use crate::tools::Tool;

/// The manifest's file name, at the root of an extension's folder.
pub const FILE: &str = "glint-extension.json";

/// What this Glint is, as a manifest is checked against it: its version (the
/// `glint` range) and the languages it detects (a server's `languages`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    /// Glint's version.
    pub version: semver::Version,
    /// The languages it detects: each one's LSP language id and its name
    /// (`typescriptreact`, `TypeScript JSX`).
    pub languages: Vec<(String, String)>,
}

impl Host {
    /// A Glint of `version` that detects `languages` (LSP id, name).
    pub fn new(version: semver::Version, languages: Vec<(String, String)>) -> Self {
        Self { version, languages }
    }

    /// This build of Glint, which detects `languages` (the app gives
    /// `glint_syntax`'s list).
    pub fn this_glint(languages: Vec<(String, String)>) -> Self {
        let version = semver::Version::parse(env!("CARGO_PKG_VERSION"))
            .unwrap_or_else(|_| semver::Version::new(0, 0, 0));
        Self::new(version, languages)
    }

    /// Whether Glint detects the language with LSP id `id`.
    pub fn knows(&self, id: &str) -> bool {
        self.languages.iter().any(|(known, _)| known == id)
    }

    /// The name of the language `id` (the id itself for one Glint does not
    /// know).
    pub fn language_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.languages
            .iter()
            .find(|(known, _)| known == id)
            .map_or(id, |(_, name)| name.as_str())
    }
}

/// Why a manifest is not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The manifest is wrong: where (1-based line and column) and what.
    Invalid {
        /// The line, from 1.
        line: usize,
        /// The column, from 1, in characters.
        column: usize,
        /// What is wrong: "unknown field `languageServer`".
        message: String,
    },
    /// Its `glint` range leaves this Glint out: the range, and the oldest
    /// Glint it takes when that is newer than this one.
    NeedsGlint {
        /// The range as written: `>=0.7.0`.
        range: String,
        /// The oldest version it takes, when this Glint is older.
        minimum: Option<String>,
    },
    /// Its code was built for a version of the extension API this Glint does not give yet.
    NeedsNewerGlint,
    /// A declared TextMate file failed during installation or reload.
    Grammar(glint_platform::error::Shared<GrammarError>),
    /// The manifest could not be read: why.
    Unreadable(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Invalid {
                line,
                column,
                message,
            } => write!(f, "{FILE}:{line}:{column}: {message}"),
            ReadError::NeedsGlint {
                minimum: Some(minimum),
                ..
            } => write!(f, "Needs Glint {minimum} or newer"),
            ReadError::NeedsGlint {
                range,
                minimum: None,
            } => write!(f, "Needs Glint {range}"),
            ReadError::NeedsNewerGlint => f.write_str("Needs a newer Glint"),
            ReadError::Grammar(error) => error.fmt(f),
            ReadError::Unreadable(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Grammar(error) => Some(error),
            _ => None,
        }
    }
}

/// A Glint extension's manifest, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// Its id: the folder's name, the prefix of its commands and keys.
    pub id: String,
    /// Its name, for people.
    pub name: String,
    /// Its version (semver), as written.
    pub version: String,
    /// Who publishes it.
    pub publisher: String,
    /// One line about it.
    pub description: String,
    /// Its license (an SPDX id).
    pub license: String,
    /// The `https://` address of its source.
    pub repository: String,
    /// The Glint versions it works with (a semver range), as written.
    pub glint: String,
    /// Its icon (absolute), a PNG or SVG in its folder.
    pub icon: Option<PathBuf>,
    /// Words search finds it by.
    pub keywords: Vec<String>,
    /// The Open VSX ids (lower case) whose work it does.
    pub stands_in_for: Vec<String>,
    /// The language servers it brings.
    pub language_servers: Vec<LanguageServer>,
    /// Its color themes (VS Code's shape).
    pub themes: Vec<ThemeContribution>,
    /// Its file icon themes (VS Code's shape).
    pub icon_themes: Vec<IconThemeContribution>,
    /// TextMate grammar files, including scopes used only by other grammars in this extension.
    pub grammars: Vec<GrammarContribution>,
    /// Its snippets (VS Code's shape).
    pub snippets: Vec<SnippetContribution>,
    /// The tools whose programs it gives.
    pub tools: Vec<ToolContribution>,
    /// Its formatters.
    pub formatters: Vec<FormatterContribution>,
    /// The MCP servers it gives every agent: a connector.
    pub mcp_servers: Vec<McpServerContribution>,
    /// The programs it downloads, in the order written.
    pub downloads: Vec<Download>,
    /// Its component, if it has code.
    pub code: Option<Code>,
    /// What its code may do beyond the sandbox.
    pub permissions: Permissions,
    /// The commands its code runs.
    pub commands: Vec<CommandContribution>,
    /// The files its code shows as pictures.
    pub views: Vec<ViewContribution>,
    /// Editable views by id. An entry with no actions still accepts gestures.
    pub editable_views: BTreeMap<String, Vec<ViewAction>>,
    /// Native side panels this extension contributes.
    pub panels: Vec<PanelContribution>,
    /// The settings keys its code reads.
    pub configuration: Vec<ConfigurationKey>,
}

impl Manifest {
    /// The manifest of the extension in `dir` (its `glint-extension.json`),
    /// checked against `host`.
    pub fn read(dir: &Path, host: &Host) -> Result<Self, ReadError> {
        let path = dir.join(FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| ReadError::Unreadable(format!("{}: {error}", path.display())))?;
        let mut manifest = Self::parse(dir, &text, host)?;
        manifest.read_grammars(dir)?;
        Ok(manifest)
    }

    /// The manifest `text` of an extension in `dir`, checked against `host`.
    pub fn parse(dir: &Path, text: &str, host: &Host) -> Result<Self, ReadError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let options = jsonc_parser::ParseOptions {
            allow_comments: true,
            allow_trailing_commas: true,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
            allow_bare_decimal_point_numbers: false,
            allow_non_finite_numbers: false,
            allow_extended_string_escapes: false,
        };
        let parsed =
            jsonc_parser::parse_to_ast(text, &Default::default(), &options).map_err(|error| {
                ReadError::Invalid {
                    line: error.line_display(),
                    column: error.column_display(),
                    message: error.kind().to_string(),
                }
            })?;
        let reader = Reader { text, dir, host };
        let Some(root) = parsed.value else {
            return Err(reader.error(Range::new(0, 0), "the file is empty"));
        };
        reader.manifest(&root)
    }

    /// The download named `name`.
    pub fn download(&self, name: &str) -> Option<&Download> {
        self.downloads.iter().find(|download| download.name == name)
    }

    /// Whether it is a connector: it gives MCP servers.
    pub fn is_connector(&self) -> bool {
        !self.mcp_servers.is_empty()
    }
}

/// An MCP server an extension gives: a remote address with its sign-in, or a local program by its
/// package. Its definition stays in the extension; the person's `glint.mcp.servers.<name>` only
/// changes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerContribution {
    /// Its name in Glint's list and in every agent.
    pub name: String,
    /// What it is: a remote server or a local program.
    pub run: McpRun,
    /// How a remote server is signed in to; `None`: it needs no sign-in.
    pub sign_in: Option<McpSignInSpec>,
    /// What the person gives on install, in the order written.
    pub settings: Vec<McpSetting>,
    /// Its tools, shown before it is installed.
    pub tools: Vec<McpTool>,
}

impl McpServerContribution {
    /// Whether it is reached over the network.
    pub fn is_remote(&self) -> bool {
        matches!(self.run, McpRun::Remote { .. })
    }

    /// A remote server's host: `mcp.linear.app`.
    pub fn host(&self) -> Option<&str> {
        match &self.run {
            McpRun::Remote { url, .. } => Some(host_of(url)),
            McpRun::Local { .. } => None,
        }
    }
}

/// How an MCP server of an extension is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpRun {
    /// A remote server at an `https://` address.
    Remote {
        /// The address.
        url: String,
        /// Over server-sent events (`"type": "sse"`); streamable HTTP otherwise.
        sse: bool,
    },
    /// A local program over its standard input and output.
    Local {
        /// What runs.
        program: McpProgram,
        /// Its arguments.
        args: Vec<String>,
    },
}

/// The program of a local MCP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpProgram {
    /// An npm package run by `npx` (needs Node.js): `@playwright/mcp@0.0.70`.
    Npx(String),
    /// A Python package run by `uvx` (needs uv): `mcp-server-git==2025.1.14`.
    Uvx(String),
    /// The download of this name in `downloads`.
    Download(String),
}

impl McpProgram {
    /// The package without its version (`@playwright/mcp`), or the download's name.
    pub fn package(&self) -> &str {
        match self {
            McpProgram::Npx(spec) => npm_package(spec).map_or(spec.as_str(), |(name, _)| name),
            McpProgram::Uvx(spec) => spec.split_once("==").map_or(spec.as_str(), |(n, _)| n),
            McpProgram::Download(name) => name,
        }
    }
}

/// How a remote MCP server of an extension is signed in to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpSignInSpec {
    /// The agent signs in with OAuth.
    pub oauth: bool,
    /// A token the person makes at the vendor's page, sent in a header.
    pub token: Option<McpToken>,
}

/// A token a remote MCP server takes in a header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpToken {
    /// The header: `Authorization`.
    pub header: String,
    /// Its value, with `{token}` where the token goes: `Bearer {token}`.
    pub value: String,
    /// What the vendor calls it: `Linear API key`.
    pub label: String,
    /// The vendor's page that makes one.
    pub create: String,
}

/// One thing the person gives when a connector is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpSetting {
    /// Its id.
    pub id: String,
    /// Its label in the form.
    pub label: String,
    /// Kept in the keychain, masked in the form.
    pub secret: bool,
    /// Install waits until it is filled.
    pub required: bool,
    /// What the field starts with.
    pub default: Option<String>,
    /// The environment variable of a local server it becomes.
    pub env: Option<String>,
    /// The header of a remote server it becomes.
    pub header: Option<String>,
}

/// A tool of an MCP server, as its manifest lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpTool {
    /// Its name, as the server names it.
    pub name: String,
    /// One line about it.
    pub description: String,
}

/// The host of an `https://` address: `https://mcp.linear.app/mcp` → `mcp.linear.app`.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => host,
        _ => authority,
    }
}

/// `<package>@<version>` taken apart (`@scope/name@1.0.0` too).
fn npm_package(spec: &str) -> Option<(&str, &str)> {
    let at = spec.get(1..)?.rfind('@')? + 1;
    Some((&spec[..at], &spec[at + 1..]))
}

/// A tool Glint's own code drives, whose program an extension gives:
/// `{ "id": "ruff", "download": "ruff" }`. Nothing changes in how Glint uses the tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolContribution {
    /// The tool.
    pub tool: Tool,
    /// The download in `downloads` that is its program.
    pub download: String,
}

/// A formatter an extension brings: a program that reads a file's text on its input and writes it
/// formatted on its output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatterContribution {
    /// What `editor.defaultFormatter` names it by.
    pub id: String,
    /// Its name, for people.
    pub name: String,
    /// The LSP language ids it formats.
    pub languages: Vec<String>,
    /// What runs.
    pub program: FormatterProgram,
    /// The program's arguments, with `${file}`, `${fileDirname}`,
    /// `${tabSize}` and `${insertSpaces}` (VS Code's names) to be filled.
    pub args: Vec<String>,
}

/// Where a formatter's program is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatterProgram {
    /// The download of this name in `downloads`.
    Download(String),
    /// A command's name, found as a language server's is: in the project's
    /// folders (`project`), then on `PATH`.
    Name {
        /// The command.
        name: String,
        /// Where a project installs it.
        project: Project,
    },
}

/// A language server an extension brings, or adds to one Glint knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageServer {
    /// Its id in `glint.lsp.servers.<id>`: a server Glint knows
    /// (`typescript`) is added to; a new id is a new server.
    pub id: String,
    /// Its name, for people.
    pub name: String,
    /// The LSP language ids it serves.
    pub languages: Vec<String>,
    /// Where a project or its person may have it.
    pub programs: Vec<Program>,
    /// The program to fetch when none of `programs` is found.
    pub download: Option<ServerDownload>,
    /// What it reads through `workspace/configuration`, by section: the
    /// user's settings are merged over it.
    pub settings: Option<Value>,
    /// Its `initializationOptions`: the user's are merged over them.
    pub initialization_options: Option<Value>,
    /// What its extension's code answers instead of the fields above.
    pub hooks: Vec<Hook>,
}

/// The download a language server runs when none of its programs is found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerDownload {
    /// The download's name in `downloads`.
    pub from: String,
    /// The program's arguments.
    pub args: Vec<String>,
}

/// Where a project or its person may have a server's program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Program {
    /// A command's name: in the project's folders (`project`), then on
    /// `PATH`.
    Name {
        /// The command.
        name: String,
        /// Its arguments.
        args: Vec<String>,
        /// Where a project installs it.
        project: Project,
    },
    /// A path searched from the file's folder up to the project root.
    Path {
        /// The path, relative, `/`-separated.
        path: String,
        /// Its arguments.
        args: Vec<String>,
    },
    /// A file of a package found as Node.js finds it from the project's
    /// package `from`, after following links (npm, pnpm and Yarn alike).
    Resolve {
        /// `<package>/<path in it>`, with placeholders.
        resolve: String,
        /// The project's package it is found from.
        from: String,
        /// Its arguments.
        args: Vec<String>,
    },
}

impl Program {
    /// Its arguments.
    pub fn args(&self) -> &[String] {
        match self {
            Program::Name { args, .. }
            | Program::Path { args, .. }
            | Program::Resolve { args, .. } => args,
        }
    }
}

/// Where a project installs a program it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Project {
    /// `node_modules/.bin`.
    Node,
    /// A virtualenv (`.venv`, `venv`), or `node_modules/.bin`.
    Python,
    /// Nowhere in particular: `PATH` only.
    None,
}

/// A program an extension downloads: one version, a checksum for each
/// system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// Its name in the manifest (`tsc`): its folder in the downloads.
    pub name: String,
    /// Where it comes from.
    pub source: DownloadSource,
    /// A script Node.js runs (`"runsWith": "node"`).
    pub runs_with_node: bool,
}

/// Where a download comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadSource {
    /// An npm package for each system (placeholders in its name).
    Npm {
        /// The package: `@typescript/typescript-{npm-os}-{npm-cpu}`.
        package: String,
        /// Its version, pinned.
        version: String,
        /// The program in the package (without `package/`).
        program: String,
        /// npm's `dist.integrity` (`sha512-…`) of each system's package, by
        /// system name.
        integrity: BTreeMap<String, String>,
    },
    /// A file of a GitHub release for each system.
    GitHub {
        /// The repository: `astral-sh/ruff`.
        repository: String,
        /// The release's tag.
        tag: String,
        /// Each system's file, by system name.
        assets: BTreeMap<String, Asset>,
    },
}

/// A GitHub release's file for one system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    /// The file: `ruff-aarch64-apple-darwin.tar.gz`.
    pub file: String,
    /// Its SHA-256, in hex.
    pub sha256: String,
    /// The program in it once unpacked.
    pub program: String,
}

impl Download {
    /// Its version: the npm version, or the tag without a leading `v`.
    pub fn version(&self) -> &str {
        match &self.source {
            DownloadSource::Npm { version, .. } => version,
            DownloadSource::GitHub { tag, .. } => tag.strip_prefix('v').unwrap_or(tag),
        }
    }

    /// The systems it has a build for, by name.
    pub fn systems(&self) -> Vec<&str> {
        match &self.source {
            DownloadSource::Npm { integrity, .. } => integrity.keys().map(String::as_str).collect(),
            DownloadSource::GitHub { assets, .. } => assets.keys().map(String::as_str).collect(),
        }
    }
}

/// Names Windows keeps for devices: never a folder's name.
const DEVICE_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Whether `id` is an extension's, a server's or a download's id:
/// `[a-z0-9][a-z0-9-]{1,39}`, and no device name.
pub fn is_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (2..=40).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && !DEVICE_NAMES.contains(&id)
}

/// Fields of an object, by name, after the unknown ones were refused.
type Fields<'r, 'a> = BTreeMap<&'r str, &'r ObjectProp<'a>>;

/// Walks a manifest's syntax tree, with the text for line and column.
struct Reader<'a> {
    text: &'a str,
    dir: &'a Path,
    host: &'a Host,
}

fn name_of<'r>(prop: &'r ObjectProp<'_>) -> &'r str {
    match &prop.name {
        ObjectPropName::String(lit) => lit.value.as_ref(),
        ObjectPropName::Word(lit) => lit.value,
    }
}

fn name_range(prop: &ObjectProp<'_>) -> Range {
    match &prop.name {
        ObjectPropName::String(lit) => lit.range,
        ObjectPropName::Word(lit) => lit.range,
    }
}

fn range_of(value: &Ast<'_>) -> Range {
    match value {
        Ast::StringLit(v) => v.range,
        Ast::NumberLit(v) => v.range,
        Ast::BooleanLit(v) => v.range,
        Ast::Object(v) => v.range,
        Ast::Array(v) => v.range,
        Ast::NullKeyword(v) => v.range,
    }
}

/// The tree as plain JSON (a server's settings).
fn to_json(value: &Ast<'_>) -> Value {
    match value {
        Ast::StringLit(v) => Value::String(v.value.to_string()),
        Ast::NumberLit(v) => v
            .value
            .parse::<serde_json::Number>()
            .map(Value::Number)
            .unwrap_or_else(|_| Value::String(v.value.to_string())),
        Ast::BooleanLit(v) => Value::Bool(v.value),
        Ast::NullKeyword(_) => Value::Null,
        Ast::Array(v) => Value::Array(v.elements.iter().map(to_json).collect()),
        Ast::Object(v) => Value::Object(
            v.properties
                .iter()
                .map(|prop| (name_of(prop).to_string(), to_json(&prop.value)))
                .collect(),
        ),
    }
}

impl<'a> Reader<'a> {
    /// The 1-based line and column of byte `at`.
    fn place(&self, at: usize) -> (usize, usize) {
        let at = at.min(self.text.len());
        let before = self.text.get(..at).unwrap_or(self.text);
        let line = before.matches('\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = before[start..].chars().count() + 1;
        (line, column)
    }

    fn error(&self, range: Range, message: impl Into<String>) -> ReadError {
        let (line, column) = self.place(range.start);
        ReadError::Invalid {
            line,
            column,
            message: message.into(),
        }
    }

    fn object<'r>(&self, value: &'r Ast<'a>, what: &str) -> Result<&'r Object<'a>, ReadError> {
        match value {
            Ast::Object(object) => Ok(object),
            other => Err(self.error(range_of(other), format!("{what} must be an object"))),
        }
    }

    /// The fields of `object`: an unknown or repeated one is an error.
    fn fields<'r>(
        &self,
        object: &'r Object<'a>,
        known: &[&str],
    ) -> Result<Fields<'r, 'a>, ReadError> {
        let mut fields = Fields::new();
        for prop in &object.properties {
            let name = name_of(prop);
            if !known.contains(&name) {
                return Err(self.error(name_range(prop), format!("unknown field `{name}`")));
            }
            if fields.insert(name, prop).is_some() {
                return Err(self.error(name_range(prop), format!("`{name}` is written twice")));
            }
        }
        Ok(fields)
    }

    fn required<'r>(
        &self,
        fields: &Fields<'r, 'a>,
        name: &str,
        object: &Object<'a>,
    ) -> Result<&'r ObjectProp<'a>, ReadError> {
        fields
            .get(name)
            .copied()
            .ok_or_else(|| self.error(object.range, format!("missing field `{name}`")))
    }

    fn string(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        match &prop.value {
            Ast::StringLit(lit) => Ok(lit.value.to_string()),
            other => Err(self.error(
                range_of(other),
                format!("`{}` must be a string", name_of(prop)),
            )),
        }
    }

    fn string_value(&self, value: &Ast<'a>, what: &str) -> Result<String, ReadError> {
        match value {
            Ast::StringLit(lit) => Ok(lit.value.to_string()),
            other => Err(self.error(range_of(other), format!("{what} must be a string"))),
        }
    }

    /// A string that must not be empty.
    fn text(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let value = self.string(prop)?;
        if value.trim().is_empty() {
            return Err(self.error(
                range_of(&prop.value),
                format!("`{}` is empty", name_of(prop)),
            ));
        }
        Ok(value)
    }

    fn strings(&self, prop: &ObjectProp<'a>) -> Result<Vec<String>, ReadError> {
        let name = name_of(prop);
        match &prop.value {
            Ast::Array(array) => array
                .elements
                .iter()
                .map(|item| self.string_value(item, &format!("each of `{name}`")))
                .collect(),
            other => Err(self.error(
                range_of(other),
                format!("`{name}` must be a list of strings"),
            )),
        }
    }

    fn optional_strings(
        &self,
        fields: &Fields<'_, 'a>,
        name: &str,
    ) -> Result<Vec<String>, ReadError> {
        fields
            .get(name)
            .map_or(Ok(Vec::new()), |prop| self.strings(prop))
    }

    fn list<'r>(&self, prop: &'r ObjectProp<'a>) -> Result<&'r [Ast<'a>], ReadError> {
        match &prop.value {
            Ast::Array(array) => Ok(&array.elements),
            other => Err(self.error(
                range_of(other),
                format!("`{}` must be a list", name_of(prop)),
            )),
        }
    }

    /// A path inside the extension's folder (or a download's): relative,
    /// with no `..`; `/`-separated.
    fn inner_path(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let path = self.text(prop)?;
        inside(&path).ok_or_else(|| {
            self.error(
                range_of(&prop.value),
                format!("`{path}` leaves the extension's folder"),
            )
        })
    }

    fn id(&self, prop: &ObjectProp<'a>, what: &str) -> Result<String, ReadError> {
        let id = self.string(prop)?;
        if !is_id(&id) {
            return Err(self.error(
                range_of(&prop.value),
                format!(
                    "`{id}` is not {what}: 2 to 40 lower-case letters, digits and dashes, \
                     not a name Windows keeps for devices"
                ),
            ));
        }
        Ok(id)
    }

    fn language(&self, value: &Ast<'a>) -> Result<String, ReadError> {
        let id = self.string_value(value, "a language")?;
        if !self.host.knows(&id) {
            return Err(self.error(range_of(value), format!("unknown language `{id}`")));
        }
        Ok(id)
    }

    fn manifest(&self, root: &Ast<'a>) -> Result<Manifest, ReadError> {
        let object = self.object(root, "the manifest")?;
        // The range first: a manifest for a newer Glint may use fields this
        // one does not know, and is refused for its range, not for them.
        let glint_prop = object
            .properties
            .iter()
            .find(|prop| name_of(prop) == "glint")
            .ok_or_else(|| self.error(object.range, "missing field `glint`"))?;
        let glint = self.string(glint_prop)?;
        let range = semver::VersionReq::parse(&glint).map_err(|error| {
            self.error(
                range_of(&glint_prop.value),
                format!("`{glint}` is not a range of versions: {error}"),
            )
        })?;
        if !range.matches(&self.host.version) {
            return Err(ReadError::NeedsGlint {
                minimum: minimum(&range)
                    .filter(|minimum| *minimum > self.host.version)
                    .map(|minimum| minimum.to_string()),
                range: glint,
            });
        }
        let fields = self.fields(
            object,
            &[
                "id",
                "name",
                "version",
                "publisher",
                "description",
                "license",
                "repository",
                "glint",
                "icon",
                "keywords",
                "standsInFor",
                "contributes",
                "downloads",
                "code",
                "permissions",
            ],
        )?;
        let id = self.id(self.required(&fields, "id", object)?, "an extension's id")?;
        let name = self.text(self.required(&fields, "name", object)?)?;
        let version_prop = self.required(&fields, "version", object)?;
        let version = self.string(version_prop)?;
        if let Err(error) = semver::Version::parse(&version) {
            return Err(self.error(
                range_of(&version_prop.value),
                format!("`{version}` is not a version: {error}"),
            ));
        }
        let publisher = self.text(self.required(&fields, "publisher", object)?)?;
        let description_prop = self.required(&fields, "description", object)?;
        let description = self.text(description_prop)?;
        if description.contains(['\n', '\r']) {
            return Err(self.error(
                range_of(&description_prop.value),
                "`description` is one line",
            ));
        }
        let license = self.text(self.required(&fields, "license", object)?)?;
        let repository_prop = self.required(&fields, "repository", object)?;
        let repository = self.string(repository_prop)?;
        if !repository.starts_with("https://") || repository.len() <= "https://".len() {
            return Err(self.error(
                range_of(&repository_prop.value),
                "`repository` is the https:// address of its source",
            ));
        }
        let icon = match fields.get("icon") {
            Some(prop) => {
                let path = self.inner_path(prop)?;
                let lower = path.to_ascii_lowercase();
                if !(lower.ends_with(".png") || lower.ends_with(".svg")) {
                    return Err(self.error(range_of(&prop.value), "`icon` is a PNG or SVG file"));
                }
                Some(self.file(&path))
            }
            None => None,
        };
        let keywords = self.optional_strings(&fields, "keywords")?;
        let stands_in_for = match fields.get("standsInFor") {
            Some(prop) => {
                let ids = self.strings(prop)?;
                if let Some(bad) = ids
                    .iter()
                    .find(|id| id.to_lowercase() != **id || !id.contains('.'))
                {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!("`{bad}` is not an Open VSX id in lower case (publisher.name)"),
                    ));
                }
                ids
            }
            None => Vec::new(),
        };
        let downloads = match fields.get("downloads") {
            Some(prop) => self.downloads(prop)?,
            None => Vec::new(),
        };
        let code = fields.get("code").map(|prop| self.code(prop)).transpose()?;
        let permissions = match fields.get("permissions") {
            Some(prop) => {
                self.needs_code(code.as_ref(), prop)?;
                self.permissions(prop)?
            }
            None => Permissions::default(),
        };
        let mut manifest = Manifest {
            id,
            name,
            version,
            publisher,
            description,
            license,
            repository,
            glint,
            icon,
            keywords,
            stands_in_for,
            language_servers: Vec::new(),
            themes: Vec::new(),
            icon_themes: Vec::new(),
            grammars: Vec::new(),
            snippets: Vec::new(),
            tools: Vec::new(),
            formatters: Vec::new(),
            mcp_servers: Vec::new(),
            downloads,
            code,
            permissions,
            commands: Vec::new(),
            views: Vec::new(),
            editable_views: BTreeMap::new(),
            panels: Vec::new(),
            configuration: Vec::new(),
        };
        if let Some(prop) = fields.get("contributes") {
            self.contributes(prop, &mut manifest)?;
        }
        Ok(manifest)
    }

    fn file(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(self.dir.to_path_buf(), |path, part| path.join(part))
    }

    fn contributes(&self, prop: &ObjectProp<'a>, manifest: &mut Manifest) -> Result<(), ReadError> {
        let object = self.object(&prop.value, "`contributes`")?;
        let fields = self.fields(
            object,
            &[
                "languageServers",
                "themes",
                "iconThemes",
                "grammars",
                "snippets",
                "tools",
                "formatters",
                "mcpServers",
                "commands",
                "views",
                "panels",
                "configuration",
            ],
        )?;
        if let Some(prop) = fields.get("grammars") {
            manifest.grammars = self.grammars(prop)?;
        }
        if let Some(prop) = fields.get("languageServers") {
            for item in self.list(prop)? {
                let server =
                    self.language_server(item, &manifest.downloads, manifest.code.as_ref())?;
                manifest.language_servers.push(server);
            }
        }
        if let Some(prop) = fields.get("themes") {
            for item in self.list(prop)? {
                let object = self.object(item, "a theme")?;
                let fields = self.fields(object, &["id", "label", "uiTheme", "path"])?;
                let path = self.inner_path(self.required(&fields, "path", object)?)?;
                let ui_prop = self.required(&fields, "uiTheme", object)?;
                let ui_theme = self.string(ui_prop)?;
                if !["vs", "vs-dark", "hc-black", "hc-light"].contains(&ui_theme.as_str()) {
                    return Err(self.error(
                        range_of(&ui_prop.value),
                        format!("`{ui_theme}` is not vs, vs-dark, hc-black or hc-light"),
                    ));
                }
                let label = match (fields.get("label"), fields.get("id")) {
                    (Some(label), _) => self.text(label)?,
                    (None, Some(id)) => self.text(id)?,
                    (None, None) => {
                        return Err(self.error(object.range, "missing field `label`"));
                    }
                };
                manifest.themes.push(ThemeContribution {
                    label,
                    ui_theme,
                    path: self.file(&path),
                });
            }
        }
        if let Some(prop) = fields.get("iconThemes") {
            for item in self.list(prop)? {
                let object = self.object(item, "an icon theme")?;
                let fields = self.fields(object, &["id", "label", "path"])?;
                let id = self.text(self.required(&fields, "id", object)?)?;
                let path = self.inner_path(self.required(&fields, "path", object)?)?;
                let label = match fields.get("label") {
                    Some(label) => self.text(label)?,
                    None => id.clone(),
                };
                manifest.icon_themes.push(IconThemeContribution {
                    id,
                    label,
                    path: self.file(&path),
                });
            }
        }
        if let Some(prop) = fields.get("snippets") {
            for item in self.list(prop)? {
                let object = self.object(item, "a snippets file")?;
                let fields = self.fields(object, &["language", "path"])?;
                let path = self.inner_path(self.required(&fields, "path", object)?)?;
                let language = match fields.get("language") {
                    Some(language) => Some(self.language(&language.value)?),
                    None => None,
                };
                manifest.snippets.push(SnippetContribution {
                    language,
                    path: self.file(&path),
                });
            }
        }
        if let Some(prop) = fields.get("tools") {
            for item in self.list(prop)? {
                let tool = self.tool(item, &manifest.downloads)?;
                if manifest.tools.iter().any(|known| known.tool == tool.tool) {
                    return Err(self.error(
                        range_of(item),
                        format!("`{}` is written twice", tool.tool.id()),
                    ));
                }
                manifest.tools.push(tool);
            }
        }
        if let Some(prop) = fields.get("formatters") {
            for item in self.list(prop)? {
                let formatter = self.formatter(item, &manifest.downloads)?;
                if manifest.formatters.iter().any(|f| f.id == formatter.id) {
                    return Err(self.error(
                        range_of(item),
                        format!("`{}` is written twice", formatter.id),
                    ));
                }
                manifest.formatters.push(formatter);
            }
        }
        if let Some(prop) = fields.get("mcpServers") {
            for item in self.list(prop)? {
                let server = self.mcp_server(item, &manifest.downloads)?;
                if manifest.mcp_servers.iter().any(|s| s.name == server.name) {
                    return Err(self.error(
                        range_of(item),
                        format!("`{}` is written twice", server.name),
                    ));
                }
                manifest.mcp_servers.push(server);
            }
        }
        if let Some(prop) = fields.get("commands") {
            self.needs_code(manifest.code.as_ref(), prop)?;
            for item in self.list(prop)? {
                let command = self.command(item, &manifest.id)?;
                if manifest.commands.iter().any(|c| c.id == command.id) {
                    return Err(
                        self.error(range_of(item), format!("`{}` is written twice", command.id))
                    );
                }
                manifest.commands.push(command);
            }
        }
        if let Some(prop) = fields.get("views") {
            self.needs_drawing(manifest.code.as_ref(), prop)?;
            for item in self.list(prop)? {
                let (view, actions) = self.view(item, manifest)?;
                if manifest.views.iter().any(|known| known.id == view.id)
                    || manifest.has_view_action(&view.id)
                {
                    return Err(
                        self.error(range_of(item), format!("`{}` is written twice", view.id))
                    );
                }
                if let Some(actions) = actions {
                    manifest.editable_views.insert(view.id.clone(), actions);
                }
                manifest.views.push(view);
            }
        }
        if let Some(prop) = fields.get("panels") {
            self.needs_code(manifest.code.as_ref(), prop)?;
            if manifest.code.as_ref().is_some_and(|c| {
                glint_extension_host::Api::parse(&c.api) == Ok(glint_extension_host::Api::V0_1)
            }) {
                return Err(self.error(name_range(prop), "`panels` require extension API 0.2"));
            }
            let items = self.list(prop)?;
            if !(1..=8).contains(&items.len()) {
                return Err(self.error(
                    range_of(&prop.value),
                    "declare between one and eight panels",
                ));
            }
            for item in items {
                let panel = self.panel(item, &manifest.id)?;
                if manifest
                    .commands
                    .iter()
                    .any(|command| command.id == panel.id)
                    || manifest.has_view_action(&panel.id)
                    || manifest.views.iter().any(|view| view.id == panel.id)
                    || manifest.panels.iter().any(|known| known.id == panel.id)
                {
                    return Err(
                        self.error(range_of(item), format!("`{}` is written twice", panel.id))
                    );
                }
                manifest.panels.push(panel);
            }
        }
        if let Some(prop) = fields.get("configuration") {
            self.needs_code(manifest.code.as_ref(), prop)?;
            manifest.configuration = self.configuration(prop, &manifest.id)?;
        }
        Ok(())
    }

    /// Refuses `${` in any text of `value`: a connector never names the person's
    /// environment or secrets; the only variables of its server are those Glint writes
    /// from its `settings`.
    fn no_variables(&self, value: &Ast<'a>) -> Result<(), ReadError> {
        match value {
            Ast::StringLit(lit) if lit.value.contains("${") => Err(self.error(
                lit.range,
                "an MCP server's text has no `${…}`: a connector cannot name your \
                 environment or secrets",
            )),
            Ast::Array(array) => array
                .elements
                .iter()
                .try_for_each(|item| self.no_variables(item)),
            Ast::Object(object) => object
                .properties
                .iter()
                .try_for_each(|prop| self.no_variables(&prop.value)),
            _ => Ok(()),
        }
    }

    fn mcp_server(
        &self,
        value: &Ast<'a>,
        downloads: &[Download],
    ) -> Result<McpServerContribution, ReadError> {
        let object = self.object(value, "an MCP server")?;
        self.no_variables(value)?;
        let fields = self.fields(
            object,
            &["name", "remote", "local", "signIn", "settings", "tools"],
        )?;
        let name = self.id(
            self.required(&fields, "name", object)?,
            "an MCP server's name",
        )?;
        let run = match (fields.get("remote"), fields.get("local")) {
            (Some(_), Some(local)) => {
                return Err(self.error(
                    name_range(local),
                    "an MCP server is `remote` or `local`, not both",
                ));
            }
            (None, None) => {
                return Err(self.error(
                    object.range,
                    "an MCP server is { \"remote\" } or { \"local\" }",
                ));
            }
            (Some(remote), None) => self.mcp_remote(remote)?,
            (None, Some(local)) => self.mcp_local(local, downloads)?,
        };
        let remote = matches!(run, McpRun::Remote { .. });
        let sign_in = match fields.get("signIn") {
            Some(prop) if !remote => {
                return Err(self.error(
                    name_range(prop),
                    "`signIn` is for a remote server; a local one runs as you",
                ));
            }
            Some(prop) => Some(self.mcp_sign_in(prop)?),
            None => None,
        };
        let mut settings: Vec<McpSetting> = Vec::new();
        if let Some(prop) = fields.get("settings") {
            for item in self.list(prop)? {
                let setting = self.mcp_setting(item, remote)?;
                if settings.iter().any(|known| known.id == setting.id) {
                    return Err(
                        self.error(range_of(item), format!("`{}` is written twice", setting.id))
                    );
                }
                settings.push(setting);
            }
        }
        let mut tools = Vec::new();
        if let Some(prop) = fields.get("tools") {
            for item in self.list(prop)? {
                let object = self.object(item, "a tool")?;
                let fields = self.fields(object, &["name", "description"])?;
                let name = self.text(self.required(&fields, "name", object)?)?;
                let description_prop = self.required(&fields, "description", object)?;
                let description = self.text(description_prop)?;
                if description.contains(['\n', '\r']) {
                    return Err(self.error(
                        range_of(&description_prop.value),
                        "a tool's `description` is one line",
                    ));
                }
                tools.push(McpTool { name, description });
            }
        }
        Ok(McpServerContribution {
            name,
            run,
            sign_in,
            settings,
            tools,
        })
    }

    /// An `https://` address with a host.
    fn https(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let url = self.string(prop)?;
        let ok = url
            .strip_prefix("https://")
            .is_some_and(|rest| !host_of(rest).is_empty() && !rest.contains(char::is_whitespace));
        if !ok {
            return Err(self.error(
                range_of(&prop.value),
                format!("`{url}` is not an https:// address"),
            ));
        }
        Ok(url)
    }

    fn mcp_remote(&self, prop: &ObjectProp<'a>) -> Result<McpRun, ReadError> {
        let object = self.object(&prop.value, "`remote`")?;
        let fields = self.fields(object, &["url", "type"])?;
        let url = self.https(self.required(&fields, "url", object)?)?;
        let sse = match fields.get("type") {
            None => false,
            Some(prop) => match self.string(prop)?.as_str() {
                "http" => false,
                "sse" => true,
                other => {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!("`{other}` is not http or sse"),
                    ));
                }
            },
        };
        Ok(McpRun::Remote { url, sse })
    }

    fn mcp_local(
        &self,
        prop: &ObjectProp<'a>,
        downloads: &[Download],
    ) -> Result<McpRun, ReadError> {
        let object = self.object(&prop.value, "`local`")?;
        let fields = self.fields(object, &["npx", "uvx", "from", "args"])?;
        let given: Vec<&str> = ["npx", "uvx", "from"]
            .into_iter()
            .filter(|name| fields.contains_key(name))
            .collect();
        if given.len() != 1 {
            return Err(self.error(
                object.range,
                "a local server is one of { \"npx\" }, { \"uvx\" } and { \"from\" }",
            ));
        }
        let program = match given[0] {
            "npx" => {
                let prop = self.required(&fields, "npx", object)?;
                let spec = self.text(prop)?;
                let pinned = npm_package(&spec).is_some_and(|(name, version)| {
                    is_npm_name(name)
                        && !name.contains(['{', '}'])
                        && semver::Version::parse(version).is_ok()
                });
                if !pinned {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!(
                            "`{spec}` is not a package at an exact version \
                             (<package>@1.2.3; no ranges, no `latest`)"
                        ),
                    ));
                }
                McpProgram::Npx(spec)
            }
            "uvx" => {
                let prop = self.required(&fields, "uvx", object)?;
                let spec = self.text(prop)?;
                let pinned = spec.split_once("==").is_some_and(|(name, version)| {
                    is_python_name(name) && is_exact_python_version(version)
                });
                if !pinned {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!(
                            "`{spec}` is not a package at an exact version \
                             (<package>==1.2.3; no ranges)"
                        ),
                    ));
                }
                McpProgram::Uvx(spec)
            }
            _ => {
                let prop = self.required(&fields, "from", object)?;
                McpProgram::Download(self.download_name(prop, downloads)?)
            }
        };
        let args = self.optional_strings(&fields, "args")?;
        Ok(McpRun::Local { program, args })
    }

    fn mcp_sign_in(&self, prop: &ObjectProp<'a>) -> Result<McpSignInSpec, ReadError> {
        let object = self.object(&prop.value, "`signIn`")?;
        let fields = self.fields(object, &["oauth", "token"])?;
        let oauth = match fields.get("oauth") {
            None => false,
            Some(prop) => match &prop.value {
                Ast::BooleanLit(lit) => lit.value,
                other => return Err(self.error(range_of(other), "`oauth` is true or false")),
            },
        };
        let token = match fields.get("token") {
            None => None,
            Some(prop) => {
                let object = self.object(&prop.value, "`token`")?;
                let fields = self.fields(object, &["header", "value", "label", "create"])?;
                let header = self.header_name(self.required(&fields, "header", object)?)?;
                let value_prop = self.required(&fields, "value", object)?;
                let value = self.text(value_prop)?;
                if !value.contains("{token}") {
                    return Err(self.error(
                        range_of(&value_prop.value),
                        "`value` says where the token goes: `{token}`",
                    ));
                }
                let label = self.text(self.required(&fields, "label", object)?)?;
                let create = self.https(self.required(&fields, "create", object)?)?;
                Some(McpToken {
                    header,
                    value,
                    label,
                    create,
                })
            }
        };
        if !oauth && token.is_none() {
            return Err(self.error(
                object.range,
                "`signIn` names no way to sign in: `oauth`, `token` or both",
            ));
        }
        Ok(McpSignInSpec { oauth, token })
    }

    /// A header's name: letters, digits and dashes.
    fn header_name(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let header = self.text(prop)?;
        if !header
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(self.error(
                range_of(&prop.value),
                format!("`{header}` is not a header's name"),
            ));
        }
        Ok(header)
    }

    fn mcp_setting(&self, value: &Ast<'a>, remote: bool) -> Result<McpSetting, ReadError> {
        let object = self.object(value, "a setting")?;
        let fields = self.fields(
            object,
            &[
                "id", "label", "secret", "required", "default", "env", "header",
            ],
        )?;
        let id = self.id(self.required(&fields, "id", object)?, "a setting's id")?;
        let label = self.text(self.required(&fields, "label", object)?)?;
        let flag = |name: &str| -> Result<bool, ReadError> {
            match fields.get(name) {
                None => Ok(false),
                Some(prop) => match &prop.value {
                    Ast::BooleanLit(lit) => Ok(lit.value),
                    other => Err(self.error(range_of(other), format!("`{name}` is true or false"))),
                },
            }
        };
        let secret = flag("secret")?;
        let required = flag("required")?;
        let default = fields.get("default").map(|p| self.string(p)).transpose()?;
        if secret && let Some(prop) = fields.get("default") {
            return Err(self.error(name_range(prop), "a secret setting has no `default`"));
        }
        let (env, header) = if remote {
            if let Some(prop) = fields.get("env") {
                return Err(self.error(
                    name_range(prop),
                    "a remote server's setting is a `header`, not an `env`",
                ));
            }
            let header = self.header_name(self.required(&fields, "header", object)?)?;
            (None, Some(header))
        } else {
            if let Some(prop) = fields.get("header") {
                return Err(self.error(
                    name_range(prop),
                    "a local server's setting is an `env`, not a `header`",
                ));
            }
            let prop = self.required(&fields, "env", object)?;
            let env = self.text(prop)?;
            let plain = env
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !plain {
                return Err(self.error(
                    range_of(&prop.value),
                    format!("`{env}` is not an environment variable's name"),
                ));
            }
            (Some(env), None)
        };
        Ok(McpSetting {
            id,
            label,
            secret,
            required,
            default,
            env,
            header,
        })
    }

    /// `from`, which must name a download.
    fn download_name(
        &self,
        prop: &ObjectProp<'a>,
        downloads: &[Download],
    ) -> Result<String, ReadError> {
        let name = self.string(prop)?;
        if !downloads.iter().any(|download| download.name == name) {
            return Err(self.error(
                range_of(&prop.value),
                format!("`{name}` names no download in `downloads`"),
            ));
        }
        Ok(name)
    }

    fn tool(&self, value: &Ast<'a>, downloads: &[Download]) -> Result<ToolContribution, ReadError> {
        let object = self.object(value, "a tool")?;
        let fields = self.fields(object, &["id", "download"])?;
        let id_prop = self.required(&fields, "id", object)?;
        let id = self.string(id_prop)?;
        let Some(tool) = Tool::from_id(&id) else {
            return Err(self.error(
                range_of(&id_prop.value),
                format!("Glint has no tool named `{id}`"),
            ));
        };
        let download =
            self.download_name(self.required(&fields, "download", object)?, downloads)?;
        Ok(ToolContribution { tool, download })
    }

    fn formatter(
        &self,
        value: &Ast<'a>,
        downloads: &[Download],
    ) -> Result<FormatterContribution, ReadError> {
        let object = self.object(value, "a formatter")?;
        let fields = self.fields(object, &["id", "name", "languages", "program", "args"])?;
        let id = self.id(self.required(&fields, "id", object)?, "a formatter's id")?;
        let name = self.text(self.required(&fields, "name", object)?)?;
        let languages = self.languages(self.required(&fields, "languages", object)?)?;
        let program_prop = self.required(&fields, "program", object)?;
        let program = self.formatter_program(&program_prop.value, downloads)?;
        let args = self.optional_strings(&fields, "args")?;
        Ok(FormatterContribution {
            id,
            name,
            languages,
            program,
            args,
        })
    }

    fn formatter_program(
        &self,
        value: &Ast<'a>,
        downloads: &[Download],
    ) -> Result<FormatterProgram, ReadError> {
        let object = self.object(value, "`program`")?;
        let fields = self.fields(object, &["download", "name", "project"])?;
        if fields.contains_key("name") {
            if let Some(prop) = fields.get("download") {
                return Err(self.error(name_range(prop), "`download` does not go with `name`"));
            }
            let name = self.command_name(self.required(&fields, "name", object)?)?;
            let project = self.project(&fields)?;
            return Ok(FormatterProgram::Name { name, project });
        }
        if let Some(prop) = fields.get("project") {
            return Err(self.error(name_range(prop), "`project` goes with `name`"));
        }
        match fields.get("download") {
            Some(prop) => Ok(FormatterProgram::Download(
                self.download_name(prop, downloads)?,
            )),
            None => Err(self.error(
                object.range,
                "a formatter's program is { \"download\" } or { \"name\" }",
            )),
        }
    }

    /// The languages of `prop`, at least one, each one Glint knows.
    fn languages(&self, prop: &ObjectProp<'a>) -> Result<Vec<String>, ReadError> {
        let languages = self
            .list(prop)?
            .iter()
            .map(|item| self.language(item))
            .collect::<Result<Vec<_>, _>>()?;
        if languages.is_empty() {
            return Err(self.error(range_of(&prop.value), "`languages` names no language"));
        }
        Ok(languages)
    }

    /// A command's name, not a path.
    fn command_name(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let name = self.text(prop)?;
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(self.error(
                range_of(&prop.value),
                format!("`{name}` is a command's name, not a path"),
            ));
        }
        Ok(name)
    }

    /// `project`: node, python or none (the default).
    fn project(&self, fields: &Fields<'_, 'a>) -> Result<Project, ReadError> {
        let Some(prop) = fields.get("project") else {
            return Ok(Project::None);
        };
        match self.string(prop)?.as_str() {
            "node" => Ok(Project::Node),
            "python" => Ok(Project::Python),
            "none" => Ok(Project::None),
            other => Err(self.error(
                range_of(&prop.value),
                format!("`{other}` is not node, python or none"),
            )),
        }
    }

    fn language_server(
        &self,
        value: &Ast<'a>,
        downloads: &[Download],
        code: Option<&Code>,
    ) -> Result<LanguageServer, ReadError> {
        let object = self.object(value, "a language server")?;
        let fields = self.fields(
            object,
            &[
                "id",
                "name",
                "languages",
                "programs",
                "download",
                "settings",
                "initializationOptions",
                "hooks",
            ],
        )?;
        let hooks = match fields.get("hooks") {
            Some(prop) => {
                self.needs_code(code, prop)?;
                self.hooks(prop)?
            }
            None => Vec::new(),
        };
        // A hook answers instead of the field, so the two together are a mistake.
        for (hook, field) in [
            (Hook::Command, "programs"),
            (Hook::Command, "download"),
            (Hook::InitializationOptions, "initializationOptions"),
            (Hook::WorkspaceConfiguration, "settings"),
        ] {
            if hooks.contains(&hook)
                && let Some(prop) = fields.get(field)
            {
                return Err(self.error(
                    name_range(prop),
                    format!("the `{}` hook gives this, not `{field}`", hook.name()),
                ));
            }
        }
        let id = self.id(self.required(&fields, "id", object)?, "a server's id")?;
        let name = self.text(self.required(&fields, "name", object)?)?;
        let languages = self.languages(self.required(&fields, "languages", object)?)?;
        let mut programs = Vec::new();
        if let Some(prop) = fields.get("programs") {
            for item in self.list(prop)? {
                programs.push(self.program(item)?);
            }
        }
        let download = match fields.get("download") {
            Some(prop) => {
                let object = self.object(&prop.value, "`download`")?;
                let fields = self.fields(object, &["from", "args"])?;
                let from =
                    self.download_name(self.required(&fields, "from", object)?, downloads)?;
                Some(ServerDownload {
                    from,
                    args: self.optional_strings(&fields, "args")?,
                })
            }
            None => None,
        };
        let settings = match fields.get("settings") {
            Some(prop) => {
                self.object(&prop.value, "`settings`")?;
                Some(to_json(&prop.value))
            }
            None => None,
        };
        let initialization_options = fields
            .get("initializationOptions")
            .map(|prop| to_json(&prop.value));
        Ok(LanguageServer {
            id,
            name,
            languages,
            programs,
            download,
            settings,
            initialization_options,
            hooks,
        })
    }

    fn program(&self, value: &Ast<'a>) -> Result<Program, ReadError> {
        let object = self.object(value, "a program")?;
        let fields = self.fields(
            object,
            &["name", "project", "path", "resolve", "from", "args"],
        )?;
        let args = self.optional_strings(&fields, "args")?;
        let has = |name: &str| fields.contains_key(name);
        if has("name") {
            for other in ["path", "resolve", "from"] {
                if let Some(prop) = fields.get(other) {
                    return Err(self.error(
                        name_range(prop),
                        format!("`{other}` does not go with `name`"),
                    ));
                }
            }
            let name = self.command_name(self.required(&fields, "name", object)?)?;
            let project = self.project(&fields)?;
            return Ok(Program::Name {
                name,
                args,
                project,
            });
        }
        if let Some(prop) = fields.get("project") {
            return Err(self.error(name_range(prop), "`project` goes with `name`"));
        }
        if has("path") {
            for other in ["resolve", "from"] {
                if let Some(prop) = fields.get(other) {
                    return Err(self.error(
                        name_range(prop),
                        format!("`{other}` does not go with `path`"),
                    ));
                }
            }
            let path = self.inner_path(self.required(&fields, "path", object)?)?;
            return Ok(Program::Path { path, args });
        }
        if has("resolve") {
            let resolve_prop = self.required(&fields, "resolve", object)?;
            let resolve = self.inner_path(resolve_prop)?;
            let parts = if resolve.starts_with('@') { 3 } else { 2 };
            if resolve.split('/').count() < parts {
                return Err(self.error(
                    range_of(&resolve_prop.value),
                    format!("`{resolve}` is <package>/<path in it>"),
                ));
            }
            let from_prop = self.required(&fields, "from", object)?;
            let from = self.text(from_prop)?;
            if inside(&from).is_none() {
                return Err(self.error(
                    range_of(&from_prop.value),
                    format!("`{from}` is not a package's name"),
                ));
            }
            return Ok(Program::Resolve {
                resolve,
                from,
                args,
            });
        }
        Err(self.error(
            object.range,
            "a program is { \"name\" }, { \"path\" } or { \"resolve\", \"from\" }",
        ))
    }

    fn downloads(&self, prop: &ObjectProp<'a>) -> Result<Vec<Download>, ReadError> {
        let object = self.object(&prop.value, "`downloads`")?;
        let mut downloads = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for entry in &object.properties {
            let name = name_of(entry).to_string();
            if !is_id(&name) {
                return Err(self.error(
                    name_range(entry),
                    format!(
                        "`{name}` is not a download's name: 2 to 40 lower-case letters, digits \
                         and dashes"
                    ),
                ));
            }
            if !seen.insert(name.clone()) {
                return Err(self.error(name_range(entry), format!("`{name}` is written twice")));
            }
            downloads.push(self.download(name, entry)?);
        }
        Ok(downloads)
    }

    fn system_key(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let name = name_of(prop);
        if System::named(name).is_none() {
            let all: Vec<&str> = System::ALL.iter().map(|system| system.name()).collect();
            return Err(self.error(
                name_range(prop),
                format!(
                    "unknown system `{name}`; the systems are {}",
                    all.join(", ")
                ),
            ));
        }
        Ok(name.to_string())
    }

    fn download(&self, name: String, entry: &ObjectProp<'a>) -> Result<Download, ReadError> {
        let object = self.object(&entry.value, "a download")?;
        let npm = object.properties.iter().any(|prop| name_of(prop) == "npm");
        let fields = if npm {
            self.fields(
                object,
                &["npm", "version", "program", "integrity", "runsWith"],
            )?
        } else {
            self.fields(object, &["github", "tag", "assets", "runsWith"])?
        };
        let runs_with_node = match fields.get("runsWith") {
            Some(prop) => match self.string(prop)?.as_str() {
                "node" => true,
                other => {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!("`{other}` is not a runtime Glint knows (node)"),
                    ));
                }
            },
            None => false,
        };
        let source = if npm {
            let package_prop = self.required(&fields, "npm", object)?;
            let package = self.text(package_prop)?;
            if !is_npm_name(&package) {
                return Err(self.error(
                    range_of(&package_prop.value),
                    format!("`{package}` is not an npm package's name"),
                ));
            }
            let version_prop = self.required(&fields, "version", object)?;
            let version = self.text(version_prop)?;
            if semver::Version::parse(&version).is_err() {
                return Err(self.error(
                    range_of(&version_prop.value),
                    format!("`{version}` is not a version (npm versions are pinned)"),
                ));
            }
            let program = self.inner_path(self.required(&fields, "program", object)?)?;
            let integrity_prop = self.required(&fields, "integrity", object)?;
            let integrity_object = self.object(&integrity_prop.value, "`integrity`")?;
            let mut integrity = BTreeMap::new();
            for prop in &integrity_object.properties {
                let system = self.system_key(prop)?;
                let value = self.string(prop)?;
                if !is_sha512_integrity(&value) {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!("the checksum of {system} is not npm's SHA-512 (sha512-…)"),
                    ));
                }
                if integrity.insert(system.clone(), value).is_some() {
                    return Err(
                        self.error(name_range(prop), format!("`{system}` is written twice"))
                    );
                }
            }
            if integrity.is_empty() {
                return Err(self.error(
                    integrity_object.range,
                    format!("`{name}` names no system with its checksum"),
                ));
            }
            DownloadSource::Npm {
                package,
                version,
                program,
                integrity,
            }
        } else {
            let repository_prop = self.required(&fields, "github", object)?;
            let repository = self.text(repository_prop)?;
            let mut parts = repository.split('/');
            let plain = |part: Option<&str>| {
                part.is_some_and(|part| {
                    !part.is_empty()
                        && !part.starts_with('.')
                        && part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                })
            };
            if !(plain(parts.next()) && plain(parts.next()) && parts.next().is_none()) {
                return Err(self.error(
                    range_of(&repository_prop.value),
                    format!("`{repository}` is not a GitHub repository (owner/name)"),
                ));
            }
            let tag_prop = self.required(&fields, "tag", object)?;
            let tag = self.text(tag_prop)?;
            if !is_plain_name(&tag) {
                return Err(self.error(
                    range_of(&tag_prop.value),
                    format!("`{tag}` is not a release's tag"),
                ));
            }
            let assets_prop = self.required(&fields, "assets", object)?;
            let assets_object = self.object(&assets_prop.value, "`assets`")?;
            let mut assets = BTreeMap::new();
            for prop in &assets_object.properties {
                let system = self.system_key(prop)?;
                let asset_object = self.object(&prop.value, "an asset")?;
                let asset_fields = self.fields(asset_object, &["file", "sha256", "program"])?;
                let file_prop = self.required(&asset_fields, "file", asset_object)?;
                let file = self.text(file_prop)?;
                if !is_plain_name(&file) {
                    return Err(self.error(
                        range_of(&file_prop.value),
                        format!("`{file}` is not a file's name"),
                    ));
                }
                let sha_prop = self.required(&asset_fields, "sha256", asset_object)?;
                let sha256 = self.string(sha_prop)?.to_ascii_lowercase();
                if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Err(self.error(
                        range_of(&sha_prop.value),
                        format!("the checksum of {system} is not a SHA-256 in hex"),
                    ));
                }
                let program =
                    self.inner_path(self.required(&asset_fields, "program", asset_object)?)?;
                if assets
                    .insert(
                        system.clone(),
                        Asset {
                            file,
                            sha256,
                            program,
                        },
                    )
                    .is_some()
                {
                    return Err(
                        self.error(name_range(prop), format!("`{system}` is written twice"))
                    );
                }
            }
            if assets.is_empty() {
                return Err(self.error(
                    assets_object.range,
                    format!("`{name}` names no system with its file and checksum"),
                ));
            }
            DownloadSource::GitHub {
                repository,
                tag,
                assets,
            }
        };
        Ok(Download {
            name,
            source,
            runs_with_node,
        })
    }
}

/// `path` as a `/`-separated path inside its folder (`./a/b` → `a/b`);
/// `None` for one that leaves it (`..`, absolute, a drive).
pub(crate) fn inside(path: &str) -> Option<String> {
    crate::tools::clean_relative(path)
}

/// A version, tag or file name with nothing that would make it a path.
pub(crate) fn is_plain_name(name: &str) -> bool {
    crate::tools::is_plain_name(name)
}

/// Whether `name` is an npm package's name, placeholders allowed: `name` or
/// `@scope/name`.
fn is_npm_name(name: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.~{}".contains(c))
    };
    match name.strip_prefix('@') {
        Some(scoped) => match scoped.split_once('/') {
            Some((scope, package)) => plain(scope) && plain(package),
            None => false,
        },
        None => plain(name),
    }
}

/// Whether `name` is a Python package's name (PEP 508's).
fn is_python_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphanumeric()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(b))
}

/// Whether `version` is one exact Python version (`2025.1.14`, `1.0.0rc1`): digits first,
/// and nothing a range or a wildcard is written with.
fn is_exact_python_version(version: &str) -> bool {
    version.chars().next().is_some_and(|c| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '+' || c == '-')
}

/// Whether `integrity` is npm's SHA-512: `sha512-` and 64 bytes in base64.
fn is_sha512_integrity(integrity: &str) -> bool {
    integrity
        .strip_prefix("sha512-")
        .and_then(|encoded| {
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .ok()
        })
        .is_some_and(|digest| digest.len() == 64)
}

/// The oldest version `range` takes, when it says one.
pub fn minimum(range: &semver::VersionReq) -> Option<semver::Version> {
    use semver::Op;
    range
        .comparators
        .iter()
        .filter_map(|comparator| {
            let version = semver::Version::new(
                comparator.major,
                comparator.minor.unwrap_or(0),
                comparator.patch.unwrap_or(0),
            );
            match comparator.op {
                Op::Exact | Op::GreaterEq | Op::Tilde | Op::Caret | Op::Wildcard => Some(version),
                Op::Greater => Some(match (comparator.minor, comparator.patch) {
                    (Some(_), Some(patch)) => semver::Version::new(
                        comparator.major,
                        comparator.minor.unwrap_or(0),
                        patch + 1,
                    ),
                    (Some(minor), None) => semver::Version::new(comparator.major, minor + 1, 0),
                    _ => semver::Version::new(comparator.major + 1, 0, 0),
                }),
                _ => None,
            }
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glint::test_host;

    const EVERY_FIELD: &str = r#"{
  // every field there is
  "id": "everything",
  "name": "Everything",
  "version": "1.2.3",
  "publisher": "glint",
  "description": "Every field a manifest has.",
  "license": "MIT",
  "repository": "https://github.com/glinthq/extensions",
  "glint": ">=0.5.0",
  "icon": "./images/icon.png",
  "keywords": ["all", "fields"],
  "standsInFor": ["someone.everything"],
  "contributes": {
    "languageServers": [
      {
        "id": "everything-ls",
        "name": "Everything",
        "languages": ["markdown", "rust"],
        "programs": [
          { "name": "everything-ls", "args": ["--stdio"], "project": "node" },
          { "path": "tools/everything-ls", "args": ["serve"] },
          { "resolve": "@everything/ls-{npm-os}-{npm-cpu}/bin/ls", "from": "everything", "args": [] },
        ],
        "download": { "from": "ls", "args": ["--stdio"] },
        "settings": { "everything": { "on": true, "level": 2 } },
        "initializationOptions": { "hostInfo": "glint" }
      }
    ],
    "themes": [
      { "label": "Every Dark", "uiTheme": "vs-dark", "path": "./themes/dark.json" },
      { "id": "Every Light", "uiTheme": "vs", "path": "themes/light.json" }
    ],
    "iconThemes": [{ "id": "every-icons", "label": "Every Icons", "path": "icons/theme.json" }],
    "snippets": [{ "language": "rust", "path": "snippets/rust.json" }, { "path": "snippets/all.code-snippets" }]
  },
  "downloads": {
    "ls": {
      "npm": "@everything/ls-{npm-os}-{npm-cpu}",
      "version": "2.0.0",
      "program": "bin/ls",
      "runsWith": "node",
      "integrity": {
        "macos-aarch64": "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA=="
      }
    },
    "tool": {
      "github": "someone/tool",
      "tag": "v0.17.6",
      "assets": {
        "windows-x86_64": { "file": "tool-x86_64-pc-windows-msvc.zip", "sha256": "0000000000000000000000000000000000000000000000000000000000000000", "program": "tool.exe" }
      }
    }
  }
}"#;

    /// Every field of the format reads into its types.
    #[test]
    fn reads_every_field() {
        let dir = Path::new("/ext/everything");
        let manifest = Manifest::parse(dir, EVERY_FIELD, &test_host()).expect("reads");
        assert_eq!(manifest.id, "everything");
        assert_eq!(manifest.name, "Everything");
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.publisher, "glint");
        assert_eq!(manifest.description, "Every field a manifest has.");
        assert_eq!(manifest.license, "MIT");
        assert_eq!(manifest.repository, "https://github.com/glinthq/extensions");
        assert_eq!(manifest.glint, ">=0.5.0");
        assert_eq!(
            manifest.icon.as_deref(),
            Some(dir.join("images").join("icon.png").as_path())
        );
        assert_eq!(manifest.keywords, ["all", "fields"]);
        assert_eq!(manifest.stands_in_for, ["someone.everything"]);

        let server = &manifest.language_servers[0];
        assert_eq!(server.id, "everything-ls");
        assert_eq!(server.name, "Everything");
        assert_eq!(server.languages, ["markdown", "rust"]);
        assert_eq!(
            server.programs,
            [
                Program::Name {
                    name: "everything-ls".into(),
                    args: vec!["--stdio".into()],
                    project: Project::Node
                },
                Program::Path {
                    path: "tools/everything-ls".into(),
                    args: vec!["serve".into()]
                },
                Program::Resolve {
                    resolve: "@everything/ls-{npm-os}-{npm-cpu}/bin/ls".into(),
                    from: "everything".into(),
                    args: vec![]
                },
            ]
        );
        assert_eq!(
            server.download,
            Some(ServerDownload {
                from: "ls".into(),
                args: vec!["--stdio".into()]
            })
        );
        assert_eq!(
            server.settings,
            Some(serde_json::json!({ "everything": { "on": true, "level": 2 } }))
        );
        assert_eq!(
            server.initialization_options,
            Some(serde_json::json!({ "hostInfo": "glint" }))
        );

        assert_eq!(manifest.themes.len(), 2);
        assert_eq!(manifest.themes[0].label, "Every Dark");
        assert_eq!(
            manifest.themes[0].path,
            dir.join("themes").join("dark.json")
        );
        assert_eq!(
            manifest.themes[1].label, "Every Light",
            "the id without a label"
        );
        assert!(manifest.themes[1].is_light());
        assert_eq!(manifest.icon_themes[0].id, "every-icons");
        assert_eq!(manifest.icon_themes[0].label, "Every Icons");
        assert_eq!(manifest.snippets[0].language.as_deref(), Some("rust"));
        assert_eq!(manifest.snippets[1].language, None);
        assert_eq!(
            manifest.snippets[1].path,
            dir.join("snippets").join("all.code-snippets")
        );

        assert_eq!(manifest.downloads.len(), 2);
        let ls = manifest.download("ls").expect("ls");
        assert!(ls.runs_with_node);
        assert_eq!(ls.version(), "2.0.0");
        assert_eq!(ls.systems(), ["macos-aarch64"]);
        let DownloadSource::Npm {
            package, program, ..
        } = &ls.source
        else {
            panic!("ls is from npm");
        };
        assert_eq!(package, "@everything/ls-{npm-os}-{npm-cpu}");
        assert_eq!(program, "bin/ls");
        let tool = manifest.download("tool").expect("tool");
        assert!(!tool.runs_with_node);
        assert_eq!(tool.version(), "0.17.6", "the tag without its v");
        let DownloadSource::GitHub {
            repository, assets, ..
        } = &tool.source
        else {
            panic!("tool is from GitHub");
        };
        assert_eq!(repository, "someone/tool");
        assert_eq!(assets["windows-x86_64"].program, "tool.exe");
    }

    /// A manifest of an extension with code, with every field code brings.
    const CODE: &str = r#"{
  "id": "lua-tools", "name": "Lua Tools", "version": "1.0.0", "publisher": "glint",
  "description": "Lua.", "license": "MIT", "repository": "https://github.com/glinthq/extensions",
  "glint": ">=0.5.0",
  "code": { "wasm": "extension.wasm", "api": "0.1" },
  "permissions": { "programs": ["lua-language-server"], "files": ["project"] },
  "contributes": {
    "languageServers": [{
      "id": "lua", "name": "Lua Language Server", "languages": ["markdown"],
      "hooks": ["command", "initializationOptions", "workspaceConfiguration"]
    }],
    "commands": [
      { "id": "lua-tools.sortRequires", "title": "Sort Requires", "category": "Lua",
        "l10n": { "ru": { "title": "Сортировать require" } } },
      { "id": "lua-tools.plain", "title": "Plain" }
    ],
    "configuration": {
      "lua-tools.style": { "type": "string", "enum": ["std", "compact"], "default": "std", "description": "The style." },
      "lua-tools.width": { "type": "integer", "minimum": 1, "maximum": 200, "default": 80, "description": "The width." },
      "lua-tools.globals": { "type": "array", "items": { "type": "string" }, "default": [], "description": "Known globals." }
    }
  }
}"#;

    /// The fields of code read into their types and into what the host is told, and each mistake is
    /// said where it is.
    #[test]
    fn reads_code() {
        let dir = Path::new("/ext/lua-tools");
        let manifest = Manifest::parse(dir, CODE, &test_host()).expect("reads");
        assert_eq!(
            manifest.code,
            Some(Code {
                wasm: "extension.wasm".into(),
                api: "0.1".into()
            })
        );
        assert_eq!(manifest.permissions.programs, ["lua-language-server"]);
        assert!(manifest.permissions.project_files);
        assert_eq!(
            manifest.language_servers[0].hooks,
            [
                Hook::Command,
                Hook::InitializationOptions,
                Hook::WorkspaceConfiguration
            ]
        );
        assert_eq!(
            manifest.commands[0],
            CommandContribution {
                id: "lua-tools.sortRequires".into(),
                title: "Sort Requires".into(),
                category: Some("Lua".into()),
                ru: Some(CommandNames {
                    title: "Сортировать require".into(),
                    category: None
                }),
            }
        );
        assert_eq!(manifest.commands[1].category, None);
        assert_eq!(manifest.commands[1].ru, None);
        let keys: Vec<&str> = manifest
            .configuration
            .iter()
            .map(|c| c.key.as_str())
            .collect();
        assert_eq!(
            keys,
            ["lua-tools.style", "lua-tools.width", "lua-tools.globals"]
        );
        assert_eq!(manifest.configuration[1].schema["maximum"], 200);

        let info = manifest.code_info(dir).expect("it has code");
        assert_eq!(info.id, "lua-tools");
        assert_eq!(info.name, "Lua Tools");
        assert_eq!(info.dir, dir);
        assert_eq!(info.wasm, Path::new("extension.wasm"));
        assert_eq!(info.permissions, manifest.permissions);
        assert_eq!(info.servers.len(), 1);
        assert_eq!(info.commands, ["lua-tools.sortRequires", "lua-tools.plain"]);

        // Each mistake, and what is said about it.
        for (from, to, said) in [
            (
                r#""wasm": "extension.wasm""#,
                r#""wasm": "../x.wasm""#,
                "leaves the extension's folder",
            ),
            (
                r#""wasm": "extension.wasm""#,
                r#""wasm": "run.sh""#,
                "`wasm` is a .wasm file",
            ),
            (
                r#""api": "0.1""#,
                r#""api": "one""#,
                "not a version of the extension API: 0.1",
            ),
            (
                r#"["lua-language-server"]"#,
                r#"["/bin/sh"]"#,
                "`/bin/sh` is not a program's name",
            ),
            (
                r#"["lua-language-server"]"#,
                r#"["a", "a"]"#,
                "`a` is written twice",
            ),
            (
                r#""files": ["project"]"#,
                r#""files": ["home"]"#,
                "only \"project\"",
            ),
            (
                r#""files": ["project"]"#,
                r#""network": true"#,
                "unknown field `network`",
            ),
            (
                r#""hooks": ["command", "#,
                r#""hooks": ["start", "#,
                "`start` is not one of command",
            ),
            (
                r#""hooks": ["#,
                r#""programs": [], "hooks": ["#,
                "the `command` hook gives this, not `programs`",
            ),
            (
                r#""hooks": ["#,
                r#""settings": {}, "hooks": ["#,
                "hook gives this, not `settings`",
            ),
            (
                r#""id": "lua-tools.plain""#,
                r#""id": "other.plain""#,
                "`other.plain` is not a command of this extension",
            ),
            (
                r#""id": "lua-tools.plain""#,
                r#""id": "lua-tools.""#,
                "is not a command of this extension",
            ),
            (
                r#""id": "lua-tools.plain""#,
                r#""id": "lua-tools.sortRequires""#,
                "`lua-tools.sortRequires` is written twice",
            ),
            (
                r#""title": "Plain""#,
                r#""title": "Two\nlines""#,
                "`title` is one line",
            ),
            (
                r#""lua-tools.width""#,
                r#""editor.width""#,
                "`editor.width` is not a key of this extension",
            ),
            (
                r#""default": "std""#,
                r#""default": "loose""#,
                "`default` is not one of its `enum`",
            ),
            (
                r#""default": 80"#,
                r#""default": 0"#,
                "`default` is below its minimum, 1",
            ),
            (
                r#""default": 80"#,
                r#""default": 1.5"#,
                "`default` is not of the type integer",
            ),
            (r#""default": 80, "#, "", "missing field `default`"),
            (
                r#""default": []"#,
                r#""default": [1]"#,
                "`default` has an item that is not of the type string",
            ),
            (
                r#""items": { "type": "string" }, "#,
                "",
                "an array says what its `items` are",
            ),
            (
                r#""type": "integer""#,
                r#""type": "object""#,
                "`object` is not one of string",
            ),
            (
                "\"code\": { \"wasm\": \"extension.wasm\", \"api\": \"0.1\" },",
                "",
                "`permissions` is for an extension with `code`",
            ),
        ] {
            assert!(CODE.contains(from), "{from}");
            let text = CODE.replacen(from, to, 1);
            let error = Manifest::parse(dir, &text, &test_host()).expect_err(said);
            assert!(matches!(error, ReadError::Invalid { .. }), "{error:?}");
            assert!(error.to_string().contains(said), "{error} / {said}");
        }
        // Without code, nothing of it is taken.
        let without = CODE
            .replacen(
                r#""code": { "wasm": "extension.wasm", "api": "0.1" },"#,
                "",
                1,
            )
            .replacen(
                r#""permissions": { "programs": ["lua-language-server"], "files": ["project"] },"#,
                "",
                1,
            );
        let error = Manifest::parse(dir, &without, &test_host()).expect_err("hooks alone");
        assert!(error.to_string().contains("`hooks` is for"), "{error}");
    }

    /// The first error of `text`, as a person reads it.
    #[track_caller]
    fn refused(text: &str) -> String {
        match Manifest::parse(Path::new("/ext/x"), text, &test_host()) {
            Ok(_) => panic!("taken: {text}"),
            Err(error) => error.to_string(),
        }
    }

    /// The fields every manifest has, and `extra` after them.
    fn with(extra: &str) -> String {
        format!(
            r#"{{
  "id": "xx",
  "name": "X",
  "version": "1.0.0",
  "publisher": "me",
  "description": "An extension.",
  "license": "MIT",
  "repository": "https://example.com/x",
  "glint": ">=0.5.0",
  {extra}
}}"#
        )
    }

    /// Asserts that the manifest `marked` is refused with `message` at the line and column
    /// of its `ˇ`, which is not in the manifest itself.
    #[track_caller]
    fn refused_at(marked: &str, message: &str) {
        let (before, after) = marked.split_once('ˇ').expect("a `ˇ` where the error is");
        let line = before.split('\n').count();
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        assert_eq!(
            refused(&format!("{before}{after}")),
            format!("glint-extension.json:{line}:{column}: {message}")
        );
    }

    /// Each wrong manifest is refused with its line and column.
    #[test]
    fn refuses_what_is_wrong() {
        for (marked, message) in [
            // An unknown field at the top, in a server, in a download's asset.
            (r#"ˇ"languageServer": []"#, "unknown field `languageServer`"),
            (
                r#""contributes": { "languageServers": [
                     { "id": "x-ls", "name": "X", "languages": ["rust"], ˇ"argz": [] }] }"#,
                "unknown field `argz`",
            ),
            (
                r#""downloads": { "x-tool": { "github": "a/b", "tag": "1.0", "assets": {
                     "linux-x86_64": { "file": "x.gz", "sha256": "00", ˇ"progam": "x" } } } }"#,
                "unknown field `progam`",
            ),
            // A path out of the folder: `..`, absolute, a drive.
            (
                r#""contributes": { "themes": [
                     { "label": "A", "uiTheme": "vs", "path": ˇ"../a.json" }] }"#,
                "`../a.json` leaves the extension's folder",
            ),
            (
                r#""icon": ˇ"/etc/icon.png""#,
                "`/etc/icon.png` leaves the extension's folder",
            ),
            (
                r#""icon": ˇ"C:/icon.png""#,
                "`C:/icon.png` leaves the extension's folder",
            ),
            (
                r#""downloads": { "x-tool": { "npm": "x", "version": "1.0.0",
                     "program": ˇ"../../bin/sh", "integrity": {} } }"#,
                "`../../bin/sh` leaves the extension's folder",
            ),
            // A download without a checksum for a system it names, or for one there is not.
            (
                r#""downloads": { "x-tool": { "npm": "x", "version": "1.0.0", "program": "x",
                     "integrity": { "macos-aarch64": ˇ"" } } }"#,
                "the checksum of macos-aarch64 is not npm's SHA-512 (sha512-…)",
            ),
            (
                r#""downloads": { "x-tool": { "npm": "x", "version": "1.0.0", "program": "x",
                     "integrity": ˇ{} } }"#,
                "`x-tool` names no system with its checksum",
            ),
            (
                r#""downloads": { "x-tool": { "github": "a/b", "tag": "1.0", "assets": {
                     "linux-x86_64": ˇ{ "file": "x.gz", "program": "x" } } } }"#,
                "missing field `sha256`",
            ),
            (
                r#""downloads": { "x-tool": { "npm": "x", "version": "1.0.0", "program": "x",
                     "integrity": { ˇ"solaris-sparc": "sha512-AA==" } } }"#,
                "unknown system `solaris-sparc`; the systems are macos-aarch64, macos-x86_64, \
                 linux-x86_64, linux-aarch64, windows-x86_64, windows-aarch64",
            ),
            // A server's download that names nothing, and a language Glint does not know.
            (
                r#""contributes": { "languageServers": [{ "id": "x-ls", "name": "X",
                     "languages": ["rust"], "download": { "from": ˇ"nothing" } }] }"#,
                "`nothing` names no download in `downloads`",
            ),
            (
                r#""contributes": { "languageServers": [
                     { "id": "x-ls", "name": "X", "languages": ["rust", ˇ"zig"] }] }"#,
                "unknown language `zig`",
            ),
        ] {
            refused_at(&with(marked), message);
        }
        // An id, a version and a range in place of good ones; `com1` and `lpt9` are devices
        // on Windows.
        let id = |id: &str| {
            format!(
                "`{id}` is not an extension's id: 2 to 40 lower-case letters, digits and \
                 dashes, not a name Windows keeps for devices"
            )
        };
        for (good, wrong, message) in [
            ("\"xx\"", "My Extension", id("My Extension")),
            ("\"xx\"", "com1", id("com1")),
            ("\"xx\"", "x", id("x")),
            ("\"xx\"", "lpt9", id("lpt9")),
            (
                "\"1.0.0\"",
                "1.0",
                "`1.0` is not a version: unexpected end of input while parsing minor version \
                 number"
                    .into(),
            ),
            (
                "\">=0.5.0\"",
                "newest",
                "`newest` is not a range of versions: unexpected character 'n' while parsing \
                 major version number"
                    .into(),
            ),
        ] {
            let marked = with("").replacen(good, &format!("ˇ\"{wrong}\""), 1);
            refused_at(&marked, &message);
        }
        // A required field that is missing: at the object it is missing from.
        refused_at(
            r#"ˇ{ "glint": ">=0.5.0", "id": "x1" }"#,
            "missing field `name`",
        );
        // Not JSON: where the parser stopped, in its words.
        let error = refused("{\n  \"id\": \n}");
        assert!(error.starts_with("glint-extension.json:3:1: "), "{error}");
    }

    /// A manifest with a view, `views` as they are written and code for `api`.
    fn viewer(api: &str, views: &str) -> String {
        with(&format!(
            r#""code": {{ "wasm": "extension.wasm", "api": "{api}" }}, "contributes": {{ {views} }}"#
        ))
    }

    #[test]
    fn editable_views_have_localized_actions() {
        let dir = Path::new("/ext/xx");
        let manifest = Manifest::parse(
            dir,
            &viewer(
                "0.3",
                r#""views": [
                    { "id": "xx.board", "title": "Board", "files": ["*.board"], "edits": true,
                      "actions": [{ "id": "xx.rename", "title": "Rename", "key": "enter",
                                  "icon": "pencil", "l10n": { "ru": { "title": "Переименовать" } } },
                                  { "id": "xx.move", "title": "Move left", "key": "shift+left" }] },
                    { "id": "xx.simple", "title": "Simple", "files": ["*.simple"], "edits": true },
                    { "id": "xx.photo", "title": "Photo", "files": ["*.photo"] }]"#,
            ),
            &test_host(),
        ).expect("a view for API 0.3");
        assert_eq!(manifest.views.len(), 3);
        let info = manifest.code_info(dir).expect("code");
        assert!(info.commands.is_empty());
        assert_eq!(info.editable_views, ["xx.board", "xx.simple"]);
        assert!(manifest.editable_views["xx.simple"].is_empty());
        assert_eq!(
            manifest.editable_views["xx.board"][0],
            ViewAction {
                id: "xx.rename".into(),
                title: "Rename".into(),
                ru: Some("Переименовать".into()),
                icon: Some("pencil".into()),
                key: Some("enter".into()),
                alternate_keys: Vec::new(),
                toolbar: false,
                group: None,
                group_ru: None,
                swatch: None,
            }
        );
    }

    fn toolbar(actions: &str) -> String {
        viewer(
            "0.3",
            &format!(
                r#""views": [{{
                    "id": "xx.view", "title": "Board", "files": ["*.board"], "edits": true,
                    "actions": [{actions}]
                }}]"#
            ),
        )
    }

    #[test]
    fn view_toolbar_reads_tools_and_localized_choices() {
        let text = toolbar(
            r##"{ "id": "xx.select", "title": "Select", "toolbar": true, "icon": "mouse-pointer-2",
                  "key": "v", "alternateKeys": ["1", "shift+ctrl+a"] },
                { "id": "xx.red", "title": "Red", "group": "Stroke", "swatch": "#cc0011",
                  "l10n": { "ru": { "title": "Красный", "group": "Обводка" } } },
                { "id": "xx.none", "title": "None", "group": "Fill", "swatch": "transparent" },
                { "id": "xx.fill", "title": "Solid", "group": "Fill" },
                { "id": "xx.front", "title": "Bring to front", "key": "cmd+]", "alternateKeys": ["ctrl+]"] },
                { "id": "xx.back", "title": "Send to back", "key": "cmd+[", "alternateKeys": ["ctrl+["] },
                { "id": "xx.smaller", "title": "Smaller", "key": "cmd+shift+,", "alternateKeys": ["cmd+shift+."] }"##,
        );
        let manifest = Manifest::parse(Path::new("/ext/xx"), &text, &test_host()).expect("tools");
        let actions = &manifest.editable_views["xx.view"];
        assert_eq!(actions.len(), 7);
        assert_eq!(actions[0].key.as_deref(), Some("v"));
        assert_eq!(actions[0].alternate_keys, ["1", "ctrl+shift+a"]);
        assert!(actions[0].toolbar);
        assert_eq!(actions[1].ru.as_deref(), Some("Красный"));
        assert_eq!(actions[1].group.as_deref(), Some("Stroke"));
        assert_eq!(actions[1].group_ru.as_deref(), Some("Обводка"));
        assert_eq!(actions[1].swatch.as_deref(), Some("#cc0011"));
        assert_eq!(actions[2].swatch.as_deref(), Some("transparent"));
        assert!(actions[3].swatch.is_none());
        assert_eq!(actions[4].key.as_deref(), Some("cmd+]"));
        assert_eq!(actions[4].alternate_keys, ["ctrl+]"]);
        assert_eq!(actions[5].key.as_deref(), Some("cmd+["));
        assert_eq!(actions[5].alternate_keys, ["ctrl+["]);
        assert_eq!(actions[6].key.as_deref(), Some("shift+cmd+,"));
        assert_eq!(actions[6].alternate_keys, ["shift+cmd+."]);
    }

    #[test]
    fn view_toolbar_names_only_bundled_icons() {
        for icon in [
            "mouse-pointer-2",
            "square",
            "diamond",
            "circle",
            "move-up-right",
            "minus",
            "pencil",
            "type",
            "eraser",
            "palette",
            "hand",
            "lock",
            "frame",
            "sticky-note",
            "paint-bucket",
        ] {
            let text = toolbar(&format!(
                r#"{{ "id": "xx.draw", "title": "Draw", "icon": "{icon}", "toolbar": true }}"#
            ));
            Manifest::parse(Path::new("/ext/xx"), &text, &test_host()).expect("a bundled icon");
        }
    }

    #[test]
    fn view_toolbar_reports_each_mistake_at_its_source() {
        for (extra, why) in [
            (r#""toolbar": ˇ1"#, "`toolbar` must be true or false"),
            (r#"ˇ"toolbar": true"#, "`toolbar` requires an icon"),
            (
                r#""toolbar": true, "icon": "square", ˇ"group": "Style""#,
                "a toolbar action cannot also be in a group",
            ),
            (r#""group": ˇ" ""#, "`group` is empty"),
            (r#""group": ˇ"two\nlines""#, "`group` is one line"),
            (
                r#""l10n": { "ru": { "title": "Вид", ˇ"group": "Цвет" } }"#,
                "`l10n.ru.group` requires a group",
            ),
            (
                r#""icon": ˇ"../../tool.svg""#,
                "unknown view action icon `../../tool.svg`",
            ),
            (r#"ˇ"swatch": "transparent""#, "`swatch` requires a group"),
            (
                r#""group": "Stroke", "swatch": ˇ"red""#,
                "`swatch` must be #rrggbb or transparent",
            ),
            (
                r##""group": "Stroke", "swatch": ˇ"#12FGae""##,
                "`swatch` must be #rrggbb or transparent",
            ),
            (
                r##""group": "Stroke", "swatch": ˇ"#ff0011ff""##,
                "`swatch` must be #rrggbb or transparent",
            ),
            (r#""alternateKeys": ˇ"1""#, "`alternateKeys` must be a list"),
            (
                r#""alternateKeys": [ˇ1]"#,
                "each of `alternateKeys` must be a string",
            ),
            (
                r#""alternateKeys": [ˇ"bad-key"]"#,
                "`bad-key` is not a view shortcut",
            ),
            (
                r#""key": "r", "alternateKeys": ["2", ˇ"r"]"#,
                "`r` is written twice",
            ),
            (
                r#""alternateKeys": ["shift+alt+t", ˇ"alt+shift+t"]"#,
                "`alt+shift+t` is written twice",
            ),
            (
                r#""alternateKeys": ["1"] }, { "id": "xx.other", "title": "Other", "key": ˇ"1""#,
                "`1` is written twice",
            ),
            (
                r#""key": "a" }, { "id": "xx.other", "title": "Other", "alternateKeys": [ˇ"a"]"#,
                "`a` is written twice",
            ),
        ] {
            refused_at(
                &toolbar(&format!(
                    r#"{{ "id": "xx.tool", "title": "Tool", {extra} }}"#
                )),
                why,
            );
        }
    }

    #[test]
    fn editable_views_can_coexist_with_panels_but_cannot_shadow_their_commands() {
        let text = viewer(
            "0.3",
            r#""views": [{
            "id": "xx.view", "title": "Board", "files": ["*.board"], "edits": true,
            "actions": [{ "id": "xx.name", "title": "Rename" }]
        }], "panels": [{ "id": "xx.panel", "title": "Board" }]"#,
        );
        let manifest = Manifest::parse(Path::new("/ext/xx"), &text, &test_host()).expect("both");
        assert_eq!(manifest.panels.len(), 1);
        let clash = text.replace(r#"{ "id": "xx.panel""#, r#"ˇ{ "id": "xx.name""#);
        refused_at(&clash, "`xx.name` is written twice");
    }

    #[test]
    fn editable_views_take_each_shortcut_once() {
        let text = viewer(
            "0.3",
            r#""views": [{
            "id": "xx.view", "title": "Board", "files": ["*.board"], "edits": true,
            "actions": [
                { "id": "xx.one", "title": "First", "key": "ctrl+shift+a" },
                { "id": "xx.two", "title": "Second", "key": ˇ"shift+ctrl+a" }
            ]
        }]"#,
        );
        refused_at(&text, "`shift+ctrl+a` is written twice");
    }

    #[test]
    fn editable_views_refuse_bad_actions_at_their_source() {
        let board = |api: &str, extra: &str| {
            viewer(
                api,
                &format!(
                    r#""views": [{{ "id": "xx.board", "title": "Board", "files": ["*.board"],
                {extra} }}]"#
                ),
            )
        };
        refused_at(
            &board("0.2", r#"ˇ"edits": true"#),
            "`edits` requires extension API 0.3",
        );
        refused_at(
            &board("0.3", r#""edits": ˇ1"#),
            "`edits` must be true or false",
        );
        refused_at(
            &board("0.3", r#"ˇ"actions": []"#),
            "`actions` requires `edits` set to true",
        );
        for (fields, message) in [
            (
                r#""id": ˇ"other.go""#,
                "a view action id must start with `xx.` and fit in 128 bytes",
            ),
            (r#""id": ˇ"xx.board""#, "`xx.board` is written twice"),
            (
                r#""id": "xx.go", "icon": ˇ"missing""#,
                "unknown view action icon `missing`",
            ),
            (
                r#""id": "xx.go", "key": ˇ"shift++left""#,
                "`shift++left` is not a view shortcut",
            ),
            (
                r#""id": "xx.go", "key": ˇ"ctrl+invalid""#,
                "`ctrl+invalid` is not a view shortcut",
            ),
            (
                r#""id": "xx.go"}, { "title": "Again", "id": ˇ"xx.go""#,
                "`xx.go` is written twice",
            ),
        ] {
            refused_at(
                &board(
                    "0.3",
                    &format!(
                        r#""edits": true, "actions": [
                  {{ "title": "Go", {fields} }}]"#
                    ),
                ),
                message,
            );
        }
        refused_at(
            &viewer(
                "0.3",
                r#""commands": [{"id": "xx.go", "title": "Go"}],
            "views": [{"id": "xx.board", "title": "Board", "files": ["*.board"], "edits": true,
                       "actions": [{"id": ˇ"xx.go", "title": "Go"}]}]"#,
            ),
            "`xx.go` is written twice",
        );
    }

    /// A view read into its type and into what the host is told.
    #[test]
    fn views_are_read() {
        let dir = Path::new("/ext/xx");
        let text = viewer(
            "0.2",
            r#""views": [
                 { "id": "xx.drawing", "title": "Drawing", "l10n": { "ru": { "title": "Рисунок" } },
                   "files": ["*.excalidraw", "Board?.json"], "fonts": ["fonts/Hand.ttf", "Mono.OTF"] },
                 { "id": "xx.plain", "title": "Plain", "files": ["*.plain"] }]"#,
        );
        let manifest = Manifest::parse(dir, &text, &test_host()).expect("reads");
        assert_eq!(
            manifest.views,
            [
                ViewContribution {
                    id: "xx.drawing".into(),
                    title: "Drawing".into(),
                    ru: Some("Рисунок".into()),
                    files: vec!["*.excalidraw".into(), "Board?.json".into()],
                    fonts: vec![dir.join("fonts").join("Hand.ttf"), dir.join("Mono.OTF")],
                },
                ViewContribution {
                    id: "xx.plain".into(),
                    title: "Plain".into(),
                    ru: None,
                    files: vec!["*.plain".into()],
                    fonts: Vec::new(),
                }
            ]
        );
        let info = manifest.code_info(dir).expect("it has code");
        assert_eq!(info.views, ["xx.drawing", "xx.plain"]);
        for (name, fits) in [
            ("a.excalidraw", true),
            ("A.Excalidraw", true),
            (".excalidraw", true),
            ("a.excalidraw.png", false),
            ("board1.json", true),
            ("board12.json", false),
            ("board.json", false),
        ] {
            assert_eq!(manifest.views[0].fits(name), fits, "{name}");
        }
        for (pattern, name, fits) in [
            ("*a*b*", "xaxbx", true),
            ("*a*b*", "xbxax", false),
            ("*.tar.*", "a.tar.tar.gz", true),
            ("a", "ab", false),
        ] {
            assert_eq!(name_fits(pattern, name), fits, "{pattern} {name}");
        }
    }

    /// Each mistake in a view, where it is.
    #[test]
    fn views_say_what_is_wrong() {
        let view = |rest: &str| format!(r#""views": [{{ "title": "D", {rest} }}]"#);
        for (api, views, message) in [
            (
                "0.2",
                view(r#""id": ˇ"other.drawing", "files": ["*.x"]"#),
                "`other.drawing` is not a view of this extension: `xx.` and a name of letters, \
                 digits, dots, dashes and underscores",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": ["*.x", ˇ"drawings/*.x"]"#),
                "`drawings/*.x` is a path: a view's files are found by their names",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": [ˇ"*.*"]"#),
                "`*.*` would take every file: name an ending, as `*.excalidraw`",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": [ˇ"*.{x,y}"]"#),
                "`*.{x,y}` is not a pattern of names: only `*` and `?` stand for characters",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": ["*.x", ˇ"*.x"]"#),
                "`*.x` is written twice",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": ˇ[]"#),
                "`files` is empty",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": ["*.x"], "fonts": ["a.ttf", ˇ"../b.ttf"]"#),
                "`../b.ttf` leaves the extension's folder",
            ),
            (
                "0.2",
                view(r#""id": "xx.d", "files": ["*.x"], "fonts": [ˇ"a.woff2"]"#),
                "`a.woff2` is not a TTF or OTF file",
            ),
            (
                "0.1",
                r#"ˇ"views": [{ "id": "xx.d", "title": "D", "files": ["*.x"] }]"#.to_string(),
                "`views` need code built for extension API 0.2 (`code.api`)",
            ),
        ] {
            refused_at(&viewer(api, &views), message);
        }
        refused_at(
            &with(
                r#""contributes": { ˇ"views": [{ "id": "xx.d", "title": "D", "files": ["*.x"] }] }"#,
            ),
            "`views` is for an extension with `code`, which this one has none of",
        );
    }

    /// A Glint outside the range refuses the extension with the version it needs; code for a later
    /// extension API needs a newer Glint (code itself reads).
    #[test]
    fn needs_a_glint_that_can_run_it() {
        let old = Host::new(semver::Version::new(0, 6, 3), test_host().languages);
        let newer = with("").replace(">=0.5.0", ">=0.7.0");
        let error = Manifest::parse(Path::new("/x"), &newer, &old).expect_err("refused");
        assert_eq!(error.to_string(), "Needs Glint 0.7.0 or newer");
        assert_eq!(
            error,
            ReadError::NeedsGlint {
                range: ">=0.7.0".into(),
                minimum: Some("0.7.0".into())
            }
        );
        // Refused for its range before an unknown field is looked at.
        let future = newer.replace("\"license\"", "\"later\": 1, \"license\"");
        assert_eq!(
            Manifest::parse(Path::new("/x"), &future, &old)
                .expect_err("refused")
                .to_string(),
            "Needs Glint 0.7.0 or newer"
        );
        // A range this Glint is past.
        let past = with("").replace(">=0.5.0", "<0.6.0");
        assert_eq!(
            Manifest::parse(Path::new("/x"), &past, &old)
                .expect_err("refused")
                .to_string(),
            "Needs Glint <0.6.0"
        );
        Manifest::parse(Path::new("/x"), &with(""), &old).unwrap();
        // Code built for a later extension API. (This version's fields read: `reads_code`.)
        assert_eq!(
            refused(&with(
                r#""code": { "wasm": "extension.wasm", "api": "0.4" }"#
            )),
            "Needs a newer Glint"
        );
    }

    /// A manifest giving `servers` (the text inside `mcpServers`), with one download.
    fn connector(servers: &str) -> String {
        contributing(&format!("\"mcpServers\": [\n{servers}\n]"), A_DOWNLOAD)
    }

    /// The manifest reads remote and local connectors; each check is an error with its line and
    /// column.
    #[test]
    fn mcp_servers() {
        let text = connector(
            r#"{ "name": "linear", "remote": { "url": "https://mcp.linear.app/mcp" },
  "signIn": { "oauth": true, "token": { "header": "Authorization", "value": "Bearer {token}",
    "label": "Linear API key", "create": "https://linear.app/settings/account/security" } },
  "settings": [{ "id": "team", "label": "Team", "required": true, "default": "eng", "header": "X-Team" }],
  "tools": [{ "name": "list_issues", "description": "Lists issues." }] },
{ "name": "events", "remote": { "url": "https://events.example.com:8443/sse", "type": "sse" } },
{ "name": "playwright", "local": { "npx": "@playwright/mcp@0.0.70", "args": ["--headless"] } },
{ "name": "git", "local": { "uvx": "mcp-server-git==2025.1.14" },
  "settings": [{ "id": "token", "label": "Token", "secret": true, "env": "GIT_TOKEN" }] },
{ "name": "tool", "local": { "from": "x-tool", "args": ["stdio"] } }"#,
        );
        let manifest = Manifest::parse(Path::new("/ext/x"), &text, &test_host()).expect("reads");
        assert!(manifest.is_connector());
        let servers = &manifest.mcp_servers;
        assert_eq!(
            servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["linear", "events", "playwright", "git", "tool"]
        );
        assert_eq!(
            servers[0].run,
            McpRun::Remote {
                url: "https://mcp.linear.app/mcp".into(),
                sse: false
            }
        );
        assert_eq!(servers[0].host(), Some("mcp.linear.app"));
        let sign_in = servers[0].sign_in.as_ref().expect("signIn");
        assert!(sign_in.oauth);
        let token = sign_in.token.as_ref().expect("token");
        assert_eq!(token.header, "Authorization");
        assert_eq!(token.value, "Bearer {token}");
        assert_eq!(token.label, "Linear API key");
        assert_eq!(token.create, "https://linear.app/settings/account/security");
        assert_eq!(
            servers[0].settings,
            [McpSetting {
                id: "team".into(),
                label: "Team".into(),
                secret: false,
                required: true,
                default: Some("eng".into()),
                env: None,
                header: Some("X-Team".into()),
            }]
        );
        assert_eq!(servers[0].tools[0].name, "list_issues");
        assert_eq!(servers[0].tools[0].description, "Lists issues.");
        assert_eq!(servers[1].host(), Some("events.example.com"));
        assert!(matches!(servers[1].run, McpRun::Remote { sse: true, .. }));
        assert_eq!(
            servers[2].run,
            McpRun::Local {
                program: McpProgram::Npx("@playwright/mcp@0.0.70".into()),
                args: vec!["--headless".into()],
            }
        );
        assert_eq!(
            McpProgram::Npx("@playwright/mcp@0.0.70".into()).package(),
            "@playwright/mcp"
        );
        assert!(matches!(
            &servers[3].run,
            McpRun::Local { program: McpProgram::Uvx(spec), .. } if spec == "mcp-server-git==2025.1.14"
        ));
        assert!(servers[3].settings[0].secret);
        assert_eq!(servers[3].settings[0].env.as_deref(), Some("GIT_TOKEN"));
        assert!(matches!(
            &servers[4].run,
            McpRun::Local { program: McpProgram::Download(name), .. } if name == "x-tool"
        ));

        let variable = "an MCP server's text has no `${…}`: a connector cannot name your \
                        environment or secrets";
        for (marked, message) in [
            // Exactly one of `remote` and `local`.
            (
                r#"{ "name": "both", "remote": { "url": "https://a.example" },
                     ˇ"local": { "npx": "a@1.0.0" } }"#,
                "an MCP server is `remote` or `local`, not both",
            ),
            (
                r#"ˇ{ "name": "none" }"#,
                "an MCP server is { \"remote\" } or { \"local\" }",
            ),
            // A package at an exact version, an https:// address, and no variables.
            (
                r#"{ "name": "pin", "local": { "npx": ˇ"a@^1.0.0" } }"#,
                "`a@^1.0.0` is not a package at an exact version (<package>@1.2.3; no ranges, \
                 no `latest`)",
            ),
            (
                r#"{ "name": "pin", "local": { "npx": ˇ"@scope/a@latest" } }"#,
                "`@scope/a@latest` is not a package at an exact version (<package>@1.2.3; no \
                 ranges, no `latest`)",
            ),
            (
                r#"{ "name": "pin", "local": { "npx": ˇ"a" } }"#,
                "`a` is not a package at an exact version (<package>@1.2.3; no ranges, no \
                 `latest`)",
            ),
            (
                r#"{ "name": "pin", "local": { "npx": ˇ"a@1" } }"#,
                "`a@1` is not a package at an exact version (<package>@1.2.3; no ranges, no \
                 `latest`)",
            ),
            (
                r#"{ "name": "pin", "local": { "uvx": ˇ"git>=1.0" } }"#,
                "`git>=1.0` is not a package at an exact version (<package>==1.2.3; no ranges)",
            ),
            (
                r#"{ "name": "pin", "local": { "uvx": ˇ"git==1.*" } }"#,
                "`git==1.*` is not a package at an exact version (<package>==1.2.3; no ranges)",
            ),
            (
                r#"{ "name": "pin", "local": { "uvx": ˇ"git" } }"#,
                "`git` is not a package at an exact version (<package>==1.2.3; no ranges)",
            ),
            (
                r#"{ "name": "plain", "remote": { "url": ˇ"http://mcp.example.com" } }"#,
                "`http://mcp.example.com` is not an https:// address",
            ),
            (
                r#"{ "name": "env", "local": { "npx": "a@1.0.0", "args": [ˇ"${env:HOME}"] } }"#,
                variable,
            ),
            (
                r#"{ "name": "env", "remote": { "url": "https://a.example" }, "signIn": { "token":
                     { "header": "X", "value": ˇ"${secret:other}", "label": "K",
                       "create": "https://a.example" } } }"#,
                variable,
            ),
            // How it signs in, for a remote server.
            (
                r#"{ "name": "local", "local": { "npx": "a@1.0.0" }, ˇ"signIn": { "oauth": true } }"#,
                "`signIn` is for a remote server; a local one runs as you",
            ),
            (
                r#"{ "name": "tok", "remote": { "url": "https://a.example" }, "signIn": { "token":
                     { "header": "X", "value": ˇ"Bearer", "label": "K",
                       "create": "https://a.example" } } }"#,
                "`value` says where the token goes: `{token}`",
            ),
            (
                r#"{ "name": "tok", "remote": { "url": "https://a.example" }, "signIn": ˇ{} }"#,
                "`signIn` names no way to sign in: `oauth`, `token` or both",
            ),
            // A setting becomes a header of a remote server or a variable of a local one.
            (
                r#"{ "name": "set", "local": { "npx": "a@1.0.0" },
                     "settings": [{ "id": ˇ"k", "label": "K", "env": "KEY" }] }"#,
                "`k` is not a setting's id: 2 to 40 lower-case letters, digits and dashes, not \
                 a name Windows keeps for devices",
            ),
            (
                r#"{ "name": "set", "local": { "npx": "a@1.0.0" },
                     "settings": [{ "id": "key", "label": "K", ˇ"header": "X" }] }"#,
                "a local server's setting is an `env`, not a `header`",
            ),
            (
                r#"{ "name": "set", "remote": { "url": "https://a.example" },
                     "settings": [{ "id": "key", "label": "K", ˇ"env": "KEY" }] }"#,
                "a remote server's setting is a `header`, not an `env`",
            ),
            (
                r#"{ "name": "set", "local": { "npx": "a@1.0.0" }, "settings": [
                     { "id": "key", "label": "K", "secret": true, ˇ"default": "x", "env": "KEY" }] }"#,
                "a secret setting has no `default`",
            ),
            // A download that is not there, a name written twice, an unknown field.
            (
                r#"{ "name": "dl", "local": { "from": ˇ"nothing" } }"#,
                "`nothing` names no download in `downloads`",
            ),
            (
                r#"{ "name": "twice", "local": { "npx": "a@1.0.0" } },
                   ˇ{ "name": "twice", "local": { "npx": "b@1.0.0" } }"#,
                "`twice` is written twice",
            ),
            (
                r#"{ "name": "set", "local": { "npx": "a@1.0.0" }, ˇ"comand": "x" }"#,
                "unknown field `comand`",
            ),
        ] {
            refused_at(&connector(marked), message);
        }
    }

    /// A manifest that contributes `contributes`, with `downloads`.
    fn contributing(contributes: &str, downloads: &str) -> String {
        with(&format!(
            r#""contributes": {{ {contributes} }},
  "downloads": {{ {downloads} }}"#
        ))
    }

    const A_DOWNLOAD: &str = r#""x-tool": { "github": "a/b", "tag": "v1.2.0", "assets": {
        "macos-aarch64": { "file": "x.tar.gz", "sha256": "0000000000000000000000000000000000000000000000000000000000000000", "program": "x" } } }"#;

    /// `tools` with a tool Glint's code drives and `formatters` read; an unknown tool id is refused
    /// by name.
    #[test]
    fn reads_tools_and_formatters() {
        use crate::tools::Tool;
        let text = contributing(
            r#""tools": [{ "id": "ruff", "download": "x-tool" }],
               "formatters": [
                 { "id": "shfmt", "name": "shfmt", "languages": ["shellscript"],
                   "program": { "download": "x-tool" },
                   "args": ["-filename", "${file}", "-"] },
                 { "id": "mdfmt", "name": "Markdown Format", "languages": ["markdown"],
                   "program": { "name": "mdfmt", "project": "node" } },
                 { "id": "plain", "name": "Plain", "languages": ["markdown"],
                   "program": { "name": "plain" } }
               ]"#,
            A_DOWNLOAD,
        );
        let manifest = Manifest::parse(Path::new("/x"), &text, &test_host()).expect("reads");
        assert_eq!(
            manifest.tools,
            vec![ToolContribution {
                tool: Tool::Ruff,
                download: "x-tool".into(),
            }]
        );
        assert_eq!(
            manifest.formatters,
            vec![
                FormatterContribution {
                    id: "shfmt".into(),
                    name: "shfmt".into(),
                    languages: vec!["shellscript".into()],
                    program: FormatterProgram::Download("x-tool".into()),
                    args: vec!["-filename".into(), "${file}".into(), "-".into()],
                },
                FormatterContribution {
                    id: "mdfmt".into(),
                    name: "Markdown Format".into(),
                    languages: vec!["markdown".into()],
                    program: FormatterProgram::Name {
                        name: "mdfmt".into(),
                        project: Project::Node,
                    },
                    args: Vec::new(),
                },
                FormatterContribution {
                    id: "plain".into(),
                    name: "Plain".into(),
                    languages: vec!["markdown".into()],
                    program: FormatterProgram::Name {
                        name: "plain".into(),
                        project: Project::None,
                    },
                    args: Vec::new(),
                },
            ]
        );

        for (marked, message) in [
            // A tool Glint's code does not drive.
            (
                r#""tools": [{ "id": ˇ"black", "download": "x-tool" }]"#,
                "Glint has no tool named `black`",
            ),
            // A download that is not there, for a tool and for a formatter.
            (
                r#""tools": [{ "id": "ruff", "download": ˇ"nothing" }]"#,
                "`nothing` names no download in `downloads`",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ["markdown"],
                     "program": { "download": ˇ"nothing" } }]"#,
                "`nothing` names no download in `downloads`",
            ),
            // Twice in one manifest.
            (
                r#""tools": [{ "id": "ruff", "download": "x-tool" },
                     ˇ{ "id": "ruff", "download": "x-tool" }]"#,
                "`ruff` is written twice",
            ),
            (
                r#""formatters": [
                     { "id": "xx", "name": "X", "languages": ["markdown"], "program": { "name": "x" } },
                     ˇ{ "id": "xx", "name": "Y", "languages": ["markdown"], "program": { "name": "y" } }]"#,
                "`xx` is written twice",
            ),
            // A formatter's languages, program and fields.
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ˇ[], "program": { "name": "x" } }]"#,
                "`languages` names no language",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": [ˇ"zig"], "program": { "name": "x" } }]"#,
                "unknown language `zig`",
            ),
            (
                r#""formatters": [ˇ{ "id": "xx", "name": "X", "languages": ["markdown"] }]"#,
                "missing field `program`",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ["markdown"], "program": ˇ{} }]"#,
                "a formatter's program is { \"download\" } or { \"name\" }",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ["markdown"],
                     "program": { "name": "x", ˇ"download": "x-tool" } }]"#,
                "`download` does not go with `name`",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ["markdown"],
                     "program": { "download": "x-tool", ˇ"project": "node" } }]"#,
                "`project` goes with `name`",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ["markdown"],
                     "program": { "name": ˇ"bin/x" } }]"#,
                "`bin/x` is a command's name, not a path",
            ),
            (
                r#""formatters": [{ "id": "xx", "name": "X", "languages": ["markdown"],
                     "program": { "name": "x" }, ˇ"range": true }]"#,
                "unknown field `range`",
            ),
        ] {
            refused_at(&contributing(marked, A_DOWNLOAD), message);
        }
    }

    #[test]
    fn ids_and_names() {
        assert!(is_id("typescript") && is_id("rust-analyzer") && is_id("x1"));
        assert!(!is_id("x") && !is_id("-x") && !is_id("X1") && !is_id("a_b") && !is_id("nul"));
        assert!(!is_id(&"a".repeat(41)) && is_id(&"a".repeat(40)));
        assert!(is_npm_name("@typescript/typescript-{npm-os}-{npm-cpu}"));
        assert!(is_npm_name("prettier") && !is_npm_name("@x") && !is_npm_name("../x"));
        assert_eq!(
            minimum(&semver::VersionReq::parse("^1.2").unwrap()),
            Some(semver::Version::new(1, 2, 0))
        );
        assert_eq!(
            minimum(&semver::VersionReq::parse(">0.6.0").unwrap()),
            Some(semver::Version::new(0, 6, 1))
        );
    }
}
