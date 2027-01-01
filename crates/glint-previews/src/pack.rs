//! What the site shows of one extension: the colors of its themes and the samples of its icons.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Error, Result, ensure};
use base64::Engine as _;
use glint_extensions::glint::manifest::{self as glint_manifest, Host};
use glint_extensions::store::publish::{host_at, sha256_hex};
use glint_extensions::{
    IconTheme, IconThemeContribution, Manifest, ThemeContribution, color_theme, json, resolve,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{colors, icons, inside, no_links, on_one_line, said};

/// How many files deep a theme's `include` is followed for the check: one more than Glint follows,
/// which refuses what is deeper.
const MAX_INCLUDES: usize = 9;

/// Pictures by name: PNG as base64.
pub type Pictures = BTreeMap<String, String>;

/// An extension in the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its version.
    pub version: String,
    /// Its color themes, in the manifest's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<ThemeColors>,
    /// Its file icon themes, in the manifest's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub icons: Vec<IconSamples>,
}

/// A color theme in the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColors {
    /// Its name.
    pub label: String,
    /// Whether it is a light one.
    pub light: bool,
    /// Its colors ([`colors::hex`]).
    pub colors: String,
}

/// A file icon theme in the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconSamples {
    /// Its id.
    pub id: String,
    /// Its name.
    pub label: String,
    /// How many icons it has: what a dark or a light theme shows of them, whichever is more, and not
    /// the drawings for both together.
    pub count: usize,
    /// The name of the picture for a dark window.
    pub dark: String,
    /// The name of the picture for a light window.
    pub light: String,
}

/// One extension alone: its entry, and the pictures that the entry names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pack {
    /// Its entry.
    #[serde(flatten)]
    pub entry: Entry,
    /// Its pictures.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pictures: Pictures,
}

/// A Glint as old as the manifest `value` takes, as `glint-store check` reads it: a pack for a newer
/// Glint than this one is read too.
pub fn host(value: &Value) -> Host {
    let oldest = value
        .get("glint")
        .and_then(Value::as_str)
        .and_then(|range| semver::VersionReq::parse(range).ok())
        .as_ref()
        .and_then(glint_manifest::minimum)
        .unwrap_or_else(|| semver::Version::new(0, 0, 0));
    host_at(oldest)
}

/// The extension unpacked in `folder`: one of Glint's, or one of VS Code's.
///
/// It may keep its process busy or end it (see [`crate::store::make`]).
pub fn folder(folder: &Path) -> Result<Pack> {
    let root = std::fs::canonicalize(folder)?;
    // A reason names the files as the pack does, and not where it lies on this machine.
    read(&root).map_err(|error| {
        let here = root.join("").display().to_string();
        Error::msg(on_one_line(&said(&error).replace(&here, "")))
    })
}

fn read(root: &Path) -> Result<Pack> {
    no_links(root)?;
    let glints = root.join(glint_manifest::FILE);
    if glints.exists() {
        let value = json::read(&glints)?;
        let read = glint_manifest::Manifest::read(root, &host(&value))?;
        draw(root, read.version, &read.themes, &read.icon_themes)
    } else {
        let read = Manifest::read(root)?;
        draw(root, read.version, &read.themes, &read.icon_themes)
    }
}

fn draw(
    root: &Path,
    version: String,
    themes: &[ThemeContribution],
    icon_themes: &[IconThemeContribution],
) -> Result<Pack> {
    ensure!(
        !themes.is_empty() || !icon_themes.is_empty(),
        "it has neither themes nor file icons"
    );
    let mut pictures = Pictures::new();
    let themes = themes
        .iter()
        .map(|theme| {
            check_theme(root, &theme.path, 0)?;
            let read = color_theme::read(theme)?;
            Ok(ThemeColors {
                label: theme.label.clone(),
                light: theme.is_light(),
                colors: colors::hex(&colors::theme(&read)),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let icons = icon_themes
        .iter()
        .map(|theme| {
            inside(root, &theme.path)?;
            let icons = IconTheme::read(theme)?;
            let mut picture = |light| -> Result<String> {
                let png = icons::pack(&icons, root, light)?;
                let mut name = sha256_hex(&png);
                name.truncate(16);
                let text = base64::engine::general_purpose::STANDARD.encode(&png);
                pictures.insert(name.clone(), text);
                Ok(name)
            };
            Ok(IconSamples {
                id: theme.id.clone(),
                label: theme.label.clone(),
                count: icons.shown(false).max(icons.shown(true)),
                dark: picture(false)?,
                light: picture(true)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Pack {
        entry: Entry {
            version,
            themes,
            icons,
        },
        pictures,
    })
}

/// Refuses a theme that names a file outside `root`: the program reads other people's packs, and what
/// it reads goes to a public page. Follows the files as `color_theme::read` does.
fn check_theme(root: &Path, path: &Path, depth: usize) -> Result<()> {
    let is_text_mate = |path: &Path| {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("tmTheme"))
    };
    // The reader says why it refuses these.
    if depth > MAX_INCLUDES || is_text_mate(path) {
        return Ok(());
    }
    let path = inside(root, path)?;
    let value = json::read(&path)?;
    let named = |key: &str| {
        let file = value.get(key).and_then(Value::as_str)?;
        Some(resolve(path.parent().unwrap_or(root), file))
    };
    if let Some(include) = named("include") {
        check_theme(root, &include, depth + 1)?;
    }
    if let Some(rules) = named("tokenColors")
        && !is_text_mate(&rules)
    {
        inside(root, &rules)?;
    }
    Ok(())
}
