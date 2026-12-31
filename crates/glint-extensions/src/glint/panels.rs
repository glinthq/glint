//! The entry point, permissions and component must agree before a panel can run.
use super::{Manifest, System, link_folder, permissions::sentences, test_host};
use crate::store::permissions::{identities, new_sentences};
use crate::tools::Arch;
use glint_l10n::Locale;
use glint_platform::Platform;
use serde_json::{Value, json};
use std::path::Path;

fn example() -> Value {
    json!({
        "id":"activity","name":"Activity","publisher":"glint","version":"1.0.0",
        "description":"Project activity.","license":"MIT",
        "repository":"https://github.com/glinthq/extensions","glint":">=0.5.0",
        "code":{"api":"0.2","wasm":"module.wasm"},
        "contributes":{"panels":[{"id":"activity.show","title":"Activity",
            "l10n":{"ru":{"title":"Активность"}},"statusBar":true,"access":["chats"]}]}
    })
}

#[test]
fn panels_require_code_scoped_ids_and_named_access() {
    let read =
        |value: &Value| Manifest::parse(Path::new("sample"), &value.to_string(), &test_host());
    let raw = example();
    let manifest = read(&raw).expect("a native panel");
    assert_eq!(
        manifest
            .code_info(Path::new("sample"))
            .expect("code")
            .panels,
        ["activity.show"]
    );
    assert_eq!(manifest.panels[0].ru.as_deref(), Some("Активность"));
    for (field, value) in [
        ("id", json!("other.show")),
        ("title", json!("")),
        ("title", json!("one\ntwo")),
        ("statusBar", json!("yes")),
        ("access", json!(["run"])),
        ("access", json!(["reply"])),
        ("access", json!(["chats", "chats"])),
        ("unknown", json!(false)),
    ] {
        let mut bad = raw.clone();
        bad["contributes"]["panels"][0][field] = value;
        read(&bad).expect_err(field);
    }
    let mut without = raw.clone();
    without.as_object_mut().expect("object").remove("code");
    read(&without).expect_err("no code");
    let mut old = raw.clone();
    old["code"]["api"] = json!("0.1");
    read(&old).expect_err("an old API");
    let mut same = raw.clone();
    same["contributes"]["panels"]
        .as_array_mut()
        .expect("panels")
        .push(raw["contributes"]["panels"][0].clone());
    read(&same).expect_err("duplicate");
    let mut collision = raw;
    collision["contributes"]["commands"] = json!([{"id":"activity.show","title":"First"}]);
    read(&collision).expect_err("the panel would shadow a command");
}

#[test]
fn panel_rights_are_reviewed_independently_in_both_languages() {
    let host = test_host();
    let read = |raw: &Value| {
        let manifest =
            Manifest::parse(Path::new("sample"), &raw.to_string(), &host).expect("panel");
        sentences(
            &manifest,
            System::new(Platform::Mac, Arch::Aarch64),
            &host,
            &|_| None,
        )
    };
    let mut raw = example();
    let first = read(&raw);
    let accepted = identities(&first);
    raw["contributes"]["panels"][0]["access"] =
        json!(["chats", "tasks", "reply", "storage", "notifications"]);
    let later = read(&raw);
    assert_eq!(new_sentences(&accepted, &later).len(), 4);
    for item in &later {
        assert_ne!(item.text(Locale::En), item.text(Locale::Ru));
        assert_ne!(item.wanted(Locale::En), item.wanted(Locale::Ru));
    }
}

#[test]
fn panel_permission_uses_the_same_localized_title_as_the_tool() {
    let host = test_host();
    let manifest =
        Manifest::parse(Path::new("sample"), &example().to_string(), &host).expect("panel");
    let said = sentences(
        &manifest,
        System::new(Platform::Mac, Arch::Aarch64),
        &host,
        &|_| None,
    );
    let panel = said
        .iter()
        .find(|s| s.identity == "panel activity.show")
        .expect("the panel");
    assert_eq!(panel.text(Locale::Ru), "Добавляет панель «Активность»");
    assert_eq!(panel.wanted(Locale::Ru), "добавить панель «Активность»");
}

#[test]
fn linking_checks_the_panel_function_before_installing() {
    let here = glint_platform::temp::run_dir("glint-extensions").join("link_panel");
    let source = here.join("source");
    let root = here.join("installed");
    std::fs::create_dir_all(&source).expect("source");
    std::fs::write(source.join("glint-extension.json"), example().to_string()).expect("manifest");
    let wasm = source.join("module.wasm");
    std::fs::write(
        &wasm,
        include_bytes!("../../../glint-extension-host/tests/fixtures/views.wasm"),
    )
    .expect("an ordinary component");
    link_folder(&source, &root, &test_host()).expect_err("no panel export");
    assert!(super::installed::records(&root).is_empty());
    std::fs::write(
        &wasm,
        include_bytes!("../../../glint-extension-host/tests/fixtures/panel.wasm"),
    )
    .expect("a panel component");
    let installed = link_folder(&source, &root, &test_host()).expect("install");
    assert_eq!(installed.manifest.panels.len(), 1);
    assert_eq!(super::installed::records(&root).len(), 1);
}

#[test]
fn a_linked_manifest_cannot_gain_panel_access_at_reload() {
    let here = glint_platform::temp::run_dir("glint-extensions").join("panel_upgrade");
    let source = here.join("extension");
    let root = here.join("installed");
    std::fs::create_dir_all(&source).expect("source");
    let manifest = source.join("glint-extension.json");
    let mut raw = example();
    std::fs::write(&manifest, raw.to_string()).expect("manifest");
    std::fs::write(
        source.join("module.wasm"),
        include_bytes!("../../../glint-extension-host/tests/fixtures/panel.wasm"),
    )
    .expect("component");
    link_folder(&source, &root, &test_host()).expect("original");
    raw["contributes"]["panels"][0]["access"] = json!(["chats", "reply"]);
    std::fs::write(&manifest, raw.to_string()).expect("changed");
    assert!(
        super::installed::list(&root, &test_host())[0]
            .extension
            .is_err(),
        "an unreviewed capability must not run"
    );
    link_folder(&source, &root, &test_host()).expect("explicit reinstall");
    super::installed::list(&root, &test_host())[0]
        .extension
        .as_ref()
        .expect("a reviewed change");
}
