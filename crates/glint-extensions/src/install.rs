//! Installing a `.vsix` into Glint's folder, and removing an extension.

use std::path::{Path, PathBuf};

use crate::manifest::{self, Manifest};
use crate::sources::{Extension, Source};
use crate::vsix;

/// Why an extension could not be installed or removed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The archive could not be read or unpacked.
    #[error("{0}")]
    Vsix(#[from] vsix::Error),
    /// The archive has no `extension/package.json`.
    #[error("the .vsix has no extension/package.json")]
    NoManifest,
    /// Its `package.json` is not UTF-8.
    #[error("package.json is not UTF-8")]
    NotUtf8(#[from] std::str::Utf8Error),
    /// Its `package.json` could not be read.
    #[error("{0}")]
    Manifest(#[from] manifest::Error),
    /// Its id and version do not make a folder name.
    #[error("{0}: not a folder name")]
    BadFolder(String),
    /// A folder could not be made or moved into place.
    #[error("{}: {source}", path.display())]
    Io {
        /// The folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// There is nothing of this id to remove.
    #[error("{0} is not installed in Glint")]
    NotInstalled(String),
}

/// Installs the `.vsix` `archive` into `glint` (Glint's extensions folder):
/// `<publisher>.<name>-<version>/`, replacing any other version of it.
pub fn install(archive: &[u8], glint: &Path) -> Result<Extension, Error> {
    let package = vsix::read_file(archive, "extension/package.json")?.ok_or(Error::NoManifest)?;
    let package = std::str::from_utf8(&package)?;
    let probe = Manifest::parse(Path::new(""), package, None)?;
    let folder = format!("{}-{}", probe.id, probe.version);
    if folder.contains(['/', '\\']) || folder.starts_with('.') {
        return Err(Error::BadFolder(folder));
    }
    std::fs::create_dir_all(glint).map_err(|source| Error::Io {
        path: glint.to_path_buf(),
        source,
    })?;
    let staging = glint.join(format!(".installing-{folder}-{}", std::process::id()));
    if let Err(error) = std::fs::remove_dir_all(&staging)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", staging);
    }
    if let Err(error) = vsix::unpack(archive, "extension/", &staging) {
        if let Err(error) = std::fs::remove_dir_all(&staging)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", staging);
        }
        return Err(error.into());
    }
    remove_versions(&probe.id, glint);
    let dir = glint.join(&folder);
    if let Err(error) = std::fs::remove_dir_all(&dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", dir);
    }
    std::fs::rename(&staging, &dir).map_err(|source| {
        if let Err(error) = std::fs::remove_dir_all(&staging)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", staging);
        }
        Error::Io {
            path: dir.clone(),
            source,
        }
    })?;
    let manifest = Manifest::read(&dir)?;
    Ok(Extension {
        manifest,
        dir,
        source: Source::Glint,
    })
}

/// Removes the extension `id` from `glint` (every version of it). Only
/// Glint's own copies: an extension of another editor stays there.
pub fn uninstall(id: &str, glint: &Path) -> Result<(), Error> {
    if remove_versions(&id.to_lowercase(), glint) == 0 {
        return Err(Error::NotInstalled(id.to_string()));
    }
    Ok(())
}

/// Removes the folders of `id` in `glint`; returns how many.
fn remove_versions(id: &str, glint: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(glint) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.filter_map(Result::ok) {
        let dir = entry.path();
        let named = dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| !name.starts_with('.'));
        if named
            && Manifest::read(&dir).is_ok_and(|manifest| manifest.id == id)
            && std::fs::remove_dir_all(&dir).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use crate::vsix::zip;

    /// The names in `dir`, sorted.
    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn package(version: &str) -> String {
        format!(
            r#"{{ "name": "theme-x", "publisher": "acme", "version": "{version}",
                 "contributes": {{ "themes": [{{ "label": "X", "uiTheme": "vs-dark", "path": "./themes/x.json" }}] }} }}"#
        )
    }

    /// Only what is under `extension/` lands in the extension's folder.
    #[test]
    fn a_vsix_installs_replaces_its_older_version_and_uninstalls() {
        let vsix = |version: &str| {
            zip(&[
                ("extension.vsixmanifest", b"<xml/>"),
                ("extension/package.json", package(version).as_bytes()),
                ("extension/themes/x.json", b"{ \"type\": \"dark\" }"),
            ])
        };
        let glint = TempDir::new("install");
        let first = install(&vsix("1.0.0"), glint.path()).unwrap();
        assert_eq!(first.manifest.id, "acme.theme-x");
        assert_eq!(first.dir, glint.path().join("acme.theme-x-1.0.0"));
        assert_eq!(listing(&first.dir), ["package.json", "themes"]);
        assert_eq!(
            std::fs::read_to_string(&first.manifest.themes[0].path).unwrap(),
            "{ \"type\": \"dark\" }"
        );
        let second = install(&vsix("1.1.0"), glint.path()).unwrap();
        assert!(second.dir.ends_with("acme.theme-x-1.1.0"));
        // The older version went, and no staging folder is left.
        assert_eq!(listing(glint.path()), ["acme.theme-x-1.1.0"]);
        uninstall("ACME.Theme-X", glint.path()).unwrap();
        assert!(listing(glint.path()).is_empty());
        let error = uninstall("acme.theme-x", glint.path()).unwrap_err();
        assert_eq!(error.to_string(), "acme.theme-x is not installed in Glint");
    }

    /// An archive that cannot be installed says why and leaves nothing, in Glint's folder and
    /// beside it.
    #[test]
    fn a_bad_vsix_installs_nothing() {
        let good = package("1.0.0");
        let with = |name: &str| zip(&[("extension/package.json", good.as_bytes()), (name, b"x")]);
        let of = |package: &[u8]| zip(&[("extension/package.json", package)]);
        for (archive, said) in [
            (b"just text".to_vec(), "not a .vsix (zip) file"),
            (
                zip(&[("extension/readme.md", b"#")]),
                "the .vsix has no extension/package.json",
            ),
            (of(b"{\xff"), "package.json is not UTF-8"),
            // A path that leads out: by `..`, from the root, with Windows' separators.
            (
                with("extension/../../escape.txt"),
                "extension/../../escape.txt: a path outside the extension",
            ),
            (
                with("extension//escape.txt"),
                "extension//escape.txt: a path outside the extension",
            ),
            (
                with("extension\\..\\escape.txt"),
                "extension/../escape.txt: a path outside the extension",
            ),
            // An id or a version that is a path.
            (
                of(package("1/../../escape").as_bytes()),
                "acme.theme-x-1/../../escape: not a folder name",
            ),
        ] {
            let dir = TempDir::new("install-bad");
            let glint = dir.path().join("extensions");
            std::fs::create_dir(&glint).unwrap();
            let error = install(&archive, &glint).unwrap_err();
            assert_eq!(error.to_string(), said);
            assert!(listing(&glint).is_empty(), "{said}: {:?}", listing(&glint));
            assert_eq!(listing(dir.path()), ["extensions"], "{said}");
            // Where the text stopped being UTF-8 is not lost.
            if let Error::NotUtf8(cause) = error {
                assert_eq!(cause.valid_up_to(), 1);
            }
        }
    }
}
