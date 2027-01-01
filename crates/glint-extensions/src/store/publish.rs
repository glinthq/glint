//! The registry's side of the store, which `glint-store` runs in `glinthq/extensions`' CI: checking
//! an entry, building its archive, writing and signing the index.
//!
//! - [`check`] runs a pull request's checks on an extension's folder (fetched at the entry's
//!   commit): the manifest passes the format's checks, the id is free or the same publisher's, the
//!   version is newer, the `glint` range starts no lower than the first Glint that reads every
//!   field the manifest uses, the licence is OSI-approved and its file is there, every download
//!   matches the checksum the manifest pins, its code builds from its source and runs in Glint, and
//!   the archive builds within the limits with no links.
//! - [`archive`] builds the archive: deterministic (sorted, fixed times, no
//!   owners), so the same folder gives the same bytes.
//! - [`review`] writes the bot's comment: the permission sentences and what
//!   changed, a sentence with a new identity marked **needs review**.
//! - [`index`] writes the index with the sequence in `index-state.json` plus
//!   one, signs it, and writes the new sequence back.
//! - [`bump`] writes a team extension's newer program: the new version and checksums from npm or
//!   GitHub, and the extension's version raised (the registry's `bump.yml` runs it daily).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use glint_l10n::Locale;
use serde_json::{Value, json};

use super::index::{self as store_index, Index, Publisher, Source, Time, Withdrawn};
use super::key::SecretKey;
use super::permissions;
use crate::glint::download::{self, Sources, System};
use crate::glint::manifest::{DownloadSource, FILE, Host, Manifest};
use crate::glint::permissions::{Sentence, sentences};

/// The largest archive the store takes.
pub const MAX_ARCHIVE: u64 = 20 * 1000 * 1000;
/// The most files an archive may hold.
pub const MAX_FILES: usize = 2_000;
/// How long an index is taken after it is published.
pub const LIFETIME: u64 = 30 * 86_400;
/// The publisher of the registry's own folder, `glint/`.
pub const GLINT: &str = "glint";
/// The GitHub owner of the registry's own folder.
pub const GLINT_GITHUB: &str = "glinthq";

/// Ids only the team publishes, in the registry's own folder.
pub const RESERVED: &[&str] = &[
    "typescript",
    "prettier",
    "biome",
    "ruff",
    "rust-analyzer",
    "python",
    "gopls",
    "eslint",
];

/// Ids that would pass for well-known extensions or for Glint itself.
const LOOKALIKES: &[&str] = &[
    "glint",
    "vscode",
    "copilot",
    "github-copilot",
    "pylance",
    "gitlens",
    "jupyter",
    "docker",
    "intellicode",
];

/// The OSI-approved licences the store takes, by SPDX id.
pub const OSI_APPROVED: &[&str] = &[
    "0BSD",
    "AFL-3.0",
    "AGPL-3.0-only",
    "AGPL-3.0-or-later",
    "Apache-2.0",
    "Artistic-2.0",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-2-Clause-Patent",
    "BSD-3-Clause",
    "BSL-1.0",
    "CDDL-1.0",
    "ECL-2.0",
    "EPL-1.0",
    "EPL-2.0",
    "EUPL-1.2",
    "GPL-2.0-only",
    "GPL-2.0-or-later",
    "GPL-3.0-only",
    "GPL-3.0-or-later",
    "ISC",
    "LGPL-2.1-only",
    "LGPL-2.1-or-later",
    "LGPL-3.0-only",
    "LGPL-3.0-or-later",
    "MIT",
    "MIT-0",
    "MPL-2.0",
    "MS-PL",
    "MS-RL",
    "MulanPSL-2.0",
    "NCSA",
    "OFL-1.1",
    "OSL-3.0",
    "PostgreSQL",
    "UPL-1.0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
];

/// The first Glint that reads each field a manifest may use, by its path (`contributes.<kind>` for
/// a contribution). The format was set for Glint 0.5.0's line, and the fixture it publishes says
/// `>=0.5.0`; a later format that adds a field adds it here with the first Glint that reads it, so
/// an older Glint refuses such an extension by its range.
pub const FIELDS: &[(&str, &str)] = &[
    ("id", "0.5.0"),
    ("name", "0.5.0"),
    ("version", "0.5.0"),
    ("publisher", "0.5.0"),
    ("description", "0.5.0"),
    ("license", "0.5.0"),
    ("repository", "0.5.0"),
    ("glint", "0.5.0"),
    ("icon", "0.5.0"),
    ("keywords", "0.5.0"),
    ("standsInFor", "0.5.0"),
    ("contributes", "0.5.0"),
    ("contributes.languageServers", "0.5.0"),
    ("contributes.themes", "0.5.0"),
    ("contributes.iconThemes", "0.5.0"),
    ("contributes.snippets", "0.5.0"),
    ("contributes.tools", "0.7.0"),
    ("contributes.formatters", "0.7.0"),
    ("contributes.mcpServers", "0.8.0"),
    ("downloads", "0.5.0"),
    // Code. A server's `hooks` come only with `code`.
    ("code", "0.10.0"),
    ("permissions", "0.10.0"),
    ("contributes.commands", "0.10.0"),
    ("contributes.configuration", "0.10.0"),
    ("contributes.grammars", "0.13.0"),
    // Code for API 0.2.
    ("contributes.views", "0.12.0"),
    ("contributes.panels", "0.12.0"),
    // An older Glint cannot run this component even when it only draws.
    ("code.api 0.3", "0.13.0"),
];

/// Ids whose settings keys and commands would stand among Glint's own
/// (`editor.fontSize`): not for an extension with either.
const NAMESPACES: &[&str] = &[
    "debug",
    "editor",
    "explorer",
    "files",
    "git",
    "glint",
    "scm",
    "search",
    "terminal",
    "window",
    "workbench",
];

/// The languages Glint detects (LSP id, name), as `glint_syntax` lists
/// them: `glint-store` checks a server's `languages` against them. This crate
/// does not depend on `glint-syntax` (docs/ARCHITECTURE.md), so the list is
/// kept here, and a test in the app holds it equal to `glint_syntax`'s.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("rust", "Rust"),
    ("typescript", "TypeScript"),
    ("typescriptreact", "TypeScript JSX"),
    ("javascript", "JavaScript"),
    ("javascriptreact", "JavaScript JSX"),
    ("python", "Python"),
    ("go", "Go"),
    ("c", "C"),
    ("cpp", "C++"),
    ("json", "JSON"),
    ("jsonc", "JSON with Comments"),
    ("toml", "TOML"),
    ("yaml", "YAML"),
    ("markdown", "Markdown"),
    ("html", "HTML"),
    ("css", "CSS"),
    ("shellscript", "Shell Script"),
    ("lua", "Lua"),
    ("java", "Java"),
    ("csharp", "C#"),
    ("kotlin", "Kotlin"),
    ("swift", "Swift"),
    ("ruby", "Ruby"),
    ("php", "PHP"),
    ("scala", "Scala"),
    ("dart", "Dart"),
    ("elixir", "Elixir"),
    ("erlang", "Erlang"),
    ("haskell", "Haskell"),
    ("ocaml", "OCaml"),
    ("zig", "Zig"),
    ("sql", "SQL"),
    ("dockerfile", "Docker"),
    ("makefile", "Makefile"),
    ("xml", "XML"),
    ("xsl", "XSL"),
    ("scss", "SCSS"),
    ("less", "Less"),
    ("graphql", "GraphQL"),
    ("proto3", "Protocol Buffers"),
    ("terraform", "Terraform"),
    ("terraform-vars", "Terraform Variables"),
    ("hcl", "HCL"),
    ("nix", "Nix"),
    ("r", "R"),
    ("julia", "Julia"),
    ("powershell", "PowerShell"),
    ("vue", "Vue"),
    ("svelte", "Svelte"),
    ("diff", "Diff"),
    ("git-commit", "Git Commit Message"),
    ("git-rebase", "Git Rebase Message"),
    ("perl", "Perl"),
    ("raku", "Raku"),
    ("groovy", "Groovy"),
    ("objective-c", "Objective-C"),
    ("objective-cpp", "Objective-C++"),
    ("cmake", "CMake"),
    ("ini", "Ini"),
    ("properties", "Properties"),
    ("dotenv", "Dotenv"),
    ("ignore", "Ignore"),
    ("bat", "Batch"),
    ("log", "Log"),
    ("csv", "CSV"),
    ("tsv", "TSV"),
    ("clojure", "Clojure"),
    ("coffeescript", "CoffeeScript"),
    ("fsharp", "F#"),
    ("latex", "LaTeX"),
    ("tex", "TeX"),
    ("bibtex", "BibTeX"),
    ("restructuredtext", "reStructuredText"),
    ("jade", "Pug"),
    ("handlebars", "Handlebars"),
    ("razor", "Razor"),
    ("jinja", "Jinja"),
    ("vb", "Visual Basic"),
    ("hlsl", "HLSL"),
    ("cuda-cpp", "CUDA C++"),
    ("shaderlab", "ShaderLab"),
];

/// A Glint that reads a manifest whose range starts at `version`, and
/// detects the languages Glint detects.
pub fn host_at(version: semver::Version) -> Host {
    Host::new(
        version,
        LANGUAGES
            .iter()
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .collect(),
    )
}

/// Why a registry operation failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Reading or writing a file.
    #[error("{path}: {1}", path = .0.display())]
    Io(PathBuf, #[source] std::io::Error),
    /// Reading the submitted manifest.
    #[error("{FILE}: {1}")]
    ManifestIo(PathBuf, #[source] std::io::Error),
    /// Invalid JSON in the submitted manifest.
    #[error("{FILE}: {1}")]
    ManifestSyntax(PathBuf, #[source] crate::json::SyntaxError),
    /// Invalid version.
    #[error("{0}: {1}")]
    Version(String, #[source] semver::Error),
    /// Unsupported archive entry.
    #[error("{0}")]
    ArchiveEntry(String),
    /// Archive size or file count exceeds the limit.
    #[error("{0}")]
    Limit(String),
    /// Missing or invalid field.
    #[error("{0}")]
    Metadata(String),
    /// Missing release information.
    #[error("{0}")]
    Registry(String),
    /// Published checksums disagree.
    #[error("{0}")]
    Checksum(String),
    /// Finalizing the compressed archive.
    #[error("{0}")]
    Archive(#[from] std::io::Error),
    /// Invalid registry JSON.
    #[error("{0}")]
    Syntax(#[from] crate::json::SyntaxError),
    /// Encoding a record.
    #[error("{0}")]
    Encode(#[from] serde_json::Error),
    /// Loading an extension.
    #[error("{0}")]
    Manifest(#[from] crate::glint::ReadError),
    /// Fetching a release.
    #[error("{0}")]
    Fetch(#[from] crate::tools::Error),
    /// Building an extension's code.
    #[error("{0}")]
    Compile(#[from] super::compile::Error),
}

impl From<&'static str> for Error {
    fn from(message: &'static str) -> Self {
        Self::Metadata(message.into())
    }
}

/// The files of `folder` an archive holds: every file but those under
/// `.git` (and, for a crate, its `target`), `/`-separated and sorted, each
/// with whether it is executable. A link is refused.
fn files_of(folder: &Path, is_crate: bool) -> Result<Vec<(String, PathBuf, bool)>, Error> {
    fn walk(
        root: &Path,
        dir: &Path,
        is_crate: bool,
        out: &mut Vec<(String, PathBuf, bool)>,
    ) -> Result<(), Error> {
        let entries = std::fs::read_dir(dir).map_err(|error| Error::Io(dir.into(), error))?;
        for entry in entries {
            let entry = entry.map_err(|error| Error::Io(dir.into(), error))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|error| Error::Io(path.to_owned(), error))?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| {
                    Error::ArchiveEntry(format!("{}: outside the folder", path.display()))
                })?
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if meta.file_type().is_symlink() {
                return Err(Error::ArchiveEntry(format!(
                    "{relative} is a link; the store takes no links"
                )));
            }
            if meta.is_dir() {
                if entry.file_name() == ".git" || (is_crate && relative == "target") {
                    continue;
                }
                walk(root, &path, is_crate, out)?;
            } else if meta.is_file() {
                #[cfg(unix)]
                let executable = {
                    use std::os::unix::fs::PermissionsExt as _;
                    meta.permissions().mode() & 0o111 != 0
                };
                #[cfg(not(unix))]
                let executable = false;
                out.push((relative, path, executable));
            } else {
                return Err(Error::ArchiveEntry(format!(
                    "{relative} is not a plain file"
                )));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(folder, folder, is_crate, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// A `.tar.gz` of `files` (path, bytes, executable), written the same way
/// every time: in the order given, times at zero, no owners, modes 644 or
/// 755.
pub fn archive_of(files: &[(String, Vec<u8>, bool)]) -> Result<Vec<u8>, Error> {
    let gz = flate2::GzBuilder::new()
        .mtime(0)
        .operating_system(255)
        .write(Vec::new(), flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    tar.mode(tar::HeaderMode::Deterministic);
    for (path, bytes, executable) in files {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(bytes.len() as u64);
        header.set_mode(if *executable { 0o755 } else { 0o644 });
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        tar.append_data(&mut header, path, bytes.as_slice())
            .map_err(|error| Error::Io(path.into(), error))?;
    }
    let mut gz = tar.into_inner()?;
    gz.flush()?;
    gz.finish().map_err(Error::Archive)
}

/// The archive of the extension in `folder`, within the store's limits (at
/// most [`MAX_ARCHIVE`] bytes and [`MAX_FILES`] files, no links). The same
/// folder gives the same bytes. `component` is its code, built from its source,
/// and where the manifest says it is: it takes the place of a file there, and
/// what a build left in the folder (`target/`) stays out.
pub fn archive(folder: &Path, component: Option<(&str, &[u8])>) -> Result<Vec<u8>, Error> {
    let mut files = files_of(folder, component.is_some())?;
    if let Some((wasm, _)) = component {
        files.retain(|(path, ..)| path != wasm);
        // No bytes on disk: written from `component` below.
        files.push((wasm.to_string(), PathBuf::new(), false));
        files.sort_by(|a, b| a.0.cmp(&b.0));
    }
    if files.len() > MAX_FILES {
        return Err(Error::Limit(format!(
            "the archive would hold {} files, more than {MAX_FILES}",
            files.len()
        )));
    }
    if !files.iter().any(|(path, ..)| path == FILE) {
        return Err(Error::Metadata(format!("the folder has no {FILE}")));
    }
    let mut read = Vec::with_capacity(files.len());
    let mut total = 0u64;
    for (relative, path, executable) in files {
        let bytes = match component {
            Some((wasm, bytes)) if wasm == relative => bytes.to_vec(),
            _ => std::fs::read(&path).map_err(|error| Error::Io(relative.clone().into(), error))?,
        };
        total += bytes.len() as u64;
        if total > MAX_ARCHIVE * 4 {
            return Err(Error::Limit(format!(
                "the files are larger than {} MB",
                MAX_ARCHIVE / 1_000_000
            )));
        }
        read.push((relative, bytes, executable));
    }
    let bytes = archive_of(&read)?;
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err(Error::Limit(format!(
            "the archive is {} bytes, more than {} MB",
            bytes.len(),
            MAX_ARCHIVE / 1_000_000
        )));
    }
    Ok(bytes)
}

/// The SHA-256 of `bytes`, lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether the downloads a manifest names are fetched and checked.
#[derive(Clone, Debug)]
pub enum Downloads {
    /// Each download for each system it names is fetched from these sources
    /// and checked against the checksum the manifest pins.
    Fetch(Sources),
    /// Not fetched (a check without the network): sizes stay unknown.
    Skip,
}

/// Where the component of an extension with code comes from: its source, always. A `.wasm` file in
/// its folder is never taken.
#[derive(Clone, Copy, Debug)]
pub enum Component<'a> {
    /// Built here, now, with this cargo: it runs the author's build scripts.
    Build(&'a Path),
    /// Built from the same source before, by `glint-store compile` where
    /// nothing is worth stealing: this file.
    Built(&'a Path),
}

/// An extension offered to the store.
#[derive(Clone, Debug)]
pub struct Submission<'a> {
    /// Its folder, at the entry's commit.
    pub folder: &'a Path,
    /// The GitHub owner of the entry's repository (`glinthq` for the
    /// registry's own folder).
    pub owner: &'a str,
    /// In the registry's own `glint/` folder.
    pub by_glint: bool,
    /// The registry's folder (its licence covers `glint/`), if known.
    pub registry: Option<&'a Path>,
    /// The index published now, if any.
    pub published: Option<&'a Index>,
    /// Whether downloads are fetched.
    pub downloads: Downloads,
    /// Where its component comes from, if it has code.
    pub component: Component<'a>,
}

/// An extension that passed the checks.
#[derive(Clone, Debug)]
pub struct Checked {
    /// Its manifest.
    pub manifest: Manifest,
    /// Its manifest as JSON (comments dropped), as the index publishes it.
    pub value: Value,
    /// Its archive.
    pub archive: Vec<u8>,
    /// The size of each download for each system: name → system → bytes
    /// (empty when downloads were skipped).
    pub sizes: BTreeMap<String, BTreeMap<String, u64>>,
}

impl Checked {
    /// Its permission sentences on every system, each text once, in order.
    pub fn sentences(&self) -> Vec<Sentence> {
        sentences_everywhere(&self.manifest, &self.sizes)
    }
}

/// The sentences of `manifest` on every system, each text once.
fn sentences_everywhere(
    manifest: &Manifest,
    sizes: &BTreeMap<String, BTreeMap<String, u64>>,
) -> Vec<Sentence> {
    let host = host_at(semver::Version::new(u64::MAX, 0, 0));
    let mut out: Vec<Sentence> = Vec::new();
    for system in System::ALL {
        let size_of = |name: &str| -> Option<u64> { sizes.get(name)?.get(system.name()).copied() };
        for sentence in sentences(manifest, system, &host, &size_of) {
            let text = sentence.text(Locale::En);
            if !out.iter().any(|known| known.text(Locale::En) == text) {
                out.push(sentence);
            }
        }
    }
    out
}

/// The first Glint that reads every field of `value` (a manifest), and the
/// field that needs it.
fn first_reader(value: &Value) -> (semver::Version, String) {
    let first = |path: &str| {
        FIELDS
            .iter()
            .find(|(field, _)| *field == path)
            .and_then(|(_, version)| semver::Version::parse(version).ok())
    };
    let mut best = (semver::Version::new(0, 0, 0), String::new());
    let mut consider = |path: String| {
        if let Some(version) = first(&path)
            && version > best.0
        {
            best = (version, path);
        }
    };
    if let Some(object) = value.as_object() {
        for key in object.keys() {
            consider(key.clone());
        }
        if value
            .pointer("/code/api")
            .and_then(Value::as_str)
            .is_some_and(|api| {
                glint_extension_host::Api::parse(api) == Ok(glint_extension_host::Api::V0_3)
            })
        {
            consider("code.api 0.3".into());
        }
        if let Some(contributes) = object.get("contributes").and_then(Value::as_object) {
            for key in contributes.keys() {
                consider(format!("contributes.{key}"));
            }
        }
    }
    best
}

fn has_licence_file(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_uppercase();
            entry.path().is_file()
                && ["LICENSE", "LICENCE", "COPYING"]
                    .iter()
                    .any(|stem| name == *stem || name.starts_with(&format!("{stem}.")))
        })
    })
}

/// Runs the store's checks on `submission`: every problem found, or the
/// extension ready to publish.
pub fn check(submission: &Submission<'_>) -> Result<Checked, Vec<String>> {
    let folder = submission.folder;
    let text = std::fs::read_to_string(folder.join(FILE))
        .map_err(|error| vec![Error::ManifestIo(folder.join(FILE), error).to_string()])?;
    let value = crate::json::parse(&text)
        .map_err(|why| vec![Error::ManifestSyntax(folder.join(FILE), why).to_string()])?;
    // The range first: a Glint at its lower bound reads the manifest, so a
    // manifest for a newer Glint than this tool's checks as such.
    let range = value
        .get("glint")
        .and_then(Value::as_str)
        .and_then(|range| semver::VersionReq::parse(range).ok());
    let floor = range
        .as_ref()
        .and_then(crate::glint::manifest::minimum)
        .unwrap_or_else(|| semver::Version::new(0, 0, 0));
    let mut manifest = Manifest::parse(folder, &text, &host_at(floor.clone()))
        .map_err(|error| vec![error.to_string()])?;
    let mut problems = Vec::new();
    let owner = submission.owner.to_ascii_lowercase();

    // Who publishes it.
    if submission.by_glint {
        if manifest.publisher != GLINT {
            problems.push(format!(
                "the registry's own extensions are published by \"{GLINT}\", not \"{}\"",
                manifest.publisher
            ));
        }
    } else {
        if manifest.publisher != owner {
            problems.push(format!(
                "`publisher` is \"{}\"; it must be the GitHub owner of the entry's repository, \"{owner}\"",
                manifest.publisher
            ));
        }
        if RESERVED.contains(&manifest.id.as_str()) {
            problems.push(format!(
                "the id \"{}\" is reserved for Glint's own extensions",
                manifest.id
            ));
        }
        if LOOKALIKES.contains(&manifest.id.as_str()) || manifest.id.starts_with("glint-") {
            problems.push(format!(
                "the id \"{}\" would pass for a well-known extension or for Glint itself",
                manifest.id
            ));
        }
    }

    // The id, and the version.
    if let Some(entry) = submission
        .published
        .and_then(|index| index.entry(&manifest.id))
    {
        let github = if submission.by_glint {
            GLINT_GITHUB
        } else {
            owner.as_str()
        };
        if !entry.publisher.github.eq_ignore_ascii_case(github) {
            problems.push(format!(
                "the id \"{}\" is taken by {} on GitHub",
                manifest.id, entry.publisher.github
            ));
        }
        let new = semver::Version::parse(&manifest.version).ok();
        if let Some(published) = entry.newest().and_then(|v| v.semver())
            && new.as_ref().is_none_or(|new| *new <= published)
        {
            problems.push(format!(
                "version {} is not newer than the published {published}",
                manifest.version
            ));
        }
    }

    // The range starts no lower than the first Glint that reads every field.
    let (first, field) = first_reader(&value);
    if floor < first {
        problems.push(format!(
            "the `glint` range starts at {floor}, below {first}, the first Glint that reads `{field}`"
        ));
    }

    if let Err(error) = manifest.read_grammars(folder) {
        problems.push(error.to_string());
    }

    // The licence.
    if !OSI_APPROVED.contains(&manifest.license.as_str()) {
        problems.push(format!(
            "the licence \"{}\" is not an OSI-approved licence's SPDX id",
            manifest.license
        ));
    }
    let licence_here = has_licence_file(folder)
        || (submission.by_glint && submission.registry.is_some_and(has_licence_file));
    if !licence_here {
        problems.push("the licence file (LICENSE, LICENCE or COPYING) is missing".to_string());
    }

    // The downloads.
    let mut sizes: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    if let Downloads::Fetch(sources) = &submission.downloads {
        for item in &manifest.downloads {
            for name in item.systems() {
                let Some(system) = System::named(name) else {
                    problems.push(format!("download `{}`: no system called {name}", item.name));
                    continue;
                };
                let resolved = match download::resolve(item, system, sources) {
                    Ok(resolved) => resolved,
                    Err(error) => {
                        problems.push(format!("download `{}` for {name}: {error}", item.name));
                        continue;
                    }
                };
                let expected = match &resolved.checksum {
                    download::Checksum::Sha512(digest) => {
                        crate::tools::Expected::Sha512(digest.clone())
                    }
                    download::Checksum::Sha256(digest) => {
                        crate::tools::Expected::Sha256(digest.clone())
                    }
                };
                match crate::tools::fetch(&resolved.url, None, &expected, &mut |_| {}, &Default::default()) {
                    Ok(bytes) => {
                        sizes
                            .entry(item.name.clone())
                            .or_default()
                            .insert(name.to_string(), bytes.len() as u64);
                    }
                    Err(crate::tools::Error::Checksum) => problems.push(format!(
                        "download `{}` for {name} ({}) does not match the checksum its manifest pins",
                        item.name, resolved.url
                    )),
                    Err(error) => problems.push(format!(
                        "download `{}` for {name} ({}): {error}",
                        item.name, resolved.url
                    )),
                }
            }
        }
    }

    // A font that is not there would only be seen as text in another one.
    for font in manifest.views.iter().flat_map(|view| &view.fonts) {
        if !font.is_file() {
            let shown = font.strip_prefix(folder).unwrap_or(font);
            problems.push(format!("the font `{}` is missing", shown.display()));
        }
    }

    // Its code: built from its source, and one Glint can run.
    let mut component = None;
    if let Some(code) = &manifest.code {
        if NAMESPACES.contains(&manifest.id.as_str())
            && !(manifest.commands.is_empty()
                && manifest.editable_views.values().all(Vec::is_empty)
                && manifest.panels.is_empty()
                && manifest.configuration.is_empty())
        {
            problems.push(format!(
                "the id \"{}\" would put its commands and settings among Glint's own",
                manifest.id
            ));
        }
        let built = match submission.component {
            Component::Build(cargo) => {
                super::compile::component(cargo, folder).map_err(Error::from)
            }
            Component::Built(file) => {
                std::fs::read(file).map_err(|error| Error::Io(file.to_owned(), error))
            }
        };
        match built {
            Ok(bytes) => {
                let checked = if manifest.panels.is_empty() {
                    crate::glint::component::check(&bytes, &code.api)
                } else {
                    crate::glint::component::check_panels(&manifest.id, &bytes, &code.api, None)
                };
                if let Err(error) = checked {
                    problems.push(format!("its code: {error}"));
                }
                component = Some((code.wasm.as_str(), bytes));
            }
            Err(error) => problems.push(format!("its code: {error}")),
        }
    }

    // The archive.
    let component = component.as_ref().map(|(wasm, bytes)| (*wasm, &bytes[..]));
    let archive = match archive(folder, component) {
        Ok(bytes) => bytes,
        Err(why) => {
            problems.push(why.to_string());
            Vec::new()
        }
    };
    if problems.is_empty() {
        Ok(Checked {
            manifest,
            value,
            archive,
            sizes,
        })
    } else {
        Err(problems)
    }
}

/// The id and version of the extension in `folder`, read from its manifest
/// without its checks (to tell whether it is published already).
pub fn id_and_version(folder: &Path) -> Result<(String, String), Error> {
    let text = std::fs::read_to_string(folder.join(FILE))
        .map_err(|error| Error::ManifestIo(folder.join(FILE), error))?;
    let value =
        crate::json::parse(&text).map_err(|why| Error::ManifestSyntax(folder.join(FILE), why))?;
    let field = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| Error::Metadata(format!("{FILE}: no {key}")))
    };
    Ok((field("id")?, field("version")?))
}

/// Whether the extension in `folder` has code to build, read from its manifest
/// without its checks.
pub fn has_code(folder: &Path) -> Result<bool, Error> {
    let text = std::fs::read_to_string(folder.join(FILE))
        .map_err(|error| Error::ManifestIo(folder.join(FILE), error))?;
    let value =
        crate::json::parse(&text).map_err(|why| Error::ManifestSyntax(folder.join(FILE), why))?;
    Ok(value.get("code").is_some())
}

/// Whether `index` lists version `version` of `id` already: CI then builds
/// it no more (a version is published once).
pub fn is_published(index: Option<&Index>, id: &str, version: &str) -> bool {
    index
        .and_then(|index| index.entry(id))
        .is_some_and(|entry| entry.versions.iter().any(|v| v.version == version))
}

/// The bot's comment on a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    /// The comment, Markdown.
    pub text: String,
    /// Whether a sentence has a new identity: the pull request then merges
    /// only with the label `permissions-reviewed`.
    pub needs_review: bool,
}

/// The comment for `checked`: its permission sentences, each one with a new
/// identity since the published version marked **needs review**, and what
/// changed.
pub fn review(checked: &Checked, published: Option<&Index>) -> Review {
    let manifest = &checked.manifest;
    let before = published
        .and_then(|index| index.entry(&manifest.id))
        .and_then(|entry| entry.newest());
    let host = host_at(semver::Version::new(u64::MAX, 0, 0));
    let old: Vec<Sentence> = before
        .and_then(|version| version.read(&host).ok())
        .map(|old| {
            sentences_everywhere(
                &old,
                &before.map(|v| v.downloads.clone()).unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let accepted = permissions::identities(&old);
    let now = checked.sentences();
    let marked = permissions::mark(&accepted, &now);
    let needs_review = marked.iter().any(|m| m.new);
    let mut text = String::new();
    text.push_str(&format!(
        "### {} {} ({})\n\n",
        manifest.name, manifest.version, manifest.id
    ));
    match before {
        Some(version) => text.push_str(&format!(
            "An update of {} {}. Review the changes below.\n\n",
            manifest.name, version.version
        )),
        None => text.push_str(
            "A first version: the team reads its source and its manifest before merging.\n\n",
        ),
    }
    text.push_str("**What it may do**\n\n");
    for item in &marked {
        // The review is for the registry's team, in English.
        let sentence = item.sentence.text(Locale::En);
        if item.new {
            text.push_str(&format!("- {sentence} — **needs review**\n"));
        } else {
            text.push_str(&format!("- {sentence}\n"));
        }
    }
    if before.is_some() {
        let gone: Vec<&Sentence> = old
            .iter()
            .filter(|sentence| !now.iter().any(|s| s.identity == sentence.identity))
            .collect();
        if !gone.is_empty() {
            text.push_str("\n**No longer**\n\n");
            for sentence in gone {
                text.push_str(&format!("- {}\n", sentence.text(Locale::En)));
            }
        }
    }
    text.push_str(&format!(
        "\nArchive: {} bytes, SHA-256 `{}`.\n",
        checked.archive.len(),
        sha256_hex(&checked.archive)
    ));
    if needs_review {
        text.push_str(
            "\nA sentence above asks for something new: merge only with the label `permissions-reviewed`.\n",
        );
    }
    Review { text, needs_review }
}

/// An archive built for publishing, as `glint-store build` records it.
#[derive(Clone, Debug, PartialEq)]
pub struct Built {
    /// The extension's id.
    pub id: String,
    /// In the registry's own folder.
    pub by_glint: bool,
    /// Who publishes it.
    pub publisher: Publisher,
    /// Its manifest as JSON.
    pub manifest: Value,
    /// The archive's file name: `typescript-1.0.0.tar.gz`.
    pub file: String,
    /// Its size.
    pub size: u64,
    /// Its SHA-256, lower-case hex.
    pub sha256: String,
    /// Where it was built from.
    pub source: Source,
    /// When it was built.
    pub published: Time,
    /// The size of each download for each system.
    pub downloads: BTreeMap<String, BTreeMap<String, u64>>,
}

impl Built {
    /// `checked` as built from `source` at `now`.
    pub fn new(checked: &Checked, by_glint: bool, github: &str, source: Source, now: Time) -> Self {
        Self {
            id: checked.manifest.id.clone(),
            by_glint,
            publisher: Publisher {
                name: checked.manifest.publisher.clone(),
                github: github.to_string(),
            },
            manifest: checked.value.clone(),
            file: archive_name(&checked.manifest.id, &checked.manifest.version),
            size: checked.archive.len() as u64,
            sha256: sha256_hex(&checked.archive),
            source,
            published: now,
            downloads: checked.sizes.clone(),
        }
    }

    /// As `built.json` records it.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "byGlint": self.by_glint,
            "publisher": { "name": self.publisher.name, "github": self.publisher.github },
            "manifest": self.manifest,
            "file": self.file,
            "size": self.size,
            "sha256": self.sha256,
            "source": { "repository": self.source.repository, "commit": self.source.commit, "path": self.source.path },
            "published": self.published.text(),
            "downloads": self.downloads,
        })
    }

    /// One record of `built.json`.
    pub fn from_json(value: &Value) -> Result<Self, Error> {
        let text = |key: &str| -> Result<String, Error> {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| Error::Metadata(format!("built.json: a record has no {key}")))
        };
        let source = value.get("source").cloned().unwrap_or(Value::Null);
        let field =
            |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let publisher = value.get("publisher").cloned().unwrap_or(Value::Null);
        let downloads = value
            .get("downloads")
            .and_then(Value::as_object)
            .map(|names| {
                names
                    .iter()
                    .map(|(name, systems)| {
                        let sizes = systems
                            .as_object()
                            .into_iter()
                            .flatten()
                            .filter_map(|(system, bytes)| Some((system.clone(), bytes.as_u64()?)))
                            .collect();
                        (name.clone(), sizes)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            id: text("id")?,
            by_glint: value.get("byGlint").and_then(Value::as_bool) == Some(true),
            publisher: Publisher {
                name: field(&publisher, "name"),
                github: field(&publisher, "github"),
            },
            manifest: value
                .get("manifest")
                .cloned()
                .ok_or("built.json: a record has no manifest")?,
            file: text("file")?,
            size: value
                .get("size")
                .and_then(Value::as_u64)
                .ok_or("built.json: a record has no size")?,
            sha256: text("sha256")?,
            source: Source {
                repository: field(&source, "repository"),
                commit: field(&source, "commit"),
                path: field(&source, "path"),
            },
            published: Time::parse(&text("published")?).ok_or("built.json: a record's time")?,
            downloads,
        })
    }
}

/// The archive's file name for `id` at `version`.
pub fn archive_name(id: &str, version: &str) -> String {
    format!("{id}-{version}.tar.gz")
}

/// One extension while the payload is written: whether it is Glint's own,
/// who publishes it, and its versions (number, JSON).
type Listing = (bool, Publisher, Vec<(String, Value)>);

/// One version of the payload, as JSON.
fn version_json(
    manifest: &Value,
    url: String,
    size: u64,
    sha256: &str,
    source: &Source,
    published: Time,
    downloads: &BTreeMap<String, BTreeMap<String, u64>>,
) -> Value {
    json!({
        "manifest": manifest,
        "archive": { "url": url, "size": size, "sha256": sha256 },
        "source": { "repository": source.repository, "commit": source.commit, "path": source.path },
        "published": published.text(),
        "downloads": downloads,
    })
}

/// The index payload: the extensions of `previous` with `built` added (each
/// extension's five newest versions, newest first), `withdrawn`, the
/// `sequence`, published `now` for [`LIFETIME`]. Archives are served under
/// `store_url`/a/.
pub fn payload(
    previous: Option<&Index>,
    built: &[Built],
    withdrawn: &[Withdrawn],
    sequence: u64,
    now: Time,
    store_url: &str,
) -> String {
    // id → (by_glint, publisher, versions as (semver text, JSON)).
    let mut extensions: BTreeMap<String, Listing> = BTreeMap::new();
    for entry in previous
        .map(|index| index.extensions.as_slice())
        .unwrap_or(&[])
    {
        let versions = entry
            .versions
            .iter()
            .map(|v| {
                (
                    v.version.clone(),
                    version_json(
                        &v.value,
                        v.archive.url.clone(),
                        v.archive.size,
                        &v.archive.sha256,
                        &v.source,
                        v.published,
                        &v.downloads,
                    ),
                )
            })
            .collect();
        extensions.insert(
            entry.id.clone(),
            (entry.by_glint, entry.publisher.clone(), versions),
        );
    }
    let base = store_url.trim_end_matches('/');
    for item in built {
        let version = item
            .manifest
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let json = version_json(
            &item.manifest,
            format!("{base}/a/{}", item.file),
            item.size,
            &item.sha256,
            &item.source,
            item.published,
            &item.downloads,
        );
        let slot = extensions
            .entry(item.id.clone())
            .or_insert_with(|| (item.by_glint, item.publisher.clone(), Vec::new()));
        slot.0 = item.by_glint;
        slot.1 = item.publisher.clone();
        slot.2.retain(|(known, _)| *known != version);
        slot.2.push((version, json));
    }
    let entries: Vec<Value> = extensions
        .into_iter()
        .map(|(id, (by_glint, publisher, mut versions))| {
            versions.sort_by(|a, b| {
                semver::Version::parse(&b.0)
                    .ok()
                    .cmp(&semver::Version::parse(&a.0).ok())
            });
            versions.truncate(5);
            json!({
                "id": id,
                "byGlint": by_glint,
                "publisher": { "name": publisher.name, "github": publisher.github },
                "versions": versions.into_iter().map(|(_, json)| json).collect::<Vec<_>>(),
            })
        })
        .collect();
    let withdrawn: Vec<Value> = withdrawn
        .iter()
        .map(|w| json!({ "id": w.id, "versions": w.versions, "reason": w.reason, "date": w.date }))
        .collect();
    json!({
        "format": store_index::FORMAT,
        "sequence": sequence,
        "published": now.text(),
        "expires": Time(now.0 + LIFETIME).text(),
        "extensions": entries,
        "withdrawn": withdrawn,
    })
    .to_string()
}

/// The sequence `index-state.json` at `path` holds (0 when there is none).
pub fn state_sequence(path: &Path) -> Result<u64, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.get("sequence")?.as_u64())
            .ok_or_else(|| Error::Metadata(format!("{}: no sequence", path.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(Error::Io(path.to_owned(), error)),
    }
}

/// `withdrawn.json`'s list.
pub fn read_withdrawn(text: &str) -> Result<Vec<Withdrawn>, Error> {
    let value: Value = crate::json::parse(text)?;
    let items = value.as_array().ok_or("withdrawn.json is not a list")?;
    items
        .iter()
        .map(|item| {
            let field = |key: &str| {
                item.get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| {
                        Error::Metadata(format!("withdrawn.json: an entry has no {key}"))
                    })
            };
            let versions: Vec<String> = item
                .get("versions")
                .and_then(Value::as_array)
                .ok_or("withdrawn.json: an entry has no versions")?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if versions.is_empty() {
                return Err(Error::Metadata(
                    "withdrawn.json: an entry names no version".into(),
                ));
            }
            Ok(Withdrawn {
                id: field("id")?,
                versions,
                reason: field("reason")?,
                date: field("date")?,
            })
        })
        .collect()
}

/// Writes and signs the index: the sequence in `state` (`index-state.json`)
/// plus one (and above `previous`'s), the extensions of `previous` with
/// `built` added, `withdrawn`. Writes the new sequence back to `state` and
/// returns the index file.
pub fn index(
    state: &Path,
    previous: Option<&Index>,
    built: &[Built],
    withdrawn: &[Withdrawn],
    store_url: &str,
    key: &SecretKey,
    now: Time,
) -> Result<String, Error> {
    let sequence = state_sequence(state)?.max(previous.map_or(0, |index| index.sequence)) + 1;
    let payload = payload(previous, built, withdrawn, sequence, now, store_url);
    let file = store_index::signed_file(&payload, key);
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({ "sequence": sequence }))?
    );
    std::fs::write(state, text).map_err(|error| Error::Io(state.into(), error))?;
    Ok(file)
}

/// What [`bump`] changed in one extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bumped {
    /// The extension's id.
    pub id: String,
    /// Each download moved: its name, the version it was at, the new one.
    pub downloads: Vec<(String, String, String)>,
    /// The extension's version before and after.
    pub version: (String, String),
}

/// A string to write into a manifest: where (keys from the top) and what.
type Edit = (Vec<String>, String);

fn edit(path: &[&str], value: &str) -> Edit {
    (
        path.iter().map(|part| part.to_string()).collect(),
        value.to_string(),
    )
}

/// Looks at npm and GitHub (`sources`) for newer releases of the programs the
/// team extension in `folder` downloads. When there are any, writes the new
/// versions and each system's checksum into its manifest, raises the
/// extension's patch version, and says what moved; comments and layout stay
/// as they are. A GitHub release's file is hashed here, and must match the
/// `.sha256` published beside it when there is one. Nothing newer: `None`,
/// and nothing written.
pub fn bump(folder: &Path, sources: &Sources) -> Result<Option<Bumped>, Error> {
    let path = folder.join(FILE);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| Error::ManifestIo(folder.join(FILE), error))?;
    let value =
        crate::json::parse(&text).map_err(|why| Error::ManifestSyntax(folder.join(FILE), why))?;
    let floor = value
        .get("glint")
        .and_then(Value::as_str)
        .and_then(|range| semver::VersionReq::parse(range).ok())
        .as_ref()
        .and_then(crate::glint::manifest::minimum)
        .unwrap_or_else(|| semver::Version::new(0, 0, 0));
    let read = |text: &str| Manifest::parse(folder, text, &host_at(floor.clone()));
    let manifest = read(&text)?;
    let mut edits: Vec<Edit> = Vec::new();
    let mut moved = Vec::new();
    for download in &manifest.downloads {
        let name = download.name.as_str();
        let old = download.version().to_string();
        match &download.source {
            DownloadSource::Npm {
                package, integrity, ..
            } => {
                let Some(first) = integrity.keys().find_map(|system| System::named(system)) else {
                    continue;
                };
                let latest = npm_version(sources, &first.fill(package), "latest")?;
                if !crate::tools::newer(&latest, &old) {
                    continue;
                }
                for system in integrity.keys() {
                    let Some(named) = System::named(system) else {
                        continue;
                    };
                    let filled = named.fill(package);
                    let said = crate::tools::npm_manifest(sources, &filled, &latest)?;
                    let checksum = said
                        .get("dist")
                        .and_then(|dist| dist.get("integrity"))
                        .and_then(Value::as_str)
                        .into_iter()
                        .flat_map(str::split_whitespace)
                        .find(|entry| entry.starts_with("sha512-"))
                        .ok_or_else(|| {
                            Error::Registry(format!("npm gives {filled} {latest} no SHA-512"))
                        })?;
                    edits.push(edit(&["downloads", name, "integrity", system], checksum));
                }
                edits.push(edit(&["downloads", name, "version"], &latest));
                moved.push((name.to_string(), old, latest));
            }
            DownloadSource::GitHub {
                repository, assets, ..
            } => {
                let tag = crate::tools::github_latest_tag(sources, repository)?;
                let new = tag.strip_prefix('v').unwrap_or(&tag).to_string();
                if !crate::tools::newer(&new, &old) {
                    continue;
                }
                for (system, asset) in assets {
                    let Some(named) = System::named(system) else {
                        continue;
                    };
                    // A file that names its version names the new one.
                    let file = asset.file.replace(&old, &new);
                    let program = asset.program.replace(&old, &new);
                    let sha256 = release_sha256(sources, repository, &tag, &named.fill(&file))?;
                    let at = ["downloads", name, "assets", system];
                    for (key, value) in
                        [("file", &file), ("sha256", &sha256), ("program", &program)]
                    {
                        edits.push(edit(&[at[0], at[1], at[2], at[3], key], value));
                    }
                }
                edits.push(edit(&["downloads", name, "tag"], &tag));
                moved.push((name.to_string(), old, new));
            }
        }
    }
    if moved.is_empty() {
        return Ok(None);
    }
    let before = manifest.version.clone();
    let mut version =
        semver::Version::parse(&before).map_err(|error| Error::Version(before.clone(), error))?;
    version.patch += 1;
    version.pre = semver::Prerelease::EMPTY;
    version.build = semver::BuildMetadata::EMPTY;
    let after = version.to_string();
    edits.push(edit(&["version"], &after));
    let new_text = written(&text, &edits)?;
    // What is written reads, or nothing is.
    read(&new_text)?;
    let temporary = folder.join(format!(".{FILE}-{}", std::process::id()));
    std::fs::write(&temporary, new_text)
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| {
            if let Err(error) = std::fs::remove_file(&temporary)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", temporary);
            }
            Error::Io(path.to_owned(), error)
        })?;
    Ok(Some(Bumped {
        id: manifest.id,
        downloads: moved,
        version: (before, after),
    }))
}

/// The version npm gives `package` at `tag`.
fn npm_version(sources: &Sources, package: &str, tag: &str) -> Result<String, Error> {
    crate::tools::npm_manifest(sources, package, tag)?
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::Registry(format!("npm gives {package} no version")))
}

/// The SHA-256 of `file` in the release `tag` of `repository`, hashed from
/// its bytes; a `.sha256` published beside it must agree.
fn release_sha256(
    sources: &Sources,
    repository: &str,
    tag: &str,
    file: &str,
) -> Result<String, Error> {
    let url = format!(
        "{}/{repository}/releases/download/{tag}/{file}",
        sources.github.trim_end_matches('/')
    );
    let bytes = crate::tools::file_at(&url, crate::tools::MAX_DOWNLOAD)?
        .ok_or_else(|| Error::Registry(format!("{repository} {tag} has no {file}")))?;
    let sha256 = sha256_hex(&bytes);
    let beside = crate::tools::file_at(&format!("{url}.sha256"), 4096)?;
    if let Some(beside) = beside {
        let text = String::from_utf8_lossy(&beside);
        let published = text.split_whitespace().next().unwrap_or_default();
        if !published.eq_ignore_ascii_case(&sha256) {
            return Err(Error::Checksum(format!(
                "{file} of {repository} {tag} does not match the .sha256 published beside it"
            )));
        }
    }
    Ok(sha256)
}

/// `text` with each of `edits` written over the string at its path, the rest
/// as it was.
fn written(text: &str, edits: &[Edit]) -> Result<String, Error> {
    use jsonc_parser::ast::{ObjectPropName, Value as Ast};
    let parsed = jsonc_parser::parse_to_ast(text, &Default::default(), &Default::default())?;
    let root = parsed
        .value
        .ok_or_else(|| Error::Metadata(format!("{FILE} is empty")))?;
    let mut ranges = Vec::new();
    for (path, value) in edits {
        let mut at = &root;
        for key in path {
            let Ast::Object(object) = at else {
                return Err(Error::Metadata(format!("{FILE}: no {}", path.join("."))));
            };
            at = object
                .properties
                .iter()
                .find(|prop| match &prop.name {
                    ObjectPropName::String(name) => name.value.as_ref() == key,
                    ObjectPropName::Word(name) => name.value == key,
                })
                .map(|prop| &prop.value)
                .ok_or_else(|| Error::Metadata(format!("{FILE}: no {}", path.join("."))))?;
        }
        let Ast::StringLit(literal) = at else {
            return Err(Error::Metadata(format!(
                "{FILE}: {} is not a string",
                path.join(".")
            )));
        };
        let quoted = serde_json::to_string(value)?;
        ranges.push((literal.range.start, literal.range.end, quoted));
    }
    // From the end, so the places before stay where they are.
    ranges.sort_by_key(|(start, ..)| std::cmp::Reverse(*start));
    let mut out = text.to_string();
    for (start, end, quoted) in ranges {
        out.replace_range(start..end, &quoted);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::index::tests::{december_first, entry, version};
    use super::super::index::{signed_file, verify};
    use super::*;
    use crate::glint::stand_in::GlintStandIn;
    use crate::test_support::TempDir;
    use crate::tools::stand_in::Checksum;

    fn manifest(id: &str, version: &str, glint: &str, licence: &str, extra: &str) -> String {
        format!(
            r#"{{
  // a test extension
  "id": "{id}", "name": "{id} extension", "version": "{version}", "publisher": "someone",
  "description": "A test extension.", "license": "{licence}",
  "repository": "https://github.com/someone/{id}", "glint": "{glint}"{extra}
}}
"#
        )
    }

    fn folder(dir: &TempDir, name: &str, manifest: &str) -> PathBuf {
        dir.write(&format!("{name}/{FILE}"), manifest);
        dir.write(&format!("{name}/LICENSE"), "MIT License\n");
        dir.write(
            &format!("{name}/themes/dark.json"),
            "{ \"type\": \"dark\" }\n",
        );
        dir.path().join(name)
    }

    fn submission<'a>(folder: &'a Path, published: Option<&'a Index>) -> Submission<'a> {
        Submission {
            folder,
            owner: "someone",
            by_glint: false,
            registry: None,
            published,
            downloads: Downloads::Skip,
            component: Component::Build(Path::new("no-cargo-in-tests")),
        }
    }

    #[test]
    fn grammar_files_and_the_first_reader_are_checked_before_publish() {
        let dir = TempDir::new("store-grammar");
        let extra = r#", "contributes":{"grammars":[
            {"language":"ada","label":"Ada","scopeName":"source.ada","path":"ada.json","extensions":[".ada"]}]}"#;
        let inspect = |range: &str| {
            let pack = folder(&dir, "ada", &manifest("ada", "1.0.0", range, "MIT", extra));
            check(&submission(&pack, None))
        };
        assert!(
            inspect(">=0.12.0")
                .err()
                .unwrap()
                .join(" ")
                .contains("contributes.grammars")
        );
        assert!(
            inspect(">=0.13.0")
                .err()
                .unwrap()
                .join(" ")
                .contains("ada.json")
        );
        dir.write(
            "ada/ada.json",
            r#"{"scopeName":"source.ada","patterns":[{"match":"if","name":"keyword"}]}"#,
        );
        inspect(">=0.13.0").expect("a pack for a compatible build");
    }

    /// The test components of the extension host.
    const PROBE: &[u8] = include_bytes!("../../../glint-extension-host/tests/fixtures/probe.wasm");
    const SOCKETS: &[u8] =
        include_bytes!("../../../glint-extension-host/tests/fixtures/sockets.wasm");

    const WITH_CODE: &str = r#", "code": { "wasm": "extension.wasm", "api": "0.1" },
        "contributes": { "commands": [{ "id": "notes.count", "title": "Count" }] }"#;

    /// An extension's folder with a crate, a component its author uploaded and what
    /// their build left.
    fn with_code(dir: &TempDir, name: &str, manifest: &str) -> PathBuf {
        let folder = folder(dir, name, manifest);
        dir.write(&format!("{name}/Cargo.toml"), "[package]\n");
        dir.write(&format!("{name}/Cargo.lock"), "version = 4\n");
        dir.write(&format!("{name}/src/lib.rs"), "// the source\n");
        dir.write(&format!("{name}/extension.wasm"), "uploaded");
        dir.write(&format!("{name}/target/left"), "a build left this");
        folder
    }

    /// The archive's component is built from the source with the pinned versions, whatever the
    /// author uploaded; one Glint cannot run, one that does not build and a folder without its
    /// source are refused.
    #[cfg(unix)]
    #[test]
    fn builds_code_from_source() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new("store-code");
        let fixture = |bytes: &[u8], name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).expect("a component");
            path
        };
        // A stand-in for cargo: it writes down what it was asked, and "builds" the
        // component where cargo would. The real one is run on the examples, by the
        // registry and by scripts/build-extension-fixtures.sh.
        let cargo = |name: &str, component: &Path, code: i32| {
            let path = dir.write(
                name,
                &format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{asked}'\npwd >> '{asked}'\n\
                     while [ \"$1\" != --target-dir ]; do shift; done\nmkdir -p \"$2\"\n\
                     cp '{component}' \"$2/notes.wasm\"\n\
                     printf '{{\"reason\":\"compiler-artifact\",\"manifest_path\":\"%s/Cargo.toml\",\"filenames\":[\"%s/notes.wasm\"]}}\\n' \"$(pwd)\" \"$2\"\n\
                     echo 'error: from the compiler' >&2\nexit {code}\n",
                    asked = dir.path().join("asked").display(),
                    component = component.display(),
                ),
            );
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("runnable");
            path
        };
        let good_cargo = cargo("cargo", &fixture(PROBE, "probe.wasm"), 0);
        let good = with_code(
            &dir,
            "good",
            &manifest("notes", "1.0.0", ">=0.10.0", "MIT", WITH_CODE),
        );
        let submitted = |folder, cargo| Submission {
            component: Component::Build(cargo),
            ..submission(folder, None)
        };
        let checked = check(&submitted(&good, &good_cargo)).expect("it builds and passes");
        let asked = std::fs::read_to_string(dir.path().join("asked")).expect("cargo was asked");
        for argument in ["build", "--release", "--locked", "wasm32-wasip2"] {
            assert!(asked.lines().any(|line| line == argument), "{asked}");
        }
        assert!(asked.ends_with(&format!("{}\n", good.display())), "{asked}");

        let unpacked = dir.path().join("unpacked");
        tar::Archive::new(flate2::read::GzDecoder::new(&checked.archive[..]))
            .unpack(&unpacked)
            .expect("unpacks");
        assert_eq!(
            std::fs::read(unpacked.join("extension.wasm")).expect("the component"),
            PROBE,
            "the built one, not the uploaded one"
        );
        assert!(unpacked.join("src/lib.rs").is_file());
        assert!(!unpacked.join("target").exists());

        // Built elsewhere from the same source: the same archive.
        let elsewhere = fixture(PROBE, "elsewhere.wasm");
        let again = check(&Submission {
            component: Component::Built(&elsewhere),
            ..submission(&good, None)
        })
        .expect("passes");
        assert_eq!(again.archive, checked.archive);

        let sockets = cargo("cargo-sockets", &fixture(SOCKETS, "sockets.wasm"), 0);
        refused(
            &submitted(&good, &sockets),
            "its code: imports wasi:sockets, which Glint does not give",
        );
        let broken = cargo("cargo-broken", &fixture(PROBE, "probe.wasm"), 101);
        refused(&submitted(&good, &broken), "error: from the compiler");
        std::fs::remove_file(good.join("Cargo.lock")).expect("removed");
        refused(
            &submitted(&good, &good_cargo),
            "the folder has no Cargo.lock",
        );

        // An older Glint would refuse the fields; an id among Glint's own keys.
        let low = with_code(
            &dir,
            "low",
            &manifest("notes", "1.0.0", ">=0.9.0", "MIT", WITH_CODE),
        );
        refused(
            &submitted(&low, &good_cargo),
            "below 0.10.0, the first Glint that reads `code`",
        );
        let editor = with_code(
            &dir,
            "editor",
            &manifest(
                "editor",
                "1.0.0",
                ">=0.10.0",
                "MIT",
                &WITH_CODE.replace("notes.", "editor."),
            ),
        );
        refused(&submitted(&editor, &good_cargo), "among Glint's own");
    }

    fn published(id: &str, github: &str, number: &str) -> Index {
        let now = december_first();
        let mut manifest = super::super::index::tests::manifest(id, number, ">=0.5.0", "");
        manifest["publisher"] = github.into();
        let mut listed = entry(id, false, vec![version(manifest, now)]);
        listed["publisher"]["github"] = github.into();
        let text = super::super::index::tests::payload(1, now, vec![listed], vec![]);
        let key = SecretKey::generate().expect("key");
        verify(&signed_file(&text, &key), &key.public_key()).expect("index")
    }

    fn refused(submission: &Submission<'_>, words: &str) {
        match check(submission) {
            Ok(_) => panic!("expected a refusal with \"{words}\""),
            Err(problems) => assert!(
                problems.iter().any(|problem| problem.contains(words)),
                "expected \"{words}\" in {problems:?}"
            ),
        }
    }

    #[test]
    fn editable_views_need_the_first_glint_with_api_0_3() {
        let mut value = serde_json::json!({
            "code": {"api": "0.3"},
            "contributes": {"views": [{"edits": true}]}
        });
        assert_eq!(first_reader(&value).0, semver::Version::new(0, 13, 0));
        value["contributes"] = serde_json::json!({});
        assert_eq!(first_reader(&value).0, semver::Version::new(0, 13, 0));
    }

    /// `check` refuses a manifest Glint would not read or would read wrongly, an id that is taken
    /// or misleads, a licence that is not OSI-approved, a folder over the store's limits or with a
    /// link, and a download that is not what its checksum says. A good extension passes, and so
    /// does its update.
    #[test]
    fn check_refuses_what_is_wrong() {
        const THEMES: &str = r#", "contributes": { "themes": [{ "label": "Dark", "uiTheme": "vs-dark", "path": "themes/dark.json" }] }"#;
        const FROM_NPM: &str = r#", "contributes": { "mcpServers": [{ "name": "notes", "local": { "npx": "@notes/mcp@1.2.3" } }] }"#;
        const VIEW: &str = r#", "code": { "wasm": "extension.wasm", "api": "0.2" }, "contributes": { "views": [{ "id": "notes.view", "title": "Notes", "files": ["*.notes"], "fonts": ["Hand.ttf"] }] }"#;
        let dir = TempDir::new("store-check");
        for (name, manifest, words) in [
            (
                "a range",
                manifest(
                    "notes",
                    "1.1.0",
                    ">=0.5.0",
                    "MIT",
                    &FROM_NPM.replace("@1.2.3", "@^1.2.3"),
                ),
                "`@notes/mcp@^1.2.3` is not a package at an exact version",
            ),
            // A `glint` range that starts below the first Glint that reads its fields.
            (
                "themes",
                manifest("notes", "1.1.0", ">=0.4.0", "MIT", THEMES),
                "the `glint` range starts at 0.4.0, below 0.5.0, the first Glint that reads",
            ),
            (
                "tools",
                manifest(
                    "notes",
                    "1.1.0",
                    ">=0.6.0",
                    "MIT",
                    r#", "contributes": { "tools": [] }"#,
                ),
                "below 0.7.0, the first Glint that reads `contributes.tools`",
            ),
            (
                "formatters",
                manifest(
                    "notes",
                    "1.1.0",
                    ">=0.6.0",
                    "MIT",
                    r#", "contributes": { "formatters": [] }"#,
                ),
                "below 0.7.0, the first Glint that reads `contributes.formatters`",
            ),
            (
                "connector",
                manifest("notes", "1.1.0", ">=0.7.0", "MIT", FROM_NPM),
                "below 0.8.0, the first Glint that reads `contributes.mcpServers`",
            ),
            (
                "view",
                manifest("notes", "1.1.0", ">=0.11.0", "MIT", VIEW),
                "below 0.12.0, the first Glint that reads `contributes.views`",
            ),
            (
                "font",
                manifest("notes", "1.1.0", ">=0.11.0", "MIT", VIEW),
                "the font `Hand.ttf` is missing",
            ),
            (
                "closed",
                manifest("notes", "1.1.0", ">=0.5.0", "Proprietary", THEMES),
                "the licence \"Proprietary\" is not an OSI-approved licence's SPDX id",
            ),
            (
                "reserved",
                manifest("prettier", "1.0.0", ">=0.5.0", "MIT", THEMES),
                "the id \"prettier\" is reserved for Glint's own extensions",
            ),
            (
                "lookalike",
                manifest("glint-notes", "1.0.0", ">=0.5.0", "MIT", THEMES),
                "the id \"glint-notes\" would pass for a well-known extension or for Glint itself",
            ),
        ] {
            refused(&submission(&folder(&dir, name, &manifest), None), words);
        }

        let good = manifest("notes", "1.1.0", ">=0.5.0", "MIT", THEMES);
        let folder_of = |name: &str| folder(&dir, name, &good);
        // A folder without a licence, with too many files, too large, with a link.
        let bare = folder_of("bare");
        std::fs::remove_file(bare.join("LICENSE")).expect("removed");
        refused(
            &submission(&bare, None),
            "the licence file (LICENSE, LICENCE or COPYING) is missing",
        );
        let many = folder_of("many");
        for n in 0..MAX_FILES {
            std::fs::write(many.join(format!("file-{n}.txt")), "x").expect("file");
        }
        refused(&submission(&many, None), "more than 2000");
        let large = folder_of("large");
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let noise: Vec<u8> = (0..(MAX_ARCHIVE + 1_000_000) / 8)
            .flat_map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()
            })
            .collect();
        std::fs::write(large.join("noise.bin"), noise).expect("noise");
        refused(&submission(&large, None), "more than 20 MB");
        #[cfg(unix)]
        {
            let linked = folder_of("linked");
            std::os::unix::fs::symlink("/etc/hosts", linked.join("hosts")).expect("link");
            refused(&submission(&linked, None), "hosts is a link");
        }

        // The same good folder: by itself, by another person, and after what is published.
        let good = folder_of("good");
        let checked = check(&submission(&good, None)).expect("a good extension passes");
        assert_eq!(checked.manifest.id, "notes");
        assert_eq!(checked.value["version"], "1.1.0", "comments are dropped");
        let by_another = Submission {
            owner: "another",
            ..submission(&good, None)
        };
        refused(
            &by_another,
            "`publisher` is \"someone\"; it must be the GitHub owner of the entry's repository, \
             \"another\"",
        );
        let theirs = published("notes", "someone-else", "1.0.0");
        refused(
            &submission(&good, Some(&theirs)),
            "the id \"notes\" is taken by someone-else on GitHub",
        );
        let same = published("notes", "someone", "1.1.0");
        refused(
            &submission(&good, Some(&same)),
            "version 1.1.0 is not newer than the published 1.1.0",
        );
        let older = published("notes", "someone", "1.0.0");
        check(&submission(&good, Some(&older))).expect("an update passes");

        // A download that does not match its pinned checksum, and one that does.
        let registry = GlintStandIn::start().expect("npm");
        let check_pinned = |name: &str, checksum: Checksum| {
            let pinned = registry
                .publish_npm(
                    "notes-ls-darwin-arm64",
                    "1.0.0",
                    &[("bin/notes-ls", b"#!/bin/sh\n".as_slice())],
                    checksum,
                )
                .expect("published");
            let downloads = format!(
                r#", "downloads": {{ "ls": {{ "npm": "notes-ls-{{npm-os}}-{{npm-cpu}}", "version": "1.0.0", "program": "bin/notes-ls", "integrity": {{ "macos-aarch64": "{pinned}" }} }} }}"#
            );
            let pinned = manifest("notes", "1.1.0", ">=0.5.0", "MIT", &downloads);
            let folder = folder(&dir, name, &pinned);
            check(&Submission {
                downloads: Downloads::Fetch(registry.sources()),
                ..submission(&folder, None)
            })
        };
        let problems = check_pinned("pinned", Checksum::Wrong).expect_err("refused");
        assert!(
            problems[0].contains("does not match the checksum its manifest pins"),
            "{problems:?}"
        );
        let checked = check_pinned("matching", Checksum::Right).expect("it passes");
        assert!(
            checked.sizes["ls"]["macos-aarch64"] > 0,
            "its size is measured"
        );
    }

    /// `build` gives the same bytes twice, from a folder copied at another time too; times are zero
    /// and there are no owners.
    #[test]
    fn archives_are_deterministic() {
        let dir = TempDir::new("store-archive");
        let one = folder(
            &dir,
            "one",
            &manifest("notes", "1.0.0", ">=0.5.0", "MIT", ""),
        );
        dir.write("one/b/z.txt", "z");
        dir.write("one/a.txt", "a");
        let first = archive(&one, None).expect("archive");
        let second = archive(&one, None).expect("archive");
        assert_eq!(first, second, "the same folder gives the same bytes");
        // A copy written later, in another order.
        dir.write("two/a.txt", "a");
        dir.write("two/b/z.txt", "z");
        dir.write("two/themes/dark.json", "{ \"type\": \"dark\" }\n");
        dir.write("two/LICENSE", "MIT License\n");
        dir.write(
            &format!("two/{FILE}"),
            &manifest("notes", "1.0.0", ">=0.5.0", "MIT", ""),
        );
        assert_eq!(
            archive(&dir.path().join("two"), None).expect("archive"),
            first
        );

        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(first.as_slice()));
        let mut names = Vec::new();
        for entry in tar.entries().expect("entries") {
            let entry = entry.expect("entry");
            let header = entry.header();
            assert_eq!(header.mtime().ok(), Some(0));
            assert_eq!(header.uid().ok(), Some(0));
            assert_eq!(header.username().ok().flatten().unwrap_or(""), "");
            names.push(entry.path().expect("path").to_string_lossy().into_owned());
        }
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "entries are sorted");
        assert!(names.contains(&FILE.to_string()));
    }

    /// `index` signs with the sequence in `index-state.json` plus one and writes it back.
    #[test]
    fn index_takes_the_next_sequence() {
        let dir = TempDir::new("store-index");
        let state = dir.write("index-state.json", "{ \"sequence\": 41 }\n");
        let key = SecretKey::generate().expect("key");
        let ext = folder(
            &dir,
            "notes",
            &manifest("notes", "1.0.0", ">=0.5.0", "MIT", ""),
        );
        let checked = check(&submission(&ext, None)).expect("checked");
        let source = Source {
            repository: "https://github.com/someone/notes".into(),
            commit: "abc123".into(),
            path: String::new(),
        };
        let built = Built::new(&checked, false, "someone", source.clone(), december_first());
        // Through built.json and back.
        let built = Built::from_json(&built.to_json()).expect("reads back");
        let now = december_first();
        let file = index(
            &state,
            None,
            std::slice::from_ref(&built),
            &[],
            "https://extensions.tryglint.dev",
            &key,
            now,
        )
        .expect("index");
        let read = verify(&file, &key.public_key()).expect("signed with the key");
        assert_eq!(read.sequence, 42);
        assert_eq!(
            state_sequence(&state).expect("sequence"),
            42,
            "the new sequence is written back"
        );
        assert_eq!(read.expires, Time(now.0 + LIFETIME));
        let notes = read.entry("notes").expect("listed");
        assert_eq!(
            notes.newest().map(|v| v.archive.url.as_str()),
            Some("https://extensions.tryglint.dev/a/notes-1.0.0.tar.gz")
        );
        assert_eq!(
            notes.newest().map(|v| v.archive.sha256.clone()),
            Some(sha256_hex(&checked.archive))
        );

        // Re-signing: no new archive, the next sequence, the same extensions.
        let resigned = index(
            &state,
            Some(&read),
            &[],
            &[],
            "https://extensions.tryglint.dev",
            &key,
            Time(now.0 + 7 * 86_400),
        )
        .expect("re-signed");
        let resigned = verify(&resigned, &key.public_key()).expect("signed");
        assert_eq!(resigned.sequence, 43);
        assert_eq!(resigned.extensions, read.extensions);
        // A published index ahead of the state file wins. A newer version stands before the one
        // it follows.
        std::fs::write(&state, "{ \"sequence\": 1 }").expect("state");
        let newer = folder(
            &dir,
            "newer/notes",
            &manifest("notes", "1.1.0", ">=0.5.0", "MIT", ""),
        );
        let newer = check(&submission(&newer, Some(&resigned))).expect("checked");
        let newer = Built::new(&newer, false, "someone", source, now);
        let ahead = index(
            &state,
            Some(&resigned),
            &[newer],
            &[],
            "https://extensions.tryglint.dev",
            &key,
            now,
        )
        .expect("index");
        let ahead = verify(&ahead, &key.public_key()).expect("signed");
        assert_eq!(ahead.sequence, 44);
        let versions = &ahead.entry("notes").expect("listed").versions;
        let versions: Vec<_> = versions.iter().map(|v| v.version.to_string()).collect();
        assert_eq!(versions, ["1.1.0", "1.0.0"]);
    }

    fn registry() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../infra/extensions-registry")
    }

    /// Every extension of the registry's `glint/` passes `check` (the registry's own check.yml
    /// fetches their downloads too). TypeScript is the fixture byte for byte, and each tool Glint
    /// drives stands in for its VS Code extension and has a file for every system.
    #[test]
    fn every_extension_of_the_registry_passes() {
        use crate::tools::Tool;
        let root = registry();
        let mut checked = BTreeMap::new();
        for entry in std::fs::read_dir(root.join("glint")).expect("glint/") {
            let folder = entry.expect("an entry").path();
            let passed = check(&Submission {
                component: Component::Build(Path::new("cargo")),
                folder: &folder,
                owner: GLINT_GITHUB,
                by_glint: true,
                registry: Some(&root),
                published: None,
                downloads: Downloads::Skip,
            })
            .unwrap_or_else(|problems| panic!("{}: {problems:?}", folder.display()));
            checked.insert(passed.manifest.id.clone(), passed.manifest);
        }
        assert!(checked["linear"].is_connector());
        assert!(!checked["typescript"].is_connector());

        assert_eq!(
            std::fs::read_to_string(root.join("glint/typescript").join(FILE)).expect("read"),
            include_str!("../../tests/fixtures/glint/typescript/glint-extension.json"),
            "byte for byte"
        );

        for (tool, name, stands_in_for, node, files) in [
            (
                Tool::Prettier,
                "Prettier",
                "esbenp.prettier-vscode",
                true,
                ["prettier prettier-{version}.tgz"; 6],
            ),
            (
                Tool::Biome,
                "Biome",
                "biomejs.biome",
                false,
                [
                    "@biomejs/cli-darwin-arm64 cli-darwin-arm64-{version}.tgz",
                    "@biomejs/cli-darwin-x64 cli-darwin-x64-{version}.tgz",
                    "@biomejs/cli-linux-x64 cli-linux-x64-{version}.tgz",
                    "@biomejs/cli-linux-arm64 cli-linux-arm64-{version}.tgz",
                    "@biomejs/cli-win32-x64 cli-win32-x64-{version}.tgz",
                    "@biomejs/cli-win32-arm64 cli-win32-arm64-{version}.tgz",
                ],
            ),
            (
                Tool::Ruff,
                "Ruff",
                "charliermarsh.ruff",
                false,
                [
                    "astral-sh/ruff ruff-aarch64-apple-darwin.tar.gz",
                    "astral-sh/ruff ruff-x86_64-apple-darwin.tar.gz",
                    "astral-sh/ruff ruff-x86_64-unknown-linux-gnu.tar.gz",
                    "astral-sh/ruff ruff-aarch64-unknown-linux-gnu.tar.gz",
                    "astral-sh/ruff ruff-x86_64-pc-windows-msvc.zip",
                    "astral-sh/ruff ruff-aarch64-pc-windows-msvc.zip",
                ],
            ),
        ] {
            let manifest = &checked[tool.id()];
            assert_eq!(manifest.name, name);
            assert_eq!(manifest.stands_in_for, [stands_in_for], "{name}");
            assert_eq!(manifest.tools.len(), 1, "{name}");
            assert_eq!(manifest.tools[0].tool, tool);
            let download = manifest
                .download(&manifest.tools[0].download)
                .expect("its download");
            assert_eq!(download.runs_with_node, node, "{name}");
            let named = System::ALL.map(|system| {
                let resolved = download::resolve(download, system, &Sources::default())
                    .unwrap_or_else(|error| panic!("{name} for {}: {error}", system.name()));
                let file = resolved.file.replace(&resolved.version, "{version}");
                format!("{} {file}", resolved.package)
            });
            assert_eq!(named, files, "{name}");
        }
    }

    /// The manifest of a team extension with an npm package for each system
    /// and a GitHub release, at the versions given, with its comments.
    fn pinned(npm: (&str, &str, &str), github: (&str, &str, &str)) -> String {
        let (npm_version, mac, linux) = npm;
        let (tag, mac_sha, linux_sha) = github;
        format!(
            r#"// a team extension
{{
  "id": "formats", "name": "Formats", "version": "1.0.0", "publisher": "glint",
  "description": "Formats.", "license": "MIT",
  "repository": "https://github.com/glinthq/extensions", "glint": ">=0.7.0",
  "downloads": {{
    // one package for each system
    "cli": {{
      "npm": "fmt-{{npm-os}}-{{npm-cpu}}",
      "version": "{npm_version}",
      "program": "fmt",
      "integrity": {{ "macos-aarch64": "{mac}", "linux-x86_64": "{linux}" }}
    }},
    "release": {{
      "github": "someone/shfmt", /* its tag has a v */
      "tag": "{tag}",
      "assets": {{
        "macos-aarch64": {{ "file": "shfmt_{tag}_darwin_arm64", "sha256": "{mac_sha}", "program": "shfmt_{tag}_darwin_arm64" }},
        "linux-x86_64": {{ "file": "shfmt_{tag}_linux_amd64", "sha256": "{linux_sha}", "program": "shfmt_{tag}_linux_amd64" }},
      }}
    }}
  }}
}}
"#
        )
    }

    /// `bump` asks npm and GitHub (stand-ins) for newer releases, writes the new version and
    /// checksums with the comments kept, raises the extension's version, and does nothing when
    /// there is nothing newer.
    #[test]
    fn bump_finds_a_newer_version() {
        use crate::tools::stand_in::{StandIn, hex, integrity, sha256, tar_gz};
        let server = StandIn::start().expect("a stand-in");
        let sources = server.sources();
        let tarball = |system: &str, version: &str| {
            tar_gz(&[(
                "package/fmt".to_string(),
                format!("{system} {version}").as_bytes(),
            )])
            .expect("tarball")
        };
        let publish_npm = |version: &str| -> (String, String) {
            let mut pinned = Vec::new();
            for system in ["darwin-arm64", "linux-x64"] {
                let bytes = tarball(system, version);
                let said = integrity(&bytes);
                server.add_npm(&format!("fmt-{system}"), version, bytes, Some(said.clone()));
                pinned.push(said);
            }
            (pinned.remove(0), pinned.remove(0))
        };
        let publish_release = |tag: &str| -> (String, String) {
            let mut pinned = Vec::new();
            for system in ["darwin_arm64", "linux_amd64"] {
                let file = format!("shfmt_{tag}_{system}");
                let bytes = format!("{system} {tag}").into_bytes();
                pinned.push(hex(&sha256(&bytes)));
                server.add_release_file(tag, &file, bytes);
            }
            (pinned.remove(0), pinned.remove(0))
        };
        let (old_mac, old_linux) = publish_npm("2.6.9");
        let (old_mac_sha, old_linux_sha) = publish_release("v3.1.0");
        let dir = TempDir::new("store-bump");
        let old = pinned(
            ("2.6.9", &old_mac, &old_linux),
            ("v3.1.0", &old_mac_sha, &old_linux_sha),
        );
        let ext = folder(&dir, "formats", &old);
        let text = || std::fs::read_to_string(ext.join(FILE)).expect("the manifest");

        // Nothing newer: nothing written.
        assert_eq!(bump(&ext, &sources).expect("check version"), None);
        assert_eq!(text(), old);

        // A newer release of each.
        let (mac, linux) = publish_npm("2.7.0");
        let (mac_sha, linux_sha) = publish_release("v3.2.0");
        let bumped = bump(&ext, &sources).expect("bumped").expect("newer");
        assert_eq!(
            bumped,
            Bumped {
                id: "formats".into(),
                downloads: vec![
                    ("cli".into(), "2.6.9".into(), "2.7.0".into()),
                    ("release".into(), "3.1.0".into(), "3.2.0".into()),
                ],
                version: ("1.0.0".into(), "1.0.1".into()),
            }
        );
        let expected = pinned(("2.7.0", &mac, &linux), ("v3.2.0", &mac_sha, &linux_sha))
            .replace("\"version\": \"1.0.0\"", "\"version\": \"1.0.1\"");
        assert_eq!(text(), expected);
        // What it wrote passes the checks with its downloads fetched.
        let checked = check(&Submission {
            component: Component::Build(Path::new("cargo")),
            folder: &ext,
            owner: GLINT_GITHUB,
            by_glint: true,
            registry: Some(&registry()),
            published: None,
            downloads: Downloads::Fetch(sources.clone()),
        })
        .unwrap_or_else(|problems| panic!("{problems:?}"));
        assert_eq!(checked.sizes["cli"].len(), 2);
        assert_eq!(
            bump(&ext, &sources).expect("check version"),
            None,
            "up to date again"
        );

        // A release whose published .sha256 does not match its file is
        // refused, and nothing is written.
        publish_release("v3.3.0");
        server.add_release_file(
            "v3.3.0",
            "shfmt_v3.3.0_darwin_arm64.sha256",
            format!("{} *shfmt\n", hex(&sha256(b"other bytes"))).into_bytes(),
        );
        let error = bump(&ext, &sources).expect_err("refused");
        assert!(
            error.to_string().contains("shfmt_v3.3.0_darwin_arm64"),
            "{error}"
        );
        assert_eq!(text(), expected, "nothing written");
    }

    /// The bot's comment marks a sentence with a new identity.
    #[test]
    fn the_review_marks_what_is_new() {
        let dir = TempDir::new("store-review");
        let themes = r#", "contributes": { "themes": [{ "label": "Dark", "uiTheme": "vs-dark", "path": "themes/dark.json" }] }"#;
        let ext = folder(
            &dir,
            "notes",
            &manifest("notes", "1.1.0", ">=0.5.0", "MIT", themes),
        );
        let checked = check(&submission(&ext, None)).expect("checked");
        let before = published("notes", "someone", "1.0.0");
        let review = review(&checked, Some(&before));
        assert!(review.needs_review);
        assert!(
            review
                .text
                .contains("Color themes: Dark — **needs review**"),
            "{}",
            review.text
        );
        assert!(review.text.contains("permissions-reviewed"));
    }
}
