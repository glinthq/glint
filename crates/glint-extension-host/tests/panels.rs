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

#[test]
fn panel_updates_never_read_another_projects_merged_settings() {
    let folders = common::folders("panel_setting", "panel");
    let app = common::App::new();
    app.settings
        .lock()
        .expect("settings")
        .insert("probe.style".into(), "private".into());
    let host = common::host(&app, &folders);
    let mut info = common::views(&folders);
    info.panels = vec!["probe.activity".into()];
    let extension = host.extension(info);
    let result = extension
        .update_panel("probe.activity", &json!({"test":"setting"}))
        .wait()
        .expect("answer");
    assert!(
        result["value"].is_null(),
        "a setting from the last project crossed into the panel"
    );
}

#[test]
fn panel_response_errors_keep_the_original_parser_error() {
    use std::error::Error as _;
    let folders = common::folders("panel_error", "panel");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    let mut info = common::views(&folders);
    info.panels = vec!["probe.activity".into()];
    let result = host
        .extension(info)
        .update_panel("probe.activity", &json!({"test":"bad"}))
        .wait()
        .expect_err("bad");
    assert!(result.source().is_some_and(|e| e.is::<serde_json::Error>()));
}

#[test]
fn the_panel_example_localizes_the_state_but_keeps_user_text() {
    let folders = common::folders("panel_locale", "example-panel");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    let mut info = common::views(&folders);
    info.panels = vec!["probe.activity".into()];
    let extension = host.extension(info);
    let input = json!({"locale":"ru","tasks":[{"id":"one","title":"Build","project":"Demo","status":"idle","stage":"plan"}],
        "chats":[{"id":"two","title":"Choose","project":"Demo","status":"waiting"}]});
    let result = extension
        .update_panel("probe.activity", &input)
        .wait()
        .expect("a view");
    assert_eq!(result["sections"][0]["rows"][0]["meta"], "Ждёт");
    assert_eq!(result["sections"][1]["rows"][0]["meta"], "План");
    assert_eq!(result["sections"][1]["rows"][0]["title"], "Build");
}

#[test]
fn a_revoked_snapshot_never_reaches_the_guest() {
    let folders = common::folders("panels_revoke", "panel");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    let mut info = common::views(&folders);
    info.panels = vec!["probe.activity".into()];
    let extension = host.extension(info);
    let call = extension.update_panel_while("probe.activity", json!({"test":"trap"}), || false);
    assert!(matches!(call.wait(), Err(CallError::Off)));
    assert!(
        extension.origin().is_none(),
        "do not load a cancelled panel"
    );
    let call = extension.update_panel_while("probe.activity", json!({"test":"trap"}), {
        let allowed = std::sync::atomic::AtomicBool::new(true);
        move || allowed.swap(false, std::sync::atomic::Ordering::Relaxed)
    });
    assert!(matches!(call.wait(), Err(CallError::Off)));
    assert!(
        extension.origin().is_some(),
        "revoked while the component loaded"
    );
    assert!(matches!(
        extension
            .update_panel("probe.activity", &json!({"test":"long-error"}))
            .wait(),
        Err(CallError::Unusable(_))
    ));
}
