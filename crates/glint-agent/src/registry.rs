//! The ACP registry (agentclientprotocol.com/get-started/registry): the agents it lists, checked,
//! kept on disk and read again.
//!
//! - [`Registry::parse`] reads the registry's JSON. An entry that does not
//!   parse, or whose fields could leave Glint's folders or pass for an option,
//!   is left out; the rest is used.
//! - [`load`] reads it from its address, or the copy kept in the cache folder
//!   when the address does not answer, and keeps what it read.
//! - [`RegistryAgent::distribution`] picks how an agent starts on this system:
//!   its build, else its npx package, else its uvx one.
//! - [`Notes`] remembers where each added agent comes from, so a changed
//!   registry cannot swap what runs on its own.
//!
//! Everything that reads the network or the disk blocks: call it off the UI
//! thread.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use glint_platform::Platform;
use glint_platform::error::Shared;
use serde_json::{Map, Value, json};

use crate::http::{self, Patience};

/// The registry's address (`glint.agent.registry` by default).
pub const DEFAULT_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// Larger than this is no registry (the real one is under 100 KiB).
pub const MAX_SIZE: u64 = 4 * 1024 * 1024;

/// Larger than this is no icon (they are 16×16 SVGs).
pub const MAX_ICON: u64 = 64 * 1024;

/// How old the copy may be when an agent from it starts (the registry is
/// updated hourly).
pub const REFRESH: Duration = Duration::from_secs(60 * 60);

/// How long reading the registry may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The registry's own entries for agents Glint has built in: Cursor is driven
/// as it is, and Glint talks to Claude Code and Codex over their own protocols
/// rather than through these adapters (two "Codex" rows would mislead).
pub const BUILT_IN: [&str; 3] = ["cursor", "claude-acp", "codex-acp"];

/// The registry as Glint takes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registry {
    /// Its agents, in its order.
    pub agents: Vec<RegistryAgent>,
}

/// One agent of the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryAgent {
    /// Lower-case letters, digits and `-` (`github-copilot-cli`).
    pub id: String,
    /// "GitHub Copilot".
    pub name: String,
    /// The version it names ("1.0.116"): its packages and builds are of it.
    pub version: String,
    /// One line about it.
    pub description: String,
    /// Who makes it: the first author without the address in `<…>`, or the
    /// host of its website when that author is only an address.
    pub maker: Option<String>,
    pub website: Option<String>,
    pub repository: Option<String>,
    pub license: Option<String>,
    /// Its icon (an SVG in one color, `currentColor`).
    pub icon: Option<String>,
    /// Its builds by the key of a system ([`platform_key`]).
    pub builds: BTreeMap<String, Build>,
    /// Its npm package, run through `npx`.
    pub npx: Option<Package>,
    /// Its PyPI package, run through `uvx`.
    pub uvx: Option<Package>,
}

/// A build of an agent for one system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// Where it is downloaded from (`https://`).
    pub archive: String,
    /// The archive's SHA-256, lower-case hex, where the registry lists one.
    pub sha256: Option<String>,
    /// The program in the unpacked archive, relative to its folder
    /// (`./opencode`).
    pub cmd: String,
    /// Its arguments (`["acp"]`).
    pub args: Vec<String>,
    /// Variables it is started with.
    pub env: BTreeMap<String, String>,
}

/// A package run through `npx` or `uvx`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// With the version the registry pins (`@github/copilot@1.0.116`,
    /// `fast-agent-acp==0.10.66`).
    pub package: String,
    /// Its arguments (`["--acp"]`).
    pub args: Vec<String>,
    /// Variables it is started with.
    pub env: BTreeMap<String, String>,
}

/// How an agent starts on a system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distribution<'a> {
    Build(&'a Build),
    Npx(&'a Package),
    Uvx(&'a Package),
}

/// What kind of file a build's archive is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `.tar.gz`, `.tgz`.
    TarGz,
    /// `.zip`.
    Zip,
    /// The program itself.
    Raw,
    /// An archive Glint cannot unpack yet (`tar.bz2`).
    Unsupported(&'static str),
}

/// Where an agent's program comes from: its package without the version, or
/// where its build downloads from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Npm(String),
    PyPi(String),
    /// The host of the build's archive and, on a host every repository shares
    /// (github.com), the repository too: `github.com/anomalyco/opencode`.
    Build(String),
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::Npm(package) => write!(f, "npm package {package}"),
            Origin::PyPi(package) => write!(f, "PyPI package {package}"),
            Origin::Build(address) => write!(f, "{address}"),
        }
    }
}

/// Why the registry could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server did not give it.
    #[error(transparent)]
    Http(#[from] http::Error),
    #[error("the ACP registry is not JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// JSON, and not the registry's.
    #[error("the ACP registry lists no agents")]
    NoAgents,
}

/// What is wrong with one entry, which is left out (for the log).
#[derive(Debug, thiserror::Error)]
enum EntryError {
    #[error("no {0}")]
    Missing(&'static str),
    #[error("the id {0:?} is not lower-case letters, digits and -")]
    Id(String),
    #[error("the version {0:?} is not letters, digits, ., + and -")]
    Version(String),
    #[error("{0} is not an object")]
    NotAnObject(&'static str),
    #[error("{system}: {source}")]
    Build {
        system: String,
        source: Box<EntryError>,
    },
    #[error("no way to start it")]
    NoStart,
    #[error("an argument is not text")]
    Argument,
    #[error("args is not a list")]
    Arguments,
    #[error("{0:?} is no variable's name")]
    VariableName(String),
    #[error("{0} is not text")]
    VariableValue(String),
    #[error("the archive's address {0:?} could lead somewhere else")]
    ArchivePath(String),
    #[error("{0:?} is on GitHub but not a release of its repository")]
    NotARelease(String),
    #[error("cmd {0:?} leaves its folder")]
    Command(String),
    #[error("sha256 is not 64 hex digits")]
    Checksum,
    #[error("the package {package:?} is not a name at the version {version}")]
    Package { package: String, version: String },
}

impl Registry {
    /// Reads the registry's JSON. Only a file that is not the registry at all
    /// (not JSON, no `agents`) is an error; a bad entry is left out.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let value: Value = serde_json::from_str(text)?;
        let entries = value
            .get("agents")
            .and_then(Value::as_array)
            .ok_or(Error::NoAgents)?;
        let agents = entries
            .iter()
            .filter_map(|entry| match agent(entry) {
                Ok(agent) => Some(agent),
                Err(why) => {
                    let id = entry.get("id").and_then(Value::as_str).unwrap_or("?");
                    log::debug!("ACP registry: left out {id}: {why}");
                    None
                }
            })
            .collect();
        Ok(Self { agents })
    }

    /// The agent `id`, Glint's own entries included.
    pub fn get(&self, id: &str) -> Option<&RegistryAgent> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    /// The agents a person can add: all but [`BUILT_IN`].
    pub fn offered(&self) -> impl Iterator<Item = &RegistryAgent> {
        self.agents.iter().filter(|agent| !agent.is_built_in())
    }
}

impl RegistryAgent {
    /// Whether this is the registry's entry for an agent Glint has built in.
    pub fn is_built_in(&self) -> bool {
        BUILT_IN.contains(&self.id.as_str())
    }

    /// How it starts on the system `key` ([`platform_key`]; `None`: a system
    /// the registry has no key for): its build for that system, else its npx
    /// package, else its uvx one. A build Glint cannot unpack gives way to a
    /// package when there is one.
    pub fn distribution(&self, key: Option<&str>) -> Option<Distribution<'_>> {
        let build = key.and_then(|key| self.builds.get(key));
        let package = self
            .npx
            .as_ref()
            .map(Distribution::Npx)
            .or_else(|| self.uvx.as_ref().map(Distribution::Uvx));
        match build {
            Some(build) if !matches!(build.format(), Format::Unsupported(_)) => {
                Some(Distribution::Build(build))
            }
            Some(build) => package.or(Some(Distribution::Build(build))),
            None => package,
        }
    }

    /// Why it cannot be added on the system `key` though it lists a way to
    /// start there: its build is in a format Glint cannot unpack yet (the
    /// picker's Soon tag says so).
    pub fn blocked(&self, key: Option<&str>) -> Option<String> {
        match self.distribution(key)? {
            Distribution::Build(build) => match build.format() {
                Format::Unsupported(format) => {
                    Some(format!("Glint cannot unpack .{format} archives yet"))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Where its program comes from on the system `key`.
    pub fn origin(&self, key: Option<&str>) -> Option<Origin> {
        Some(match self.distribution(key)? {
            Distribution::Build(build) => Origin::Build(build_origin(&build.archive)?),
            Distribution::Npx(package) => Origin::Npm(package_name(&package.package).to_string()),
            Distribution::Uvx(package) => Origin::PyPi(package_name(&package.package).to_string()),
        })
    }
}

impl Build {
    /// What kind of file its archive is, by the address's ending; a build
    /// with none of the archive endings is the program itself.
    pub fn format(&self) -> Format {
        let path = self
            .archive
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if path.ends_with(".tar.gz") || path.ends_with(".tgz") {
            Format::TarGz
        } else if path.ends_with(".zip") {
            Format::Zip
        } else if path.ends_with(".tar.bz2") || path.ends_with(".tbz2") {
            Format::Unsupported("tar.bz2")
        } else if path.ends_with(".tar.xz") || path.ends_with(".txz") {
            Format::Unsupported("tar.xz")
        } else {
            Format::Raw
        }
    }
}

/// A package without the version it is pinned at: `@scope/name@1.2.3` →
/// `@scope/name`, `name==1.0` → `name`.
pub fn package_name(package: &str) -> &str {
    let package = package.split("==").next().unwrap_or(package);
    // A scope's own `@` is the first character.
    match package.get(1..).and_then(|rest| rest.find('@')) {
        Some(at) => &package[..at + 1],
        None => package,
    }
}

/// The registry's key of a system (`darwin-aarch64`); `arch` is
/// [`std::env::consts::ARCH`]'s value. Glint's own Linux build needs glibc, so
/// the plain Linux keys, as the registry's FORMAT.md advises; the `-musl` ones
/// are not used.
pub fn platform_key(platform: Platform, arch: &str) -> Option<&'static str> {
    Some(match (platform, arch) {
        (Platform::Mac, "aarch64") => "darwin-aarch64",
        (Platform::Mac, "x86_64") => "darwin-x86_64",
        (Platform::Linux, "aarch64") => "linux-aarch64",
        (Platform::Linux, "x86_64") => "linux-x86_64",
        (Platform::Windows, "aarch64") => "windows-aarch64",
        (Platform::Windows, "x86_64") => "windows-x86_64",
        _ => return None,
    })
}

/// The key of the system Glint runs on.
pub fn this_system() -> Option<&'static str> {
    platform_key(Platform::native(), std::env::consts::ARCH)
}

/// A system as a sentence names it ("Windows on Arm").
pub fn system_name(key: &str) -> Option<String> {
    Some(
        match key {
            "darwin-aarch64" => "a Mac with Apple silicon",
            "darwin-x86_64" => "an Intel Mac",
            "linux-aarch64" => "Linux on Arm",
            "linux-x86_64" => "Linux on x86-64",
            "windows-aarch64" => "Windows on Arm",
            "windows-x86_64" => "Windows on x86-64",
            _ => return None,
        }
        .to_string(),
    )
}

// ----- reading one entry -----

fn text_field(entry: &Value, key: &str) -> Option<String> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn agent(entry: &Value) -> Result<RegistryAgent, EntryError> {
    let id = text_field(entry, "id").ok_or(EntryError::Missing("id"))?;
    if !is_id(&id) {
        return Err(EntryError::Id(id));
    }
    let name = text_field(entry, "name").ok_or(EntryError::Missing("name"))?;
    let version = text_field(entry, "version").ok_or(EntryError::Missing("version"))?;
    if !is_version(&version) {
        return Err(EntryError::Version(version));
    }
    let website = text_field(entry, "website").filter(|url| http::allowed(url));
    let repository = text_field(entry, "repository").filter(|url| http::allowed(url));
    let distribution = entry
        .get("distribution")
        .and_then(Value::as_object)
        .ok_or(EntryError::Missing("distribution"))?;
    let mut builds = BTreeMap::new();
    if let Some(binary) = distribution.get("binary") {
        let binary = binary
            .as_object()
            .ok_or(EntryError::NotAnObject("binary"))?;
        for (key, build) in binary {
            let build = self::build(build).map_err(|source| EntryError::Build {
                system: key.clone(),
                source: Box::new(source),
            })?;
            if http::allowed(&build.archive) {
                builds.insert(key.clone(), build);
            } else {
                log::debug!("ACP registry: {id} {key}: {} is not https", build.archive);
            }
        }
    }
    let npx = distribution
        .get("npx")
        .map(|value| package(value, "npx", &version))
        .transpose()?;
    let uvx = distribution
        .get("uvx")
        .map(|value| package(value, "uvx", &version))
        .transpose()?;
    if builds.is_empty() && npx.is_none() && uvx.is_none() {
        return Err(EntryError::NoStart);
    }
    Ok(RegistryAgent {
        maker: maker(entry, website.as_deref()),
        description: text_field(entry, "description").unwrap_or_default(),
        license: text_field(entry, "license"),
        icon: text_field(entry, "icon").filter(|url| http::allowed(url)),
        id,
        name,
        version,
        website,
        repository,
        builds,
        npx,
        uvx,
    })
}

fn strings(value: Option<&Value>) -> Result<Vec<String>, EntryError> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or(EntryError::Argument)
            })
            .collect(),
        Some(_) => Err(EntryError::Arguments),
    }
}

fn env(value: Option<&Value>) -> Result<BTreeMap<String, String>, EntryError> {
    match value {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(vars)) => vars
            .iter()
            .map(|(name, value)| {
                if !is_variable_name(name) {
                    return Err(EntryError::VariableName(name.clone()));
                }
                value
                    .as_str()
                    .map(|value| (name.clone(), value.to_string()))
                    .ok_or_else(|| EntryError::VariableValue(name.clone()))
            })
            .collect(),
        Some(_) => Err(EntryError::NotAnObject("env")),
    }
}

fn build(value: &Value) -> Result<Build, EntryError> {
    let archive = text_field(value, "archive").ok_or(EntryError::Missing("archive"))?;
    if !is_plain_path(&archive) {
        return Err(EntryError::ArchivePath(archive));
    }
    if !is_release_on_github(&archive) {
        return Err(EntryError::NotARelease(archive));
    }
    let cmd = text_field(value, "cmd").ok_or(EntryError::Missing("cmd"))?;
    if !is_inside(&cmd) {
        return Err(EntryError::Command(cmd));
    }
    let sha256 = text_field(value, "sha256").map(|hex| hex.to_ascii_lowercase());
    if let Some(hex) = &sha256
        && !(hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(EntryError::Checksum);
    }
    Ok(Build {
        archive,
        sha256,
        cmd,
        args: strings(value.get("args"))?,
        env: env(value.get("env"))?,
    })
}

fn package(value: &Value, kind: &str, version: &str) -> Result<Package, EntryError> {
    let package = text_field(value, "package").ok_or(EntryError::Missing("package"))?;
    if !is_pinned(&package, kind, version) {
        return Err(EntryError::Package {
            package,
            version: version.to_string(),
        });
    }
    Ok(Package {
        package,
        args: strings(value.get("args"))?,
        env: env(value.get("env"))?,
    })
}

/// Whether `package` is a name at exactly `version`: `@scope/name@1.2.3` (npx)
/// or `name==1.2.3`, `name@1.2.3` (uvx), and nothing npm or uv would read as
/// another package, a URL or a repository (`name@npm:other@1`,
/// `name@https://…`, `name@github:…`). The registry pins every package so.
fn is_pinned(package: &str, kind: &str, version: &str) -> bool {
    let name = if kind == "uvx" {
        package
            .strip_suffix(&format!("=={version}"))
            .or_else(|| package.strip_suffix(&format!("@{version}")))
    } else {
        package.strip_suffix(&format!("@{version}"))
    };
    let Some(name) = name else {
        return false;
    };
    let plain = |part: &str| {
        part.bytes()
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
            && part.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~')
            })
    };
    match name.strip_prefix('@') {
        // A scoped npm name: `@scope/name`.
        Some(scoped) if kind != "uvx" => scoped
            .split_once('/')
            .is_some_and(|(scope, rest)| plain(scope) && plain(rest)),
        Some(_) => false,
        None => plain(name),
    }
}

/// Whether `name` can name a variable: letters, digits and `_`, not starting
/// with a digit. Anything else (a `=`) would set another variable than the one
/// checked.
pub fn is_variable_name(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Whether `id` is an agent id by the registry's rule: lower-case letters,
/// digits and `-`, which also keeps it one folder's name (no `..`, no `/`).
pub fn is_agent_id(id: &str) -> bool {
    is_id(id)
}

/// The registry's rule for an id, which also keeps it a folder's name.
fn is_id(id: &str) -> bool {
    id.bytes()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// A version is one folder's name: no `/`, nothing that starts with `.`.
fn is_version(version: &str) -> bool {
    version
        .bytes()
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-'))
}

/// Whether `path` stays inside the folder it is relative to: not absolute, no
/// drive, no `..`.
fn is_inside(path: &str) -> bool {
    if path.starts_with(['/', '\\']) || path.contains(':') {
        return false;
    }
    path.split(['/', '\\'])
        .all(|part| part != ".." && !part.contains('\0'))
}

/// What follows `scheme://` in `url`, without the query and the fragment: the
/// authority, then the path (`github.com/anomalyco/opencode/…`).
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['?', '#']).next().unwrap_or_default()
}

/// Whether nothing in `url`'s path could take a server to another place than
/// the path reads: no `.` or `..` part, also written with `%2e`, and no `\`,
/// `%2f` or `%5c`, which some servers read as `/`. On github.com that place
/// would be another repository's release, though the address names ours.
fn is_plain_path(url: &str) -> bool {
    let path = path_of(url).to_ascii_lowercase();
    !path.contains('\\')
        && !path.contains("%2f")
        && !path.contains("%5c")
        && path.split('/').all(|part| {
            let part = part.replace("%2e", ".");
            part != "." && part != ".."
        })
}

/// GitHub's hosts. Every repository's files share them, and under a
/// repository's own path they also serve what was pushed to its forks and its
/// pull requests (`raw/<commit>/…`, `archive/<commit>.zip`, the same on
/// `raw.githubusercontent.com` and `codeload.github.com`). Every other host in
/// the registry serves one maker's builds.
const GITHUB_HOSTS: [&str; 2] = ["github.com", "githubusercontent.com"];

/// The host of `url` in lower case, without a final dot (`github.com.` is
/// `github.com`).
fn host_of(url: &str) -> Option<String> {
    http::host(url).map(|host| host.trim_end_matches('.').to_string())
}

fn is_github(host: &str) -> bool {
    GITHUB_HOSTS
        .iter()
        .any(|github| host == *github || host.ends_with(&format!(".{github}")))
}

/// Whether a build at `archive` is one Glint takes from its host: anything on
/// a host that is not GitHub's, and on GitHub only a release of the
/// repository, `github.com/<owner>/<repo>/releases/download/<tag>/<file>` or
/// `…/releases/latest/download/<file>` (`www.github.com` too). Only the
/// repository's own people publish its releases; any other address on GitHub
/// could be a fork's file under the repository's name.
fn is_release_on_github(archive: &str) -> bool {
    let Some(host) = host_of(archive) else {
        // Not an address Glint reads at all: the https check leaves it out.
        return true;
    };
    if !is_github(&host) {
        return true;
    }
    if host != "github.com" && host != "www.github.com" {
        return false;
    }
    let path = path_of(archive).to_ascii_lowercase();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let named = |part: &&str| !part.is_empty();
    match parts.as_slice() {
        [owner, repo, "releases", "download", tag @ .., file] => {
            named(owner) && named(repo) && !tag.is_empty() && tag.iter().all(named) && named(file)
        }
        [owner, repo, "releases", "latest", "download", file] => {
            named(owner) && named(repo) && named(file)
        }
        _ => false,
    }
}

/// Where a build at `archive` downloads from ([`Origin::Build`]): its host,
/// and on GitHub the repository too (`github.com/<owner>/<repo>`, also for
/// `www.github.com`), in lower case, as GitHub reads its names.
fn build_origin(archive: &str) -> Option<String> {
    let host = host_of(archive)?;
    if !is_github(&host) {
        return Some(host);
    }
    let host = host.strip_prefix("www.").unwrap_or(&host);
    // After the authority come the owner and the repository. One that is
    // missing stays empty, so the origin differs from every real one.
    let mut parts = path_of(archive).split('/').skip(1);
    let owner = parts.next().unwrap_or_default();
    let repository = parts.next().unwrap_or_default();
    Some(format!("{host}/{owner}/{repository}").to_ascii_lowercase())
}

/// Who makes an agent (see [`RegistryAgent::maker`]).
fn maker(entry: &Value, website: Option<&str>) -> Option<String> {
    let first = entry
        .get("authors")
        .and_then(Value::as_array)
        .and_then(|authors| authors.first())
        .and_then(Value::as_str)?;
    let without_address = match (first.find('<'), first.rfind('>')) {
        (Some(start), Some(end)) if start < end => {
            format!("{}{}", &first[..start], &first[end + 1..])
        }
        _ => first.to_string(),
    };
    let name = without_address.trim();
    if name.is_empty() || (name.contains('@') && !name.contains(' ')) {
        return website.and_then(http::host);
    }
    Some(name.to_string())
}

// ----- the copy on disk -----

/// Why the registry is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// The person opened the picker: read it now.
    Asked,
    /// An agent from it starts: read it when the copy is more than
    /// [`REFRESH`] old.
    Starting,
}

/// A copy of the registry and when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub registry: Registry,
    pub read_at: SystemTime,
}

/// What [`load`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    /// The registry as last read, here or before.
    pub copy: Option<Copy>,
    /// Why it could not be read now (the copy, if any, is older).
    pub error: Option<Shared<Error>>,
    /// `glint.agent.registry` is `""`: nothing was asked.
    pub off: bool,
}

/// The file the copy is kept in, in the cache folder's `agents`.
const COPY: &str = "registry.json";

/// The copy kept in `dir` (`<cache>/agents`), without asking the address:
/// what an agent with its own `command` reads (its name and page), since the
/// registry is never read for one.
pub fn kept(dir: &Path) -> Option<Copy> {
    read_copy(dir)
}

impl Loaded {
    /// The registry an agent from it may start from: none while
    /// `glint.agent.registry` is off, whose kept copy then only names the
    /// added agents (the card says the registry is off).
    pub fn for_start(&self) -> Option<&Registry> {
        (!self.off)
            .then_some(self.copy.as_ref())
            .flatten()
            .map(|copy| &copy.registry)
    }
}

/// The registry from `address` (`glint.agent.registry`; `""`: off), or the
/// copy kept in `dir` (`<cache>/agents`). `now` decides whether the copy is
/// fresh enough for [`Read::Starting`].
pub fn load(dir: &Path, address: &str, why: Read, now: SystemTime) -> Loaded {
    load_with(dir, address, why, now, TIMEOUT)
}

/// [`load`] with the time a request may take.
pub(crate) fn load_with(
    dir: &Path,
    address: &str,
    why: Read,
    now: SystemTime,
    timeout: Duration,
) -> Loaded {
    let copy = read_copy(dir);
    let address = address.trim();
    if address.is_empty() {
        return Loaded {
            copy,
            error: None,
            off: true,
        };
    }
    let fresh = copy.as_ref().is_some_and(|copy| {
        now.duration_since(copy.read_at)
            .is_ok_and(|age| age < REFRESH)
    });
    if why == Read::Starting && fresh {
        return Loaded {
            copy,
            error: None,
            off: false,
        };
    }
    match fetch(address, timeout) {
        Ok((text, registry)) => {
            if let Err(error) = keep(dir, &text) {
                log::warn!("ACP registry: could not keep a copy: {error}");
            }
            Loaded {
                copy: Some(Copy {
                    registry,
                    read_at: now,
                }),
                error: None,
                off: false,
            }
        }
        Err(error) => Loaded {
            copy,
            error: Some(error.into()),
            off: false,
        },
    }
}

fn fetch(address: &str, timeout: Duration) -> Result<(String, Registry), Error> {
    let what = "the ACP registry";
    let mut response = http::get(
        address,
        what,
        Patience {
            total: Some(timeout),
            per_read: timeout,
        },
    )?;
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_SIZE)
        .read_to_string()
        .map_err(|error| http::Error::network(what, error))?;
    let registry = Registry::parse(&text)?;
    Ok((text, registry))
}

fn read_copy(dir: &Path) -> Option<Copy> {
    let path = dir.join(COPY);
    let read_at = std::fs::metadata(&path).ok()?.modified().ok()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let registry = Registry::parse(&text).ok()?;
    Some(Copy { registry, read_at })
}

fn keep(dir: &Path, text: &str) -> io::Result<()> {
    static PARTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::fs::create_dir_all(dir)?;
    // A part file of its own: another read may be keeping its copy now.
    let part = dir.join(format!(
        "{COPY}.{}-{}.part",
        std::process::id(),
        PARTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&part, text)?;
    std::fs::rename(&part, dir.join(COPY))
}

// ----- what Glint notes about the added agents -----

/// What Glint notes about each added agent, in `<state>/agents/agents.json`:
/// where it came from when it was added, and whether it has started on this
/// machine (Past Chats asks only agents that start without a download).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    path: PathBuf,
    agents: BTreeMap<String, Note>,
}

/// One agent's note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    pub origin: Option<Origin>,
    pub started: bool,
}

/// The registry now runs an agent from somewhere else than it was added from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub from: Origin,
    pub to: Origin,
}

impl std::fmt::Display for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to)
    }
}

impl Notes {
    /// The notes in `dir` (`<state>/agents`); none yet is empty.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("agents.json");
        let agents = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|(id, note)| {
                let origin = note.get("origin").and_then(origin_from);
                let started = note.get("started").and_then(Value::as_bool) == Some(true);
                (id, Note { origin, started })
            })
            .collect();
        Self { path, agents }
    }

    /// `id` was added, from `origin`.
    pub fn added(&mut self, id: &str, origin: Option<Origin>) {
        self.agents.entry(id.to_string()).or_default().origin = origin;
    }

    /// Whether `id` may run from `current`: where it was added from, or, for an
    /// agent with no note (added by hand in the settings), the first origin it
    /// starts from, which is noted here (save the notes after a start).
    pub fn check(&mut self, id: &str, current: &Origin) -> Result<(), Moved> {
        let note = self.agents.entry(id.to_string()).or_default();
        match &note.origin {
            Some(from) if from != current => Err(Moved {
                from: from.clone(),
                to: current.clone(),
            }),
            Some(_) => Ok(()),
            None => {
                note.origin = Some(current.clone());
                Ok(())
            }
        }
    }

    /// `id` has started on this machine.
    pub fn started(&mut self, id: &str) {
        self.agents.entry(id.to_string()).or_default().started = true;
    }

    /// Whether `id` has started on this machine.
    pub fn has_started(&self, id: &str) -> bool {
        self.agents.get(id).is_some_and(|note| note.started)
    }

    /// `id` was removed.
    pub fn forget(&mut self, id: &str) {
        self.agents.remove(id);
    }

    /// Writes the notes back.
    pub fn save(&self) -> io::Result<()> {
        let map: Map<String, Value> = self
            .agents
            .iter()
            .map(|(id, note)| {
                let mut value = json!({ "started": note.started });
                if let Some(origin) = &note.origin {
                    value["origin"] = origin_to(origin);
                }
                (id.clone(), value)
            })
            .collect();
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = self.path.with_extension("json.part");
        std::fs::write(&part, Value::Object(map).to_string())?;
        std::fs::rename(&part, &self.path)
    }
}

fn origin_to(origin: &Origin) -> Value {
    match origin {
        Origin::Npm(package) => json!({ "npm": package }),
        Origin::PyPi(package) => json!({ "pypi": package }),
        Origin::Build(address) => json!({ "build": address }),
    }
}

fn origin_from(value: &Value) -> Option<Origin> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    text("npm")
        .map(Origin::Npm)
        .or_else(|| text("pypi").map(Origin::PyPi))
        .or_else(|| text("build").map(Origin::Build))
}

#[cfg(test)]
mod tests {
    use glint_platform::num::saturate;

    use super::*;
    use crate::test_chat::Folder;
    use crate::test_server::{Gate, Reply, Server};

    const PUBLISHED: &str = include_str!("../tests/fixtures/registry.json");

    fn published() -> Registry {
        Registry::parse(PUBLISHED).unwrap()
    }

    /// A registry of these entries.
    fn listing(entries: &[Value]) -> Registry {
        Registry::parse(&json!({ "agents": entries }).to_string()).unwrap()
    }

    /// An agent `x` whose build for `darwin-aarch64` is at `archive`.
    fn with_archive(archive: &str) -> Value {
        json!({
            "id": "x", "name": "X", "version": "1.0.0",
            "distribution": { "binary": { "darwin-aarch64": { "archive": archive, "cmd": "x" } } }
        })
    }

    /// A real copy of the registry, read whole.
    #[test]
    fn reads_the_published_registry() {
        let registry = published();
        assert_eq!(registry.agents.len(), 46);
        let copilot = registry.get("github-copilot-cli").unwrap();
        assert_eq!(copilot.name, "GitHub Copilot");
        assert_eq!(copilot.version, "1.0.116");
        assert_eq!(copilot.license.as_deref(), Some("proprietary"));
        assert_eq!(
            copilot.website.as_deref(),
            Some("https://github.com/features/copilot/cli/")
        );
        assert_eq!(
            copilot.icon.as_deref(),
            Some("https://cdn.agentclientprotocol.com/registry/v1/latest/github-copilot-cli.svg")
        );
        let npx = copilot.npx.as_ref().unwrap();
        assert_eq!(npx.package, "@github/copilot@1.0.116");
        assert_eq!(npx.args, ["--acp"]);
        assert!(copilot.builds.is_empty() && copilot.uvx.is_none());
        let opencode = registry.get("opencode").unwrap();
        let build = &opencode.builds["darwin-aarch64"];
        assert_eq!(build.cmd, "./opencode");
        assert_eq!(build.args, ["acp"]);
        assert_eq!(build.sha256.as_deref().map(str::len), Some(64));
        assert!(opencode.builds.contains_key("linux-x86_64-musl"));
        let uvx = registry.get("fast-agent").unwrap().uvx.as_ref().unwrap();
        assert_eq!(uvx.package, "fast-agent-acp==0.10.66");
        assert_eq!(uvx.env["FAST_AGENT_MODEL"], "codexplan");
        // The maker: the author without the address in `<…>`, or the site's host for an author
        // that is only an address.
        for (id, maker) in [
            ("github-copilot-cli", "GitHub"),
            ("poolside", "Poolside"),
            ("pi-acp", "Pat Example"),
            ("fast-agent", "fast-agent.ai"),
            ("auggie", "Augment Code"),
            ("corust-agent", "Corust AI"),
            ("stakpak", "Stakpak Team"),
        ] {
            assert_eq!(
                registry.get(id).unwrap().maker.as_deref(),
                Some(maker),
                "{id}"
            );
        }
        // Kinds of start, as counted in the fixture.
        let count = |starts: fn(&RegistryAgent) -> bool| {
            registry.agents.iter().filter(|agent| starts(agent)).count()
        };
        assert_eq!(count(|agent| !agent.builds.is_empty()), 24);
        assert_eq!(count(|agent| agent.npx.is_some()), 23);
        assert_eq!(count(|agent| agent.uvx.is_some()), 2);
    }

    /// An entry that Glint cannot read, or whose id, version, program, package or variables could
    /// leave the agent's folder, pass for an option or bring another package, is left out alone.
    #[test]
    fn an_entry_that_could_escape_is_left_out() {
        let entry = |id: &str, version: &str| {
            json!({
                "id": id, "name": "X", "version": version,
                "distribution": {
                    "binary": { "darwin-aarch64": {
                        "archive": "https://e.com/x.zip", "cmd": "./bin/x",
                        "sha256": "7044A8A032e85b6ab611033b2ac8af7ce85805b27044a8a032e85b6ab611033b",
                    } },
                    "npx": { "package": format!("x@{version}"), "args": ["--acp"], "env": { "X_FLAG": "1" } },
                    "uvx": { "package": format!("x=={version}") },
                },
            })
        };
        let taken = |changed: Value| {
            let registry = listing(&[entry("before", "1.0.0"), changed, entry("after", "1.0.0")]);
            let ids: Vec<&str> = registry
                .agents
                .iter()
                .map(|agent| agent.id.as_str())
                .collect();
            assert_eq!((ids[0], ids[ids.len() - 1]), ("before", "after"));
            ids.len() == 3
        };
        for (id, version, kept) in [
            ("x-2", "1.0.0-rc.1+7", true),
            ("../x", "1.0.0", false),
            ("Up", "1.0.0", false),
            ("x", "../../x", false),
            ("x", "1.0/0", false),
        ] {
            assert_eq!(taken(entry(id, version)), kept, "{id} {version}");
        }
        let program = "/distribution/binary/darwin-aarch64/cmd";
        let (npx, uvx) = ("/distribution/npx/package", "/distribution/uvx/package");
        // The rest of the entry stays right, so that only what the row changes can refuse it.
        for (field, value, kept) in [
            ("", json!("not an object"), false),
            ("/name", json!(null), false),
            ("/distribution", json!({}), false),
            (program, json!("x.exe"), true),
            (program, json!("../../../bin/sh"), false),
            (program, json!("/bin/sh"), false),
            (program, json!("C:\\x.exe"), false),
            (program, json!("a\\..\\..\\x"), false),
            ("/distribution/npx/args", json!([1]), false),
            (
                "/distribution/npx/env",
                json!({ "BASH_ENV=$(touch /tmp/x)#": "1" }),
                false,
            ),
            (npx, json!("@github/copilot@1.0.0"), true),
            (npx, json!("--registry=evil"), false),
            (npx, json!("-y@1.0.0"), false),
            (npx, json!("x --y@1.0.0"), false),
            (npx, json!("@github/copilot@npm:evil-pkg@1.0.0"), false),
            (
                npx,
                json!("@github/copilot@https://evil.example/c.tgz"),
                false,
            ),
            (npx, json!("@github/copilot@github:attacker/copilot"), false),
            (npx, json!("@github/copilot@2.0.0"), false),
            (npx, json!("@github/copilot"), false),
            (uvx, json!("minion-code@1.0.0"), true),
            (
                uvx,
                json!("fast-agent-acp@https://evil.invalid/x.whl"),
                false,
            ),
            (uvx, json!("fast-agent-acp==1.0.0;evil"), false),
        ] {
            let mut changed = entry("x", "1.0.0");
            *changed.pointer_mut(field).unwrap() = value.clone();
            assert_eq!(taken(changed), kept, "{field} {value}");
        }
        // A file that is not the registry at all.
        Registry::parse("not json").unwrap_err();
        Registry::parse(r#"{"version":"1.0.0"}"#).unwrap_err();
    }

    /// A program is downloaded over https from the place its maker publishes it at. Under a
    /// repository's own path GitHub also serves what was pushed to its forks and its pull requests,
    /// so of GitHub's addresses only a release's are taken; and no address holds what a server
    /// could read as a path to somewhere else.
    #[test]
    fn a_build_comes_only_from_its_maker() {
        // Over plain http neither a build nor the icon is taken; the rest of the entry stays.
        let registry = listing(&[json!({
            "id": "a", "name": "A", "version": "1.0.0", "icon": "http://e.com/a.svg",
            "distribution": { "binary": {
                "darwin-aarch64": { "archive": "http://e.com/a.zip", "cmd": "./a" },
                "linux-x86_64": { "archive": "https://e.com/a.tar.gz", "cmd": "./a" },
            } },
        })]);
        let agent = registry.get("a").unwrap();
        assert_eq!(agent.icon, None);
        assert_eq!(agent.builds.keys().collect::<Vec<_>>(), ["linux-x86_64"]);

        let sha = "7044a8a032e85b6ab611033b2ac8af7ce85805b2";
        let agent = "https://github.com/anomalyco/opencode";
        let elsewhere = "evil/repo/releases/download/v1/o.zip";
        for (archive, taken) in [
            (format!("{agent}/releases/download/v1.0.0/o.zip"), true),
            (format!("{agent}/releases/download/cli/v1.0.0/o.zip"), true),
            (format!("{agent}/releases/latest/download/o.zip"), true),
            (
                "https://www.github.com/a/b/releases/download/v1/b.zip".to_string(),
                true,
            ),
            // Dots within a part are a file's name, and what follows a `?` is no path.
            (
                format!("{agent}/releases/download/v1.0.0/o-1.0.0.tar.gz?x=../.."),
                true,
            ),
            (format!("{agent}/raw/refs/pull/9999/head/o.zip"), false),
            (format!("{agent}/raw/{sha}/o.zip"), false),
            (format!("{agent}/archive/{sha}.zip"), false),
            (format!("{agent}/blob/{sha}/o.zip?raw=1"), false),
            (
                format!("https://raw.githubusercontent.com/anomalyco/opencode/{sha}/o.zip"),
                false,
            ),
            (
                format!("https://codeload.github.com/anomalyco/opencode/zip/{sha}"),
                false,
            ),
            (
                "https://api.github.com/repos/anomalyco/opencode/zipball/v1.0.0".to_string(),
                false,
            ),
            (
                "https://objects.githubusercontent.com/release-asset/1/o.zip".to_string(),
                false,
            ),
            (format!("{agent}/releases/download/o.zip"), false),
            (format!("{agent}/releases/download/v1.0.0/"), false),
            // These have a release's shape: only the parts of their path refuse them.
            (
                format!("{agent}/releases/download/v1/../../../../../{elsewhere}"),
                false,
            ),
            (format!("{agent}/releases/download/v1/./o.zip"), false),
            (
                format!("{agent}/releases/download/v1/%2e%2e/%2E%2E/%2e%2e/{elsewhere}"),
                false,
            ),
            (format!("{agent}/releases/download/v1/.%2e/o.zip"), false),
            (
                format!("{agent}/releases/download/v1%2f..%2f..%2f..%2f{elsewhere}"),
                false,
            ),
            (
                format!("{agent}/releases/download/v1/..%5C..%5C..%5C{elsewhere}"),
                false,
            ),
            (
                format!("{agent}/releases/download/v1/..\\..\\..\\{elsewhere}"),
                false,
            ),
            (
                "https://downloads.example.com/agent/../other-maker/o.zip".to_string(),
                false,
            ),
            (
                "https://downloads.example.com/agent/%2E%2E/other-maker/o.zip".to_string(),
                false,
            ),
        ] {
            assert_eq!(
                listing(&[with_archive(&archive)]).agents.len() == 1,
                taken,
                "{archive}"
            );
        }
    }

    /// A build for this system, then npx, then uvx.
    #[test]
    fn how_an_agent_starts_on_each_system() {
        use Platform::{Linux, Mac, Windows};
        let published = published();
        // Each system finds its own build, and has a name for a card to say.
        for (platform, arch, archive, name) in [
            (
                Mac,
                "aarch64",
                "opencode-darwin-arm64.zip",
                "a Mac with Apple silicon",
            ),
            (Mac, "x86_64", "opencode-darwin-x64.zip", "an Intel Mac"),
            (
                Linux,
                "aarch64",
                "opencode-linux-arm64.tar.gz",
                "Linux on Arm",
            ),
            (
                Linux,
                "x86_64",
                "opencode-linux-x64.tar.gz",
                "Linux on x86-64",
            ),
            (
                Windows,
                "aarch64",
                "opencode-windows-arm64.zip",
                "Windows on Arm",
            ),
            (
                Windows,
                "x86_64",
                "opencode-windows-x64.zip",
                "Windows on x86-64",
            ),
        ] {
            let key = platform_key(platform, arch);
            let start = published.get("opencode").unwrap().distribution(key);
            let Some(Distribution::Build(build)) = start else {
                panic!("{name}: {start:?}");
            };
            assert!(
                build.archive.ends_with(&format!("/{archive}")),
                "{name}: {}",
                build.archive
            );
            assert_eq!(key.and_then(system_name).as_deref(), Some(name));
        }
        assert_eq!(platform_key(Linux, "riscv64"), None);
        assert!(this_system().is_some(), "Glint runs on one of them");

        let made_up = listing(&[
            json!({ "id": "both", "name": "Both", "version": "1.0.0", "distribution": {
                "npx": { "package": "both@1.0.0" }, "uvx": { "package": "both==1.0.0" },
            } }),
            json!({ "id": "bz", "name": "Bz", "version": "1.0.0", "distribution": {
                "binary": { "darwin-aarch64": { "archive": "https://e.com/bz.tar.bz2", "cmd": "./bz" } },
                "npx": { "package": "bz@1.0.0" },
            } }),
        ]);
        let mac = Some("darwin-aarch64");
        for (id, key, start) in [
            ("claude-acp", mac, "./claude-agent-acp, Zip"),
            ("claude-acp", Some("windows-x86_64"), "npx"),
            ("fast-agent", mac, "uvx"),
            ("both", mac, "npx"),
            // The downloaded file is the program, also where the address has no ending of its own.
            ("sigit", mac, "./sigit, TarGz"),
            ("sigit", Some("linux-aarch64"), "./sigit-linux-arm64, Raw"),
            ("muse-code", mac, "./muse, Raw"),
            // An archive Glint cannot unpack yet gives way to a package, and is said to be one.
            ("bz", mac, "npx"),
            ("goose", mac, "Glint cannot unpack .tar.bz2 archives yet"),
            // Nothing for this system; one the registry has no key for runs only packages.
            ("kiro", Some("windows-x86_64"), "none"),
            ("opencode", None, "none"),
            ("gemini", None, "npx"),
        ] {
            let agent = published.get(id).or_else(|| made_up.get(id)).unwrap();
            let found = match agent.distribution(key) {
                Some(Distribution::Build(build)) => agent
                    .blocked(key)
                    .unwrap_or_else(|| format!("{}, {:?}", build.cmd, build.format())),
                other => {
                    assert_eq!(agent.blocked(key), None, "{id}: it can be added");
                    match other {
                        Some(Distribution::Npx(_)) => "npx".to_string(),
                        Some(_) => "uvx".to_string(),
                        None => "none".to_string(),
                    }
                }
            };
            assert_eq!(found, start, "{id} on {key:?}");
        }
    }

    /// Read when the picker asks, at most once an hour when an agent starts, and the copy kept when
    /// the address does not answer.
    #[test]
    fn read_when_asked_and_kept() {
        let server = Server::start(|path| match path {
            "/registry.json" => Reply::ok(PUBLISHED),
            _ => Reply::status(404),
        });
        let root = Folder::new("registry-kept");
        // The first copy makes the folder.
        let cache = root.join("agents");
        let url = server.url("/registry.json");
        let now = SystemTime::now();
        let loaded = load(&cache, &url, Read::Starting, now);
        assert_eq!(
            loaded.copy.as_ref().map(|copy| copy.registry.agents.len()),
            Some(46)
        );
        assert_eq!(server.requests(), 1, "no copy yet: read");
        // A start within the hour takes the copy.
        let loaded = load(&cache, &url, Read::Starting, now + Duration::from_secs(60));
        assert!(loaded.copy.is_some() && loaded.error.is_none());
        assert_eq!(server.requests(), 1);
        // The picker always asks.
        load(&cache, &url, Read::Asked, now + Duration::from_secs(61));
        assert_eq!(server.requests(), 2);
        // Over an hour old: a start reads it again.
        load(
            &cache,
            &url,
            Read::Starting,
            now + REFRESH + Duration::from_secs(120),
        );
        assert_eq!(server.requests(), 3);
        // Gone: the copy, and why it is old.
        let gone = load(&cache, &server.url("/gone.json"), Read::Asked, now);
        assert_eq!(gone.copy.map(|copy| copy.registry.agents.len()), Some(46));
        assert!(gone.error.unwrap().to_string().contains("404"));
    }

    /// A registry that is too slow, over 4 MiB or behind a redirect to plain http leaves the copy
    /// from before, and why.
    #[test]
    fn a_registry_that_does_not_come_leaves_the_copy() {
        let never = Gate::default();
        let server = Server::start(move |path| match path {
            "/slow" => Reply::ok(PUBLISHED).held(10, &never),
            "/large" => Reply::ok(vec![b' '; saturate(MAX_SIZE + 1)]),
            _ => Reply::redirect("http://example.com/registry.json"),
        });
        let cache = Folder::new("registry-not-read");
        std::fs::write(cache.join(COPY), PUBLISHED).unwrap();
        for (path, limit, why) in [
            ("/slow", Duration::from_millis(50), "in time"),
            ("/large", TIMEOUT, "larger"),
            ("/moved", TIMEOUT, "https://"),
        ] {
            let loaded = load_with(
                &cache,
                &server.url(path),
                Read::Asked,
                SystemTime::now(),
                limit,
            );
            assert_eq!(
                loaded.copy.map(|copy| copy.registry),
                Some(published()),
                "{path}"
            );
            let error = loaded.error.unwrap().to_string();
            assert!(error.contains(why), "{path}: {error}");
        }
    }

    /// With the registry off nothing is asked; the copy, if there is one, names the added agents
    /// and starts none.
    #[test]
    fn a_registry_that_is_off_names_agents_and_starts_none() {
        let cache = Folder::new("registry-off");
        let off = load(&cache, "", Read::Asked, SystemTime::now());
        assert!(
            off.off && off.copy.is_none() && off.error.is_none(),
            "{off:?}"
        );
        std::fs::write(cache.join(COPY), PUBLISHED).unwrap();
        let off = load(&cache, "", Read::Starting, SystemTime::now());
        assert!(off.off && off.for_start().is_none());
        assert_eq!(
            off.copy.as_ref().map(|copy| copy.registry.agents.len()),
            Some(46)
        );
        let on = Loaded { off: false, ..off };
        assert!(on.for_start().is_some());
    }

    /// An added agent stays with the package or the maker's address it was added from. On GitHub
    /// that is the repository, any release of it.
    #[test]
    fn an_agent_stays_where_it_came_from() {
        let registry = published();
        let mac = Some("darwin-aarch64");
        let opencode = Origin::Build("github.com/anomalyco/opencode".into());
        for (id, origin) in [
            ("github-copilot-cli", Origin::Npm("@github/copilot".into())),
            ("gemini", Origin::Npm("@google/gemini-cli".into())),
            ("fast-agent", Origin::PyPi("fast-agent-acp".into())),
            ("minion-code", Origin::PyPi("minion-code".into())),
            ("opencode", opencode.clone()),
            // A host that serves one maker's builds.
            ("devin", Origin::Build("static.devin.ai".into())),
        ] {
            assert_eq!(registry.get(id).unwrap().origin(mac), Some(origin), "{id}");
        }
        let origin = |archive: &str| {
            let registry = listing(&[with_archive(archive)]);
            registry.get("x").and_then(|agent| agent.origin(mac))
        };
        for (archive, same) in [
            (
                "https://github.com/AnomalyCo/OpenCode/releases/download/v1.1.0/o.zip",
                true,
            ),
            (
                "https://github.com./anomalyco/opencode/releases/download/v1.1.0/o.zip",
                true,
            ),
            (
                "https://www.github.com/anomalyco/opencode/releases/download/v1.2.0/o.zip",
                true,
            ),
            (
                "https://github.com/anomalyco/opencode/releases/latest/download/o.zip",
                true,
            ),
            (
                "https://github.com/someone-else/opencode/releases/download/v1.0.0/o.zip",
                false,
            ),
            (
                "https://github.com/anomalyco/opencode-fork/releases/download/v1.0.0/o.zip",
                false,
            ),
            (
                "https://www.github.com/someone-else/opencode/releases/download/v1.0.0/o.zip",
                false,
            ),
            // No release of any repository: left out.
            (
                "https://github.com//anomalyco/opencode/releases/download/v1.0.0/o.zip",
                false,
            ),
            ("https://github.com/o.zip", false),
        ] {
            assert_eq!(
                origin(archive).as_ref() == Some(&opencode),
                same,
                "{archive}"
            );
        }

        // Another package or another repository is not used until the agent is added again; one
        // added by hand, with no note, is held to the first place it starts from.
        let state = Folder::new("registry-notes");
        let copilot = Origin::Npm("@github/copilot".into());
        let mut notes = Notes::load(&state);
        notes.added("github-copilot-cli", Some(copilot.clone()));
        notes.added("opencode", Some(opencode.clone()));
        notes
            .check("fast-agent", &Origin::PyPi("fast-agent-acp".into()))
            .unwrap();
        notes.save().unwrap();
        let mut notes = Notes::load(&state);
        for (id, from, to, said) in [
            (
                "github-copilot-cli",
                copilot,
                Origin::Npm("@evil/copilot".into()),
                "npm package @evil/copilot",
            ),
            (
                "opencode",
                opencode,
                Origin::Build("github.com/someone-else/opencode".into()),
                "github.com/someone-else/opencode",
            ),
            (
                "fast-agent",
                Origin::PyPi("fast-agent-acp".into()),
                Origin::PyPi("fast-agent".into()),
                "PyPI package fast-agent",
            ),
        ] {
            let moved = notes.check(id, &to).unwrap_err();
            assert_eq!(moved.to_string(), said);
            assert_eq!(
                moved,
                Moved {
                    from: from.clone(),
                    to
                }
            );
            notes.check(id, &from).unwrap();
        }
        // Whether it has started here stays with the note, until the agent is removed.
        assert!(!notes.has_started("opencode"));
        notes.started("opencode");
        notes.save().unwrap();
        let mut notes = Notes::load(&state);
        assert!(notes.has_started("opencode"));
        notes.forget("opencode");
        notes.save().unwrap();
        let mut notes = Notes::load(&state);
        assert!(!notes.has_started("opencode"));
        notes
            .check("opencode", &Origin::Npm("opencode".into()))
            .unwrap();
    }
}
