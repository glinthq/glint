//! The packs of the store's index, and the one file made of them.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use glint_extensions::glint::installed::install_archive;
use glint_extensions::store::index::{Entry as Listed, Index, Version};
use glint_extensions::store::publish::{archive_name, sha256_hex};
use glint_platform::process::{Spawn as _, command};
use serde::Serialize;
use serde_json::Value;

use crate::pack::{self, Entry, Pack, Pictures};
use crate::{colors, icons, on_one_line, said};

/// The format of the file. The site refuses another one.
const FORMAT: u32 = 1;
/// The largest file the site takes.
const MAX_BYTES: usize = 8_000_000;
/// The most that one pack may take of it. The largest pack so far takes less than a fifth of this.
const MAX_PACK_BYTES: u64 = 1_000_000;
/// The pause between two looks at whether a pack is drawn.
const PAUSE: Duration = Duration::from_millis(2);

/// The file: `previews.json` of the store's release `index`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Previews {
    format: u32,
    /// What each six digits of a theme's colors are.
    colors: Vec<&'static str>,
    /// What each 40 pixels of a picture show.
    samples: Vec<String>,
    /// The packs by id.
    pub extensions: BTreeMap<String, Entry>,
    /// The pictures of all packs: one that several share is here once.
    pub pictures: Pictures,
}

/// A pack that is not in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// The name of its archive.
    pub archive: String,
    /// Why.
    pub reason: String,
}

/// A pack of the index, by the version that the site shows.
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    /// Its id.
    pub id: &'a str,
    /// The version.
    pub version: &'a Version,
}

impl Shown<'_> {
    /// The name of its archive.
    pub fn archive(&self) -> String {
        archive_name(self.id, &self.version.version)
    }
}

/// The theme and icon packs of `index`, each by the version that the site shows (`site/lib/store.ts`):
/// the newest one that has a name and is neither a pre-release nor withdrawn.
pub fn shown(index: &Index) -> Vec<Shown<'_>> {
    index
        .extensions
        .iter()
        .filter_map(|entry| newest(index, entry))
        .filter(|shown| {
            ["themes", "iconThemes"].iter().any(|kind| {
                shown
                    .version
                    .value
                    .get("contributes")
                    .and_then(|contributes| contributes.get(kind))
                    .and_then(Value::as_array)
                    .is_some_and(|list| !list.is_empty())
            })
        })
        .collect()
}

fn newest<'a>(index: &Index, entry: &'a Listed) -> Option<Shown<'a>> {
    let named = |version: &Version| {
        version
            .value
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.is_empty())
    };
    // The index keeps an extension's versions newest first.
    let version = entry.versions.iter().find(|version| {
        version.semver().is_some_and(|number| number.pre.is_empty())
            && index.withdrawn(&entry.id, &version.version).is_none()
            && named(version)
    })?;
    Some(Shown {
        id: &entry.id,
        version,
    })
}

impl Previews {
    /// The bytes of the file. One that the site would refuse is an error, so that the last good file
    /// stays where it is.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        ensure!(
            bytes.len() <= MAX_BYTES,
            "the file has {} bytes, more than the {MAX_BYTES} that the site takes",
            bytes.len()
        );
        Ok(bytes)
    }
}

/// Who draws the packs: `glint-previews folder`, in a process of its own for each pack.
///
/// Packs are other people's files, and some drawings end a program or never end, which no code around
/// them can catch: a chain of patterns uses up the stack, a filter counts to two billion. That may cost
/// a pack its own picture, and nobody else theirs.
#[derive(Clone, Copy, Debug)]
pub struct Painter<'a> {
    /// The program `glint-previews`.
    pub program: &'a Path,
    /// How long one pack may take.
    pub time: Duration,
}

/// The file for the packs of `index`, whose archives are in the folder `archives`, and the packs that
/// are not in it. One that cannot be drawn holds up no other.
pub fn make(index: &Index, archives: &Path, painter: Painter) -> Result<(Previews, Vec<LeftOut>)> {
    let scratch = glint_platform::temp::run_dir("glint-previews");
    let mut previews = Previews {
        format: FORMAT,
        colors: colors::names().to_vec(),
        samples: icons::names().to_vec(),
        extensions: BTreeMap::new(),
        pictures: Pictures::new(),
    };
    let mut left_out = Vec::new();
    for shown in shown(index) {
        std::fs::create_dir_all(&scratch).with_context(|| scratch.display().to_string())?;
        match draw(&shown, archives, &scratch, painter) {
            Ok(pack) => {
                previews.extensions.insert(shown.id.to_string(), pack.entry);
                previews.pictures.extend(pack.pictures);
            }
            Err(error) => left_out.push(LeftOut {
                archive: shown.archive(),
                reason: on_one_line(&said(&error)),
            }),
        }
        std::fs::remove_dir_all(&scratch).with_context(|| scratch.display().to_string())?;
    }
    Ok((previews, left_out))
}

/// One pack, from its archive: unpacked under `scratch` by the code that installs extensions.
fn draw(shown: &Shown, archives: &Path, scratch: &Path, painter: Painter) -> Result<Pack> {
    let published = &shown.version.archive;
    let bytes = std::fs::read(archives.join(shown.archive())).context("its archive")?;
    ensure!(
        bytes.len() as u64 == published.size && sha256_hex(&bytes) == published.sha256,
        "its archive is not the one that the index lists"
    );
    let unpacked = scratch.join("unpacked");
    let installed = install_archive(&bytes, &unpacked, &pack::host(&shown.version.value))?;
    ensure!(
        installed.manifest.id == shown.id && installed.manifest.version == shown.version.version,
        "its archive holds {} {}",
        installed.manifest.id,
        installed.manifest.version
    );
    painter.paint(&installed.dir, scratch)
}

impl Painter<'_> {
    /// What `glint-previews folder` makes of the extension in `folder`. Its files go to `scratch`.
    fn paint(self, folder: &Path, scratch: &Path) -> Result<Pack> {
        let (out, complaint) = (scratch.join("pack.json"), scratch.join("complaint"));
        // To a file, which takes a complaint of any length: a full pipe would hold the program up.
        let words = File::create(&complaint).with_context(|| complaint.display().to_string())?;
        let mut child = command(self.program)
            .arg("folder")
            .arg(folder)
            .arg("--out")
            .arg(&out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(words)
            .spawn_alone()
            .with_context(|| self.program.display().to_string())?;
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if started.elapsed() > self.time {
                child.kill()?;
                child.wait()?;
                bail!("drawing it took more than {:?}", self.time);
            }
            std::thread::sleep(PAUSE);
        };
        if !status.success() {
            let words = std::fs::read(&complaint).unwrap_or_default();
            let words = String::from_utf8_lossy(&words);
            // The program's own words are a line with its name and the folder before the reason.
            let before = format!("{}: ", folder.display());
            match words.split_once(&before) {
                Some((_, reason)) if status.code() == Some(1) => bail!("{}", reason.trim()),
                _ => bail!("drawing it ended with {status}: {}", words.trim()),
            }
        }
        let size = std::fs::metadata(&out)?.len();
        ensure!(
            size <= MAX_PACK_BYTES,
            "it takes {size} bytes of the file, more than the {MAX_PACK_BYTES} that one pack may"
        );
        serde_json::from_slice(&std::fs::read(&out)?).context("what was drawn")
    }
}
