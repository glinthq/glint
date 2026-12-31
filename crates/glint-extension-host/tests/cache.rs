//! No code runs before an extension's first call; the first call compiles and caches the compiled
//! code in Glint's own folder for it (`<cache>/<wasmtime version>/<extension id>/`); a second start
//! of Glint uses the cache, and a changed component or another wasmtime compiles again. Compiled
//! code runs without checks, so nothing in an extension's own folder, which an archive fills, is
//! ever taken for it.

use crate::common;

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{App, Folders};
use glint_extension_host::{
    Api, CallError, Host, HostOptions, LoadError, Origin, WASMTIME_VERSION,
};
use glint_platform::timing::HANG_GUARD;
use ring::digest;
use serde_json::Value;

/// The probe's compiled code in the test's cache folder.
fn cached(folders: &Folders) -> Vec<PathBuf> {
    let folder = common::compiled(folders)
        .join(WASMTIME_VERSION)
        .join("probe");
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.sort();
    files
}

/// Every name in the extension's folder but its component.
fn written_into(extension: &Path) -> Vec<String> {
    std::fs::read_dir(extension)
        .expect("the extension's folder")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "extension.wasm")
        .collect()
}

/// Runs the probe's command on `host`, and says where its code came from.
fn run(host: &Host, folders: &Folders) -> Option<Origin> {
    let probe = host.extension(common::probe(folders));
    assert_eq!(probe.origin(), None, "no code runs before the first call");
    probe
        .run_command("probe.print", &Value::Null)
        .wait()
        .expect("the probe runs");
    let origin = probe.origin();
    // The probe's thread ends by itself after its handle is gone. Until then Windows lets nobody
    // write or remove the compiled code it runs.
    drop(probe);
    let started = Instant::now();
    for file in cached(folders) {
        while let Err(error) = OpenOptions::new().write(true).open(&file) {
            assert!(started.elapsed() < HANG_GUARD, "{file:?} is held: {error}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    origin
}

#[test]
fn compiled_code_is_cached_and_never_stale() {
    let folders = common::folders("compiled_code_is_cached", "probe");
    let app = App::new();
    // Every host is a start of Glint.
    let start = || common::host(&app, &folders);
    let older = common::compiled(&folders).join("50.0.0");
    std::fs::create_dir_all(older.join("probe")).expect("an older wasmtime's cache");
    std::fs::write(older.join("probe").join("old.cwasm"), b"old").expect("old code");

    let first = start();
    let _probe = first.extension(common::probe(&folders));
    assert_eq!(
        cached(&folders),
        Vec::<PathBuf>::new(),
        "nothing is compiled before the first call"
    );
    assert_eq!(run(&first, &folders), Some(Origin::Compiled));
    let files = cached(&folders);
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0].extension().and_then(|e| e.to_str()), Some("cwasm"));
    assert!(!older.exists(), "an older wasmtime's cache is removed");

    assert_eq!(run(&start(), &folders), Some(Origin::Cache));
    assert_eq!(cached(&folders), files);

    // A cache file that is not compiled code is compiled over.
    std::fs::write(&files[0], b"not compiled code").expect("break the cache");
    assert_eq!(run(&start(), &folders), Some(Origin::Compiled));
    assert_eq!(run(&start(), &folders), Some(Origin::Cache));

    // The same component with a custom section added at its end: another file.
    let wasm = folders.extension.join("extension.wasm");
    let mut bytes = std::fs::read(&wasm).expect("component");
    bytes.extend_from_slice(&[0x00, 0x05, 0x04, b'n', b'o', b't', b'e']);
    std::fs::write(&wasm, bytes).expect("changed component");
    assert_eq!(run(&start(), &folders), Some(Origin::Compiled));
    let after = cached(&folders);
    assert_eq!(
        after.len(),
        1,
        "the old compiled code is removed: {after:?}"
    );
    assert_ne!(after, files);

    // Without a folder for compiled code there is no other place for it.
    let without = || Host::with_options(app.clone(), HostOptions::default()).expect("host");
    assert_eq!(run(&without(), &folders), Some(Origin::Compiled));
    assert_eq!(run(&without(), &folders), Some(Origin::Compiled));
    assert_eq!(
        written_into(&folders.extension),
        Vec::<String>::new(),
        "nothing is ever written into the extension's folder"
    );
}

#[test]
fn compiled_code_in_the_extension_folder_is_never_run() {
    // An extension whose own component Glint refuses brings, in its folder, the probe's
    // compiled code under the name the cache would give its component.
    let donor = common::folders("compiled_code_in_the_extension_folder_donor", "probe");
    common::host(&App::new(), &donor)
        .extension(common::probe(&donor))
        .run_command("probe.print", &Value::Null)
        .wait()
        .expect("the probe compiles");
    let compiled = cached(&donor).pop().expect("the probe's compiled code");

    let folders = common::folders("compiled_code_in_the_extension_folder", "newer-api");
    let wasm = std::fs::read(folders.extension.join("extension.wasm")).expect("component");
    let name: String = digest::digest(&digest::SHA256, &wasm)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let planted = folders
        .extension
        .join(format!(".compiled-{WASMTIME_VERSION}"));
    std::fs::create_dir_all(&planted).expect("a folder in the extension");
    std::fs::copy(&compiled, planted.join(format!("{name}.cwasm"))).expect("plant");

    let app = App::new();
    let newer = common::host(&app, &folders).extension(common::probe(&folders));
    assert!(
        matches!(
            newer.run_command("probe.print", &Value::Null).wait(),
            Err(CallError::Load(LoadError::NeedsNewerGlint { .. }))
        ),
        "the extension's own component is what runs, and it is refused"
    );
    assert!(
        !app.lines()
            .contains(&"hello from the extension".to_string())
    );
}

#[test]
fn installing_fills_the_cache() {
    let folders = common::folders("installing_fills_the_cache", "probe");
    let app = App::new();
    let wasm = std::fs::read(folders.extension.join("extension.wasm")).expect("component");
    let install = |api| common::host(&app, &folders).check_and_keep("probe", &wasm, api);

    // Refused for its API, and for the function 0.2 has and it does not: nothing is kept.
    install("0.4").expect_err("an API this Glint does not give");
    install("0.2").expect_err("a component of another API than its manifest says");
    let empty = common::host(&app, &folders).check_and_keep("probe", b"\0asm\x0d\0\x01\0", "0.2");
    assert!(matches!(empty, Err(LoadError::Invalid { .. })), "{empty:?}");
    assert_eq!(cached(&folders), Vec::<PathBuf>::new());

    assert_eq!(install("0.1"), Ok(Api::V0_1));
    let files = cached(&folders);
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(
        run(&common::host(&app, &folders), &folders),
        Some(Origin::Cache),
        "the first call reads what installing compiled"
    );

    // Installing the same component again keeps what is there.
    let written = |file: &Path| {
        std::fs::metadata(file)
            .and_then(|m| m.modified())
            .expect("a time")
    };
    let before = written(&files[0]);
    assert_eq!(install("0.1"), Ok(Api::V0_1));
    assert_eq!(cached(&folders), files);
    assert_eq!(written(&files[0]), before, "it is not compiled again");
}

#[test]
fn the_cache_is_named_for_the_wasmtime_in_the_lock_file() {
    let lock = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("Cargo.lock"),
    )
    .expect("Cargo.lock");
    let version = lock
        .split("[[package]]")
        .find(|package| package.contains("\nname = \"wasmtime\"\n"))
        .and_then(|package| {
            package
                .lines()
                .find_map(|line| line.strip_prefix("version = \""))
                .map(|rest| rest.trim_end_matches('"').to_string())
        })
        .expect("wasmtime in Cargo.lock");
    assert_eq!(WASMTIME_VERSION, version);
}
