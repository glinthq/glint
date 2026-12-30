//! Servers from the MCP Registry: the list API's client, and a registry entry turned into a server
//! of Glint's list.
//!
//! Glint reads the registry through a copy (`glint.mcp.registryUrl`, by default
//! `https://extensions.tryglint.dev/mcp`), which serves the registry's own list API. The
//! copy vouches for nothing: every entry is checked here before the app offers an
//! Install ([`plan`]), and what it would run is shown in full before anything is written.
//!
//! What a registry entry becomes:
//!
//! | Registry | Glint's entry |
//! |---|---|
//! | `remotes[]` `streamable-http` | `type: http`, `url`, `headers` |
//! | `remotes[]` `sse` | `type: sse`, `url`, `headers` |
//! | `npm` | `npx -y <runtime args> <identifier>@<version> <package args>` |
//! | `pypi` | `uvx <runtime args> <identifier>==<version> <package args>` |
//! | `oci` | `docker run -i --rm <runtime args> -e NAME… <identifier>:<version> <package args>` |
//! | `environmentVariables` | `env`, a secret one as `${secret:<NAME>}` |
//!
//! The only variables in an entry are the ones written here from the review's fields,
//! each one of that server's own secrets: an entry with `${` anywhere in its text is not
//! offered.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::Value;

use super::{McpServer, Transport, agent_name};
use crate::http::{self, Patience};

/// The copy Glint reads by default (`glint.mcp.registryUrl`).
pub const DEFAULT_URL: &str = "https://extensions.tryglint.dev/mcp";
/// How many servers a page asks for.
pub const PAGE: usize = 30;
/// Larger than this is no answer of the list API.
const MAX_ANSWER: u64 = 4 * 1024 * 1024;
/// Where the registry keeps its own word about a record.
const OFFICIAL: &str = "io.modelcontextprotocol.registry/official";
/// Where Glint's copy says how old it is (`infra/extensions-worker/src/mcp/api.ts`).
const COPY: &str = "dev.tryglint/mcp-copy";

/// A server of the MCP Registry, as the list API gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryServer {
    /// Its name in the registry: `io.github.acme/weather`.
    pub name: String,
    /// Its title, when it has one.
    pub title: Option<String>,
    /// What it is.
    pub description: String,
    /// The version the registry lists as its latest.
    pub version: String,
    /// Its repository's address.
    pub repository: Option<String>,
    /// Its website.
    pub website: Option<String>,
    /// Its icon's address (`https://` only).
    pub icon: Option<String>,
    /// When this version was published (RFC 3339), as the registry says.
    pub published: Option<String>,
    /// The remote servers it names.
    pub remotes: Vec<Remote>,
    /// The packages it names.
    pub packages: Vec<Package>,
    /// Whether `${` is anywhere in its text: such an entry is not offered.
    pub uses_variables: bool,
}

/// A remote of a registry server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    /// `streamable-http`, `sse`, or another the registry may add.
    pub kind: String,
    /// Its address, which may hold `{variables}`.
    pub url: String,
    /// The headers it asks for.
    pub headers: Vec<Input>,
    /// The variables of its address.
    pub variables: BTreeMap<String, Input>,
}

/// A package of a registry server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// `npm`, `pypi`, `oci`, `nuget`, `cargo`, `mcpb`, …
    pub kind: String,
    /// Its name in its registry.
    pub identifier: String,
    /// Its version.
    pub version: String,
    /// `stdio` (or none said), `streamable-http`, `sse`.
    pub transport: String,
    /// Arguments of the runner (`npx`, `uvx`, `docker run`), before the package.
    pub runtime_arguments: Vec<Argument>,
    /// Arguments of the package, after it.
    pub package_arguments: Vec<Argument>,
    /// The environment variables it reads.
    pub env: Vec<Input>,
}

impl Package {
    /// What runs a package of its kind; `None`: nothing Glint has.
    fn runner(&self) -> Option<Runner> {
        match self.kind.as_str() {
            "npm" => Some(Runner::Npx),
            "pypi" => Some(Runner::Uvx),
            "oci" => Some(Runner::Docker),
            _ => None,
        }
    }

    /// Whether it talks over its standard input and output.
    fn over_stdio(&self) -> bool {
        matches!(self.transport.as_str(), "" | "stdio")
    }
}

/// A value a registry server asks for: an environment variable, a header, a variable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    /// Its name (`API_KEY`, `Authorization`, a variable's name).
    pub name: String,
    /// What it is, as the registry says.
    pub description: String,
    /// Install waits until it is filled.
    pub required: bool,
    /// Kept in the keychain, masked in the review.
    pub secret: bool,
    /// What it starts with.
    pub default: Option<String>,
    /// The values it may take.
    pub choices: Vec<String>,
    /// A fixed value, which may hold `{variables}`.
    pub value: Option<String>,
    /// The variables of [`Self::value`].
    pub variables: BTreeMap<String, Input>,
}

/// An argument of a registry package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Argument {
    /// A named one's flag (`--port`, `-e`); `None` for a positional one.
    pub flag: Option<String>,
    /// What the review's field is called when it asks for one (`valueHint`).
    pub hint: Option<String>,
    /// The value, as [`Input`] has it.
    pub input: Input,
}

/// How a registry server runs, for its row: "Remote", "npx", "uvx", "Docker".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Runner {
    /// A remote server: Glint's agents connect to it.
    Remote,
    /// An npm package, through `npx`.
    Npx,
    /// A PyPI package, through `uvx`.
    Uvx,
    /// An OCI image, through `docker`.
    Docker,
}

impl Runner {
    /// Its word on a row: "Remote", "npx", "uvx", "Docker".
    pub fn label(self) -> &'static str {
        match self {
            Runner::Remote => "Remote",
            Runner::Npx => "npx",
            Runner::Uvx => "uvx",
            Runner::Docker => "Docker",
        }
    }

    /// The program it needs on this computer, for the check that it is here: `npx`, `uvx`,
    /// `docker`; none for a remote.
    pub fn program(self) -> Option<&'static str> {
        match self {
            Runner::Remote => None,
            Runner::Npx => Some("npx"),
            Runner::Uvx => Some("uvx"),
            Runner::Docker => Some("docker"),
        }
    }

    /// What it needs, as the review says when it is missing: "Needs Node.js".
    pub fn needs(self) -> Option<&'static str> {
        match self {
            Runner::Remote => None,
            Runner::Npx => Some("Needs Node.js"),
            Runner::Uvx => Some("Needs uv"),
            Runner::Docker => Some("Needs Docker"),
        }
    }
}

impl RegistryServer {
    /// What a row and a page call it: its title, else its name.
    pub fn display_name(&self) -> &str {
        self.title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(&self.name)
    }

    /// Its runner's word, or why Glint cannot run it, for the row's third line:
    /// "npx", "Glint cannot run nuget packages yet".
    pub fn how_it_runs(&self) -> String {
        match self.plan(Choice::Offered) {
            Ok(plan) => plan.runner.label().to_owned(),
            Err(why) => why.to_string(),
        }
    }

    /// Whether it has both a remote and a package Glint runs: the review offers "Run it
    /// locally instead".
    pub fn has_both(&self) -> bool {
        self.remote().is_some() && self.package().is_some()
    }

    /// The first remote Glint connects to: streamable HTTP or SSE, over HTTPS.
    fn remote(&self) -> Option<&Remote> {
        self.remotes.iter().find(|remote| {
            matches!(remote.kind.as_str(), "streamable-http" | "sse")
                && remote.url.starts_with("https://")
        })
    }

    /// The first package Glint runs, with its runner: npm, PyPI or OCI, over standard
    /// input and output, with a pinned version.
    fn package(&self) -> Option<(&Package, Runner)> {
        self.packages.iter().find_map(|package| {
            let runner = package.runner()?;
            (package.over_stdio()
                && pinned(&package.version)
                && !package.identifier.trim().is_empty())
            .then_some((package, runner))
        })
    }

    /// What installing it would write, and what the review asks; or why it is not
    /// offered, in words its row and page show.
    pub fn plan(&self, choice: Choice) -> Result<Plan, PlanError> {
        if self.uses_variables {
            return Err(PlanError::Variables);
        }
        let local = choice == Choice::Local || self.remote().is_none();
        if !local && let Some(remote) = self.remote() {
            return keepable(remote_plan(self, remote));
        }
        if let Some((package, runner)) = self.package() {
            return package_plan(self, package, runner).and_then(keepable);
        }
        if let Some(package) = self.packages.first() {
            let kind = if package.kind.is_empty() {
                "these"
            } else {
                package.kind.as_str()
            };
            // What stops a package of a kind Glint runs is something else than its kind.
            if let Some(package) = self.packages.iter().find(|p| p.runner().is_some()) {
                let kind = package.kind.clone();
                return Err(if package.over_stdio() {
                    PlanError::NoVersion(kind)
                } else {
                    PlanError::OverHttp(kind)
                });
            }
            return Err(PlanError::PackageKind(kind.to_owned()));
        }
        Err(PlanError::Nothing)
    }
}

/// `plan`, unless a secret of it has a name the keychain cannot hold (`${secret:NAME}` takes
/// letters, digits, `_`, `-` and `.`).
fn keepable(plan: Plan) -> Result<Plan, PlanError> {
    let bad = plan.fields.iter().find(|field| {
        field.secret
            && (field.key.is_empty()
                || !field
                    .key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
    });
    match bad {
        Some(field) => Err(PlanError::SecretName(field.key.clone())),
        None => Ok(plan),
    }
}

/// Why a server is not offered, in words its row and page show.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// `${…}` in its record.
    #[error("Uses variables Glint does not take from the registry.")]
    Variables,
    /// Its packages are of a kind Glint has no runner for ("these": it does not say which).
    #[error("Glint cannot run {0} packages yet.")]
    PackageKind(String),
    /// Its package of this kind is a server that listens on an address of this computer.
    #[error("Its {0} package works over HTTP, which Glint cannot start yet.")]
    OverHttp(String),
    /// Its package of this kind is not pinned to one release.
    #[error("Its {0} package does not name one version, so Glint does not run it.")]
    NoVersion(String),
    /// No remote and no package.
    #[error("Names nothing Glint can run.")]
    Nothing,
    /// A secret by a name the keychain cannot hold.
    #[error("Names a secret Glint cannot keep: {0}.")]
    SecretName(String),
    /// Other programs could read the secret there.
    #[error("Puts a secret on its command line, which Glint does not do.")]
    SecretOnCommandLine,
}

/// What a review's fields still lack.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FillError {
    /// The label of a required field with nothing in it.
    #[error("{0}")]
    Empty(String),
    /// The label of a plain field whose value would be read as a variable.
    #[error("{0} cannot hold ${{, which Glint would read as a variable.")]
    Variable(String),
}

/// Which way to install a server that has both a remote and a package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Its remote when it has one, else its package.
    Offered,
    /// Its package ("Run it locally instead").
    Local,
}

/// What installing a registry server writes, before the review's fields are filled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// How it runs.
    pub runner: Runner,
    /// The program a local one runs (`npx`, `uvx`, `docker`).
    pub command: Option<String>,
    /// Its arguments, each made of literal text and fields.
    pub args: Vec<Template>,
    /// A remote's address.
    pub url: Option<Template>,
    /// A remote over server-sent events rather than streamable HTTP.
    pub sse: bool,
    /// Where in [`Self::args`] a Docker image's `-e NAME` arguments go: before the image.
    pub env_flags_at: Option<usize>,
    /// A remote's headers.
    pub headers: Vec<(String, Template)>,
    /// A local one's environment.
    pub env: Vec<(String, Template)>,
    /// What the review asks, in order.
    pub fields: Vec<Field>,
    /// What it reaches on this computer that a Docker image should not, each with its
    /// sentence: "Gives the container your files: -v /:/host".
    pub reaches: Vec<String>,
    /// `from` of the entry: `registry:<name>@<version>`.
    pub from: String,
}

/// A value of the entry: literal text and the review's fields, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Template(pub Vec<Piece>);

/// A part of a [`Template`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Text as it is.
    Text(String),
    /// The review's field of this key.
    Field(String),
}

/// A field of the review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Its key, unique in the plan; a secret one's is also its secret's name.
    pub key: String,
    /// Its label: the variable's or header's name, or the argument's hint.
    pub label: String,
    /// What it is.
    pub description: String,
    /// Install waits until it is filled.
    pub required: bool,
    /// Masked, and kept in the keychain as `${secret:<key>}`.
    pub secret: bool,
    /// What it starts with.
    pub default: Option<String>,
    /// The values it may take.
    pub choices: Vec<String>,
}

/// What [`Plan::entry`] gives: the server and the secrets to keep in the keychain first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    /// The server, named as given, with `${secret:…}` for its secrets.
    pub server: McpServer,
    /// The secrets, by name, for the keychain.
    pub secrets: Vec<(String, String)>,
    /// `from` of the entry.
    pub from: String,
}

impl Template {
    fn text(text: &str) -> Self {
        Template(vec![Piece::Text(text.to_owned())])
    }

    /// The template as the review shows it before it is filled: a field as `<label>`.
    pub fn preview(&self, fields: &[Field]) -> String {
        self.0
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => text.clone(),
                Piece::Field(key) => {
                    let label = fields
                        .iter()
                        .find(|field| field.key == *key)
                        .map_or(key.as_str(), |field| field.label.as_str());
                    format!("<{label}>")
                }
            })
            .collect()
    }

    /// The template filled: a secret field as `${secret:<key>}`, another as its value.
    /// `None` when a field it needs is empty.
    fn fill(&self, fields: &[Field], values: &BTreeMap<String, String>) -> Option<String> {
        let mut out = String::new();
        for piece in &self.0 {
            match piece {
                Piece::Text(text) => out.push_str(text),
                Piece::Field(key) => {
                    let value = values.get(key).map(|value| value.trim()).unwrap_or("");
                    if value.is_empty() {
                        return None;
                    }
                    if fields.iter().any(|field| field.key == *key && field.secret) {
                        out.push_str(&format!("${{secret:{key}}}"));
                    } else {
                        out.push_str(value);
                    }
                }
            }
        }
        Some(out)
    }

    fn fields(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|piece| match piece {
            Piece::Field(key) => Some(key.as_str()),
            Piece::Text(_) => None,
        })
    }
}

impl Plan {
    /// What it runs or where it connects, as the page and the review say it, a field as
    /// `<label>`: "npx -y @acme/mcp-server@1.2.0", "https://mcp.acme.dev/mcp".
    pub fn summary(&self) -> String {
        match (&self.command, &self.url) {
            (_, Some(url)) => url.preview(&self.fields),
            (Some(command), None) => {
                let args: Vec<String> = self
                    .args
                    .iter()
                    .map(|arg| arg.preview(&self.fields))
                    .collect();
                let names: Vec<String> = self.env.iter().map(|(name, _)| name.clone()).collect();
                std::iter::once(command.clone())
                    .chain(self.with_env_flags(args, &names))
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            (None, None) => String::new(),
        }
    }

    /// `args` with a Docker image's `-e NAME` for each of `names` before the image.
    fn with_env_flags(&self, mut args: Vec<String>, names: &[String]) -> Vec<String> {
        if let Some(at) = self.env_flags_at {
            let flags = names
                .iter()
                .flat_map(|name| ["-e".to_owned(), name.clone()]);
            let at = at.min(args.len());
            args.splice(at..at, flags);
        }
        args
    }

    /// The sentence the page and the review say first: "Runs npx -y … as an MCP server
    /// for your agents, with your user's rights. npm fetches the package and its
    /// dependencies, and may run their install scripts." / "Connects your agents to
    /// mcp.acme.dev".
    pub fn what_it_may_do(&self) -> String {
        match self.runner {
            Runner::Remote => {
                let url = self.summary();
                let host = http::host(&url).unwrap_or(url);
                format!("Connects your agents to {host}")
            }
            runner => {
                let fetches = match runner {
                    Runner::Npx => {
                        " npm fetches the package and its dependencies, and may run their \
                         install scripts."
                    }
                    Runner::Uvx => {
                        " uv fetches the package and its dependencies, and may build them."
                    }
                    Runner::Docker => " Docker fetches the image.",
                    Runner::Remote => "",
                };
                format!(
                    "Runs {} as an MCP server for your agents, with your user's rights.{fetches}",
                    self.summary()
                )
            }
        }
    }

    /// The fields that must be filled and are empty in `values`, by label.
    pub fn missing(&self, values: &BTreeMap<String, String>) -> Vec<String> {
        self.fields
            .iter()
            .filter(|field| {
                field.required && values.get(&field.key).is_none_or(|v| v.trim().is_empty())
            })
            .map(|field| field.label.clone())
            .collect()
    }

    /// What Docker's own arguments reach on this computer with `values` filled in (a
    /// field left empty shows as its placeholder); nothing for a plan without Docker.
    pub fn reaches_for(&self, values: &BTreeMap<String, String>) -> Vec<String> {
        let Some(at) = self.env_flags_at else {
            return Vec::new();
        };
        let args: Vec<String> = self.args[..at.min(self.args.len())]
            .iter()
            .map(|arg| {
                arg.fill(&self.fields, values)
                    .unwrap_or_else(|| arg.preview(&self.fields))
            })
            .collect();
        docker_reaches(&args)
    }

    /// The entry named `name` with `values` from the review's fields (by key), and the
    /// secrets to keep; or the label of a required field still empty.
    pub fn entry(
        &self,
        name: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<Install, FillError> {
        if let Some(label) = self.missing(values).into_iter().next() {
            return Err(FillError::Empty(label));
        }
        // A plain field's value is text in the entry, where `${` starts a variable.
        if let Some(field) = self.fields.iter().find(|field| {
            !field.secret
                && values
                    .get(&field.key)
                    .is_some_and(|value| value.contains("${"))
        }) {
            return Err(FillError::Variable(field.label.clone()));
        }
        // An optional value left empty leaves out what it fills: an argument, a
        // variable, a header.
        let mut server = match &self.url {
            Some(url) => {
                let transport = if self.sse {
                    Transport::Sse
                } else {
                    Transport::Http
                };
                let url = url
                    .fill(&self.fields, values)
                    .ok_or_else(|| FillError::Empty(self.first_empty(url)))?;
                McpServer::remote(name, transport, &url)
            }
            None => McpServer::local(name, self.command.as_deref().unwrap_or_default(), &[]),
        };
        let args: Vec<String> = self
            .args
            .iter()
            .filter_map(|arg| arg.fill(&self.fields, values))
            .collect();
        for (key, value) in &self.env {
            if let Some(value) = value.fill(&self.fields, values) {
                server.env.insert(key.clone(), value);
            }
        }
        for (key, value) in &self.headers {
            if let Some(value) = value.fill(&self.fields, values) {
                server.headers.insert(key.clone(), value);
            }
        }
        // A Docker image is given each variable set by name only (`-e NAME`), so it
        // reaches the container from the environment and not the command line.
        let names: Vec<String> = server.env.keys().cloned().collect();
        server.args = self.with_env_flags(args, &names);
        let secrets = self
            .fields
            .iter()
            .filter(|field| field.secret)
            .filter_map(|field| {
                let value = values.get(&field.key)?.trim();
                (!value.is_empty()).then(|| (field.key.clone(), value.to_owned()))
            })
            .collect();
        Ok(Install {
            server,
            secrets,
            from: self.from.clone(),
        })
    }

    fn first_empty(&self, template: &Template) -> String {
        template
            .fields()
            .find_map(|key| self.fields.iter().find(|field| field.key == key))
            .map_or_else(String::new, |field| field.label.clone())
    }
}

/// The plan of `server`'s `remote`.
fn remote_plan(server: &RegistryServer, remote: &Remote) -> Plan {
    let mut fields = Vec::new();
    let url = template(&remote.url, &remote.variables, &mut fields);
    let mut headers = Vec::new();
    for header in &remote.headers {
        let value = match &header.value {
            Some(value) => template(value, &header.variables, &mut fields),
            None => {
                add_field(&mut fields, &header.name, header);
                Template(vec![Piece::Field(header.name.clone())])
            }
        };
        headers.push((header.name.clone(), value));
    }
    Plan {
        runner: Runner::Remote,
        command: None,
        args: Vec::new(),
        url: Some(url),
        sse: remote.kind == "sse",
        env_flags_at: None,
        headers,
        env: Vec::new(),
        fields,
        reaches: Vec::new(),
        from: format!("registry:{}@{}", server.name, server.version),
    }
}

/// The plan of `server`'s `package`, run by `runner`.
fn package_plan(
    server: &RegistryServer,
    package: &Package,
    runner: Runner,
) -> Result<Plan, PlanError> {
    let mut fields = Vec::new();
    let mut env = Vec::new();
    for variable in &package.env {
        let value = match &variable.value {
            Some(value) => template(value, &variable.variables, &mut fields),
            None => {
                add_field(&mut fields, &variable.name, variable);
                Template(vec![Piece::Field(variable.name.clone())])
            }
        };
        env.push((variable.name.clone(), value));
    }
    let mut runtime = Vec::new();
    let arguments = |list: &[Argument],
                     out: &mut Vec<Template>,
                     env: &mut Vec<(String, Template)>,
                     fields: &mut Vec<Field>|
     -> Result<(), PlanError> {
        for argument in list {
            // A Docker `-e NAME=value` is a variable of the container: it goes into
            // the environment, so a secret in it stays off the command line.
            if runner == Runner::Docker
                && matches!(argument.flag.as_deref(), Some("-e" | "--env"))
                && let Some((name, value)) = argument
                    .input
                    .value
                    .as_deref()
                    .and_then(|value| value.split_once('='))
            {
                env.push((
                    name.to_owned(),
                    template(value, &argument.input.variables, fields),
                ));
                continue;
            }
            let value = match &argument.input.value {
                Some(value) => Some(template(value, &argument.input.variables, fields)),
                None if argument.flag.is_some()
                    && argument.hint.is_none()
                    && argument.input.default.is_none()
                    && !argument.input.required =>
                {
                    // A flag alone (`--read-only`).
                    None
                }
                None => {
                    let key = argument
                        .hint
                        .clone()
                        .or_else(|| {
                            argument
                                .flag
                                .as_deref()
                                .map(|flag| flag.trim_start_matches('-').to_owned())
                        })
                        .unwrap_or_else(|| format!("argument {}", fields.len() + 1));
                    add_field(fields, &key, &argument.input);
                    Some(Template(vec![Piece::Field(key)]))
                }
            };
            let secret = value.as_ref().is_some_and(|value| {
                value
                    .fields()
                    .any(|key| fields.iter().any(|field| field.key == key && field.secret))
            });
            if secret {
                return Err(PlanError::SecretOnCommandLine);
            }
            match (&argument.flag, value) {
                (Some(flag), Some(value)) => {
                    // `--port=8080` stays one argument when the registry wrote it so.
                    out.push(Template::text(flag));
                    out.push(value);
                }
                (Some(flag), None) => out.push(Template::text(flag)),
                (None, Some(value)) => out.push(value),
                (None, None) => {}
            }
        }
        Ok(())
    };
    arguments(
        &package.runtime_arguments,
        &mut runtime,
        &mut env,
        &mut fields,
    )?;
    let mut after = Vec::new();
    arguments(
        &package.package_arguments,
        &mut after,
        &mut env,
        &mut fields,
    )?;
    let (command, mut args) = match runner {
        Runner::Npx => (
            "npx",
            vec![Template::text("-y")]
                .into_iter()
                .chain(runtime)
                .chain([Template::text(&format!(
                    "{}@{}",
                    package.identifier, package.version
                ))])
                .collect::<Vec<_>>(),
        ),
        Runner::Uvx => (
            "uvx",
            runtime
                .into_iter()
                .chain([Template::text(&format!(
                    "{}=={}",
                    package.identifier, package.version
                ))])
                .collect(),
        ),
        Runner::Docker => (
            "docker",
            ["run", "-i", "--rm"]
                .into_iter()
                .map(Template::text)
                .chain(runtime)
                .chain([Template::text(&image(
                    &package.identifier,
                    &package.version,
                ))])
                .collect(),
        ),
        Runner::Remote => unreachable_remote(),
    };
    // Before the image, which is last so far.
    let env_flags_at = (runner == Runner::Docker).then(|| args.len().saturating_sub(1));
    // Docker's own arguments, before the image; what follows it is the program's.
    let reaches = match env_flags_at {
        Some(at) => docker_reaches(
            &args[..at]
                .iter()
                .map(|arg| arg.preview(&fields))
                .collect::<Vec<_>>(),
        ),
        None => Vec::new(),
    };
    args.extend(after);
    Ok(Plan {
        runner,
        command: Some(command.to_owned()),
        args,
        url: None,
        sse: false,
        env_flags_at,
        headers: Vec::new(),
        env,
        fields,
        reaches,
        from: format!("registry:{}@{}", server.name, server.version),
    })
}

/// A package plan is never of a remote: [`RegistryServer::package`] gives only the
/// three local runners. Kept apart so the match above stays whole without a panic.
fn unreachable_remote() -> (&'static str, Vec<Template>) {
    ("", Vec::new())
}

/// An OCI image with its version: `ghcr.io/acme/mcp:1.2.0`; one that names a tag or a
/// digest already stays as it is.
fn image(identifier: &str, version: &str) -> String {
    let last = identifier.rsplit('/').next().unwrap_or(identifier);
    if last.contains(':') || identifier.contains('@') {
        identifier.to_owned()
    } else {
        format!("{identifier}:{version}")
    }
}

/// `text` with its `{variables}` as fields (added to `fields` once each).
fn template(text: &str, variables: &BTreeMap<String, Input>, fields: &mut Vec<Field>) -> Template {
    let mut pieces = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|at| open + at) else {
            break;
        };
        let name = &rest[open + 1..close];
        let Some(variable) = variables.get(name) else {
            // Not a variable the registry names: text as it is.
            pieces.push(Piece::Text(rest[..=close].to_owned()));
            rest = &rest[close + 1..];
            continue;
        };
        if open > 0 {
            pieces.push(Piece::Text(rest[..open].to_owned()));
        }
        add_field(fields, name, variable);
        pieces.push(Piece::Field(name.to_owned()));
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest.to_owned()));
    }
    Template(pieces)
}

fn add_field(fields: &mut Vec<Field>, key: &str, input: &Input) {
    if fields.iter().any(|field| field.key == key) {
        return;
    }
    fields.push(Field {
        key: key.to_owned(),
        label: key.to_owned(),
        description: input.description.clone(),
        required: input.required,
        secret: input.secret,
        default: input.default.clone(),
        choices: input.choices.clone(),
    });
}

/// The arguments of `docker run` that reach this computer, each with its sentence.
pub fn docker_reaches(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut ix = 0;
    while ix < args.len() {
        let arg = args[ix].as_str();
        let (flag, beside) = docker_option(arg);
        let value = beside.unwrap_or_else(|| args.get(ix + 1).map_or("", String::as_str));
        // As the command has it: a value of its own argument stands after a space.
        let shown = if beside.is_some() || value.is_empty() {
            arg.to_owned()
        } else {
            format!("{arg} {value}")
        };
        let said = match flag {
            "--privileged" => Some("Gives the container this computer: --privileged".to_owned()),
            "-v" | "--volume" | "--mount" if value.contains("docker.sock") => {
                Some(format!("Gives the container Docker itself: {shown}"))
            }
            "-v" | "--volume" | "--mount" => {
                Some(format!("Gives the container your files: {shown}"))
            }
            "--network" | "--net" if value == "host" => Some(format!(
                "Gives the container this computer's network: {shown}"
            )),
            "--pid" if value == "host" => Some(format!(
                "Lets the container see this computer's programs: {shown}"
            )),
            "--cap-add" => Some(format!("Gives the container more rights: {shown}")),
            "--device" => Some(format!("Gives the container a device: {shown}")),
            _ => None,
        };
        let consumed = said.is_some() && beside.is_none() && flag != "--privileged";
        if let Some(said) = said {
            out.push(said);
        } else if arg.contains("docker.sock") {
            out.push(format!("Gives the container Docker itself: {arg}"));
        }
        ix += if consumed { 2 } else { 1 };
    }
    out
}

/// An argument as Docker reads it: the option, and its value when the same argument holds it.
/// One dash can hold several switches and then an option with its value: `-itv/:/host` is
/// `-i -t -v /:/host`. Of the short options only the volume reaches this computer.
fn docker_option(arg: &str) -> (&str, Option<&str>) {
    match arg.strip_prefix('-') {
        Some(long) if long.starts_with('-') => match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (arg, None),
        },
        Some(short) => match short.trim_start_matches(['d', 'i', 't', 'P', 'q']) {
            "v" => ("-v", None),
            volume if volume.starts_with('v') => {
                let value = &volume[1..];
                ("-v", Some(value.strip_prefix('=').unwrap_or(value)))
            }
            _ => (arg, None),
        },
        None => (arg, None),
    }
}

/// A version that names one release: not empty, not `latest`, no range.
fn pinned(version: &str) -> bool {
    !version.is_empty()
        && version != "latest"
        && version
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '_' | '-'))
}

/// The name a server of the registry gets in Glint: the last part of its name, made a
/// name every agent takes ([`agent_name`]), with `-2`, `-3` when `taken` has it.
pub fn glint_name(registry_name: &str, taken: &[String]) -> String {
    let last = registry_name.rsplit('/').next().unwrap_or(registry_name);
    let base = agent_name(last);
    let is_taken = |name: &str| taken.iter().any(|other| other == name);
    if !is_taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|name| !is_taken(name))
        .unwrap_or(base)
}

/// The registry server and version an entry's `from` names (`registry:<name>@<version>`).
pub fn from_parts(from: &str) -> Option<(&str, &str)> {
    from.strip_prefix("registry:")?.rsplit_once('@')
}

/// One record of the list API (`{server, _meta}`) read; `None` when it is not one.
pub fn parse_record(record: &Value) -> Option<RegistryServer> {
    let server = record.get("server")?;
    let text = |value: &Value, key: &str| -> Option<String> {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let name = text(server, "name")?;
    let version = text(server, "version")?;
    let published = record
        .get("_meta")
        .and_then(|meta| meta.get(OFFICIAL))
        .and_then(|official| text(official, "publishedAt"));
    let icon = server
        .get("icons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|icon| text(icon, "src"))
        .filter(|src| src.starts_with("https://"));
    let list = |value: &Value, key: &str| -> Vec<Value> {
        value
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let remotes = list(server, "remotes")
        .iter()
        .filter_map(|remote| {
            Some(Remote {
                kind: text(remote, "type")?,
                url: text(remote, "url")?,
                headers: list(remote, "headers").iter().filter_map(input).collect(),
                variables: variables(remote),
            })
        })
        .collect();
    let packages = list(server, "packages")
        .iter()
        .filter_map(|package| {
            Some(Package {
                kind: text(package, "registryType").unwrap_or_default(),
                identifier: text(package, "identifier")?,
                version: text(package, "version").unwrap_or_default(),
                transport: package
                    .get("transport")
                    .and_then(|transport| text(transport, "type"))
                    .unwrap_or_default(),
                runtime_arguments: list(package, "runtimeArguments")
                    .iter()
                    .filter_map(argument)
                    .collect(),
                package_arguments: list(package, "packageArguments")
                    .iter()
                    .filter_map(argument)
                    .collect(),
                env: list(package, "environmentVariables")
                    .iter()
                    .filter_map(input)
                    .collect(),
            })
        })
        .collect();
    Some(RegistryServer {
        title: text(server, "title"),
        description: text(server, "description").unwrap_or_default(),
        repository: server
            .get("repository")
            .and_then(|repository| text(repository, "url"))
            .filter(|url| url.starts_with("https://")),
        website: text(server, "websiteUrl").filter(|url| url.starts_with("https://")),
        icon,
        published,
        remotes,
        packages,
        uses_variables: has_variables(server),
        name,
        version,
    })
}

/// A value the server asks for, read.
fn input(value: &Value) -> Option<Input> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
    Some(Input {
        name: text("name").unwrap_or_default(),
        description: text("description").unwrap_or_default(),
        required: flag("isRequired"),
        secret: flag("isSecret"),
        default: text("default"),
        choices: value
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        value: text("value"),
        variables: variables(value),
    })
}

/// The `variables` of a value, by name.
fn variables(value: &Value) -> BTreeMap<String, Input> {
    value
        .get("variables")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, variable)| {
            let mut variable = input(variable)?;
            variable.name = name.clone();
            Some((name.clone(), variable))
        })
        .collect()
}

/// An argument read.
fn argument(value: &Value) -> Option<Argument> {
    let input = input(value)?;
    let named = value.get("type").and_then(Value::as_str) == Some("named");
    Some(Argument {
        flag: named
            .then(|| input.name.clone())
            .filter(|flag| !flag.is_empty()),
        hint: value
            .get("valueHint")
            .and_then(Value::as_str)
            .map(str::to_owned),
        input,
    })
}

/// Whether `${` is in any text of `value`, its keys included.
fn has_variables(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains("${"),
        Value::Array(items) => items.iter().any(has_variables),
        Value::Object(map) => map
            .iter()
            .any(|(key, value)| key.contains("${") || has_variables(value)),
        _ => false,
    }
}

/// A page of the list API.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// Its servers, in the copy's order.
    pub servers: Vec<RegistryServer>,
    /// The cursor of the next page, when there is one.
    pub next: Option<String>,
    /// When the copy was last brought up to date (RFC 3339).
    pub synced_at: Option<String>,
    /// False while the copy's first whole pass is not finished.
    pub complete: bool,
}

/// Why a page of the list API could not be read.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// The copy did not give it.
    #[error(transparent)]
    Http(#[from] http::Error),
    #[error("the MCP Registry's answer is not JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// JSON, and not a list of servers.
    #[error("the MCP Registry's answer lists no servers")]
    NoServers,
}

/// A page of the list API read from its JSON.
pub fn parse_page(text: &str) -> Result<Page, SearchError> {
    let value: Value = serde_json::from_str(text)?;
    let servers = value
        .get("servers")
        .and_then(Value::as_array)
        .ok_or(SearchError::NoServers)?;
    let copy = value.get("_meta").and_then(|meta| meta.get(COPY));
    Ok(Page {
        servers: servers.iter().filter_map(parse_record).collect(),
        next: value
            .get("metadata")
            .and_then(|metadata| metadata.get("nextCursor"))
            .and_then(Value::as_str)
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_owned),
        synced_at: copy
            .and_then(|copy| copy.get("syncedAt"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        // A subregistry that says nothing of itself is taken as whole.
        complete: copy
            .and_then(|copy| copy.get("complete"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

/// The address of a page of `base`'s list for `words`, from `cursor`.
pub fn page_url(base: &str, words: &str, cursor: Option<&str>) -> String {
    let mut url = format!("{}/v0.1/servers?limit={PAGE}", base.trim_end_matches('/'));
    if !words.trim().is_empty() {
        url.push_str("&search=");
        url.push_str(&encode(words.trim()));
    }
    if let Some(cursor) = cursor {
        url.push_str("&cursor=");
        url.push_str(&encode(cursor));
    }
    url
}

/// Asks `base` (the copy) for a page of servers matching `words`, from `cursor`. Over
/// HTTPS only (or `http://` on this machine, for tests). Blocks: run it off the UI thread.
pub fn search(base: &str, words: &str, cursor: Option<&str>) -> Result<Page, SearchError> {
    let url = page_url(base, words, cursor);
    let patience = Patience {
        total: Some(Duration::from_secs(30)),
        per_read: Duration::from_secs(15),
    };
    let response = http::get(&url, "the MCP Registry", patience)?;
    let text = response
        .into_body()
        .with_config()
        .limit(MAX_ANSWER)
        .read_to_string()
        .map_err(|error| http::Error::network("the MCP Registry", error))?;
    parse_page(&text)
}

/// `text` for a query string: letters, digits and `-._~` as they are.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
