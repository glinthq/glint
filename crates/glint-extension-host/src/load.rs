//! Loading an extension's component: what it imports, the API it was built for, and its compiled
//! code, cached in Glint's own folder for it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use ring::digest;
use wasmtime::Engine;
use wasmtime::component::Component;

use crate::{Api, LoadError, Origin};

/// The wasmtime this host is built with. Compiled code is cached per version, since a
/// compiled component only loads in the wasmtime that made it; `tests/cache.rs` keeps
/// this the same as `Cargo.lock`'s.
pub const WASMTIME_VERSION: &str = "51.0.2";

/// The interfaces of WASI 0.2 that Glint gives (`wit/wasi/given.wit`).
const GIVEN_WASI: [&str; 20] = [
    "wasi:io/error",
    "wasi:io/poll",
    "wasi:io/streams",
    "wasi:cli/environment",
    "wasi:cli/exit",
    "wasi:cli/stdin",
    "wasi:cli/stdout",
    "wasi:cli/stderr",
    "wasi:cli/terminal-input",
    "wasi:cli/terminal-output",
    "wasi:cli/terminal-stdin",
    "wasi:cli/terminal-stdout",
    "wasi:cli/terminal-stderr",
    "wasi:clocks/monotonic-clock",
    "wasi:clocks/wall-clock",
    "wasi:filesystem/types",
    "wasi:filesystem/preopens",
    "wasi:random/random",
    "wasi:random/insecure",
    "wasi:random/insecure-seed",
];

/// The interfaces of Glint's own API an extension may import.
const GLINT: [&str; 3] = [
    "glint:extension/host",
    "glint:extension/types",
    "glint:extension/views",
];

/// Compiles `wasm` and checks that it can run for an extension whose manifest says it
/// was built for API `api`: the API is one this Glint gives, and the component imports
/// nothing but that API and the WASI Glint gives. A manifest for an API this Glint does
/// not give is refused before anything is compiled.
pub(crate) fn compile_checked(
    engine: &Engine,
    wasm: &[u8],
    api: &str,
) -> Result<(Component, Api), LoadError> {
    Api::parse(api)?;
    let component = Component::new(engine, wasm).map_err(|error| LoadError::Invalid {
        message: error.to_string(),
    })?;
    let api = check(engine, &component, api)?;
    Ok((component, api))
}

/// Checks what the compiled `component` imports against `api` and the WASI Glint gives.
fn check(engine: &Engine, component: &Component, api: &str) -> Result<Api, LoadError> {
    let declared = Api::parse(api)?;
    for (name, _) in component.component_type().imports(engine) {
        check_import(name, declared)?;
    }
    Ok(declared)
}

fn check_import(name: &str, declared: Api) -> Result<(), LoadError> {
    let (interface, version) = name.split_once('@').unwrap_or((name, ""));
    if GLINT.contains(&interface) {
        // The component's own copy of the API says which version it was built for. A
        // newer one than the manifest says is a component this Glint cannot run either.
        let built_for = Api::parse(version)?;
        if built_for != declared {
            return Err(LoadError::Invalid {
                message: format!(
                    "its manifest says extension API {}, but it was built for {version}",
                    declared.name()
                ),
            });
        }
        return Ok(());
    }
    if GIVEN_WASI.contains(&interface) && is_wasi_0_2(version) {
        return Ok(());
    }
    // Name the package when Glint gives nothing from it, as people know them
    // (`wasi:sockets`, `wasi:http`); else the interface.
    let package = interface
        .split_once('/')
        .map_or(interface, |(package, _)| package);
    let gives_some = GIVEN_WASI
        .iter()
        .chain(GLINT.iter())
        .any(|given| given.split_once('/').map(|(p, _)| p) == Some(package));
    let name = if gives_some { interface } else { package };
    Err(LoadError::Imports {
        name: name.to_string(),
    })
}

fn is_wasi_0_2(version: &str) -> bool {
    let mut parts = version.split('.');
    parts.next() == Some("0")
        && parts.next() == Some("2")
        && parts
            .next()
            .is_some_and(|patch| patch.parse::<u64>().is_ok())
        && parts.next().is_none()
}

/// The folder of `extension`'s compiled code in Glint's cache folder `cache`:
/// `<cache>/<wasmtime version>/<extension id>`. An id that is not a plain name (it should
/// always be, but the host does not trust it to be) is replaced by a hash of it, so it
/// cannot lead out of the cache.
pub(crate) fn cache_folder(cache: &Path, extension: &str) -> PathBuf {
    let plain = !extension.is_empty()
        && !extension.starts_with('.')
        && extension
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'));
    let name = if plain {
        extension.to_string()
    } else {
        let hash = hex(digest::digest(&digest::SHA256, extension.as_bytes()).as_ref());
        format!("id-{}", &hash[..16])
    };
    cache.join(WASMTIME_VERSION).join(name)
}

/// The component at `wasm`, checked against `api` and compiled: read from Glint's cache
/// folder `cache` when it holds this very file's compiled code, else compiled and cached
/// there. Without a cache folder it is compiled every time.
///
/// The cache is never in the extension's own folder: an archive fills that folder, and
/// compiled code runs without checks (wasmtime: "arbitrary data loaded from a file may
/// trick Wasmtime into arbitrary code execution"), so only Glint may write it.
pub(crate) fn load(
    engine: &Engine,
    cache: Option<&Path>,
    extension: &str,
    wasm: &Path,
    api: &str,
) -> Result<(Component, Origin, Api), LoadError> {
    let bytes = std::fs::read(wasm).map_err(|error| LoadError::Read {
        message: error.to_string(),
    })?;
    load_bytes(engine, cache, extension, &bytes, api, |_, _| Ok(()))
}

/// [`load`] for a component already read. `accept` has the last word on a component before its
/// compiled code is cached.
pub(crate) fn load_bytes(
    engine: &Engine,
    cache: Option<&Path>,
    extension: &str,
    bytes: &[u8],
    api: &str,
    accept: impl FnOnce(&Component, Api) -> Result<(), LoadError>,
) -> Result<(Component, Origin, Api), LoadError> {
    // A manifest for an API this Glint does not give is refused before anything else.
    Api::parse(api)?;
    let name = hex(digest::digest(&digest::SHA256, bytes).as_ref());
    let cached = cache.map(|cache| cache_folder(cache, extension).join(format!("{name}.cwasm")));
    if let Some(cached) = cached.as_ref().filter(|cached| cached.is_file()) {
        // SAFETY: wasmtime runs a deserialized component without checking it, so the
        // file must be one `Component::serialize` wrote. It is: only this host writes
        // Glint's cache folder, which no extension archive or extension folder is in,
        // under the name of the SHA-256 of the component it was compiled from; and
        // wasmtime refuses one written by another version or configuration.
        match unsafe { Component::deserialize_file(engine, cached) } {
            Ok(component) => {
                let api = check(engine, &component, api)?;
                accept(&component, api)?;
                return Ok((component, Origin::Cache, api));
            }
            Err(error) => {
                log::warn!(
                    "compiled code {} is not usable ({error}); compiling again",
                    cached.display()
                );
            }
        }
    }
    let (component, api) = compile_checked(engine, bytes, api)?;
    accept(&component, api)?;
    if let (Some(cache), Some(cached)) = (cache, cached.as_ref())
        && let Err(error) = store(cache, cached, &component)
    {
        // The extension still runs; it compiles again next time.
        log::warn!("cannot cache compiled code in {}: {error}", cache.display());
    }
    Ok((component, Origin::Compiled, api))
}

/// Writes `component`'s compiled code to `path` (through a temporary file, so a
/// half-written one is never read), and removes what other components of the same
/// extension, or other wasmtime versions, left in Glint's cache folder `cache`.
fn store(cache: &Path, path: &Path, component: &Component) -> std::io::Result<()> {
    let bytes = component
        .serialize()
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let Some(folder) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(folder)?;
    // Installing and an extension that starts may cache the same code at once.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let temporary = folder.join(format!(
        ".writing-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&temporary, &bytes)?;
    std::fs::rename(&temporary, path)?;
    tidy(cache, folder, path);
    Ok(())
}

/// Removes, inside Glint's cache folder `cache` only, the folders of other wasmtime
/// versions (named as versions, `50.0.0`) and the extension's other compiled code in
/// `current`.
fn tidy(cache: &Path, current: &Path, keep: &Path) {
    if let Ok(entries) = std::fs::read_dir(cache) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let version = name.split('.').count() == 3
                && name.split('.').all(|part| part.parse::<u64>().is_ok());
            if version
                && name != WASMTIME_VERSION
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
                && let Err(error) = std::fs::remove_dir_all(entry.path())
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", entry.path());
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(current) {
        for entry in entries.flatten() {
            let path = entry.path();
            let ours = path == keep || entry.file_name().to_string_lossy().starts_with(".writing-");
            if !ours
                && entry.file_type().is_ok_and(|kind| kind.is_file())
                && let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove {:?}: {error}", path);
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_cannot_lead_out_of_the_cache() {
        let cache = Path::new("cache");
        assert_eq!(
            cache_folder(cache, "lua-tools"),
            cache.join(WASMTIME_VERSION).join("lua-tools")
        );
        for id in ["../../etc", "", ".hidden", "a/b", "A"] {
            let folder = cache_folder(cache, id);
            assert_eq!(
                folder.parent(),
                Some(cache.join(WASMTIME_VERSION).as_path())
            );
            let name = folder.file_name().and_then(|n| n.to_str()).unwrap_or("");
            assert!(name.starts_with("id-"), "{id:?} gave {name}");
        }
    }

    #[test]
    fn imports_are_named_as_people_know_them() {
        let api = Api::V0_1;
        assert_eq!(check_import("wasi:cli/stdout@0.2.12", api), Ok(()));
        assert_eq!(check_import("wasi:cli/stdout@0.2.0", api), Ok(()));
        assert_eq!(check_import("glint:extension/host@0.1.0", api), Ok(()));
        assert_eq!(
            check_import("wasi:sockets/tcp@0.2.12", api),
            Err(LoadError::Imports {
                name: "wasi:sockets".into()
            })
        );
        assert_eq!(
            check_import("wasi:cli/run@0.2.12", api),
            Err(LoadError::Imports {
                name: "wasi:cli/run".into()
            })
        );
        assert_eq!(
            check_import("wasi:cli/stdout@0.3.0", api),
            Err(LoadError::Imports {
                name: "wasi:cli/stdout".into()
            })
        );
        assert_eq!(
            check_import("glint:extension/host@0.4.0", api),
            Err(LoadError::NeedsNewerGlint {
                api: "0.4.0".into()
            })
        );
    }
}
