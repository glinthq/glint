//! The tools Glint 0.5 and 0.6 installed (`<data>/tools/<tool>/`), made into Glint's extensions.
//!
//! At the first start of a Glint that has them, each such tool becomes the installed extension of
//! its id: the registry's manifest at the program's own version, recorded as from the store and as
//! an earlier Glint's, with the permissions that manifest asks for (the person chose that tool from
//! that source). Its program stays where it is, so it works with no network. A record so marked
//! counts as older than any version in the store, and the store's version, once installed, takes
//! its place: then, as when the person uninstalls it, `<data>/tools/<tool>/` is removed.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::Tool;
use super::fetch::{clean_relative, is_plain_name};
use crate::glint::installed::{self, Origin};
use crate::glint::manifest::{FILE, Host, Manifest};

/// The note in a tool's folder of the version installed and its program
/// (relative to the tool's folder, `/`-separated), as Glint 0.5 and 0.6
/// wrote it.
const NOTE: &str = "installed.json";

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{path}: {1}", path = .0.display())]
    Write(PathBuf, #[source] std::io::Error),
    #[error("{0}")]
    Parse(#[from] crate::json::SyntaxError),
    #[error("the registry's manifest has no downloads")]
    NoDownloads,
    #[error("{0}")]
    Encode(#[from] serde_json::Error),
    #[error("{0}")]
    Manifest(#[from] crate::glint::manifest::ReadError),
    #[error("{0}")]
    Install(#[from] installed::Error),
}

/// `tool`'s manifest as the registry publishes it.
fn registry_manifest(tool: Tool) -> &'static str {
    match tool {
        Tool::Prettier => include_str!(
            "../../../../infra/extensions-registry/glint/prettier/glint-extension.json"
        ),
        Tool::Biome => {
            include_str!("../../../../infra/extensions-registry/glint/biome/glint-extension.json")
        }
        Tool::Ruff => {
            include_str!("../../../../infra/extensions-registry/glint/ruff/glint-extension.json")
        }
    }
}

/// The tools folder of an earlier Glint: beside the extensions folder, in
/// Glint's data folder.
fn folder_of(extensions: &Path) -> Option<PathBuf> {
    extensions.parent().map(|data| data.join("tools"))
}

/// What an earlier Glint installed of `tool` in `tools`: its version and its
/// program, when the note names one inside the tool's folder that is there.
fn found(tools: &Path, tool: Tool) -> Option<(String, PathBuf)> {
    let home = tools.join(tool.id());
    let text = std::fs::read_to_string(home.join(NOTE)).ok()?;
    let note: Value = serde_json::from_str(&text).ok()?;
    let version = note.get("version")?.as_str()?.to_string();
    let relative = clean_relative(note.get("program")?.as_str()?)?;
    if !is_plain_name(&version) || !relative.starts_with(&format!("{version}/")) {
        return None;
    }
    let program = relative.split('/').fold(home, |path, part| path.join(part));
    program.is_file().then_some((version, program))
}

/// The program of `tool` an earlier Glint installed, for the extensions in
/// `extensions`: what an extension recorded as that Glint's runs.
pub fn earlier_program(extensions: &Path, tool: Tool) -> Option<PathBuf> {
    found(&folder_of(extensions)?, tool).map(|(_, program)| program)
}

/// Makes each tool an earlier Glint installed the installed extension of its
/// id in `extensions`, and removes what is left of a tool whose extension has
/// the store's version by now. Returns the tools made extensions now. Reads
/// and writes files: not on the UI thread. A record that does not read (a
/// hand edit, a newer Glint's) is never written over.
pub fn migrate(extensions: &Path, host: &Host) -> Vec<Tool> {
    let mut adopted = Vec::new();
    let Some(tools) = folder_of(extensions).filter(|tools| tools.is_dir()) else {
        return adopted;
    };
    if !installed::record_reads(extensions) {
        return adopted;
    }
    for tool in Tool::ALL {
        let record = installed::records(extensions)
            .into_iter()
            .find(|record| record.id == tool.id() && record.origin == Origin::Store);
        match record {
            // The store's version took its place.
            Some(record) if !record.earlier => remove(extensions, tool),
            Some(_) => {}
            None => {
                let Some((version, _)) = found(&tools, tool) else {
                    continue;
                };
                match adopt(extensions, host, tool, &version) {
                    Ok(()) => adopted.push(tool),
                    Err(why) => log::warn!("{} {version} of an earlier Glint: {why}", tool.name()),
                }
            }
        }
    }
    // Only when nothing is left in it.
    if let Err(error) = std::fs::remove_dir(&tools)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", tools);
    }
    adopted
}

/// Writes the extension of `tool` at `version` into `extensions` and records
/// it as an earlier Glint's.
fn adopt(extensions: &Path, host: &Host, tool: Tool, version: &str) -> Result<(), Error> {
    let text = manifest_at(tool, version)?;
    let dir = extensions.join(tool.id()).join(version);
    std::fs::create_dir_all(&dir).map_err(|error| Error::Write(dir.clone(), error))?;
    let path = dir.join(FILE);
    std::fs::write(&path, text).map_err(|error| Error::Write(path, error))?;
    let manifest = Manifest::read(&dir, host)?;
    installed::adopt(extensions, &manifest, host).map_err(Error::Install)
}

/// The registry's manifest of `tool` with its version, and its download's,
/// set to `version`. Its checksums are the registry's pinned ones and are
/// never used: an earlier Glint's program is never fetched again.
fn manifest_at(tool: Tool, version: &str) -> Result<String, Error> {
    let mut value = crate::json::parse(registry_manifest(tool))?;
    value["version"] = version.into();
    let downloads = value
        .get_mut("downloads")
        .and_then(Value::as_object_mut)
        .ok_or(Error::NoDownloads)?;
    for download in downloads.values_mut() {
        let key = if download.get("npm").is_some() {
            "version"
        } else {
            "tag"
        };
        download[key] = version.into();
    }
    serde_json::to_string_pretty(&value).map_err(Error::Encode)
}

/// Removes what an earlier Glint installed of `tool` beside `extensions`, and
/// the tools folder when that was the last. The note goes first, so what
/// cannot be removed now (a program that still runs, on Windows) is not taken
/// for installed again.
pub(crate) fn remove(extensions: &Path, tool: Tool) {
    let Some(tools) = folder_of(extensions) else {
        return;
    };
    let home = tools.join(tool.id());
    if !home.is_dir() {
        return;
    }
    if let Err(error) = std::fs::remove_file(home.join(NOTE))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", home.join(NOTE));
    }
    if let Err(error) = std::fs::remove_dir_all(&home) {
        log::info!("{}: {error}", home.display());
    }
    if let Err(error) = std::fs::remove_dir(&tools)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", tools);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glint::download::System;
    use crate::glint::permissions::sentences;
    use crate::test_support::TempDir;

    /// This Glint, at the first version that reads `tools`.
    fn host() -> Host {
        Host::new(
            semver::Version::new(0, 7, 0),
            crate::store::publish::LANGUAGES
                .iter()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect(),
        )
    }

    /// A tool as Glint 0.5 and 0.6 left it.
    fn installed_earlier(data: &TempDir, tool: &str, version: &str, program: &str) -> PathBuf {
        data.write(
            &format!("tools/{tool}/{NOTE}"),
            &format!(r#"{{ "version": "{version}", "program": "{version}/{program}" }}"#),
        );
        data.write(&format!("tools/{tool}/{version}/{program}"), "#!/bin/sh\n");
        data.path()
            .join("tools")
            .join(tool)
            .join(version)
            .join(program)
    }

    /// Each tool of an earlier Glint becomes the installed extension of its id at the program's
    /// version, with the permissions the store's extension asks for, and its program stays where it
    /// was. Uninstalling it, or the store's version taking its place, removes what the earlier
    /// Glint installed.
    #[test]
    fn tools_of_an_earlier_glint_become_extensions() {
        let data = TempDir::new("tools-migrate");
        let root = data.path().join("extensions");
        let prettier = installed_earlier(&data, "prettier", "3.7.4", "bin/prettier.cjs");
        let ruff = installed_earlier(&data, "ruff", "0.12.0", "ruff");
        installed_earlier(&data, "biome", "2.2.0", "biome");
        data.write("tools/other/keep.txt", "not a tool of Glint's");
        let host = host();
        assert_eq!(
            migrate(&root, &host),
            vec![Tool::Prettier, Tool::Biome, Tool::Ruff]
        );
        assert_eq!(migrate(&root, &host), vec![], "once");
        assert_eq!(
            earlier_program(&root, Tool::Prettier),
            Some(prettier.clone())
        );
        assert!(prettier.is_file() && ruff.is_file(), "left where they are");
        let listed = installed::list(&root, &host);
        assert_eq!(listed.len(), 3);
        for listed in &listed {
            let record = &listed.record;
            assert_eq!(record.origin, Origin::Store);
            assert!(record.earlier, "{}", record.id);
            let extension = listed.extension.as_ref().expect("reads");
            assert!(extension.earlier);
            let tool = Tool::from_id(&record.id).expect("a tool");
            assert_eq!(extension.manifest.tools[0].tool, tool);
            // The permissions the store's extension asks for.
            let store = Manifest::parse(Path::new(""), registry_manifest(tool), &host)
                .expect("the registry's");
            let system = System::native().expect("a system");
            let identities: Vec<String> = sentences(&store, system, &host, &|_| None)
                .into_iter()
                .map(|sentence| sentence.identity)
                .collect();
            assert_eq!(record.accepted, identities, "{}", record.id);
        }
        let ruff_record = listed.iter().find(|l| l.record.id == "ruff").expect("ruff");
        assert_eq!(ruff_record.record.version, "0.12.0");
        assert_eq!(
            installed::records(&root)
                .iter()
                .filter(|record| record.earlier)
                .count(),
            3,
            "the mark is kept"
        );

        // Uninstalled: what the earlier Glint installed goes too, so the next
        // start does not bring it back.
        installed::uninstall("biome", &root).expect("uninstalled");
        assert!(!data.path().join("tools/biome").exists());
        assert_eq!(migrate(&root, &host), vec![]);
        assert!(installed::records(&root).iter().all(|r| r.id != "biome"));

        // The store's version installed: the same.
        let archive = crate::glint::stand_in::tar_gz(&[crate::glint::stand_in::Entry::File(
            FILE,
            registry_manifest(Tool::Ruff).as_bytes(),
        )])
        .expect("archive");
        installed::install_archive(&archive, &root, &host).expect("updated");
        assert!(!data.path().join("tools/ruff").exists());
        let record = installed::records(&root)
            .into_iter()
            .find(|record| record.id == "ruff")
            .expect("ruff");
        assert!(!record.earlier);
        // Only what is Glint's own goes; the folder stays while something is
        // in it.
        installed::uninstall("prettier", &root).expect("uninstalled");
        assert!(!data.path().join("tools/prettier").exists());
        assert!(data.path().join("tools/other/keep.txt").is_file());
    }

    /// A record that does not read is never written over, and a note that
    /// points outside its folder installs nothing.
    #[test]
    fn migration_takes_nothing_it_cannot_trust() {
        let data = TempDir::new("tools-migrate-broken");
        let root = data.path().join("extensions");
        installed_earlier(&data, "ruff", "0.12.0", "ruff");
        data.write("extensions/installed.json", "{ not json");
        assert_eq!(migrate(&root, &host()), vec![]);
        assert_eq!(
            std::fs::read_to_string(root.join("installed.json")).expect("kept"),
            "{ not json"
        );
        assert!(data.path().join("tools/ruff/0.12.0/ruff").is_file());

        std::fs::remove_file(root.join("installed.json")).expect("removed");
        data.write("outside", "x");
        data.write(
            &format!("tools/ruff/{NOTE}"),
            r#"{ "version": "0.12.0", "program": "0.12.0/../../../outside" }"#,
        );
        assert_eq!(migrate(&root, &host()), vec![]);
        assert!(installed::records(&root).is_empty());
    }
}
