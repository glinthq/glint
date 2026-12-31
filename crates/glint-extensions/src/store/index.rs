//! The store's index: one file holding the index and its signature, so the two can never come from
//! different publishes.
//!
//! ```jsonc
//! { "payload": "<the index, as JSON text>", "signature": "<base64 Ed25519 over the payload's bytes>" }
//! ```
//!
//! Before an index is used, Glint checks its signature with the store key,
//! that its sequence is not lower than the last one accepted (the same
//! sequence only with the same bytes), and that it has not expired. The last
//! index accepted and its sequence are kept in `<data>/extensions/store.json`
//! ([`Kept`]); a refused or failed fetch changes nothing there.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use glint_platform::num::saturate;
use serde_json::{Value, json};

use super::key::PublicKey;
use crate::glint::download::{self, Sources, System};
use crate::glint::manifest::{Host, Manifest, ReadError};

/// The index format this Glint reads.
pub const FORMAT: u64 = 1;
/// The file in the extensions folder that keeps the last index accepted.
pub const KEPT: &str = "store.json";
/// The largest index file read.
pub(crate) const MAX_INDEX: u64 = 32 * 1024 * 1024;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A moment, in seconds since 1970 (UTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(pub u64);

/// A calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    /// The year.
    pub year: i64,
    /// The month, 1–12.
    pub month: u32,
    /// The day of the month, 1–31.
    pub day: u32,
}

impl Time {
    /// Now, by this machine's clock.
    pub fn now() -> Self {
        Self(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
        )
    }

    /// `2026-12-01T10:00:00Z` read; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 20
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || bytes[10] != b'T'
            || bytes[13] != b':'
            || bytes[16] != b':'
            || bytes[19] != b'Z'
        {
            return None;
        }
        let number = |from: usize, to: usize| -> Option<u64> {
            let part = text.get(from..to)?;
            part.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| part.parse().ok())?
        };
        let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
        let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
        // Four digits and two: they always fit.
        let (year, month, day) = (
            saturate::<i64>(year),
            saturate::<u32>(month),
            saturate::<u32>(day),
        );
        if !(1..=12).contains(&month)
            || day == 0
            || day > days_in_month(year, month)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        let days = days_from_civil(year, month, day);
        let days = u64::try_from(days).ok()?;
        Some(Self(days * 86_400 + hour * 3_600 + minute * 60 + second))
    }

    /// The day it falls on (UTC).
    pub fn date(self) -> Date {
        let (year, month, day) = civil_from_days(saturate(self.0 / 86_400));
        Date { year, month, day }
    }

    /// As the index writes it: `2026-12-01T10:00:00Z`.
    pub fn text(self) -> String {
        let date = self.date();
        let rest = self.0 % 86_400;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            date.year,
            date.month,
            date.day,
            rest / 3_600,
            rest % 3_600 / 60,
            rest % 60
        )
    }
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let month = month as i64;
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i64 - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date of a count of days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = saturate(day_of_year - (153 * shifted + 2) / 5 + 1);
    let month: u32 = saturate(if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    });
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Who publishes an extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Publisher {
    /// The manifest's `publisher`: `glint`.
    pub name: String,
    /// The GitHub owner of its repository: `glinthq`.
    pub github: String,
}

/// An extension's archive, as the store serves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    /// Its address.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, lower-case hex.
    pub sha256: String,
}

/// Where an archive was built from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The repository.
    pub repository: String,
    /// The commit.
    pub commit: String,
    /// The folder in it (empty for its top).
    pub path: String,
}

/// One published version of an extension.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    /// Its `glint-extension.json` as published, JSON text.
    pub manifest: String,
    /// The manifest's `version`, read loosely (shown even when this Glint
    /// cannot read the whole manifest).
    pub version: String,
    /// Its archive.
    pub archive: Archive,
    /// Where it was built from.
    pub source: Source,
    /// When it was published.
    pub published: Time,
    /// The size in bytes of each of its downloads for each system the
    /// registry's CI measured: download name → system name → bytes.
    pub downloads: BTreeMap<String, BTreeMap<String, u64>>,
    /// The manifest, as JSON, for search and rows.
    pub value: Value,
}

impl Version {
    /// Its manifest, checked against `host`.
    pub fn read(&self, host: &Host) -> Result<Manifest, ReadError> {
        Manifest::parse(Path::new(""), &self.manifest, host)
    }

    /// The size of one download for `system`, when the index gives it.
    pub fn download_size(&self, name: &str, system: System) -> Option<u64> {
        self.downloads.get(name)?.get(system.name()).copied()
    }

    /// What installing it fetches on `system`, in bytes: its archive and its
    /// downloads for that system (those the index measured).
    pub fn size_on(&self, system: System) -> u64 {
        self.archive.size
            + self
                .downloads
                .values()
                .filter_map(|sizes| sizes.get(system.name()))
                .sum::<u64>()
    }

    /// Its semver version, when it parses.
    pub fn semver(&self) -> Option<semver::Version> {
        semver::Version::parse(&self.version).ok()
    }
}

/// One extension in the index.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Its id.
    pub id: String,
    /// In the registry's own `glint/` folder: "by Glint".
    pub by_glint: bool,
    /// Who publishes it.
    pub publisher: Publisher,
    /// Its versions, newest first (at most five).
    pub versions: Vec<Version>,
}

impl Entry {
    /// Its newest version.
    pub fn newest(&self) -> Option<&Version> {
        self.versions.first()
    }

    /// A string of its newest manifest.
    pub fn field(&self, key: &str) -> &str {
        self.newest()
            .and_then(|version| version.value.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
    }

    /// Its name, for people (its id when the manifest has none).
    pub fn name(&self) -> &str {
        match self.field("name") {
            "" => &self.id,
            name => name,
        }
    }

    /// The Open VSX ids it stands in for (lower case).
    pub fn stands_in_for(&self) -> Vec<String> {
        strings(self.newest().map(|v| &v.value), "standsInFor")
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect()
    }

    /// Its keywords.
    pub fn keywords(&self) -> Vec<String> {
        strings(self.newest().map(|v| &v.value), "keywords")
    }

    /// The language ids its servers serve or its grammars highlight.
    pub fn languages(&self) -> Vec<String> {
        let mut out = Vec::new();
        let servers = self
            .newest()
            .and_then(|v| v.value.get("contributes"))
            .and_then(|c| c.get("languageServers"))
            .and_then(Value::as_array);
        for server in servers.into_iter().flatten() {
            for language in strings(Some(server), "languages") {
                if !out.contains(&language) {
                    out.push(language);
                }
            }
        }
        let grammars = self
            .newest()
            .and_then(|v| v.value.get("contributes"))
            .and_then(|c| c.get("grammars"))
            .and_then(Value::as_array);
        for grammar in grammars.into_iter().flatten() {
            if let Some(id) = grammar.get("language").and_then(Value::as_str)
                && !out.iter().any(|known| known == id)
            {
                out.push(id.to_owned());
            }
        }
        out
    }

    /// Its MCP servers, as its newest manifest gives them.
    fn mcp_servers(&self) -> Vec<&Value> {
        self.newest()
            .and_then(|v| v.value.get("contributes"))
            .and_then(|c| c.get("mcpServers"))
            .and_then(Value::as_array)
            .map(|servers| servers.iter().collect())
            .unwrap_or_default()
    }

    /// Whether it is a connector: it gives MCP servers.
    pub fn is_connector(&self) -> bool {
        !self.mcp_servers().is_empty()
    }

    /// The names of its MCP servers' tools, as its manifest lists them: search finds a
    /// connector by them.
    pub fn mcp_tools(&self) -> Vec<String> {
        self.mcp_servers()
            .into_iter()
            .filter_map(|server| server.get("tools").and_then(Value::as_array))
            .flatten()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect()
    }
}

fn strings(value: Option<&Value>, key: &str) -> Vec<String> {
    value
        .and_then(|v| v.get(key))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Versions of an extension Glint removes, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Withdrawn {
    /// The extension.
    pub id: String,
    /// Its versions, or `*` for every one.
    pub versions: Vec<String>,
    /// Why, in a sentence: "It sent the person's tokens to a server."
    pub reason: String,
    /// When: `2026-12-03`.
    pub date: String,
}

impl Withdrawn {
    /// Whether `version` is withdrawn.
    pub fn covers(&self, version: &str) -> bool {
        self.versions.iter().any(|v| v == "*" || v == version)
    }
}

/// The store's index, its signature checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    /// Grows with every publish and every re-signing.
    pub sequence: u64,
    /// When it was published.
    pub published: Time,
    /// When it stops being taken.
    pub expires: Time,
    /// The extensions.
    pub extensions: Vec<Entry>,
    /// What Glint removes.
    pub withdrawn: Vec<Withdrawn>,
    /// The payload as signed.
    pub payload: String,
}

/// What a version choice gives for one extension on this Glint.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice<'a> {
    /// The version to install: the newest this Glint runs that is not
    /// withdrawn, and its manifest.
    Install {
        /// The version.
        version: &'a Version,
        /// Its manifest, read.
        manifest: Box<Manifest>,
    },
    /// Its newest version needs a newer Glint: "0.8.0", the oldest that
    /// takes it, or empty when that cannot be said.
    NeedsGlint(String),
    /// The version this Glint would install has no build for this system
    /// (its name).
    NoBuild(String),
    /// It is not in the index, or every version is withdrawn.
    Unavailable,
}

impl Index {
    /// The extension `id`.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.extensions.iter().find(|entry| entry.id == id)
    }

    /// Why `version` of `id` is withdrawn, if it is.
    pub fn withdrawn(&self, id: &str, version: &str) -> Option<&Withdrawn> {
        self.withdrawn
            .iter()
            .find(|withdrawn| withdrawn.id == id && withdrawn.covers(version))
    }

    /// Whether the index is past its expiry at `now`.
    pub fn expired(&self, now: Time) -> bool {
        now >= self.expires
    }

    /// Which version of `id` this Glint installs on `system`: the newest
    /// whose `glint` range it meets and that is not withdrawn.
    pub fn choose(&self, id: &str, host: &Host, system: System) -> Choice<'_> {
        let Some(entry) = self.entry(id) else {
            return Choice::Unavailable;
        };
        let mut versions: Vec<&Version> = entry
            .versions
            .iter()
            .filter(|version| self.withdrawn(id, &version.version).is_none())
            .collect();
        versions.sort_by_key(|version| std::cmp::Reverse(version.semver()));
        let mut needs: Option<String> = None;
        for version in versions {
            match version.read(host) {
                Ok(manifest) => {
                    if let Some(system) = no_build(&manifest, system) {
                        return Choice::NoBuild(system);
                    }
                    return Choice::Install {
                        version,
                        manifest: Box::new(manifest),
                    };
                }
                Err(ReadError::NeedsGlint { minimum, range }) => {
                    needs.get_or_insert(minimum.unwrap_or(range));
                }
                Err(ReadError::NeedsNewerGlint) => {
                    needs.get_or_insert_with(String::new);
                }
                // A manifest that does not read is skipped: an older one may.
                Err(_) => {}
            }
        }
        needs.map_or(Choice::Unavailable, Choice::NeedsGlint)
    }
}

/// The system's name when `manifest` has a download with no build for it.
fn no_build(manifest: &Manifest, system: System) -> Option<String> {
    manifest.downloads.iter().find_map(|download| {
        match download::resolve(download, system, &Sources::default()) {
            Err(download::Error::NoBuild(name)) => Some(name),
            _ => None,
        }
    })
}

/// Why an index is not taken.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The file is not an index: why.
    Malformed(String),
    /// Its signature does not hold for the store key: why.
    Signature(super::key::SignatureError),
    /// A newer format than this Glint reads.
    Format(u64),
    /// Its sequence is lower than the last one Glint accepted.
    Older {
        /// Its sequence.
        sequence: u64,
        /// The last one accepted.
        kept: u64,
    },
    /// The same sequence as the last one accepted, with other bytes.
    Replayed(u64),
    /// Past its expiry. The index is given for browsing only.
    Expired(Box<Index>),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Malformed(why) => write!(f, "its list is damaged ({why})"),
            Refused::Signature(why) => write!(f, "its list is not signed by Glint's store ({why})"),
            Refused::Format(format) => {
                write!(f, "its list is in a newer format ({format}); update Glint")
            }
            Refused::Older { sequence, kept } => write!(
                f,
                "it sent an older list ({sequence}) than the one Glint has ({kept})"
            ),
            Refused::Replayed(sequence) => {
                write!(f, "it sent a list numbered {sequence} with other contents")
            }
            Refused::Expired(index) => {
                write!(f, "its list is out of date ({})", index.published.text())
            }
        }
    }
}

impl std::error::Error for Refused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Signature(error) => Some(error),
            _ => None,
        }
    }
}

/// The payload and signature of the index file `text`.
fn split(text: &str) -> Result<(String, String), Refused> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| Refused::Malformed(format!("not JSON: {error}")))?;
    let payload = value
        .get("payload")
        .and_then(Value::as_str)
        .ok_or_else(|| Refused::Malformed("no payload".into()))?;
    let signature = value
        .get("signature")
        .and_then(Value::as_str)
        .ok_or_else(|| Refused::Malformed("no signature".into()))?;
    Ok((payload.to_string(), signature.to_string()))
}

/// The index in the file `text`, its signature checked with `key`. Its
/// sequence and expiry are not checked here ([`accept`] does).
pub fn verify(text: &str, key: &PublicKey) -> Result<Index, Refused> {
    let (payload, signature) = split(text)?;
    key.verify(payload.as_bytes(), &signature)
        .map_err(Refused::Signature)?;
    parse(&payload)
}

/// The index in the file `text` without checking its signature: for the
/// registry's pull-request check, which compares ids and versions with the
/// published index and holds no key. Glint itself never reads an index so.
pub fn read_unchecked(text: &str) -> Result<Index, Refused> {
    let (payload, _) = split(text)?;
    parse(&payload)
}

/// The index in `payload` (signed already).
fn parse(payload: &str) -> Result<Index, Refused> {
    let malformed = |why: &str| Refused::Malformed(why.to_string());
    let value: Value =
        serde_json::from_str(payload).map_err(|error| Refused::Malformed(error.to_string()))?;
    let format = value
        .get("format")
        .and_then(Value::as_u64)
        .ok_or_else(|| malformed("no format"))?;
    if format != FORMAT {
        return Err(Refused::Format(format));
    }
    let time = |value: &Value, key: &str| -> Result<Time, Refused> {
        value
            .get(key)
            .and_then(Value::as_str)
            .and_then(Time::parse)
            .ok_or_else(|| Refused::Malformed(format!("no {key} time")))
    };
    let text = |value: &Value, key: &str| -> String {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let mut extensions = Vec::new();
    for entry in value
        .get("extensions")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("no extensions"))?
    {
        let id = text(entry, "id");
        if !crate::glint::manifest::is_id(&id) {
            return Err(Refused::Malformed(format!("an extension's id \"{id}\"")));
        }
        let publisher = entry.get("publisher").unwrap_or(&Value::Null);
        let mut versions = Vec::new();
        for version in entry
            .get("versions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let manifest = version
                .get("manifest")
                .filter(|m| m.is_object())
                .ok_or_else(|| Refused::Malformed(format!("{id}: a version has no manifest")))?;
            let archive = version.get("archive").unwrap_or(&Value::Null);
            let source = version.get("source").unwrap_or(&Value::Null);
            let size = archive
                .get("size")
                .and_then(Value::as_u64)
                .ok_or_else(|| Refused::Malformed(format!("{id}: an archive has no size")))?;
            let sha256 = text(archive, "sha256").to_ascii_lowercase();
            if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Refused::Malformed(format!("{id}: an archive's sha256")));
            }
            let mut downloads = BTreeMap::new();
            if let Some(sizes) = version.get("downloads").and_then(Value::as_object) {
                for (name, systems) in sizes {
                    let mut by_system = BTreeMap::new();
                    for (system, bytes) in systems.as_object().into_iter().flatten() {
                        if let Some(bytes) = bytes.as_u64() {
                            by_system.insert(system.clone(), bytes);
                        }
                    }
                    downloads.insert(name.clone(), by_system);
                }
            }
            versions.push(Version {
                manifest: manifest.to_string(),
                version: text(manifest, "version"),
                archive: Archive {
                    url: text(archive, "url"),
                    size,
                    sha256,
                },
                source: Source {
                    repository: text(source, "repository"),
                    commit: text(source, "commit"),
                    path: text(source, "path"),
                },
                published: time(version, "published")?,
                downloads,
                value: manifest.clone(),
            });
        }
        versions.sort_by_key(|version| std::cmp::Reverse(version.semver()));
        extensions.push(Entry {
            by_glint: entry.get("byGlint").and_then(Value::as_bool) == Some(true),
            publisher: Publisher {
                name: text(publisher, "name"),
                github: text(publisher, "github"),
            },
            id,
            versions,
        });
    }
    let withdrawn = value
        .get("withdrawn")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| Withdrawn {
            id: text(item, "id"),
            versions: strings(Some(item), "versions"),
            reason: text(item, "reason"),
            date: text(item, "date"),
        })
        .collect();
    Ok(Index {
        sequence: value
            .get("sequence")
            .and_then(Value::as_u64)
            .ok_or_else(|| malformed("no sequence"))?,
        published: time(&value, "published")?,
        expires: time(&value, "expires")?,
        extensions,
        withdrawn,
        payload: payload.to_string(),
    })
}

/// The last index Glint accepted, as `<data>/extensions/store.json` keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// Its sequence.
    pub sequence: u64,
    /// The index file as fetched (payload and signature).
    pub file: String,
    /// When it was last fetched (accepted, or the same one again).
    pub fetched: Time,
}

impl Kept {
    /// What `root` keeps, if anything reads.
    pub fn load(root: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(root.join(KEPT)).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        Some(Self {
            sequence: value.get("sequence")?.as_u64()?,
            file: value.get("file")?.as_str()?.to_string(),
            fetched: Time(value.get("fetched")?.as_u64()?),
        })
    }

    /// The index it keeps, its signature checked again with `key` (a file
    /// changed on disk is not taken).
    pub fn index(&self, key: &PublicKey) -> Option<Index> {
        verify(&self.file, key)
            .ok()
            .filter(|index| index.sequence == self.sequence)
    }

    fn save(&self, root: &Path) -> Result<(), SaveError> {
        std::fs::create_dir_all(root).map_err(|error| SaveError::Write(root.into(), error))?;
        let text = serde_json::to_string_pretty(&json!({
            "sequence": self.sequence,
            "file": self.file,
            "fetched": self.fetched.0,
        }))?;
        let temporary = root.join(format!(
            ".{KEPT}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&temporary, text)
            .map_err(|error| SaveError::Write(temporary.clone(), error))?;
        std::fs::rename(&temporary, root.join(KEPT)).map_err(|error| {
            if let Err(error) = std::fs::remove_file(&temporary)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", temporary);
            }
            SaveError::Write(root.join(KEPT), error)
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum SaveError {
    #[error("{path}: {1}", path = .0.display())]
    Write(std::path::PathBuf, #[source] std::io::Error),
    #[error("{0}")]
    Encode(#[from] serde_json::Error),
}

/// Takes the index file `text` if it holds: its signature checks with
/// `key`, its sequence is not lower than the one `root` keeps (the same one
/// only with the same bytes), and it has not expired at `now`. A taken index
/// is kept in `root`; a refused one changes nothing there.
pub fn accept(text: &str, key: &PublicKey, root: &Path, now: Time) -> Result<Index, Refused> {
    let index = verify(text, key)?;
    let kept = Kept::load(root);
    if let Some(kept) = &kept {
        if index.sequence < kept.sequence {
            return Err(Refused::Older {
                sequence: index.sequence,
                kept: kept.sequence,
            });
        }
        if index.sequence == kept.sequence
            && split(&kept.file)
                .map(|(payload, _)| payload)
                .ok()
                .as_deref()
                != Some(index.payload.as_str())
        {
            return Err(Refused::Replayed(index.sequence));
        }
    }
    if index.expired(now) {
        return Err(Refused::Expired(Box::new(index)));
    }
    let keep = Kept {
        sequence: index.sequence,
        file: text.to_string(),
        fetched: now,
    };
    if let Err(why) = keep.save(root) {
        log::warn!("could not keep the store's index: {why}");
    }
    Ok(index)
}

/// Writes the index file for `payload`, signed with `key` (the registry's
/// CI, and tests' stand-ins).
pub fn signed_file(payload: &str, key: &super::key::SecretKey) -> String {
    let file = json!({ "payload": payload, "signature": key.sign(payload.as_bytes()) });
    let mut text = serde_json::to_string_pretty(&file).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::key::SecretKey;
    use super::*;
    use crate::glint::test_host;
    use crate::test_support::TempDir;
    use glint_platform::Platform;

    pub(crate) const DAY: u64 = 86_400;

    /// 2026-12-01T10:00:00Z.
    pub(crate) fn december_first() -> Time {
        Time::parse("2026-12-01T10:00:00Z").expect("a time")
    }

    /// A manifest's JSON for `id` at `version` needing `glint`, with `extra`
    /// fields.
    pub(crate) fn manifest(id: &str, version: &str, glint: &str, extra: &str) -> Value {
        let text = format!(
            r#"{{ "id": "{id}", "name": "{id} extension", "version": "{version}", "publisher": "me",
               "description": "A test extension for {id}.", "license": "MIT",
               "repository": "https://example.com/{id}", "glint": "{glint}"{extra} }}"#
        );
        serde_json::from_str(&text).expect("manifest JSON")
    }

    /// One version of the payload.
    pub(crate) fn version(manifest: Value, published: Time) -> Value {
        let id = manifest["id"].as_str().unwrap_or("").to_string();
        let number = manifest["version"].as_str().unwrap_or("").to_string();
        json!({
            "manifest": manifest,
            "archive": { "url": format!("https://extensions.tryglint.dev/a/{id}-{number}.tar.gz"), "size": 2210, "sha256": "ab".repeat(32) },
            "source": { "repository": "https://github.com/glinthq/extensions", "commit": "0123abc", "path": format!("glint/{id}") },
            "published": published.text(),
        })
    }

    /// A payload of `sequence`, published at `published` for 30 days.
    pub(crate) fn payload(
        sequence: u64,
        published: Time,
        extensions: Vec<Value>,
        withdrawn: Vec<Value>,
    ) -> String {
        json!({
            "format": FORMAT,
            "sequence": sequence,
            "published": published.text(),
            "expires": Time(published.0 + 30 * DAY).text(),
            "extensions": extensions,
            "withdrawn": withdrawn,
        })
        .to_string()
    }

    pub(crate) fn entry(id: &str, by_glint: bool, versions: Vec<Value>) -> Value {
        json!({ "id": id, "byGlint": by_glint, "publisher": { "name": "glint", "github": "glinthq" }, "versions": versions })
    }

    fn simple(sequence: u64, published: Time) -> String {
        payload(
            sequence,
            published,
            vec![entry(
                "typescript",
                true,
                vec![version(
                    manifest("typescript", "1.0.0", ">=0.5.0", ""),
                    published,
                )],
            )],
            vec![],
        )
    }

    #[test]
    fn times_read_and_write() {
        let time = december_first();
        assert_eq!(time.text(), "2026-12-01T10:00:00Z");
        assert_eq!(
            time.date(),
            Date {
                year: 2026,
                month: 12,
                day: 1
            }
        );
        assert_eq!(Time::parse("1970-01-01T00:00:00Z"), Some(Time(0)));
        assert_eq!(
            Time::parse("2024-02-29T23:59:59Z")
                .map(Time::text)
                .as_deref(),
            Some("2024-02-29T23:59:59Z")
        );
        assert_eq!(Time::parse("2026-02-29T00:00:00Z"), None);
        assert_eq!(Time::parse("2026-12-01 10:00:00"), None);
    }

    /// An index reads and verifies with the store key from its one file; a bad signature is
    /// refused.
    #[test]
    fn verifies_the_signature() {
        let key = SecretKey::generate().expect("key");
        let file = signed_file(&simple(1042, december_first()), &key);
        let index = verify(&file, &key.public_key()).expect("verifies");
        assert_eq!(index.sequence, 1042);
        assert_eq!(index.published, december_first());
        assert_eq!(index.extensions.len(), 1);
        let typescript = index.entry("typescript").expect("listed");
        assert!(typescript.by_glint);
        assert_eq!(typescript.publisher.github, "glinthq");
        assert_eq!(
            typescript.newest().map(|v| v.version.as_str()),
            Some("1.0.0")
        );
        assert_eq!(typescript.newest().map(|v| v.archive.size), Some(2210));

        let other = SecretKey::generate().expect("key");
        assert!(matches!(
            verify(&file, &other.public_key()),
            Err(Refused::Signature(_))
        ));
        // A payload changed after signing.
        let tampered = file.replace("1042", "1043");
        assert!(matches!(
            verify(&tampered, &key.public_key()),
            Err(Refused::Signature(_))
        ));
        // Not an index file at all.
        assert!(matches!(
            verify("{}", &key.public_key()),
            Err(Refused::Malformed(_))
        ));
    }

    /// A forged, older, changed, expired or broken index is refused, and changes nothing kept; the
    /// extensions installed do not depend on it. The same index again and a later one are taken.
    #[test]
    fn a_refused_index_keeps_the_kept_one() {
        let key = SecretKey::generate().expect("key");
        let public = key.public_key();
        let now = december_first();
        let after = |days: u64| Time(now.0 + days * DAY);
        let signed = |sequence, published| signed_file(&simple(sequence, published), &key);
        let forged = signed_file(&simple(1043, now), &SecretKey::generate().expect("key"));

        // Nothing is kept: a forged one and an expired one, given for browsing, leave it so.
        let root = TempDir::new("store-kept");
        accept(&forged, &public, root.path(), now).unwrap_err();
        match accept(&signed(1041, now), &public, root.path(), after(31)) {
            Err(Refused::Expired(index)) => assert_eq!(index.sequence, 1041),
            other => panic!("expected an expired index, got {other:?}"),
        }
        assert_eq!(Kept::load(root.path()), None);

        let good = signed(1042, now);
        accept(&good, &public, root.path(), after(29)).expect("taken before its expiry");
        // An extension installed from the store, in the same folder.
        let archive = crate::glint::stand_in::tar_gz(&[crate::glint::stand_in::Entry::File(
            crate::glint::manifest::FILE,
            manifest("notes", "1.0.0", ">=0.5.0", "")
                .to_string()
                .as_bytes(),
        )])
        .expect("archive");
        crate::glint::install_archive(&archive, root.path(), &test_host()).expect("installed");

        for (file, at, said) in [
            (
                &forged,
                now,
                "its list is not signed by Glint's store (the signature does not match the \
                 store key)",
            ),
            (
                &signed(1041, now),
                now,
                "it sent an older list (1041) than the one Glint has (1042)",
            ),
            (
                &signed(1042, Time(now.0 + 60)),
                now,
                "it sent a list numbered 1042 with other contents",
            ),
            (
                &signed(1043, now),
                after(31),
                "its list is out of date (2026-12-01T10:00:00Z)",
            ),
            (&"{}".to_string(), now, "its list is damaged (no payload)"),
        ] {
            let refused = accept(file, &public, root.path(), at).unwrap_err();
            assert_eq!(refused.to_string(), said);
            let kept = Kept::load(root.path()).expect("kept");
            assert_eq!((kept.sequence, &kept.file), (1042, &good), "{said}");
        }

        let kept = Kept::load(root.path()).expect("kept");
        assert_eq!(kept.index(&public).map(|i| i.sequence), Some(1042));
        // A kept file changed on disk is not taken.
        let changed = Kept {
            file: kept
                .file
                .replace("\"sequence\\\":1042", "\"sequence\\\":1043"),
            ..kept.clone()
        };
        assert_ne!(changed.file, kept.file);
        assert_eq!(changed.index(&public), None);
        // Installed extensions keep working whatever the store sent.
        let listed = crate::glint::installed::list(root.path(), &test_host());
        assert_eq!(listed.len(), 1);
        assert!(
            listed[0]
                .extension
                .as_ref()
                .is_ok_and(|installed| installed.manifest.version == "1.0.0"),
            "{listed:?}"
        );

        // The same index again (another fetch within five minutes), and a later one.
        accept(&good, &public, root.path(), Time(now.0 + 300)).expect("the same is taken");
        accept(&signed(1043, now), &public, root.path(), now).expect("a later one is taken");
        assert_eq!(Kept::load(root.path()).map(|k| k.sequence), Some(1043));
    }

    /// The newest version this Glint runs that is not withdrawn is chosen; when none is, what the
    /// newest one needs is said, or that it has no build for this system.
    #[test]
    fn chooses_a_version_this_glint_runs() {
        let key = SecretKey::generate().expect("key");
        let now = december_first();
        let host = test_host(); // Glint 0.5.0
        let mac = System::new(Platform::Mac, crate::tools::Arch::Aarch64);
        let linux = System::new(Platform::Linux, crate::tools::Arch::Aarch64);
        let versions = |id: &str, versions: &[(&str, &str)], extra: &str| {
            let versions = versions
                .iter()
                .map(|(number, glint)| version(manifest(id, number, glint, extra), now))
                .collect();
            entry(id, false, versions)
        };
        let for_macs = r#", "downloads": { "ls": { "npm": "ls-{npm-os}-{npm-cpu}", "version": "1.0.0", "program": "bin/ls",
            "integrity": { "macos-aarch64": "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==" } } }"#;
        let text = payload(
            1,
            now,
            vec![
                versions(
                    "notes",
                    &[
                        ("1.3.0", ">=0.8.0"),
                        ("1.2.0", ">=0.5.0"),
                        ("1.1.0", ">=0.5.0"),
                        ("1.0.0", ">=0.5.0"),
                    ],
                    "",
                ),
                versions("future", &[("2.0.0", ">=0.8.0"), ("1.0.0", ">=0.7.0")], ""),
                versions("gone", &[("1.0.0", ">=0.5.0")], ""),
                versions("built", &[("1.0.0", ">=0.5.0")], for_macs),
            ],
            vec![
                json!({ "id": "notes", "versions": ["1.2.0"], "reason": "It broke Glint.", "date": "2026-12-03" }),
                json!({ "id": "gone", "versions": ["*"], "reason": "It stole.", "date": "2026-12-03" }),
            ],
        );
        let index = verify(&signed_file(&text, &key), &key.public_key()).expect("verifies");
        for (id, system, chosen) in [
            // 1.3.0 needs Glint 0.8.0, and 1.2.0 is withdrawn.
            ("notes", mac, "1.1.0"),
            ("future", mac, "needs Glint 0.8.0"),
            ("gone", mac, "unavailable"),
            ("missing", mac, "unavailable"),
            ("built", mac, "1.0.0"),
            ("built", linux, "no build for linux-aarch64"),
        ] {
            let choice = match index.choose(id, &host, system) {
                Choice::Install { version, manifest } => {
                    assert_eq!(version.version, manifest.version);
                    manifest.version
                }
                Choice::NeedsGlint(glint) => format!("needs Glint {glint}"),
                Choice::NoBuild(system) => format!("no build for {system}"),
                Choice::Unavailable => "unavailable".into(),
            };
            assert_eq!(choice, chosen, "{id} on {}", system.name());
        }
        assert_eq!(
            index
                .withdrawn("gone", "1.0.0")
                .map(|withdrawn| withdrawn.reason.as_str()),
            Some("It stole.")
        );
    }
}
