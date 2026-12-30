//! Where extensions are installed: Glint's own folder, and the folders of the
//! VS Code-family editors on this machine.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::manifest::Manifest;

/// Where an extension was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// Installed in Glint (`<config>/extensions`).
    Glint,
    /// VS Code (`~/.vscode/extensions`).
    VsCode,
    /// VS Code Insiders.
    VsCodeInsiders,
    /// Cursor.
    Cursor,
    /// VSCodium.
    VsCodium,
    /// Windsurf.
    Windsurf,
    /// A Glint extension, in Glint's data folder.
    GlintExtension,
}

impl Source {
    /// The editor's name, as it writes it.
    pub fn label(self) -> &'static str {
        match self {
            Source::Glint => "Glint",
            Source::VsCode => "VS Code",
            Source::VsCodeInsiders => "VS Code Insiders",
            Source::Cursor => "Cursor",
            Source::VsCodium => "VSCodium",
            Source::Windsurf => "Windsurf",
            Source::GlintExtension => "Glint Extensions",
        }
    }
}

/// An extension installed somewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
    /// What it declares.
    pub manifest: Manifest,
    /// Its folder.
    pub dir: PathBuf,
    /// Where it was found.
    pub source: Source,
}

/// The extension folders of the VS Code-family editors under `home`: the
/// same on every system (`~/.vscode/extensions`, `%USERPROFILE%\.cursor\extensions`).
pub fn other_editors(home: &Path) -> Vec<(Source, PathBuf)> {
    [
        (Source::VsCode, ".vscode"),
        (Source::VsCodeInsiders, ".vscode-insiders"),
        (Source::Cursor, ".cursor"),
        (Source::VsCodium, ".vscode-oss"),
        (Source::Windsurf, ".windsurf"),
    ]
    .into_iter()
    .map(|(source, dir)| (source, home.join(dir).join("extensions")))
    .filter(|(_, dir)| dir.is_dir())
    .collect()
}

/// The extensions in Glint's folder (`glint`) and in `others`: each extension
/// once. Glint's own copy wins; else the newest version. A folder the editor
/// marked obsolete (removed, not yet deleted) and a folder without a readable
/// `package.json` are skipped.
pub fn scan(glint: Option<&Path>, others: &[(Source, PathBuf)]) -> Vec<Extension> {
    let mut found: HashMap<String, Extension> = HashMap::new();
    let folders = glint
        .map(|dir| (Source::Glint, dir.to_path_buf()))
        .into_iter()
        .chain(others.iter().cloned());
    for (source, root) in folders {
        let obsolete = obsolete(&root);
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| !name.starts_with('.') && !obsolete.contains(name))
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            let manifest = match Manifest::read(&dir) {
                Ok(manifest) => manifest,
                Err(error) => {
                    log::debug!("extension {}: {error}", dir.display());
                    continue;
                }
            };
            let extension = Extension {
                manifest,
                dir,
                source,
            };
            match found.get(&extension.manifest.id) {
                Some(kept) if !replaces(&extension, kept) => {}
                _ => {
                    found.insert(extension.manifest.id.clone(), extension);
                }
            }
        }
    }
    let mut all: Vec<Extension> = found.into_values().collect();
    all.sort_by(|a, b| {
        a.manifest
            .display_name
            .to_lowercase()
            .cmp(&b.manifest.display_name.to_lowercase())
            .then_with(|| a.manifest.id.cmp(&b.manifest.id))
    });
    all
}

/// Glint's own extensions as the pickers list them beside VS Code's: each in `listed` that reads
/// and that `disabled` does not name, with its color themes, file icon themes and snippets under
/// its name. In `listed`'s order (install order).
pub fn glint_extensions(
    listed: &[crate::glint::Listed],
    disabled: &dyn Fn(&str) -> bool,
) -> Vec<Extension> {
    listed
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .filter(|installed| !disabled(&installed.manifest.id))
        .map(|installed| {
            let glint = &installed.manifest;
            Extension {
                manifest: Manifest {
                    id: glint.id.clone(),
                    publisher: glint.publisher.clone(),
                    name: glint.id.clone(),
                    version: glint.version.clone(),
                    display_name: glint.name.clone(),
                    description: glint.description.clone(),
                    categories: Vec::new(),
                    has_code: false,
                    themes: glint.themes.clone(),
                    icon_themes: glint.icon_themes.clone(),
                    snippets: glint.snippets.clone(),
                    languages: Vec::new(),
                },
                dir: installed.dir.clone(),
                source: Source::GlintExtension,
            }
        })
        .collect()
}

/// Every extension whose themes, icon themes and snippets Glint offers:
/// Glint's own extensions first ([`glint_extensions`]), then the VS Code
/// extensions [`scan`] finds.
pub fn scan_with_glint(
    listed: &[crate::glint::Listed],
    disabled: &dyn Fn(&str) -> bool,
    glint: Option<&Path>,
    others: &[(Source, PathBuf)],
) -> Vec<Extension> {
    let mut all = glint_extensions(listed, disabled);
    all.extend(scan(glint, others));
    all
}

/// Whether `new` should be kept instead of `kept` (same id).
fn replaces(new: &Extension, kept: &Extension) -> bool {
    if kept.source == Source::Glint && new.source != Source::Glint {
        return false;
    }
    if new.source == Source::Glint && kept.source != Source::Glint {
        return true;
    }
    version_key(&new.manifest.version) > version_key(&kept.manifest.version)
}

fn version_key(version: &str) -> (semver::Version, String) {
    (
        semver::Version::parse(version).unwrap_or(semver::Version::new(0, 0, 0)),
        version.to_string(),
    )
}

/// The folders an editor marked obsolete (`.obsolete`: `{ "folder": true }`).
fn obsolete(root: &Path) -> std::collections::HashSet<String> {
    std::fs::read_to_string(root.join(".obsolete"))
        .ok()
        .and_then(|text| crate::json::parse(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .map(|map| {
            map.into_iter()
                .filter(|(_, marked)| marked.as_bool() == Some(true))
                .map(|(name, _)| name)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn package(dir: &TempDir, folder: &str, publisher: &str, name: &str, version: &str) {
        dir.write(
            &format!("{folder}/package.json"),
            &format!(
                r#"{{ "name": "{name}", "publisher": "{publisher}", "version": "{version}", "displayName": "{name}" }}"#
            ),
        );
    }

    #[test]
    fn each_extension_once_glints_own_first_then_the_newest() {
        let glint = TempDir::new("sources-glint");
        let cursor = TempDir::new("sources-cursor");
        let vscode = TempDir::new("sources-vscode");
        package(&glint, "a.one-1.0.0", "a", "one", "1.0.0");
        package(&cursor, "a.one-9.0.0", "a", "one", "9.0.0");
        package(&cursor, "b.two-1.2.0", "b", "two", "1.2.0");
        package(&vscode, "b.two-1.10.0", "B", "Two", "1.10.0");
        package(&vscode, "c.gone-1.0.0", "c", "gone", "1.0.0");
        vscode.write(".obsolete", r#"{ "c.gone-1.0.0": true }"#);
        vscode.write("broken/package.json", "{ not json");
        let others = vec![
            (Source::Cursor, cursor.path().to_path_buf()),
            (Source::VsCode, vscode.path().to_path_buf()),
        ];
        let all = scan(Some(glint.path()), &others);
        let brief: Vec<(&str, &str, Source)> = all
            .iter()
            .map(|e| {
                (
                    e.manifest.id.as_str(),
                    e.manifest.version.as_str(),
                    e.source,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                ("a.one", "1.0.0", Source::Glint),
                // 1.10.0 is newer than 1.2.0 (not by the letters).
                ("b.two", "1.10.0", Source::VsCode),
            ]
        );
    }

    /// A Glint extension's color theme, icon theme and snippets are listed beside VS Code
    /// extensions', under its name; a disabled one and a broken one give nothing.
    #[test]
    fn glint_extensions_are_scanned() {
        use crate::glint::{installed, test_host};
        let data = TempDir::new("sources-glint-extensions");
        let vscode = TempDir::new("sources-glint-extensions-vscode");
        package(&vscode, "a.theme-1.0.0", "a", "theme", "1.0.0");
        let root = data.path().join("extensions");
        data.write(
            "author/glint-extension.json",
            r#"{ "id": "night", "name": "Night", "version": "1.0.0", "publisher": "me",
                 "description": "A dark theme.", "license": "MIT",
                 "repository": "https://example.com/night", "glint": ">=0.5.0",
                 "contributes": {
                   "themes": [{ "label": "Night", "uiTheme": "vs-dark", "path": "themes/night.json" }],
                   "iconThemes": [{ "id": "night-icons", "label": "Night Icons", "path": "icons.json" }],
                   "snippets": [{ "language": "rust", "path": "snippets/rust.json" }]
                 } }"#,
        );
        data.write(
            "broken/glint-extension.json",
            r#"{ "id": "broken", "name": "B", "version": "1.0.0", "publisher": "me",
                 "description": "B.", "license": "MIT", "repository": "https://example.com/b",
                 "glint": ">=0.5.0" }"#,
        );
        let host = test_host();
        installed::link_folder(&data.path().join("author"), &root, &host).expect("linked");
        installed::link_folder(&data.path().join("broken"), &root, &host).expect("linked");
        data.write("broken/glint-extension.json", "{ not json");
        let listed = installed::list(&root, &host);
        let others = vec![(Source::VsCode, vscode.path().to_path_buf())];
        let all = scan_with_glint(&listed, &|_| false, None, &others);
        let brief: Vec<(&str, &str, Source)> = all
            .iter()
            .map(|e| {
                (
                    e.manifest.id.as_str(),
                    e.manifest.display_name.as_str(),
                    e.source,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                ("night", "Night", Source::GlintExtension),
                ("a.theme", "theme", Source::VsCode),
            ]
        );
        let night = &all[0];
        let author = crate::glint::installed::without_verbatim(
            &std::fs::canonicalize(data.path().join("author")).expect("canonical"),
        );
        assert_eq!(night.dir, author);
        assert_eq!(night.manifest.themes[0].label, "Night");
        assert_eq!(
            night.manifest.themes[0].path,
            author.join("themes").join("night.json")
        );
        assert_eq!(night.manifest.icon_themes[0].id, "night-icons");
        assert_eq!(night.manifest.snippets[0].language.as_deref(), Some("rust"));
        assert_eq!(Source::GlintExtension.label(), "Glint Extensions");
        // Disabled: nothing of it.
        let all = scan_with_glint(&listed, &|id| id == "night", None, &others);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].manifest.id, "a.theme");
    }

    #[test]
    fn the_editors_folders_are_found_under_home() {
        let home = TempDir::new("sources-home");
        home.write(".cursor/extensions/x/package.json", "{}");
        home.write(".vscode/extensions/.obsolete", "{}");
        let found: Vec<Source> = other_editors(home.path())
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        assert_eq!(found, [Source::VsCode, Source::Cursor]);
    }
}
