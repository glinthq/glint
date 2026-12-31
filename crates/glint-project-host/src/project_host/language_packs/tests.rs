//! Language discovery with local signed indexes, real archives and stand-in servers.

use super::*;
use glint_base::{config, extensions};
use glint_extensions::store::stand_in::StoreStandIn;
use glint_extensions_ui::extensions_store as shop;
use glint_platform::timing::HANG_GUARD;
use gpui_kit::TestAppContext;
use std::time::Instant;

// A held lookup lets file checks finish in scheduler order without a network race.
// The model is a set of live, distinct files inside the trusted folder.
#[gpui_kit::test(iterations = 20)]
fn random_automatic_language_opens_and_closes(cx: &mut TestAppContext) {
    use glint_extensions::store::{Lookup, State};
    use std::collections::HashSet;
    let mut rng = glint_platform::seeds::Rng::new(cx.executor().rng().random::<u64>());
    let folder = glint_platform::temp::run_dir("pack-queue");
    let root = folder.join("trusted");
    std::fs::create_dir_all(&root).unwrap();
    cx.update(|cx| {
        config::init_static(cx);
        extensions::set_glint_extensions_dir(folder.join("store"), cx);
        shop::state(cx).loading = true;
    });
    let host = cx.new(|cx| ProjectHost::new(Some(root.clone()), true, cx));
    host.update(cx, |h, _| h.trusted = std::cell::OnceCell::from(true));
    let mut model = HashSet::new();
    let mut docs: Vec<Option<Entity<Document>>> = vec![None; 5];
    let mut trace = Vec::new();
    for step in 0..24 {
        let i = rng.below(docs.len());
        let close = rng.chance(30);
        trace.push((i, close));
        if close {
            if let Some(old) = docs[i].take() {
                model.remove(&old.entity_id());
            }
        } else {
            let doc = docs[i].get_or_insert_with(|| {
                let doc = cx.new(|cx| Document::new("text", None, cx));
                let path = if i == 0 {
                    folder.join("outside.demo")
                } else {
                    root.join(format!("{i}.demo"))
                };
                doc.update(cx, |doc, cx| doc.set_path(path, cx));
                doc
            });
            host.update(cx, |host, cx| host.language_opened(doc, cx));
            if i != 0 {
                model.insert(doc.entity_id());
            }
        }
        if step % 4 != 3 {
            continue;
        }
        cx.run_until_parked();
        let waiting = host.read_with(cx, |host, _| {
            host.language_pending
                .iter()
                .filter_map(|request| request.doc.upgrade())
                .map(|doc| doc.entity_id())
                .collect::<Vec<_>>()
        });
        assert_eq!(waiting.len(), model.len(), "{trace:?}");
        assert!(waiting.iter().all(|id| model.contains(id)), "{trace:?}");
        cx.update(|cx| {
            let now = cx.background_executor().now();
            let shop = shop::state(cx);
            shop.loading = false;
            shop.lookup = Some(Lookup {
                index: None,
                state: State::Unreachable("offline".into()),
            });
            shop.looked_at = Some(now);
            shop::changed(cx);
        });
        cx.run_until_parked();
        host.read_with(cx, |host, _| {
            assert!(host.language_pending.is_empty(), "{trace:?}")
        });
        model.clear();
        cx.update(|cx| shop::state(cx).loading = true);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[gpui_kit::test]
fn automatic_language_prefers_an_explicit_mode_over_installed_suffixes(cx: &mut TestAppContext) {
    let root = glint_platform::temp::run_dir("explicit-language");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("glint-extension.json"),r#"{"id":"gleam-syntax","publisher":"glint","version":"1.0.0",
      "name":"Gleam","description":"Test grammar.","license":"MIT","repository":"https://example.com/gleam","glint":">=0.5.0",
      "contributes":{"grammars":[{"language":"gleam","label":"Gleam","scopeName":"source.gleam","path":"gleam.json","extensions":[".gleam"]}]}}"#).unwrap();
    std::fs::write(
        root.join("gleam.json"),
        r#"{"scopeName":"source.gleam","patterns":[{"name":"keyword","match":"item"}]}"#,
    )
    .unwrap();
    let installed = root.join("installed");
    glint_extensions::glint::link_folder(&root, &installed, &extensions::host()).unwrap();
    cx.update(|cx| {
        config::init_static(cx);
        extensions::set_glint_extensions_dir(installed, cx);
        config::set_user_settings_text(r#"{"files.associations":{"*.gleam":"prisma"}}"#, cx);
    });
    let doc = cx.new(|cx| Document::new("item", None, cx));
    doc.update(cx, |d, cx| d.set_path(root.join("item.gleam"), cx));
    cx.update(|cx| {
        crate::language::apply_in(&doc, Some(&root), cx);
        assert_eq!(
            ProjectHost::language_need(&doc, &config::settings(cx), cx).map(|(need, _)| need),
            Some(LanguageNeed::Mode("prisma".into()))
        );
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
fn automatic_language_does_not_add_a_redundant_offer(cx: &mut TestAppContext) {
    let root = glint_platform::temp::run_dir("automatic-offer");
    std::fs::create_dir_all(&root).unwrap();
    cx.update(|cx| {
        glint_theme::init(cx);
        config::init_static(cx);
        extensions::set_glint_extensions_dir(root.join("store"), cx);
    });
    let host = cx.new(|cx| ProjectHost::new(Some(root.clone()), true, cx));
    host.update(cx, |h, cx| {
        h.trusted = std::cell::OnceCell::from(true);
        assert!(
            !h.may_offer("typescript", cx),
            "automatic lookup supersedes an offer even if the store is offline"
        );
        assert!(h.may_offer("excalidraw", cx), "unrelated offers still work");
    });
    cx.update(|cx| {
        config::set_user_settings_text(r#"{"glint.extensions.autoInstallLanguages":false}"#, cx)
    });
    host.read_with(cx, |h, cx| assert!(h.may_offer("typescript", cx)));
    cx.update(|cx|config::set_user_settings_text(r#"{"glint.extensions.autoInstallLanguages":false,"glint.extensions.disabled":["typescript"]}"#,cx));
    host.read_with(cx, |h, cx| assert!(!h.may_offer("typescript", cx)));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui_kit::test]
fn automatic_language_never_delays_an_explicit_server(cx: &mut TestAppContext) {
    cx.update(|cx| {
        config::init_static(cx);
        config::set_user_settings_text(
            r#"{"glint.lsp.servers":{"typescript":{"path":"local-tsc"}}}"#,
            cx,
        );
    });
    let doc = cx.new(|cx| Document::new("let n = 1", None, cx));
    doc.update(cx, |d, cx| d.set_path("item.ts", cx));
    cx.update(|cx| assert!(ProjectHost::language_need(&doc, &config::settings(cx), cx).is_none()));
}

#[gpui_kit::test]
fn automatic_language_keeps_external_files_out_of_a_trusted_folder(cx: &mut TestAppContext) {
    let temp = glint_platform::temp::run_dir("language-outside");
    let root = temp.join("project");
    std::fs::create_dir_all(&root).unwrap();
    let elsewhere = temp.join("outside.demo");
    std::fs::write(&elsewhere, "sample").unwrap();
    let store = StoreStandIn::start().unwrap();
    cx.update(|cx| {
        config::init_static(cx);
        extensions::set_glint_extensions_dir(temp.join("store"), cx);
        shop::use_store(store.store(), cx);
    });
    let host = cx.new(|cx| ProjectHost::new(Some(root.clone()), true, cx));
    host.update(cx, |h, _| h.trusted = std::cell::OnceCell::from(true));
    let outside = cx.new(|cx| Document::open(&elsewhere, cx));
    cx.run_until_parked();
    host.update(cx, |h, cx| h.language_opened(&outside, cx));
    cx.run_until_parked();
    assert_eq!(store.index_requests(), 0);
    #[cfg(unix)]
    {
        let alias = root.join("alias.demo");
        std::os::unix::fs::symlink(&elsewhere, &alias).unwrap();
        let through_link = cx.new(|cx| Document::open(alias, cx));
        cx.run_until_parked();
        host.update(cx, |h, cx| h.language_opened(&through_link, cx));
        cx.run_until_parked();
        assert_eq!(store.index_requests(), 0);
    }
    std::fs::remove_dir_all(temp).unwrap();
}

#[gpui_kit::test]
fn automatic_language_respects_project_associations_and_routes_its_notice(cx: &mut TestAppContext) {
    use crate::project_host::HostEvent;
    use std::cell::RefCell;
    use std::rc::Rc;

    let temp = glint_platform::temp::run_dir("language-folders");
    let root = temp.join("owner");
    let other = temp.join("other");
    let path = root.join("sample.gleam");
    std::fs::create_dir_all(root.join(".glint")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        root.join(".glint/settings.json"),
        r#"{"files.associations":{"*.gleam":"latex","*.ts":"plaintext","*.custom":"typescript"}}"#,
    )
    .unwrap();
    for file in ["sample.gleam", "sample.ts", "sample.custom"] {
        std::fs::write(root.join(file), "item").unwrap();
    }
    let store = StoreStandIn::start().unwrap();
    for id in ["latex", "gleam"] {
        let manifest = format!(
            r#"{{"id":"{id}-syntax","name":"{id}","version":"1.0.0","publisher":"glint",
            "repository":"https://github.com/glinthq/extensions","license":"MIT","glint":">=0.5.0","description":"Colors.",
            "contributes":{{"grammars":[{{"scopeName":"source.{id}","path":"test.json","language":"{id}","label":"{id}","extensions":[".{id}"]}}]}}}}"#
        );
        let grammar = format!(
            r#"{{"scopeName":"source.{id}","patterns":[{{"match":"item","name":"keyword"}}]}}"#
        );
        store
            .publish(&[
                ("glint-extension.json", manifest.as_bytes()),
                ("test.json", grammar.as_bytes()),
            ])
            .unwrap();
    }
    cx.executor().allow_parking();
    cx.update(|cx| {
        config::init_static(cx);
        config::set_project_root(Some(&other), cx);
        extensions::set_glint_extensions_dir(temp.join("store"), cx);
        shop::use_store(store.store(), cx);
    });
    let host = cx.new(|cx| ProjectHost::new(Some(root.clone()), true, cx));
    cx.update(|cx| ProjectHost::remember(&host, cx));
    host.update(cx, |h, _| h.trusted = std::cell::OnceCell::from(true));
    let notified = Rc::new(RefCell::new(Vec::new()));
    let notices = notified.clone();
    let _events = cx.update(|cx| {
        cx.subscribe(&host, move |_, event: &HostEvent, _| {
            if let HostEvent::Notify(n) = event {
                notices.borrow_mut().push(n.title.to_string());
            }
        })
    });
    let open = |path: std::path::PathBuf, cx: &mut TestAppContext| {
        let doc = cx.new(|cx| Document::open(path, cx));
        cx.run_until_parked();
        doc
    };
    let plain = open(root.join("sample.ts"), cx);
    host.update(cx, |h, cx| h.language_opened(&plain, cx));
    cx.run_until_parked();
    assert_eq!(store.index_requests(), 0, "plain text in its own folder");
    let selected = open(path, cx);
    host.update(cx, |h, cx| h.language_opened(&selected, cx));
    let until = Instant::now() + HANG_GUARD;
    loop {
        cx.run_until_parked();
        if cx.update(|cx| !extensions::glint_extensions(cx).is_empty()) {
            break;
        }
        assert!(Instant::now() < until, "no install: {:?}", store.requests());
        std::thread::yield_now();
    }
    cx.update(|cx| {
        assert_eq!(
            extensions::glint_extensions(cx)[0].record.id,
            "latex-syntax"
        );
        assert!(
            shop::peek(cx).unwrap().notices.is_empty(),
            "no unrelated window can take it"
        );
    });
    assert_eq!(notified.borrow().len(), 1);
    let custom = open(root.join("sample.custom"), cx);
    host.update(cx, |h, cx| {
        h.language_opened(&custom, cx);
        assert_eq!(custom.read(cx).language_id(), Some("typescript"));
    });
    cx.run_until_parked();
    std::fs::remove_dir_all(temp).unwrap();
}

#[gpui_kit::test]
fn automatic_language_waits_for_the_index_before_starting_a_missing_server(
    cx: &mut TestAppContext,
) {
    use glint_extensions::store::{Lookup, State};
    use glint_lsp::fake::{FakeLauncher, FakeOptions};
    let root = glint_platform::temp::run_dir("language-start");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("main.ts");
    std::fs::write(&path, "let count=4;").unwrap();
    let store = StoreStandIn::start().unwrap();
    cx.executor().allow_parking();
    cx.update(|cx| {
        config::init_static(cx);
        extensions::set_glint_extensions_dir(root.join("store"), cx);
        shop::use_store(store.store(), cx);
        shop::state(cx).loading = true;
    });
    let host = cx.new(|cx| ProjectHost::new(Some(root.clone()), true, cx));
    let doc = cx.new(|cx| Document::open(path, cx));
    cx.run_until_parked();
    host.update(cx, |host, cx| {
        host.trusted = std::cell::OnceCell::from(true);
        let mut launcher = FakeLauncher::new(FakeOptions::default());
        launcher.search_path = Some(std::ffi::OsString::new());
        host.lsp_unattended(Some(std::sync::Arc::new(launcher)), cx);
        host.language_opened(&doc, cx);
        host.lsp_open(&doc, cx);
        assert!(
            !host.lsp.docs.contains_key(&doc.entity_id()),
            "the missing server cannot have failed before the automatic lookup"
        );
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let now = cx.background_executor().now();
        let shop = shop::state(cx);
        shop.loading = false;
        shop.looked_at = Some(now);
        shop.lookup = Some(Lookup {
            index: None,
            state: State::Unreachable("offline".into()),
        });
        shop::changed(cx);
    });
    cx.run_until_parked();
    host.read_with(cx, |h, _| {
        assert!(
            h.lsp.docs.contains_key(&doc.entity_id()),
            "normal fallback when offline"
        )
    });
    std::fs::remove_dir_all(root).unwrap();
}

// No process runs here. Exercise the automatic store decision and the real signed archive.
#[gpui_kit::test]
fn automatic_language_installs_once_then_names_the_file_kind(cx: &mut TestAppContext) {
    let store = StoreStandIn::start().expect("store");
    store
        .publish(&[(
            "glint-extension.json",
            br#"{
        "id":"typescript","name":"TypeScript","version":"1.0.0","publisher":"glint",
        "repository":"https://github.com/glinthq/extensions","glint":">=0.5.0",
        "description":"Test language.","license":"MIT","contributes":{"languageServers":[
        {"id":"typescript","name":"TypeScript","languages":["typescript","typescriptreact"],
        "programs":[{"name":"tsc","args":["--lsp","--stdio"]}]}]}}"#,
        )])
        .unwrap();
    let temp = glint_platform::temp::run_dir("automatic-language");
    let root = temp.join("project");
    std::fs::create_dir_all(&root).unwrap();
    let installed = temp.join("extensions");
    cx.executor().allow_parking();
    cx.update(|cx| {
        config::init_static(cx);
        extensions::set_glint_extensions_dir(installed.clone(), cx);
        shop::use_store(store.store(), cx);
    });
    let host = cx.new(|cx| ProjectHost::new(Some(root.clone()), true, cx));
    let first = cx.new(|cx| Document::new("let n = 1;", None, cx));
    first.update(cx, |doc, cx| doc.set_path(root.join("one.ts"), cx));
    let second = cx.new(|cx| Document::new("let m = 2;", None, cx));
    second.update(cx, |doc, cx| doc.set_path(root.join("two.ts"), cx));
    host.update(cx, |host, cx| host.language_opened(&first, cx));
    cx.run_until_parked();
    assert_eq!(store.index_requests(), 0, "untrusted folder");
    host.update(cx, |host, _| host.trusted = std::cell::OnceCell::from(true));
    cx.update(|cx| {
        config::set_user_settings_text(r#"{"glint.extensions.autoInstallLanguages":false}"#, cx)
    });
    host.update(cx, |host, cx| host.language_opened(&first, cx));
    cx.run_until_parked();
    assert_eq!(store.index_requests(), 0, "user opt-out");
    cx.update(|cx| config::set_user_settings_text("{}", cx));
    host.update(cx, |host, cx| {
        host.language_opened(&first, cx);
        host.language_opened(&second, cx);
    });
    let until = Instant::now() + HANG_GUARD;
    loop {
        cx.run_until_parked();
        if cx.update(|cx| !extensions::glint_extensions(cx).is_empty()) {
            break;
        }
        assert!(Instant::now() < until, "no install: {:?}", store.requests());
        std::thread::yield_now();
    }
    assert_eq!(store.index_requests(), 1);
    host.update(cx, |host, cx| host.language_opened(&first, cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let listed = extensions::glint_extensions(cx);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].record.id, "typescript");
        let notices = &shop::peek(cx).unwrap().notices;
        assert_eq!(notices.len(), 1);
        assert_eq!(
            &*notices[0].title,
            "You opened a .ts file. Glint automatically installed the TypeScript extension."
        );
    });
    assert_eq!(
        store
            .requests()
            .iter()
            .filter(|p| p.contains(".tar.gz"))
            .count(),
        1
    );
    std::fs::remove_dir_all(temp).unwrap();
}
