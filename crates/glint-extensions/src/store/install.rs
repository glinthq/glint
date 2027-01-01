//! Installing an extension from the store: the version this Glint runs, its archive checked against
//! the index's size and SHA-256, its downloads for this system fetched and checked against the
//! checksums its manifest pins, then the archive put in place ([`crate::glint::install_archive`])
//! with the permission sentences it was accepted with. A stopped or failed install leaves nothing:
//! a first install removes its folder, an update what it fetched, and the version before stays.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::index::{Choice, Index};
use super::languages::LanguageNeed;
use crate::glint::download::{self, Cancel, Sources, System};
use crate::glint::installed::{self, Installed};
use crate::glint::manifest::Host;
use crate::tools::Expected;

/// How far an install is: bytes received of the archive and the downloads
/// together, and their total as the index gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// Bytes received so far.
    pub received: u64,
    /// What the install fetches in all.
    pub total: u64,
}

/// Why an install did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The extension is not in the store, or every version is withdrawn.
    Unavailable(String),
    /// Its newest version needs a newer Glint ("0.8.0", or empty).
    NeedsGlint(String),
    /// No build for this system (its name).
    NoBuild(String),
    /// The store did not answer, or not with the archive: why.
    Store(String),
    /// The archive did not match the index's size or SHA-256; it was
    /// deleted.
    Checksum,
    /// The archive's manifest is not the one the index publishes.
    Mismatch,
    /// A download failed: its name, version and why.
    Download {
        /// The download's name in the manifest.
        name: String,
        /// Its version.
        version: String,
        /// Why.
        error: download::Error,
    },
    /// The archive or its declared files failed installation.
    Archive(installed::Error),
    /// Putting it in place failed: why.
    Install(String),
    /// Stopped.
    Stopped,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unavailable(id) => write!(f, "{id} is not in the extension store"),
            Error::NeedsGlint(minimum) if minimum.is_empty() => f.write_str("Needs a newer Glint"),
            Error::NeedsGlint(minimum) => write!(f, "Needs Glint {minimum}"),
            Error::NoBuild(system) => write!(f, "No build for this system ({system})."),
            Error::Store(why) => f.write_str(why),
            Error::Checksum => f.write_str(
                "the archive did not match the store's published checksum and was deleted",
            ),
            Error::Mismatch => {
                f.write_str("the archive is not the extension the store lists, and was deleted")
            }
            Error::Download {
                name,
                version,
                error,
            } => write!(f, "{name} {version}: {error}"),
            Error::Archive(error) => error.fmt(f),
            Error::Install(why) => f.write_str(why),
            Error::Stopped => f.write_str("stopped"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Archive(error) => Some(error),
            Self::Download { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// Where an extension is installed, and for what.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    /// The extensions folder (`<data>/extensions`).
    pub root: &'a Path,
    /// This Glint.
    pub host: &'a Host,
    /// This system.
    pub system: System,
    /// Where downloads come from.
    pub sources: &'a Sources,
}

/// Installs the extension `id` from `index` into `place`: the newest version
/// its Glint runs that is not withdrawn. Its archive comes from the address
/// the index gives and must have the index's size and SHA-256; its downloads
/// come from the place's sources. `progress` hears how far it is; `cancel`
/// stops it.
pub fn install(
    index: &Index,
    id: &str,
    place: &Place<'_>,
    progress: &mut dyn FnMut(Progress),
    cancel: &Cancel,
) -> Result<Installed, Error> {
    install_for(index, id, place, progress, cancel, None)
}

/// Like [`install`], but only for an absent first-party language extension. Recheck the
/// exact signed index used for download after acquiring the extension's install lock.
pub fn install_language(
    index: &Index,
    id: &str,
    place: &Place<'_>,
    progress: &mut dyn FnMut(Progress),
    cancel: &Cancel,
    need: &LanguageNeed,
) -> Result<Installed, Error> {
    install_for(index, id, place, progress, cancel, Some(need))
}

fn install_for(
    index: &Index,
    id: &str,
    place: &Place<'_>,
    progress: &mut dyn FnMut(Progress),
    cancel: &Cancel,
    need: Option<&LanguageNeed>,
) -> Result<Installed, Error> {
    let Place {
        root,
        host,
        system,
        sources,
    } = *place;
    let turn = install_turn(&root.join(id));
    let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(request) = need
        && (index.automatic_language(request, host, system) != Some(id)
            || installed::records(root)
                .iter()
                .any(|record| record.id == id))
    {
        return Err(Error::Unavailable(id.to_owned()));
    }
    let (version, manifest) = match index.choose(id, host, system) {
        Choice::Install { version, manifest } => (version, manifest),
        Choice::NeedsGlint(minimum) => return Err(Error::NeedsGlint(minimum)),
        Choice::NoBuild(system) => return Err(Error::NoBuild(system)),
        Choice::Unavailable => return Err(Error::Unavailable(id.to_string())),
    };
    let total = version.size_on(system);
    progress(Progress { received: 0, total });

    let expected = hex(&version.archive.sha256)
        .map(Expected::Sha256)
        .ok_or(Error::Checksum)?;
    let first = !installed::records(root).iter().any(|r| r.id == manifest.id);
    // The store counts new installs, and learns nothing else.
    let url = format!(
        "{}{}reason={}",
        version.archive.url,
        if version.archive.url.contains('?') {
            '&'
        } else {
            '?'
        },
        if first { "install" } else { "update" }
    );
    let archive = crate::tools::fetch(
        &url,
        Some(version.archive.size),
        &expected,
        &mut |step| {
            progress(Progress {
                received: step.received.min(version.archive.size),
                total,
            })
        },
        cancel,
    )
    .map_err(|error| match error {
        crate::tools::Error::Stopped => Error::Stopped,
        crate::tools::Error::Checksum => Error::Checksum,
        crate::tools::Error::Source(why) | crate::tools::Error::Failed(why) => Error::Store(why),
        crate::tools::Error::NoChecksum => Error::Checksum,
    })?;
    if archive.len() as u64 != version.archive.size {
        return Err(Error::Checksum);
    }
    // The archive carries the manifest the index publishes, so the sentences
    // the person read are the ones it gets.
    let text = installed::manifest_in(&archive).map_err(|_| Error::Mismatch)?;
    if crate::json::parse(&text).ok().as_ref() != Some(&version.value) {
        return Err(Error::Mismatch);
    }

    let home = root.join(&manifest.id);
    let downloads = home.join(installed::DOWNLOADS);
    let mut fetched_now: Vec<PathBuf> = Vec::new();
    let result = (|| {
        let mut done = version.archive.size;
        for item in &manifest.downloads {
            if cancel.is_stopped() {
                return Err(Error::Stopped);
            }
            let dir = downloads.join(&item.name).join(item.version());
            let there = dir.exists();
            let expected_size = version.download_size(&item.name, system);
            let base = done;
            let fetched = download::fetch(
                item,
                system,
                &downloads,
                sources,
                &mut |step| {
                    progress(Progress {
                        received: base + step.received,
                        total,
                    })
                },
                cancel,
            )
            .map_err(|error| match error {
                download::Error::Stopped => Error::Stopped,
                error => Error::Download {
                    name: item.name.clone(),
                    version: item.version().to_string(),
                    error,
                },
            })?;
            if !there {
                fetched_now.push(fetched.dir);
            }
            done = base + expected_size.unwrap_or(0);
        }
        if cancel.is_stopped() {
            return Err(Error::Stopped);
        }
        installed::install_archive_checked(&archive, root, host, need.is_some())
            .map_err(Error::Archive)
    })();
    if result.is_err() {
        if first && !installed::records(root).iter().any(|r| r.id == manifest.id) {
            if let Err(error) = std::fs::remove_dir_all(&home)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", home);
            }
        } else {
            for dir in fetched_now {
                if let Err(error) = std::fs::remove_dir_all(&dir)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("could not remove {:?}: {error}", dir);
                }
            }
        }
    } else {
        progress(Progress {
            received: total,
            total,
        });
    }
    result
}

/// The turn of the installs of one extension in one folder: a second one
/// (Install pressed again right after Stop) waits until the first has ended
/// and removed what it left, so neither removes the other's files.
fn install_turn(home: &Path) -> Arc<Mutex<()>> {
    static TURNS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    TURNS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(home.to_path_buf())
        .or_default()
        .clone()
}

/// Removes the store's copy of `id` from `root` (a withdrawn version), in its turn with the
/// installs of `id`: an Install pressed meanwhile waits until it is gone. What a running server
/// still holds (Windows) is tried again for three seconds; what is left then goes at the next
/// start.
pub fn remove_withdrawn(root: &Path, id: &str) -> Result<installed::Uninstalled, installed::Error> {
    let turn = install_turn(&root.join(id));
    let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
    let mut removed = installed::uninstall_store(id, root)?;
    for _ in 0..12 {
        if removed.left.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        removed
            .left
            .retain(|left| std::fs::remove_dir_all(left).is_err() && left.exists());
    }
    Ok(removed)
}

/// `text` as bytes, from lower-case hex.
fn hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::stand_in::StoreStandIn;
    use super::*;
    use crate::glint::stand_in::GlintStandIn;
    use crate::glint::test_host;
    use crate::test_support::TempDir;
    use crate::tools::Arch;
    use crate::tools::stand_in::Checksum;
    use glint_platform::Platform;

    fn system() -> System {
        System::new(Platform::Mac, Arch::Aarch64)
    }

    fn manifest(version: &str, integrity: &str) -> String {
        format!(
            r#"{{ "id": "notes", "name": "Notes", "version": "{version}", "publisher": "me",
               "description": "Notes.", "license": "MIT", "repository": "https://github.com/me/notes",
               "glint": ">=0.5.0",
               "contributes": {{ "languageServers": [{{ "id": "notes-ls", "name": "Notes", "languages": ["markdown"],
                 "download": {{ "from": "ls", "args": ["--stdio"] }} }}] }},
               "downloads": {{ "ls": {{ "npm": "notes-ls-{{npm-os}}-{{npm-cpu}}", "version": "1.2.0", "program": "bin/notes-ls",
                 "integrity": {{ "macos-aarch64": "{integrity}" }} }} }} }}"#
        )
    }

    #[test]
    fn grammar_install_keeps_the_file_error_through_the_store() {
        let store = StoreStandIn::start().unwrap();
        let manifest=br#"{"id":"sample","name":"Sample","version":"1.0.0","publisher":"glint",
            "description":"Test language.","license":"MIT","repository":"https://github.com/glinthq/extensions",
            "glint":">=0.5.0","contributes":{"grammars":[{"language":"demo","label":"Demo","path":"missing.json","scopeName":"source.demo","extensions":[".demo"]}]}}"#;
        store
            .publish(&[("glint-extension.json", manifest)])
            .unwrap();
        let tmp = TempDir::new("grammar-store-error");
        let registry = GlintStandIn::start().unwrap();
        let error = install_language(
            &store.fresh_index(),
            "sample",
            &Place {
                root: tmp.path(),
                host: &test_host(),
                system: system(),
                sources: &registry.sources(),
            },
            &mut |_| {},
            &Cancel::default(),
            &LanguageNeed::Grammar("a.demo".into()),
        )
        .expect_err("missing grammar");
        assert!(error.to_string().contains("missing.json"), "{error}");
        let mut cause = std::error::Error::source(&error);
        while let Some(e) = cause {
            if e.is::<std::io::Error>() {
                return;
            }
            cause = e.source();
        }
        panic!("error lost its filesystem cause");
    }

    /// The store's install: archive checked, unpacked, downloads fetched,
    /// permissions recorded.
    #[test]
    fn installs_with_its_downloads() {
        let registry = GlintStandIn::start().expect("npm");
        let integrity = registry
            .publish_npm(
                "notes-ls-darwin-arm64",
                "1.2.0",
                &[("bin/notes-ls", b"#!/bin/sh\n".as_slice())],
                Checksum::Right,
            )
            .expect("published");
        let store = StoreStandIn::start().expect("store");
        store
            .publish(&[(
                "glint-extension.json",
                manifest("1.0.0", &integrity).as_bytes(),
            )])
            .expect("published");
        let root = TempDir::new("store-install");
        let index = store.fresh_index();
        let mut heard = Vec::new();
        let sources = registry.sources();
        let host = test_host();
        let place = Place {
            root: root.path(),
            host: &host,
            system: system(),
            sources: &sources,
        };
        let installed = install(
            &index,
            "notes",
            &place,
            &mut |p| heard.push(p),
            &Cancel::default(),
        )
        .expect("installed");
        assert_eq!(installed.manifest.version, "1.0.0");
        assert!(
            root.path()
                .join("notes")
                .join("1.0.0")
                .join("glint-extension.json")
                .is_file()
        );
        assert!(
            root.path()
                .join("notes")
                .join("downloads")
                .join("ls")
                .join("1.2.0")
                .join("bin")
                .join("notes-ls")
                .is_file()
        );
        let record = installed::records(root.path());
        assert_eq!(record.len(), 1);
        assert!(
            record[0]
                .accepted
                .iter()
                .any(|identity| identity.contains("notes-ls")),
            "{:?}",
            record[0].accepted
        );
        assert!(heard.last().is_some_and(|p| p.received == p.total));
    }

    /// Install pressed again right after Stop: the
    /// second install waits for the first to end and clean up, and has every
    /// download in place.
    #[test]
    fn an_install_after_a_stop_keeps_its_files() {
        let registry = GlintStandIn::start().expect("npm");
        let mut pins = Vec::new();
        for name in ["one-ls", "two-ls"] {
            let integrity = registry
                .publish_npm(
                    &format!("{name}-darwin-arm64"),
                    "1.0.0",
                    &[("bin/ls", vec![7u8; 200_000].as_slice())],
                    Checksum::Right,
                )
                .expect("published");
            pins.push((name, integrity));
        }
        let downloads: Vec<String> = pins
            .iter()
            .map(|(name, integrity)| {
                format!(
                    r#""{name}": {{ "npm": "{name}-{{npm-os}}-{{npm-cpu}}", "version": "1.0.0", "program": "bin/ls",
                        "integrity": {{ "macos-aarch64": "{integrity}" }} }}"#
                )
            })
            .collect();
        let text = format!(
            r#"{{ "id": "pair", "name": "Pair", "version": "1.0.0", "publisher": "me", "description": "Two downloads.",
               "license": "MIT", "repository": "https://github.com/me/pair", "glint": ">=0.5.0",
               "downloads": {{ {} }} }}"#,
            downloads.join(", ")
        );
        let store = StoreStandIn::start().expect("store");
        store
            .publish(&[("glint-extension.json", text.as_bytes())])
            .expect("published");
        let index = store.fresh_index();
        let root = TempDir::new("store-install-after-stop");
        let sources = registry.sources();
        let host = test_host();
        let place = Place {
            root: root.path(),
            host: &host,
            system: system(),
            sources: &sources,
        };
        registry.hold_downloads();
        let first_cancel = Cancel::default();
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| install(&index, "pair", &place, &mut |_| {}, &first_cancel));
            // The first is under way (held half-way through a download):
            // Stop, then Install again.
            let deadline = std::time::Instant::now() + glint_platform::timing::HANG_GUARD;
            while !registry.requests().iter().any(|r| r.contains("one-ls")) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the first install never started"
                );
                std::thread::yield_now();
            }
            first_cancel.stop();
            let second =
                scope.spawn(|| install(&index, "pair", &place, &mut |_| {}, &Cancel::default()));
            registry.release();
            (first.join().expect("first"), second.join().expect("second"))
        });
        assert_eq!(first.err(), Some(Error::Stopped));
        second.expect("the second install");
        for name in ["one-ls", "two-ls"] {
            assert!(
                root.path()
                    .join("pair")
                    .join("downloads")
                    .join(name)
                    .join("1.0.0")
                    .join("bin")
                    .join("ls")
                    .is_file(),
                "{name} is in place"
            );
        }
    }

    /// A download that does not match its pinned checksum, an archive with other bytes than the
    /// index lists or with another manifest in it, and a stop each leave nothing.
    #[test]
    fn a_mismatch_or_a_stop_leaves_nothing() {
        let registry = GlintStandIn::start().expect("npm");
        let wrong = registry
            .publish_npm(
                "notes-ls-darwin-arm64",
                "1.2.0",
                &[("bin/notes-ls", b"#!/bin/sh\n".as_slice())],
                Checksum::Wrong,
            )
            .expect("published");
        let store = StoreStandIn::start().expect("store");
        store
            .publish(&[("glint-extension.json", manifest("1.0.0", &wrong).as_bytes())])
            .expect("published");
        let root = TempDir::new("store-install-mismatch");
        let index = store.fresh_index();
        let sources = registry.sources();
        let host = test_host();
        let place = Place {
            root: root.path(),
            host: &host,
            system: system(),
            sources: &sources,
        };
        let gone = |error: Option<Error>| {
            assert!(!root.path().join("notes").exists(), "after {error:?}");
            error
        };
        let run = |index: &Index, cancel: &Cancel| {
            gone(install(index, "notes", &place, &mut |_| {}, cancel).err())
        };
        assert!(matches!(
            run(&index, &Cancel::default()),
            Some(Error::Download {
                error: download::Error::Checksum,
                ..
            })
        ));

        store.serve_other_archive("notes", "1.0.0", b"other bytes".to_vec());
        assert_eq!(run(&index, &Cancel::default()), Some(Error::Checksum));

        // The bytes the index lists, with another manifest than the person was shown.
        let other = super::super::publish::archive_of(&[(
            "glint-extension.json".into(),
            manifest("1.0.1", &wrong).into_bytes(),
            false,
        )])
        .expect("archive");
        let mut listed = index.clone();
        let archive = &mut listed.extensions[0].versions[0].archive;
        archive.size = other.len() as u64;
        archive.sha256 = super::super::publish::sha256_hex(&other);
        store.serve_other_archive("notes", "1.0.0", other);
        assert_eq!(run(&listed, &Cancel::default()), Some(Error::Mismatch));

        let cancel = Cancel::default();
        cancel.stop();
        assert_eq!(run(&index, &cancel), Some(Error::Stopped));
        assert!(installed::records(root.path()).is_empty());
    }
}
