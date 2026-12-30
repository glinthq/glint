//! The Open VSX registry (open-vsx.org): search, and download with its
//! checksum checked.
//!
//! Open VSX is the registry VSCodium, Cursor and other editors use; the
//! Visual Studio Marketplace's terms allow only Microsoft's products.
//!
//! Its recent answers are kept ([`Answers`]), so a list seen before shows at
//! once; the most downloaded themes are also kept on
//! disk between runs ([`keep_themes`], [`read_kept_themes`]).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::store::Time;

/// The registry's address.
pub const REGISTRY: &str = "https://open-vsx.org";

/// The largest `.vsix` downloaded.
const MAX_DOWNLOAD: u64 = 256 * 1024 * 1024;

/// How long an answer stays fresh, in seconds: an hour, as the extension
/// store's index (DESIGN.md, "The Glint tab"). The most downloaded themes and
/// a search's order change over days, not minutes. An older answer still
/// shows at once while a newer one is asked for, so this age sets how often
/// Glint asks Open VSX, never how long a person waits.
pub const FRESH_FOR: u64 = 60 * 60;

/// How many queries' answers [`Answers`] keeps.
pub const ANSWERS_KEPT: usize = 32;

/// The file in Glint's cache folder that keeps the most downloaded themes
/// (the empty query's answer) between runs.
pub const KEPT_THEMES: &str = "open-vsx-themes.json";

/// The format of [`KEPT_THEMES`] this Glint writes and reads.
const KEPT_FORMAT: u64 = 1;

/// The largest [`KEPT_THEMES`] read: thirty listings take a few kilobytes.
const MAX_KEPT: u64 = 4 * 1024 * 1024;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// An extension the registry lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// Its publisher (namespace).
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// Its newest version.
    pub version: String,
    /// Its display name.
    pub display_name: String,
    /// One line about it.
    pub description: String,
    /// How many times it was downloaded.
    pub downloads: u64,
}

impl Listing {
    /// `namespace.name` in lower case: the id an installed copy has.
    pub fn id(&self) -> String {
        format!("{}.{}", self.namespace, self.name).to_lowercase()
    }
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(true)
        .user_agent(concat!("Glint/", env!("CARGO_PKG_VERSION")))
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build()
        .new_agent()
}

/// Why a call to Open VSX, or keeping its answer, failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The registry did not answer, or not with a body Glint reads.
    #[error("Open VSX: {source}")]
    Http {
        /// The requested resource.
        url: String,
        /// The original diagnostic.
        #[source]
        source: ureq::Error,
    },
    /// Its answer is not JSON.
    #[error("Open VSX: {source}")]
    Json {
        /// The requested resource.
        url: String,
        /// The original diagnostic.
        #[source]
        source: serde_json::Error,
    },
    /// The metadata at this URL lists no files.
    #[error("Open VSX: no files listed")]
    NoFiles(String),
    /// The metadata at this URL names no download.
    #[error("Open VSX: no download for this extension")]
    NoDownload(String),
    /// The download at this URL does not match its published checksum.
    #[error("the download does not match its published checksum")]
    Checksum(String),
    /// Encoding the local cache failed.
    #[error("{source}")]
    Encode {
        /// Destination of the cached answer.
        path: PathBuf,
        /// The serialization failure.
        #[source]
        source: serde_json::Error,
    },
    /// The kept answer could not be written.
    #[error("{}: {source}", path.display())]
    Write {
        /// The file or folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

fn http_error(url: &str) -> impl FnOnce(ureq::Error) -> Error + '_ {
    |source| Error::Http {
        url: url.into(),
        source,
    }
}

fn parse_metadata(url: &str, text: &str) -> Result<Value, Error> {
    serde_json::from_str(text).map_err(|source| Error::Json {
        url: url.into(),
        source,
    })
}

fn get_json(url: &str) -> Result<Value, Error> {
    let mut response = agent().get(url).call().map_err(http_error(url))?;
    let text = response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(http_error(url))?;
    parse_metadata(url, &text)
}

fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let mut response = agent().get(url).call().map_err(http_error(url))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(http_error(url))
}

/// Percent-encodes `text` for a query string.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The registry's answer to a search, as [`Listing`]s.
pub(crate) fn listings(value: &Value) -> Vec<Listing> {
    value
        .get("extensions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let text = |key: &str| {
                item.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            let namespace = text("namespace");
            let name = text("name");
            if namespace.is_empty() || name.is_empty() {
                return None;
            }
            let display = text("displayName");
            Some(Listing {
                display_name: if display.is_empty() {
                    name.clone()
                } else {
                    display
                },
                namespace,
                name,
                version: text("version"),
                description: text("description"),
                downloads: item
                    .get("downloadCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// Extensions matching `query`, the most downloaded first, at most `size`.
pub fn search(query: &str, size: usize) -> Result<Vec<Listing>, Error> {
    Ok(listings(&get_json(&search_url(query, None, size))?))
}

/// The most downloaded extensions of a marketplace category (`Themes`), at
/// most `size`.
pub fn popular(category: &str, size: usize) -> Result<Vec<Listing>, Error> {
    search_category("", category, size)
}

/// Extensions of a marketplace category matching `query` (none: all of them),
/// the most downloaded first, at most `size`.
pub fn search_category(query: &str, category: &str, size: usize) -> Result<Vec<Listing>, Error> {
    Ok(listings(&get_json(&search_url(
        query,
        Some(category),
        size,
    ))?))
}

fn search_url(query: &str, category: Option<&str>, size: usize) -> String {
    let query = query.trim();
    let mut asked = Vec::new();
    if !query.is_empty() {
        asked.push(format!("query={}", encode(query)));
    }
    if let Some(category) = category {
        asked.push(format!("category={}", encode(category)));
    }
    asked.push(format!("size={size}&sortBy=downloadCount&sortOrder=desc"));
    format!("{REGISTRY}/api/-/search?{}", asked.join("&"))
}

/// Where an extension's README and changelog are, and what the registry says
/// of it now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Documents {
    /// The README's address.
    pub readme: Option<String>,
    /// The changelog's address.
    pub changelog: Option<String>,
    /// Its newest version.
    pub version: Option<String>,
    /// How many downloaded it.
    pub downloads: Option<u64>,
}

impl Documents {
    /// From the registry's metadata of one extension. Only an https address
    /// counts.
    fn of(metadata: &Value) -> Self {
        let address = |key: &str| {
            metadata
                .get("files")
                .and_then(|files| files.get(key))
                .and_then(Value::as_str)
                .filter(|url| url.starts_with("https://"))
                .map(str::to_string)
        };
        Self {
            readme: address("readme"),
            changelog: address("changelog"),
            version: metadata
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_string),
            downloads: metadata.get("downloadCount").and_then(Value::as_u64),
        }
    }
}

/// The longest README or changelog read.
const MAX_DOCUMENT: u64 = 2 * 1024 * 1024;

/// Where `namespace.name`'s README and changelog are.
pub fn documents(namespace: &str, name: &str) -> Result<Documents, Error> {
    let url = format!("{REGISTRY}/api/{}/{}", encode(namespace), encode(name));
    Ok(Documents::of(&get_json(&url)?))
}

/// The text at `url`, one of [`Documents`]' addresses.
pub fn document(url: &str) -> Result<String, Error> {
    let bytes = get_bytes(url, MAX_DOCUMENT)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Downloads the newest `.vsix` of `namespace.name` and checks it against the
/// checksum the registry publishes.
pub fn download(namespace: &str, name: &str) -> Result<Vec<u8>, Error> {
    let url = format!("{REGISTRY}/api/{}/{}", encode(namespace), encode(name));
    let metadata = get_json(&url)?;
    let (download, checksum) = download_files(&url, &metadata)?;
    let archive = get_bytes(download, MAX_DOWNLOAD)?;
    if let Some(sha) = checksum {
        let expected = String::from_utf8(get_bytes(sha, 4096)?).unwrap_or_default();
        verify(download, &archive, &expected)?;
    }
    Ok(archive)
}

fn download_files<'a>(url: &str, metadata: &'a Value) -> Result<(&'a str, Option<&'a str>), Error> {
    let files = metadata
        .get("files")
        .ok_or_else(|| Error::NoFiles(url.into()))?;
    let file = |key: &str| files.get(key).and_then(Value::as_str);
    let download = file("download").ok_or_else(|| Error::NoDownload(url.into()))?;
    Ok((download, file("sha256")))
}

/// Checks `archive` against a published SHA-256 (`hex`, maybe followed by a
/// file name).
pub(crate) fn verify(url: &str, archive: &[u8], published: &str) -> Result<(), Error> {
    let expected = published
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let digest = ring::digest::digest(&ring::digest::SHA256, archive);
    let actual: String = digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if expected != actual {
        return Err(Error::Checksum(url.into()));
    }
    Ok(())
}

/// An answer Open VSX gave, and when it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The extensions it listed, in its order.
    pub listings: Vec<Listing>,
    /// When Glint asked, by this machine's clock.
    pub asked: Time,
}

impl Answer {
    /// Whether it is younger than [`FRESH_FOR`] at `now`. One asked "in the
    /// future" is not: the clock was turned back, and asking again is safe.
    pub fn is_fresh(&self, now: Time) -> bool {
        now.0
            .checked_sub(self.asked.0)
            .is_some_and(|age| age < FRESH_FOR)
    }
}

/// Open VSX's recent answers by query, the query trimmed and otherwise as
/// typed: a query asked before shows its answer at once. The newest
/// [`ANSWERS_KEPT`] are kept, and always the empty query's (the most
/// downloaded themes, which the tab opens on).
#[derive(Clone, Debug, Default)]
pub struct Answers {
    /// The oldest first.
    entries: Vec<(String, Answer)>,
}

impl Answers {
    /// The answer kept for `query`.
    pub fn get(&self, query: &str) -> Option<&Answer> {
        let query = query.trim();
        self.entries
            .iter()
            .find(|(asked, _)| asked == query)
            .map(|(_, answer)| answer)
    }

    /// Keeps `answer` for `query`, in place of any older one, and lets the
    /// oldest go past [`ANSWERS_KEPT`].
    pub fn put(&mut self, query: &str, answer: Answer) {
        let query = query.trim();
        self.entries.retain(|(asked, _)| asked != query);
        self.entries.push((query.to_string(), answer));
        while self.entries.len() > ANSWERS_KEPT {
            match self.entries.iter().position(|(asked, _)| !asked.is_empty()) {
                Some(oldest) => {
                    self.entries.remove(oldest);
                }
                None => break,
            }
        }
    }
}

/// The most downloaded themes kept in `dir` (Glint's cache folder), when a
/// file this Glint reads is there.
pub fn read_kept_themes(dir: &Path) -> Option<Answer> {
    let mut text = String::new();
    std::fs::File::open(dir.join(KEPT_THEMES))
        .ok()?
        .take(MAX_KEPT)
        .read_to_string(&mut text)
        .ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    if value.get("format")?.as_u64()? != KEPT_FORMAT {
        return None;
    }
    // The extensions are kept as Open VSX lists them, so one reader serves both.
    value.get("extensions")?.as_array()?;
    Some(Answer {
        asked: Time(value.get("asked")?.as_u64()?),
        listings: listings(&value),
    })
}

/// Keeps `answer` as the most downloaded themes in `dir`, creating it. The
/// file is written beside the old one and renamed over it, so a reader never
/// sees half of one.
pub fn keep_themes(dir: &Path, answer: &Answer) -> Result<(), Error> {
    std::fs::create_dir_all(dir).map_err(|source| Error::Write {
        path: dir.to_path_buf(),
        source,
    })?;
    let extensions: Vec<Value> = answer
        .listings
        .iter()
        .map(|listing| {
            json!({
                "namespace": listing.namespace,
                "name": listing.name,
                "version": listing.version,
                "displayName": listing.display_name,
                "description": listing.description,
                "downloadCount": listing.downloads,
            })
        })
        .collect();
    let text = serde_json::to_string_pretty(&json!({
        "format": KEPT_FORMAT,
        "asked": answer.asked.0,
        "extensions": extensions,
    }))
    .map_err(|source| Error::Encode {
        path: dir.join(KEPT_THEMES),
        source,
    })?;
    let path = dir.join(KEPT_THEMES);
    let temporary = dir.join(format!(
        ".{KEPT_THEMES}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&temporary, text).map_err(|source| {
        if let Err(error) = std::fs::remove_file(&temporary)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", temporary);
        }
        Error::Write {
            path: temporary.clone(),
            source,
        }
    })?;
    std::fs::rename(&temporary, &path).map_err(|source| {
        if let Err(error) = std::fs::remove_file(&temporary)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", temporary);
        }
        Error::Write {
            path: path.clone(),
            source,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each failure in a person's words, with what was asked and the cause under it; a failure of
    /// Glint's own file is not blamed on Open VSX.
    #[test]
    fn open_vsx_errors_say_what_failed() {
        use std::error::Error as _;
        let url = "http://invalid.invalid/example";
        let error = document(url).expect_err("HTTPS only");
        assert!(matches!(&error, Error::Http { url: at, .. } if at == url));
        assert_eq!(
            error.to_string(),
            format!("Open VSX: {}", error.source().expect("HTTP"))
        );
        let error = parse_metadata(url, "{").expect_err("JSON");
        assert!(matches!(&error, Error::Json { url: at, .. } if at == url));
        assert_eq!(
            error.to_string(),
            "Open VSX: EOF while parsing an object at line 1 column 1"
        );
        assert!(error.source().expect("parser").is::<serde_json::Error>());

        let error = download_files(url, &json!({})).expect_err("no files");
        assert!(matches!(&error, Error::NoFiles(at) if at == url));
        let error = download_files(url, &json!({"files": {}})).expect_err("no download");
        assert!(matches!(&error, Error::NoDownload(at) if at == url));

        // The published checksum, in either case, with a file's name after it or without.
        let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        verify(url, b"hello", sha).expect("the same bytes");
        verify(url, b"hello", &format!("{} hello.vsix", sha.to_uppercase()))
            .expect("the same bytes");
        let error = verify(url, b"hellO", sha).expect_err("other bytes");
        assert!(matches!(&error, Error::Checksum(at) if at == url));
        assert_eq!(
            error.to_string(),
            "the download does not match its published checksum"
        );

        let source = serde_json::to_string(&std::collections::BTreeMap::from([((1, 2), 3)]))
            .expect_err("non-string map key");
        let error = Error::Encode {
            path: KEPT_THEMES.into(),
            source,
        };
        assert_eq!(error.to_string(), "key must be a string");
    }

    /// A category goes with the words, encoded; with no words it is asked alone.
    #[test]
    fn a_search_sends_the_category() {
        let tail = "&size=30&sortBy=downloadCount&sortOrder=desc";
        assert_eq!(
            search_url("go lang", Some("Programming Languages"), 30),
            format!(
                "{REGISTRY}/api/-/search?query=go%20lang&category=Programming%20Languages{tail}"
            )
        );
        assert_eq!(
            search_url("  ", Some("Themes"), 30),
            format!("{REGISTRY}/api/-/search?category=Themes{tail}")
        );
        assert_eq!(
            search_url(" a&b/ä ", None, 30),
            format!("{REGISTRY}/api/-/search?query=a%26b%2F%C3%A4{tail}")
        );
    }

    /// Where an extension's README and changelog are, https only.
    #[test]
    fn the_readme_address_is_read() {
        let value: Value = serde_json::from_str(
            r#"{ "files": { "readme": "https://open-vsx.org/api/a/b/1/file/README.md",
                            "changelog": "http://elsewhere.example/CHANGELOG.md" } }"#,
        )
        .expect("json");
        assert_eq!(
            Documents::of(&value),
            Documents {
                readme: Some("https://open-vsx.org/api/a/b/1/file/README.md".into()),
                changelog: None,
                version: None,
                downloads: None,
            }
        );
        let none: Value = serde_json::from_str(r#"{ "files": {} }"#).expect("json");
        assert_eq!(Documents::of(&none), Documents::default());
    }

    #[test]
    fn a_search_answer_becomes_listings() {
        let value: Value = serde_json::from_str(
            r#"{ "offset": 0, "totalSize": 2, "extensions": [
              { "namespace": "dracula-theme", "name": "theme-dracula", "version": "2.25.1",
                "displayName": "Dracula Theme Official", "description": "Official Dracula Theme.", "downloadCount": 470000 },
              { "namespace": "acme", "name": "plain", "version": "1.0.0" },
              { "name": "no-namespace" }
            ] }"#,
        )
        .unwrap();
        let found = listings(&value);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id(), "dracula-theme.theme-dracula");
        assert_eq!(found[0].downloads, 470000);
        assert_eq!(
            found[1].display_name, "plain",
            "the name without a display name"
        );
    }

    fn answer(names: &[&str], asked: u64) -> Answer {
        Answer {
            listings: names
                .iter()
                .map(|name| Listing {
                    namespace: "acme".into(),
                    name: (*name).into(),
                    version: "1.0.0".into(),
                    display_name: format!("Acme {name}"),
                    description: format!("The {name} theme."),
                    downloads: 1200,
                })
                .collect(),
            asked: Time(asked),
        }
    }

    #[test]
    fn an_answer_is_fresh_for_an_hour() {
        let asked = 1_764_669_600;
        let answer = answer(&["dark"], asked);
        assert!(answer.is_fresh(Time(asked)));
        assert!(answer.is_fresh(Time(asked + FRESH_FOR - 1)));
        assert!(!answer.is_fresh(Time(asked + FRESH_FOR)), "an hour old");
        assert!(
            !answer.is_fresh(Time(asked - 1)),
            "asked in the future: the clock was turned back"
        );
    }

    #[test]
    fn recent_answers_are_kept_by_query() {
        let mut answers = Answers::default();
        answers.put("", answer(&["popular"], 1));
        answers.put(" dracula ", answer(&["dracula"], 2));
        assert_eq!(answers.get("dracula").map(|a| a.asked), Some(Time(2)));
        assert_eq!(answers.get("  dracula").map(|a| a.asked), Some(Time(2)));
        assert_eq!(answers.get("Dracula"), None, "the query as typed");
        answers.put("dracula", answer(&["dracula"], 3));
        assert_eq!(answers.get("dracula").map(|a| a.asked), Some(Time(3)));

        // The oldest go first, but never the most downloaded themes.
        for n in 0..ANSWERS_KEPT {
            answers.put(&format!("query {n}"), answer(&["x"], 10 + n as u64));
        }
        assert!(answers.get("").is_some(), "the empty query stays");
        assert!(answers.get("dracula").is_none(), "the oldest went");
        assert!(answers.get("query 0").is_none());
        assert!(
            answers
                .get(&format!("query {}", ANSWERS_KEPT - 1))
                .is_some()
        );
    }

    #[test]
    fn the_most_downloaded_themes_are_kept_on_disk() {
        let temp = crate::test_support::TempDir::new("openvsx-kept");
        let dir = temp.path();
        assert_eq!(read_kept_themes(dir), None, "nothing kept yet");
        let kept = answer(&["dark", "light"], 1_764_669_600);
        keep_themes(&dir.join("cache"), &kept).expect("kept");
        assert_eq!(read_kept_themes(&dir.join("cache")), Some(kept));
        // A newer answer replaces it, and no temporary file is left.
        let newer = answer(&["light"], 1_764_673_200);
        keep_themes(&dir.join("cache"), &newer).expect("kept");
        assert_eq!(read_kept_themes(&dir.join("cache")), Some(newer));
        let files: Vec<_> = std::fs::read_dir(dir.join("cache"))
            .expect("read")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        assert_eq!(files, [KEPT_THEMES]);

        // A broken file, or one of another format, is not read.
        let path = dir.join("cache").join(KEPT_THEMES);
        std::fs::write(&path, "{ \"format\": 1, \"asked\": 1, \"extens").expect("write");
        assert_eq!(read_kept_themes(&dir.join("cache")), None);
        std::fs::write(&path, r#"{ "format": 2, "asked": 1, "extensions": [] }"#).expect("write");
        assert_eq!(read_kept_themes(&dir.join("cache")), None);
    }
}
