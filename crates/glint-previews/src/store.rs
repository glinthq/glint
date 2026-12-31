//! The packs of the store's index, and the one file made of them.

use std::any::Any;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use anyhow::{Context as _, Result, anyhow, ensure};
use glint_extensions::glint::installed::install_archive;
use glint_extensions::store::index::{Entry as Listed, Index, Version};
use glint_extensions::store::publish::{archive_name, sha256_hex};
use serde::Serialize;
use serde_json::Value;

use crate::pack::{self, Entry, Pack, Pictures};
use crate::{colors, icons};

/// The format of the file. The site refuses another one.
const FORMAT: u32 = 1;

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

/// The file for the packs of `index`, whose archives are in the folder `archives`, and the packs that
/// are not in it. One that cannot be drawn holds up no other.
pub fn make(index: &Index, archives: &Path) -> Result<(Previews, Vec<LeftOut>)> {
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
        // The libraries that read a pack's pictures and fonts are not Glint's: one of them may panic
        // over a broken file, and that is this pack's trouble alone.
        let drawn = catch_unwind(AssertUnwindSafe(|| draw(&shown, archives, &scratch)))
            .unwrap_or_else(|panic| Err(anyhow!("a panic: {}", words(&*panic))));
        match drawn {
            Ok(pack) => {
                previews.extensions.insert(shown.id.to_string(), pack.entry);
                previews.pictures.extend(pack.pictures);
            }
            Err(error) => left_out.push(LeftOut {
                archive: shown.archive(),
                reason: format!("{error:#}"),
            }),
        }
        if scratch.exists() {
            std::fs::remove_dir_all(&scratch).with_context(|| scratch.display().to_string())?;
        }
    }
    Ok((previews, left_out))
}

/// One pack, from its archive: unpacked under `scratch` by the code that installs extensions.
fn draw(shown: &Shown, archives: &Path, scratch: &Path) -> Result<Pack> {
    let published = &shown.version.archive;
    let bytes = std::fs::read(archives.join(shown.archive())).context("its archive")?;
    ensure!(
        bytes.len() as u64 == published.size && sha256_hex(&bytes) == published.sha256,
        "its archive is not the one that the index lists"
    );
    let installed = install_archive(&bytes, scratch, &pack::host(&shown.version.value))?;
    ensure!(
        installed.manifest.id == shown.id && installed.manifest.version == shown.version.version,
        "its archive holds {} {}",
        installed.manifest.id,
        installed.manifest.version
    );
    pack::folder(&installed.dir)
}

/// What a panic said.
fn words(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("without a word")
}
