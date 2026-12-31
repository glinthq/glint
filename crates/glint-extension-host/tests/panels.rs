//! The optional panel ABI must not grant Glint's editor or file operations to a render.
use crate::common;
use glint_extension_host::{Api, CallError, LoadError};
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};

#[test]
fn panels_need_the_export_and_a_declaration() {
    let folders = common::folders("panels_check", "views");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    let wasm = std::fs::read(common::fixture("views")).expect("a regular extension");
    assert_eq!(host.check(&wasm, "0.2"), Ok(Api::V0_2));
    assert!(matches!(
        host.check_panels(&wasm, "0.2"),
        Err(LoadError::Invalid { .. })
    ));
    let extension = host.extension(common::views(&folders));
    assert!(matches!(
        extension
            .update_panel("probe.activity", &Value::Null)
            .wait(),
        Err(CallError::Refused(_))
    ));
    assert!(extension.origin().is_none());
}

#[test]
fn a_panel_runs_in_isolation_and_recovers_from_bad_output() {
    let folders = common::folders("panels_run", "panel");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    let wasm = std::fs::read(common::fixture("panel")).expect("a panel extension");
    assert_eq!(host.check_panels(&wasm, "0.2"), Ok(Api::V0_2));
    let mut info = common::views(&folders);
    info.panels = vec!["probe.activity".into()];
    let extension = host.extension(info);
    let render = |value: &Value| {
        extension
            .update_panel("probe.activity", value)
            .wait_for(HANG_GUARD)
            .expect("the extension answers before the hang guard")
    };
    assert!(matches!(
        render(&json!({"test":"bad"})),
        Err(CallError::Unusable(_))
    ));
    assert!(matches!(
        render(&json!({"test":"large"})),
        Err(CallError::Unusable(_))
    ));
    assert!(matches!(
        render(&json!({"test":"fail"})),
        Err(CallError::Failed(_))
    ));
    assert!(matches!(
        render(&json!({"test":"trap"})),
        Err(CallError::Stopped { .. })
    ));
    for _ in 0..2 {
        let input = json!({"test":"isolation"});
        let answer = render(&input).expect("each panel call has only its input");
        assert_eq!(
            answer,
            json!({"id":"probe.activity","first":true,"isolated":true})
        );
    }
    assert!(matches!(
        render(&json!("x".repeat(5 * 1024 * 1024))),
        Err(CallError::Refused(_))
    ));
}

#[test]
fn the_panel_contract_matches_the_sdk() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let guest = root.join("../../infra/extensions-registry/api/wit/panels/panel.wit");
    let host = root.join("wit/panels/panel.wit");
    assert_eq!(
        std::fs::read_to_string(host).expect("the host's world"),
        std::fs::read_to_string(guest).expect("the guest's world")
    );
}
