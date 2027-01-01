//! A file icon theme an extension contributes.
//!
//! An icon theme file is JSON with comments: `iconDefinitions` (an id for each
//! icon: its `iconPath`, an SVG or PNG beside the theme), then which icon each
//! thing gets: `file`, `folder`, `folderExpanded`, `rootFolder`,
//! `rootFolderExpanded` (the defaults), `fileNames`, `fileExtensions`,
//! `languageIds`, `folderNames`, `folderNamesExpanded`, `rootFolderNames`,
//! `rootFolderNamesExpanded`. A `light` section overrides any of these on
//! light themes.
//!
//! A file resolves the way VS Code resolves it: its name, then its extensions
//! longest first (`d.ts` before `ts`), then its language, else `file`. Names
//! and extensions match in any case.
//!
//! Icons drawn from a font (`fontCharacter`, as VS Code's own Seti does) are
//! not read yet: a theme made only of those is an error.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::manifest::IconThemeContribution;
use crate::{json, resolve};

/// Which icon (an id of `iconDefinitions`) each thing gets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Associations {
    file: Option<String>,
    folder: Option<String>,
    folder_expanded: Option<String>,
    root_folder: Option<String>,
    root_folder_expanded: Option<String>,
    file_names: HashMap<String, String>,
    file_extensions: HashMap<String, String>,
    language_ids: HashMap<String, String>,
    folder_names: HashMap<String, String>,
    folder_names_expanded: HashMap<String, String>,
    root_folder_names: HashMap<String, String>,
    root_folder_names_expanded: HashMap<String, String>,
}

/// One of the maps of [`Associations`]: which icon a name gets.
type Names = fn(&Associations) -> &HashMap<String, String>;

impl Associations {
    fn parse(value: &Value) -> Self {
        let id = |key: &str| json::string(value, key).map(str::to_string);
        let map = |key: &str| -> HashMap<String, String> {
            value
                .get(key)
                .and_then(Value::as_object)
                .map(|entries| {
                    entries
                        .iter()
                        // VS Code also matches `folder/name` keys against the
                        // path's last segments; Glint matches names only.
                        .filter(|(name, _)| !name.contains('/'))
                        .filter_map(|(name, icon)| {
                            Some((name.to_lowercase(), icon.as_str()?.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            file: id("file"),
            folder: id("folder"),
            folder_expanded: id("folderExpanded"),
            root_folder: id("rootFolder"),
            root_folder_expanded: id("rootFolderExpanded"),
            file_names: map("fileNames"),
            file_extensions: map("fileExtensions"),
            language_ids: value
                .get("languageIds")
                .and_then(Value::as_object)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|(id, icon)| Some((id.clone(), icon.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
            folder_names: map("folderNames"),
            folder_names_expanded: map("folderNamesExpanded"),
            root_folder_names: map("rootFolderNames"),
            root_folder_names_expanded: map("rootFolderNamesExpanded"),
        }
    }
}

/// A file icon theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconTheme {
    /// Its id: what `workbench.iconTheme` holds.
    pub id: String,
    /// Its name in the list.
    pub label: String,
    /// Each icon's file (absolute), by id.
    definitions: HashMap<String, Arc<Path>>,
    base: Associations,
    light: Option<Associations>,
}

/// Why a theme file gives no icons Glint can draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoIcons {
    /// Its icons are glyphs of a font.
    #[error("its icons are font glyphs, which Glint does not draw yet")]
    FontGlyphs,
    /// It defines no icon with a file.
    #[error("no icons (iconDefinitions with iconPath)")]
    Empty,
}

/// Why an icon theme could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Its file could not be read or is not JSON.
    #[error(transparent)]
    Json(#[from] json::Error),
    /// Its file gives no icons Glint can draw.
    #[error("{}: {why}", path.display())]
    NoIcons {
        /// The theme file.
        path: PathBuf,
        /// Why.
        #[source]
        why: NoIcons,
    },
}

impl IconTheme {
    /// The icon theme `contribution` names.
    pub fn read(contribution: &IconThemeContribution) -> Result<Self, Error> {
        let value = json::read(&contribution.path)?;
        let dir = contribution.path.parent().unwrap_or(Path::new(""));
        Self::parse(&contribution.id, &contribution.label, dir, &value).map_err(|why| {
            Error::NoIcons {
                path: contribution.path.clone(),
                why,
            }
        })
    }

    /// The icon theme in `value`, a theme file in `dir`.
    pub fn parse(id: &str, label: &str, dir: &Path, value: &Value) -> Result<Self, NoIcons> {
        let definitions: HashMap<String, Arc<Path>> = value
            .get("iconDefinitions")
            .and_then(Value::as_object)
            .map(|definitions| {
                definitions
                    .iter()
                    .filter_map(|(id, definition)| {
                        let path = json::string(definition, "iconPath")?;
                        let path: PathBuf = resolve(dir, path);
                        Some((id.clone(), Arc::from(path)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if definitions.is_empty() {
            return Err(if value.get("fonts").is_some() {
                NoIcons::FontGlyphs
            } else {
                NoIcons::Empty
            });
        }
        Ok(Self {
            id: id.to_string(),
            label: label.to_string(),
            definitions,
            base: Associations::parse(value),
            light: value.get("light").map(Associations::parse),
        })
    }

    /// How many icons it has.
    pub fn len(&self) -> usize {
        self.definitions.len()
    }

    /// Whether it has no icons (never, for a theme that was read).
    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }

    /// How many different icon files [`IconTheme::file`] and [`IconTheme::folder`] can give on a dark
    /// or a `light` theme. A pack that is drawn twice, once for each, has as many again in
    /// [`IconTheme::len`].
    pub fn shown(&self, light: bool) -> usize {
        let defaults: [fn(&Associations) -> Option<&String>; 5] = [
            |a| a.file.as_ref(),
            |a| a.folder.as_ref(),
            |a| a.folder_expanded.as_ref(),
            |a| a.root_folder.as_ref(),
            |a| a.root_folder_expanded.as_ref(),
        ];
        let names: [Names; 7] = [
            |a| &a.file_names,
            |a| &a.file_extensions,
            |a| &a.language_ids,
            |a| &a.folder_names,
            |a| &a.folder_names_expanded,
            |a| &a.root_folder_names,
            |a| &a.root_folder_names_expanded,
        ];
        let mut pictures: HashSet<Arc<Path>> = defaults
            .into_iter()
            .filter_map(|pick| self.find(light, pick))
            .collect();
        for of in names {
            let names: HashSet<&String> = self.layers(light).flat_map(|a| of(a).keys()).collect();
            pictures.extend(
                names
                    .into_iter()
                    .filter_map(|name| self.find(light, |a| of(a).get(name))),
            );
        }
        pictures.len()
    }

    /// The associations to try, the light ones first on a light theme.
    fn layers(&self, light: bool) -> impl Iterator<Item = &Associations> {
        light
            .then_some(self.light.as_ref())
            .flatten()
            .into_iter()
            .chain(std::iter::once(&self.base))
    }

    /// The first icon `pick` names in any layer.
    fn find<'a>(
        &'a self,
        light: bool,
        pick: impl Fn(&'a Associations) -> Option<&'a String>,
    ) -> Option<Arc<Path>> {
        self.layers(light)
            .find_map(|layer| pick(layer).and_then(|id| self.definitions.get(id)))
            .cloned()
    }

    /// The icon of a file named `name` (a name, or a `/`- or `\`-separated
    /// path) whose language is `language`.
    pub fn file(&self, name: &str, language: Option<&str>, light: bool) -> Option<Arc<Path>> {
        let name = name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(name)
            .to_lowercase();
        self.find(light, |layer| layer.file_names.get(&name))
            .or_else(|| {
                name.match_indices('.')
                    .map(|(dot, _)| &name[dot + 1..])
                    .filter(|ext| !ext.is_empty())
                    .find_map(|ext| self.find(light, |layer| layer.file_extensions.get(ext)))
            })
            .or_else(|| {
                let language = language?;
                self.find(light, |layer| layer.language_ids.get(language))
            })
            .or_else(|| self.find(light, |layer| layer.file.as_ref()))
    }

    /// The icon of a folder named `name` (empty: any folder), open or
    /// closed; `root` for a workspace's root folder.
    pub fn folder(&self, name: &str, open: bool, root: bool, light: bool) -> Option<Arc<Path>> {
        let name = name.to_lowercase();
        let by_name = |names: fn(&Associations) -> &HashMap<String, String>| {
            self.find(light, |layer| names(layer).get(&name))
        };
        let default = |pick: fn(&Associations) -> Option<&String>| self.find(light, pick);
        let folder = || {
            if open {
                by_name(|a| &a.folder_names_expanded)
                    .or_else(|| by_name(|a| &a.folder_names))
                    .or_else(|| default(|a| a.folder_expanded.as_ref()))
                    .or_else(|| default(|a| a.folder.as_ref()))
            } else {
                by_name(|a| &a.folder_names).or_else(|| default(|a| a.folder.as_ref()))
            }
        };
        if !root {
            return folder();
        }
        let root_folder = if open {
            by_name(|a| &a.root_folder_names_expanded)
                .or_else(|| by_name(|a| &a.root_folder_names))
                .or_else(|| default(|a| a.root_folder_expanded.as_ref()))
                .or_else(|| default(|a| a.root_folder.as_ref()))
        } else {
            by_name(|a| &a.root_folder_names).or_else(|| default(|a| a.root_folder.as_ref()))
        };
        root_folder.or_else(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> IconTheme {
        let value = json::parse(
            r#"{
                "iconDefinitions": {
                    "file": { "iconPath": "./icons/file.svg" },
                    "folder": { "iconPath": "./icons/folder.svg" },
                    "folder-open": { "iconPath": "./icons/folder-open.svg" },
                    "folder-src": { "iconPath": "./icons/folder-src.svg" },
                    "folder-src-open": { "iconPath": "./icons/folder-src-open.svg" },
                    "root": { "iconPath": "./icons/root.svg" },
                    "ts": { "iconPath": "./icons/ts.svg" },
                    "dts": { "iconPath": "./icons/dts.svg" },
                    "npm": { "iconPath": "../shared/npm.svg" },
                    "rust": { "iconPath": "./icons/rust.png" },
                    "ts-light": { "iconPath": "./icons/ts-light.svg" },
                    "glyph": { "fontCharacter": "\\E001" }
                },
                "file": "file",
                "folder": "folder",
                "folderExpanded": "folder-open",
                "rootFolder": "root",
                "folderNames": { "SRC": "folder-src" },
                "folderNamesExpanded": { "src": "folder-src-open" },
                "fileExtensions": { "ts": "ts", "d.ts": "dts", "glyph": "glyph" },
                "fileNames": { "Package.json": "npm", "a/b.txt": "ts" },
                "languageIds": { "rust": "rust" },
                "light": { "fileExtensions": { "ts": "ts-light" } }
            }"#,
        )
        .unwrap();
        IconTheme::parse("demo-icons", "Demo Icons", Path::new("/ext/theme"), &value).unwrap()
    }

    fn name(path: Option<Arc<Path>>) -> String {
        let path = path.expect("an icon");
        path.file_name().unwrap().to_string_lossy().into_owned()
    }

    /// The name first, then the longest extension, then the language, then the theme's icon
    /// for any file; a light theme's own icons before those of both.
    #[test]
    fn a_file_gets_its_icon_by_name_extension_language_and_theme() {
        let theme = theme();
        for (file, language, light, icon) in [
            ("package.JSON", None, false, "/ext/shared/npm.svg"),
            ("src/index.d.ts", None, false, "/ext/theme/icons/dts.svg"),
            ("src\\app.TS", None, false, "/ext/theme/icons/ts.svg"),
            ("main.rs", Some("rust"), false, "/ext/theme/icons/rust.png"),
            ("main.rs", None, false, "/ext/theme/icons/file.svg"),
            ("app.ts", Some("rust"), false, "/ext/theme/icons/ts.svg"),
            // Only the extension `ts` has an icon for light themes.
            ("app.ts", None, true, "/ext/theme/icons/ts-light.svg"),
            ("index.d.ts", None, true, "/ext/theme/icons/dts.svg"),
            // A glyph of a font is no icon, and a path is no file's name.
            ("x.glyph", None, false, "/ext/theme/icons/file.svg"),
            ("b.txt", None, false, "/ext/theme/icons/file.svg"),
        ] {
            assert_eq!(
                theme.file(file, language, light).as_deref(),
                Some(Path::new(icon)),
                "{file}, {language:?}, light: {light}"
            );
        }
    }

    #[test]
    fn folders_by_name_open_or_closed_and_roots() {
        let t = theme();
        assert_eq!(name(t.folder("Src", false, false, false)), "folder-src.svg");
        assert_eq!(
            name(t.folder("src", true, false, false)),
            "folder-src-open.svg"
        );
        assert_eq!(name(t.folder("docs", false, false, false)), "folder.svg");
        assert_eq!(
            name(t.folder("docs", true, false, false)),
            "folder-open.svg"
        );
        assert_eq!(name(t.folder("", true, false, false)), "folder-open.svg");
        assert_eq!(name(t.folder("ide", false, true, false)), "root.svg");
        assert_eq!(name(t.folder("ide", true, true, false)), "root.svg");
    }

    /// A picture for the other kind of theme is not counted, nor one that no file gets, and one that
    /// two icons share is counted once.
    #[test]
    fn what_one_theme_shows_is_counted_without_the_copies_for_the_other() {
        // `ts-light` takes the place of `ts` on a light theme. The glyph has no picture.
        assert_eq!(theme().len(), 11);
        assert_eq!((theme().shown(false), theme().shown(true)), (10, 10));

        let value = json::parse(
            r#"{
                "iconDefinitions": {
                    "file": { "iconPath": "./file.svg" }, "file-light": { "iconPath": "./file-light.svg" },
                    "js": { "iconPath": "./js.svg" }, "mjs": { "iconPath": "./js.svg" },
                    "go-light": { "iconPath": "./go.svg" }, "nobody": { "iconPath": "./nobody.svg" }
                },
                "file": "file",
                "fileExtensions": { "js": "js", "mjs": "mjs", "ts": "missing" },
                "fileNames": { "a/b.txt": "nobody" },
                "light": { "file": "file-light", "fileExtensions": { "go": "go-light", "js": "missing" } }
            }"#,
        )
        .unwrap();
        let theme = IconTheme::parse("x", "X", Path::new("/ext"), &value).unwrap();
        assert_eq!((theme.shown(false), theme.shown(true)), (2, 3));
    }

    #[test]
    fn a_font_theme_is_an_error() {
        let value = json::parse(
            r#"{ "fonts": [{ "id": "seti" }], "iconDefinitions": { "a": { "fontCharacter": "\\E001" } } }"#,
        )
        .unwrap();
        let error = IconTheme::parse("seti", "Seti", Path::new("/x"), &value).unwrap_err();
        assert!(error.to_string().contains("font"), "{error}");
    }
}
