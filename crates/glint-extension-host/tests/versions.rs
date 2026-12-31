//! What this Glint cannot run (a component or a manifest for a newer API, one that imports the
//! network, one without the functions Glint calls) is refused in words that say why, by the install
//! and by the first call alike.

use crate::common;

use common::App;
use glint_extension_host::{Api, CallError, LoadError};
use serde_json::Value;

#[test]
fn what_cannot_run_is_refused_at_install_and_at_the_first_call() {
    for (component, api, words, sentence) in [
        (
            "newer-api",
            "0.1",
            "Needs a newer Glint",
            "The Lua Tools extension needs a newer Glint.",
        ),
        (
            "probe",
            "0.3",
            "Needs a newer Glint",
            "The Lua Tools extension needs a newer Glint.",
        ),
        (
            "sockets",
            "0.1",
            "imports wasi:sockets, which Glint does not give",
            "The Lua Tools extension cannot run: imports wasi:sockets, which Glint does not give.",
        ),
    ] {
        let folders = common::folders(&format!("what_cannot_run_{component}"), component);
        let app = App::new();
        let host = common::host(&app, &folders);
        let wasm = std::fs::read(common::fixture(component)).expect("component");
        let refused = host.check(&wasm, api).expect_err(component);
        assert_eq!(refused.to_string(), words, "{component}");

        let mut info = common::probe(&folders);
        info.api = api.into();
        let error = host
            .extension(info)
            .run_command("probe.print", &Value::Null)
            .wait()
            .expect_err(component);
        assert_eq!(error, CallError::Load(refused), "{component}");
        assert_eq!(error.sentence("Lua Tools"), sentence);
        assert!(
            !common::compiled(&folders).exists(),
            "{component}: no compiled code is kept of what cannot run"
        );
    }
}

#[test]
fn installing_takes_a_component_with_the_functions_glint_calls() {
    let folders = common::folders("installing_takes_a_component", "probe");
    let host = common::host(&App::new(), &folders);
    let probe = std::fs::read(common::fixture("probe")).expect("component");
    assert_eq!(host.check(&probe, "0.1"), Ok(Api::V0_1));
    // A component with nothing in it: it imports nothing, and exports none of them.
    let empty = host.check(b"\0asm\x0d\x00\x01\x00", "0.1");
    assert!(matches!(empty, Err(LoadError::Invalid { .. })), "{empty:?}");
}
