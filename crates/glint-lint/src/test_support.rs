//! A temporary folder for tests, with shell scripts that stand in for
//! linters (Unix only: the tests that run them are).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{Found, Linter};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A folder removed when dropped.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> Self {
        let path = glint_platform::temp::run_dir(&format!(
            "glint-lint-{name}-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if let Err(error) = std::fs::remove_dir_all(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", path);
        }
        std::fs::create_dir_all(&path).expect("temp dir");
        // Canonical: `/var` is `/private/var` on macOS, and paths are compared.
        Self(std::fs::canonicalize(&path).expect("canonical temp dir"))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Writes `text` to `rel` (folders created).
    pub(crate) fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("folders");
        }
        std::fs::write(&path, text).expect("write");
        path
    }

    /// An executable script at `rel`.
    pub(crate) fn script(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.write(rel, text);
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("chmod");
        path
    }

    /// A program at `rel` that stands in for a linter or a formatter: it notes what it is run
    /// with ([`TempDir::ran`]), then does `body` in this folder, its input in `input.txt`.
    pub(crate) fn stand_in(&self, rel: &str, body: &str) -> PathBuf {
        let here = self.0.display();
        self.script(
            rel,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{here}/args.txt'\npwd > '{here}/cwd.txt'\n\
                 cat > '{here}/input.txt'\ncd '{here}'\n{body}\n"
            ),
        )
    }

    /// `linter`, found in this folder: a [`TempDir::stand_in`] that does `body`.
    pub(crate) fn linter(&self, linter: Linter, body: &str) -> Found {
        Found {
            linter,
            program: self.stand_in(linter.id(), body),
            root: self.0.clone(),
        }
    }

    /// What this folder's stand-in was last run with, this folder written as `.`.
    pub(crate) fn ran(&self) -> Ran {
        let read = |name: &str| std::fs::read_to_string(self.0.join(name)).expect("it ran");
        let here = self.0.to_str().expect("utf-8");
        let cwd = std::fs::canonicalize(read("cwd.txt").trim()).expect("a folder");
        Ran {
            args: read("args.txt").replace(here, "."),
            cwd: cwd.to_str().expect("utf-8").replace(here, "."),
            input: read("input.txt"),
        }
    }
}

/// What a stand-in was run with.
pub(crate) struct Ran {
    /// Its arguments, each on a line of its own.
    args: String,
    /// The folder it ran in.
    pub(crate) cwd: String,
    /// What it read on its input.
    pub(crate) input: String,
}

impl Ran {
    /// Its arguments.
    pub(crate) fn args(&self) -> Vec<&str> {
        self.args.lines().collect()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", self.0);
        }
    }
}
