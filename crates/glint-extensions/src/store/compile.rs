//! Building an extension's component from its source, as the registry's CI does: a component an
//! author uploaded is never taken.
//!
//! `cargo build` runs the author's build scripts and macros. CI therefore builds
//! as a user of its own, on a machine with no secret (the registry's `check.yml`
//! and `publish.yml`), and hands the component over as a file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use glint_platform::process::{Spawn as _, command};
use serde_json::Value;

/// The target an extension is built for.
pub const TARGET: &str = "wasm32-wasip2";

static NEXT: AtomicU32 = AtomicU32::new(0);

/// Why an extension's component was not built.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Its folder has no crate to build.
    #[error("the folder has no {0}: the registry builds an extension's code from its source")]
    NoSource(&'static str),
    /// Cargo could not start.
    #[error("{program}: {source}", program = .program.display())]
    Start {
        /// The program tried.
        program: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// Cargo ran and failed: the end of what it said.
    #[error("the code does not build:\n{0}")]
    Failed(String),
    /// The crate made no component.
    #[error(
        "cargo built no .wasm file: the crate must be a library with crate-type = [\"cdylib\"]"
    )]
    NoComponent,
    /// The component could not be read.
    #[error("{path}: {source}", path = .path.display())]
    Read {
        /// The component.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
}

/// Builds the component of the extension in `folder` from its source, with the
/// program `cargo` and the versions its `Cargo.lock` pins. Nothing is written in
/// `folder`.
pub fn component(cargo: &Path, folder: &Path) -> Result<Vec<u8>, Error> {
    for file in ["Cargo.toml", "Cargo.lock"] {
        if !folder.join(file).is_file() {
            return Err(Error::NoSource(file));
        }
    }
    let read = |path: &Path, source| Error::Read {
        path: path.to_path_buf(),
        source,
    };
    let folder = folder
        .canonicalize()
        .map(|path| crate::glint::installed::without_verbatim(&path))
        .map_err(|source| read(folder, source))?;
    let target = glint_platform::temp::run_dir(&format!(
        "glint-store-build-{}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let built = build(cargo, &folder, &target);
    if let Err(error) = std::fs::remove_dir_all(&target)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {}: {error}", target.display());
    }
    built
}

fn build(cargo: &Path, folder: &Path, target: &Path) -> Result<Vec<u8>, Error> {
    let output = command(cargo)
        .args([
            "build",
            "--release",
            "--locked",
            "--target",
            TARGET,
            "--message-format",
            "json-render-diagnostics",
            "--target-dir",
        ])
        .arg(target)
        .current_dir(folder)
        .env("CARGO_ENCODED_RUSTFLAGS", neutral_paths(folder))
        .output_alone()
        .map_err(|source| Error::Start {
            program: cargo.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = said.lines().collect();
        let from = lines.len().saturating_sub(40);
        return Err(Error::Failed(lines[from..].join("\n")));
    }
    let messages = String::from_utf8_lossy(&output.stdout);
    let path = component_in(&messages, &folder.join("Cargo.toml")).ok_or(Error::NoComponent)?;
    std::fs::read(&path).map_err(|source| Error::Read { path, source })
}

/// The flags that keep this machine's folders out of a component (a panic names
/// its source file), so that the same source gives the same bytes anywhere.
fn neutral_paths(folder: &Path) -> OsString {
    let home = |variable: &str, default: &str| {
        std::env::var_os(variable).map(PathBuf::from).or_else(|| {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(PathBuf::from(home).join(default))
        })
    };
    let mut flags = OsString::new();
    for (from, to) in [
        (home("CARGO_HOME", ".cargo"), "/cargo"),
        (home("RUSTUP_HOME", ".rustup"), "/rustup"),
        (Some(folder.to_path_buf()), "/extension"),
    ] {
        let Some(from) = from else { continue };
        if !flags.is_empty() {
            // What CARGO_ENCODED_RUSTFLAGS puts between two flags.
            flags.push("\u{1f}");
        }
        flags.push("--remap-path-prefix=");
        flags.push(from);
        flags.push("=");
        flags.push(to);
    }
    flags
}

/// The `.wasm` file that cargo's `messages` say the crate of `manifest` made.
fn component_in(messages: &str, manifest: &Path) -> Option<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["manifest_path"]
                    .as_str()
                    .is_some_and(|path| Path::new(path) == manifest)
        })
        .filter_map(|message| {
            message["filenames"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .find(|file| file.ends_with(".wasm"))
                .map(PathBuf::from)
        })
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_component_is_the_crates_own() {
        let messages = r#"{"reason":"compiler-artifact","manifest_path":"/dep/Cargo.toml","filenames":["/t/dep.wasm"]}
not json
{"reason":"build-script-executed","manifest_path":"/ext/Cargo.toml"}
{"reason":"compiler-artifact","manifest_path":"/ext/Cargo.toml","filenames":["/t/build-script"]}
{"reason":"compiler-artifact","manifest_path":"/ext/Cargo.toml","filenames":["/t/ext.d","/t/ext.wasm"]}
{"reason":"build-finished","success":true}"#;
        assert_eq!(
            component_in(messages, Path::new("/ext/Cargo.toml")),
            Some(PathBuf::from("/t/ext.wasm"))
        );
        assert_eq!(component_in(messages, Path::new("/other/Cargo.toml")), None);
    }
}
