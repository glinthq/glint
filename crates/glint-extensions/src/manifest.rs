//! What an extension declares: its `package.json`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::json;

/// Why an extension's `package.json` could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file could not be read: missing, not readable or not UTF-8.
    #[error("{}: {source}", path.display())]
    Read {
        /// The `package.json`.
        path: PathBuf,
        /// Why; its kind tells a missing file from the rest.
        #[source]
        source: std::io::Error,
    },
    /// The file is not JSON.
    #[error("{source}")]
    Syntax {
        /// Location of the manifest.
        path: PathBuf,
        /// Parser diagnostic with the position.
        #[source]
        source: json::SyntaxError,
    },
    /// It has no `name`.
    #[error("package.json has no name")]
    NoName(PathBuf),
}

/// A color theme an extension contributes (`contributes.themes`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeContribution {
    /// Its name in the theme list (`label`, or `id`).
    pub label: String,
    /// VS Code's `uiTheme`: `vs` (light), `vs-dark`, `hc-black`, `hc-light`.
    pub ui_theme: String,
    /// The theme file (absolute).
    pub path: PathBuf,
}

impl ThemeContribution {
    /// Whether the theme is a light one (`vs`, `hc-light`).
    pub fn is_light(&self) -> bool {
        matches!(self.ui_theme.as_str(), "vs" | "hc-light")
    }
}

/// A file icon theme an extension contributes (`contributes.iconThemes`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconThemeContribution {
    /// Its id: what `workbench.iconTheme` holds.
    pub id: String,
    /// Its name in the list.
    pub label: String,
    /// The icon theme file (absolute).
    pub path: PathBuf,
}

/// Snippets an extension contributes (`contributes.snippets`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetContribution {
    /// The language they are for (a VS Code language id); `None`: every
    /// language the snippets' own `scope` names.
    pub language: Option<String>,
    /// The snippets file (absolute).
    pub path: PathBuf,
}

/// A language an extension contributes or extends (`contributes.languages`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LanguageContribution {
    /// Its VS Code id (`rust`, `vue`).
    pub id: String,
    /// File extensions, with their dot (`.vue`).
    pub extensions: Vec<String>,
    /// Whole file names (`Dockerfile`).
    pub filenames: Vec<String>,
    /// Names people call it (the first is its display name).
    pub aliases: Vec<String>,
    /// Its `language-configuration.json` (absolute), if it has one.
    pub configuration: Option<PathBuf>,
}

/// An extension's `package.json`, as far as Glint reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// `publisher.name`, in lower case: how VS Code and Open VSX name it.
    pub id: String,
    /// Its publisher (Open VSX: namespace), as written.
    pub publisher: String,
    /// Its name, as written.
    pub name: String,
    /// Its version.
    pub version: String,
    /// Its display name (`displayName`, else `name`).
    pub display_name: String,
    /// One line about it.
    pub description: String,
    /// Marketplace categories (`Themes`, `Snippets`, …).
    pub categories: Vec<String>,
    /// It carries code (`main` or `browser`): Glint runs none of it, and
    /// takes only what the extension declares.
    pub has_code: bool,
    /// Color themes.
    pub themes: Vec<ThemeContribution>,
    /// File icon themes.
    pub icon_themes: Vec<IconThemeContribution>,
    /// Snippets.
    pub snippets: Vec<SnippetContribution>,
    /// Languages.
    pub languages: Vec<LanguageContribution>,
}

impl Manifest {
    /// Reads the extension in `dir` (its `package.json`, and the default
    /// `package.nls.json` for `%key%` strings).
    pub fn read(dir: &Path) -> Result<Self, Error> {
        let path = dir.join("package.json");
        let package =
            std::fs::read_to_string(&path).map_err(|source| Error::Read { path, source })?;
        let nls = std::fs::read_to_string(dir.join("package.nls.json")).ok();
        Self::parse(dir, &package, nls.as_deref())
    }

    /// The manifest of an extension in `dir` from its `package.json` text and
    /// its `package.nls.json` text.
    pub fn parse(dir: &Path, package: &str, nls: Option<&str>) -> Result<Self, Error> {
        let value = json::parse(package).map_err(|source| Error::Syntax {
            path: dir.join("package.json"),
            source,
        })?;
        let strings = nls
            .and_then(|text| json::parse(text).ok())
            .map(nls_strings)
            .unwrap_or_default();
        let text = |value: Option<&Value>| -> String {
            let raw = value.and_then(Value::as_str).unwrap_or_default();
            localized(raw, &strings)
        };
        let publisher = json::string(&value, "publisher")
            .unwrap_or_default()
            .to_string();
        let name = json::string(&value, "name")
            .ok_or_else(|| Error::NoName(dir.join("package.json")))?
            .to_string();
        let id = if publisher.is_empty() {
            name.to_lowercase()
        } else {
            format!("{publisher}.{name}").to_lowercase()
        };
        let display_name = match text(value.get("displayName")) {
            shown if !shown.trim().is_empty() => shown,
            _ => name.clone(),
        };
        let file = |relative: &str| dir.join(relative.trim_start_matches("./"));
        let contributes = value.get("contributes").cloned().unwrap_or(Value::Null);
        let list = |key: &str| {
            contributes
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let themes = list("themes")
            .iter()
            .filter_map(|theme| {
                let path = json::string(theme, "path")?;
                let label = match text(theme.get("label")) {
                    label if !label.is_empty() => label,
                    _ => json::string(theme, "id")?.to_string(),
                };
                Some(ThemeContribution {
                    label,
                    ui_theme: json::string(theme, "uiTheme")
                        .unwrap_or("vs-dark")
                        .to_string(),
                    path: file(path),
                })
            })
            .collect();
        let icon_themes = list("iconThemes")
            .iter()
            .filter_map(|theme| {
                let id = json::string(theme, "id")?.to_string();
                let path = json::string(theme, "path")?;
                let label = match text(theme.get("label")) {
                    label if !label.is_empty() => label,
                    _ => id.clone(),
                };
                Some(IconThemeContribution {
                    id,
                    label,
                    path: file(path),
                })
            })
            .collect();
        let snippets = list("snippets")
            .iter()
            .filter_map(|snippet| {
                Some(SnippetContribution {
                    language: json::string(snippet, "language").map(str::to_string),
                    path: file(json::string(snippet, "path")?),
                })
            })
            .collect();
        let strings_of = |value: &Value, key: &str| -> Vec<String> {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let languages = list("languages")
            .iter()
            .filter_map(|language| {
                Some(LanguageContribution {
                    id: json::string(language, "id")?.to_string(),
                    extensions: strings_of(language, "extensions"),
                    filenames: strings_of(language, "filenames"),
                    aliases: strings_of(language, "aliases"),
                    configuration: json::string(language, "configuration").map(file),
                })
            })
            .collect();
        Ok(Self {
            id,
            publisher,
            version: json::string(&value, "version")
                .unwrap_or("0.0.0")
                .to_string(),
            display_name,
            description: text(value.get("description")),
            categories: strings_of(&value, "categories"),
            has_code: value.get("main").is_some() || value.get("browser").is_some(),
            name,
            themes,
            icon_themes,
            snippets,
            languages,
        })
    }
}

/// The strings of a `package.nls.json`: a value is a string, or
/// `{ "message": …, "comment": … }`.
fn nls_strings(value: Value) -> HashMap<String, String> {
    let Value::Object(map) = value else {
        return HashMap::new();
    };
    map.into_iter()
        .filter_map(|(key, value)| {
            let message = match value {
                Value::String(text) => text,
                Value::Object(entry) => entry.get("message")?.as_str()?.to_string(),
                _ => return None,
            };
            Some((key, message))
        })
        .collect()
}

/// `raw`, or the string it names when it is `%key%`.
fn localized(raw: &str, strings: &HashMap<String, String>) -> String {
    match raw
        .strip_prefix('%')
        .and_then(|rest| rest.strip_suffix('%'))
    {
        Some(key) => strings.get(key).cloned().unwrap_or_else(|| raw.to_string()),
        None => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_bad_are_different_errors() {
        let dir = crate::test_support::TempDir::new("missing-manifest");
        let missing = dir.path().join("missing");
        match Manifest::read(&missing) {
            Err(Error::Read { path, source }) => {
                assert_eq!(path, missing.join("package.json"));
                assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            }
            other => panic!("a missing manifest: {other:?}"),
        }
        assert!(matches!(
            Manifest::parse(Path::new(""), "{ \"name\": ", None),
            Err(Error::Syntax { .. })
        ));
        assert!(matches!(
            Manifest::parse(Path::new(""), "{}", None),
            Err(Error::NoName(_))
        ));
    }

    const PACKAGE: &str = r#"{
      "name": "theme-dracula", "publisher": "dracula-theme", "version": "2.25.1",
      "displayName": "%displayName%", "description": "Official Dracula Theme.",
      "categories": ["Themes"],
      "contributes": {
        "themes": [
          { "label": "Dracula Theme", "uiTheme": "vs-dark", "path": "./theme/dracula.json" },
          { "id": "Dracula Soft", "uiTheme": "vs-dark", "path": "./theme/dracula-soft.json" },
          { "label": "broken, no path" }
        ],
        "iconThemes": [{ "id": "dracula-icons", "label": "Dracula Icons", "path": "icons.json" }],
        "snippets": [{ "language": "rust", "path": "./snippets/rust.json" }],
        "languages": [{ "id": "vue", "extensions": [".vue"], "aliases": ["Vue"], "configuration": "./language-configuration.json" }]
      }
    }"#;

    #[test]
    fn a_manifest_names_its_contributions_with_their_files() {
        let dir = Path::new("/ext/dracula");
        let manifest = Manifest::parse(
            dir,
            PACKAGE,
            Some(r#"{ "displayName": { "message": "Dracula Official", "comment": ["x"] } }"#),
        )
        .unwrap();
        assert_eq!(manifest.id, "dracula-theme.theme-dracula");
        assert_eq!(manifest.display_name, "Dracula Official");
        assert_eq!(manifest.version, "2.25.1");
        assert!(!manifest.has_code);
        assert_eq!(manifest.themes.len(), 2);
        assert_eq!(manifest.themes[0].label, "Dracula Theme");
        assert_eq!(
            manifest.themes[0].path,
            Path::new("/ext/dracula/theme/dracula.json")
        );
        assert_eq!(
            manifest.themes[1].label, "Dracula Soft",
            "the id when there is no label"
        );
        assert!(!manifest.themes[0].is_light());
        assert_eq!(manifest.icon_themes[0].id, "dracula-icons");
        assert_eq!(
            manifest.icon_themes[0].path,
            Path::new("/ext/dracula/icons.json")
        );
        assert_eq!(manifest.snippets[0].language.as_deref(), Some("rust"));
        assert_eq!(manifest.languages[0].extensions, [".vue"]);
        assert_eq!(
            manifest.languages[0].configuration.as_deref(),
            Some(Path::new("/ext/dracula/language-configuration.json"))
        );

        // An extension of code only, with a string its package.nls.json does not have.
        let manifest = Manifest::parse(
            dir,
            r#"{ "name": "Python", "publisher": "ms-python", "main": "./out/extension.js",
                 "displayName": "%missing%" }"#,
            None,
        )
        .unwrap();
        assert_eq!(manifest.id, "ms-python.python");
        assert!(manifest.has_code);
        assert_eq!(manifest.display_name, "%missing%");
    }
}
