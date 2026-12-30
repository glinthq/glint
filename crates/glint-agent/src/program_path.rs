//! The `PATH` an agent's CLI runs with, and finds the person's programs on; and whether a
//! folder's own configuration may run in it.
//!
//! An app started from Finder or the Dock has a bare `PATH` (`/usr/bin:/bin:…`). A CLI
//! npm installed is `#!/usr/bin/env node`, `npx` runs `node`, and an agent's commands run
//! the person's `npm`, `gh` or `cargo`: with that `PATH` none of them is found. The app
//! gives the login shell's `PATH` here ([`use_source`]) and says, for each folder, what a
//! program started there gets: in a folder the person has not trusted, that `PATH` without
//! its relative entries, which would name the folder's own files.
//!
//! A folder may also carry an agent's configuration that runs programs: Claude Code's
//! `.claude/settings.json` hooks, `env` and `apiKeyHelper`, its `.mcp.json` servers. A CLI
//! started by another program shows no trust prompt of its own, so the app says which
//! folders the person trusts ([`use_trust`]), and a CLI started in any other folder is told
//! to leave the folder's configuration out ([`crate::process::Launch::untrusted_args`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use glint_platform::Platform;
use glint_platform::process::{is_executable, search};

/// For a program started in a folder (`None`: for none, as a sign-in is), the `PATH` it
/// gets; `None`: this process's own.
type Source = dyn Fn(Option<&Path>) -> Option<OsString> + Send + Sync;

static SOURCE: OnceLock<Arc<Source>> = OnceLock::new();

/// Agent CLIs, and the programs they run, find programs as `source` says from now on: for
/// a program started in a folder (`None`: in none), the `PATH` it gets, or `None` for this
/// process's own. The app passes the login shell's: whole for a trusted folder and for none,
/// without its relative entries for an untrusted one (`glint_app`'s `program_path`). It
/// is asked on the thread that starts the program, never the UI's, so it may wait for the
/// shell's first answer; it should keep that answer, since it is asked at every start.
/// Only the first call counts. Without one (tests, screenshots) every CLI keeps this
/// process's `PATH` and no shell is asked.
pub fn use_source(source: impl Fn(Option<&Path>) -> Option<OsString> + Send + Sync + 'static) {
    SOURCE.set(Arc::new(source)).ok();
}

/// Whether the person trusts a folder (a folder in it included).
type Trust = dyn Fn(&Path) -> bool + Send + Sync;

static TRUST: OnceLock<Arc<Trust>> = OnceLock::new();

/// Agent CLIs take each folder's trust as `trusted` says from now on: whether the person
/// trusts the folder, so its own configuration may run in a CLI started there. The app
/// passes its own rule (Trust Folder). It is asked on the thread that starts the program,
/// never the UI's. Only the first call counts. Without one (tests, screenshots) every folder
/// counts as trusted, as before.
pub fn use_trust(trusted: impl Fn(&Path) -> bool + Send + Sync + 'static) {
    TRUST.set(Arc::new(trusted)).ok();
}

/// Whether a CLI started in `folder` may run the folder's own configuration ([`use_trust`]).
/// Reads files: never on the UI thread.
pub fn trusted(folder: &Path) -> bool {
    TRUST.get().is_none_or(|trusted| trusted(folder))
}

/// Whether every folder counts as trusted because no rule was given ([`use_trust`]): known
/// without reading anything, so it may be asked on any thread.
pub(crate) fn every_folder_trusted() -> bool {
    TRUST.get().is_none()
}

/// The `PATH` for a program started in `folder` (`None`: in none); `None`: this process's
/// own. May wait for the login shell: never on the UI thread.
pub(crate) fn for_folder(folder: Option<&Path>) -> Option<OsString> {
    SOURCE.get().and_then(|source| source(folder))
}

/// Starts `command` with [`for_folder`]'s `PATH`, set before the program is looked up and
/// before the variables an agent's own settings add (a `PATH` there wins).
pub(crate) fn apply(command: &mut Command, folder: Option<&Path>) {
    if let Some(path) = for_folder(folder) {
        command.env("PATH", path);
    }
}

/// Finds `name` on the login shell's `PATH` as the app gives it (for no folder), in its
/// absolute folders only: a relative one (`.`, `node_modules/.bin`) would name whatever
/// folder Glint runs in. `None` without a source: nothing is asked.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    let path = for_folder(None)?;
    let pathext = std::env::var("PATHEXT").ok();
    search(
        name,
        std::env::split_paths(&path).filter(|dir| dir.is_absolute()),
        Platform::native(),
        pathext.as_deref(),
        is_executable,
    )
}
